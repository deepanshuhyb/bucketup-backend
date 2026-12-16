use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::{
    dto::{
        Appliance, GeneratePlanRequest, PantryStapleDto, ShoppingTripDto, StorageType,
        TripGroceryItemDto,
    },
    solver::{
        filter::effective_shelf_life_days,
        packer::{build_store_search_url, pack_ingredient},
        spoilage::compute_storage_tip,
        types::{CatalogSnapshot, MealAssignment, ShoppingWindow},
    },
};

pub struct AggregationOutput {
    pub trips: Vec<ShoppingTripDto>,
    pub total_cost_minor_units: i32,
    pub pantry_used_items: Vec<PantryStapleDto>,
}

/// Scales recipe ingredients, subtracts pantry staples, assigns bulk staples to Trip 1
/// (rolling remaining grams across Trips 2+), and packs perishables per window.
pub fn aggregate_trips(
    windows: &[ShoppingWindow],
    meals: &[MealAssignment],
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
    price_overrides: &BTreeMap<Uuid, i32>,
    plan_month: i32,
) -> AggregationOutput {
    let pantry_ids: BTreeSet<Uuid> = req.pantry_ingredient_ids.iter().copied().collect();
    let has_fridge = req.appliances.contains(&Appliance::Fridge);
    let has_freezer = req.appliances.contains(&Appliance::Freezer);

    // Track (trip_index, ingredient_id) -> (total_qty, first_day, last_day)
    let mut usage_per_trip: BTreeMap<(i32, Uuid), (i32, i32, i32)> = BTreeMap::new();
    let mut used_pantry_ids: BTreeSet<Uuid> = BTreeSet::new();

    for m in meals {
        // Batch leftover lunch is already cooked during the previous dinner (2x servings)
        if m.is_batch_leftover {
            continue;
        }
        let Some(recipe) = catalog.recipes.get(&m.recipe_id) else {
            continue;
        };
        let scale = (m.servings as f64) / (recipe.base_servings.max(1) as f64);

        for line in &recipe.ingredients {
            if line.is_optional {
                continue;
            }
            if pantry_ids.contains(&line.ingredient_id) {
                used_pantry_ids.insert(line.ingredient_id);
                continue;
            }
            let scaled_qty = ((line.quantity_base as f64) * scale).ceil().max(1.0) as i32;
            let entry = usage_per_trip
                .entry((m.trip_index, line.ingredient_id))
                .or_insert((0, m.day, m.day));
            entry.0 += scaled_qty;
            entry.1 = entry.1.min(m.day);
            entry.2 = entry.2.max(m.day);
        }
    }

    // Subtract "Clear My Fridge" carryover inventory from Trip 1 first (or bulk totals)
    let mut carryover_map: BTreeMap<Uuid, i32> = BTreeMap::new();
    for item in &req.carryover_inventory {
        if item.quantity_base > 0 {
            *carryover_map.entry(item.ingredient_id).or_insert(0) += item.quantity_base;
        }
    }

    // Deduct carryover from Trip 1 perishable usage first, then bulk totals
    for (&(t_idx, ing_id), entry) in &mut usage_per_trip {
        if t_idx == 1 {
            if let Some(avail) = carryover_map.get_mut(&ing_id) {
                let deduct = (*avail).min(entry.0);
                entry.0 -= deduct;
                *avail -= deduct;
            }
        }
    }
    usage_per_trip.retain(|_, v| v.0 > 0);

    // Identify bulk staples (pantry storage and effective shelf life >= total plan days)
    let mut bulk_totals: BTreeMap<Uuid, i32> = BTreeMap::new();
    let mut is_bulk_map: BTreeMap<Uuid, bool> = BTreeMap::new();

    for (&(_trip_idx, ing_id), &(qty, _, _)) in &usage_per_trip {
        let is_bulk = is_bulk_map.entry(ing_id).or_insert_with(|| {
            catalog
                .ingredients
                .get(&ing_id)
                .map(|ing| {
                    ing.storage_type == StorageType::Pantry
                        && effective_shelf_life_days(ing, catalog, has_fridge, has_freezer)
                            >= req.days
                })
                .unwrap_or(false)
        });
        if *is_bulk {
            *bulk_totals.entry(ing_id).or_insert(0) += qty;
        }
    }
    for (ing_id, total_req) in &mut bulk_totals {
        if let Some(avail) = carryover_map.get_mut(ing_id) {
            let deduct = (*avail).min(*total_req);
            *total_req -= deduct;
            *avail -= deduct;
        }
    }
    bulk_totals.retain(|_, qty| *qty > 0);

    // Pack bulk items once on Trip 1
    let mut trip1_bulk_items: Vec<TripGroceryItemDto> = Vec::new();
    for (ing_id, total_req) in &bulk_totals {
        let Some(ing) = catalog.ingredients.get(ing_id) else {
            continue;
        };
        let packs = catalog
            .packs_by_ingredient
            .get(ing_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let cover = pack_ingredient(*total_req, packs, price_overrides);
        trip1_bulk_items.push(TripGroceryItemDto {
            ingredient_id: ing.id,
            canonical_name: ing.canonical_name.clone(),
            category: ing.category,
            base_unit: ing.base_unit,
            required_quantity_base: *total_req,
            purchased_quantity_base: cover.purchased_quantity_base,
            leftover_quantity_base: cover.leftover_quantity_base,
            line_total_minor_units: cover.total_cost_minor_units,
            is_bulk_staple: true,
            carried_over_from_trip_1: false,
            is_in_season: ing.peak_seasons.contains(&plan_month),
            packs: cover.packs,
            storage_tip: None,
            store_search_url: build_store_search_url(&catalog.search_url_template, &ing.canonical_name),
        });
    }

    let mut trips = Vec::with_capacity(windows.len());
    let mut grand_total = 0i32;

    for w in windows {
        let mut items: Vec<TripGroceryItemDto> = Vec::new();

        if w.trip_index == 1 {
            items.extend(trip1_bulk_items.clone());
        } else {
            // Show carried-over bulk items with 0 cost so users know why they aren't re-bought
            for (&(t_idx, ing_id), &(qty, _, _)) in &usage_per_trip {
                if t_idx == w.trip_index && *is_bulk_map.get(&ing_id).unwrap_or(&false) {
                    if let Some(ing) = catalog.ingredients.get(&ing_id) {
                        items.push(TripGroceryItemDto {
                            ingredient_id: ing.id,
                            canonical_name: ing.canonical_name.clone(),
                            category: ing.category,
                            base_unit: ing.base_unit,
                            required_quantity_base: qty,
                            purchased_quantity_base: 0,
                            leftover_quantity_base: 0,
                            line_total_minor_units: 0,
                            is_bulk_staple: true,
                            carried_over_from_trip_1: true,
                            is_in_season: ing.peak_seasons.contains(&plan_month),
                            packs: Vec::new(),
                            storage_tip: None,
                            store_search_url: build_store_search_url(
                                &catalog.search_url_template,
                                &ing.canonical_name,
                            ),
                        });
                    }
                }
            }
        }

        // Perishables for this specific shopping window
        for (&(t_idx, ing_id), &(qty, first_day, last_day)) in &usage_per_trip {
            if t_idx != w.trip_index || *is_bulk_map.get(&ing_id).unwrap_or(&false) {
                continue;
            }
            let Some(ing) = catalog.ingredients.get(&ing_id) else {
                continue;
            };
            let packs = catalog
                .packs_by_ingredient
                .get(&ing_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let cover = pack_ingredient(qty, packs, price_overrides);
            let storage_tip = compute_storage_tip(
                ing,
                first_day,
                last_day,
                w.start_day,
                has_fridge,
                has_freezer,
            );

            items.push(TripGroceryItemDto {
                ingredient_id: ing.id,
                canonical_name: ing.canonical_name.clone(),
                category: ing.category,
                base_unit: ing.base_unit,
                required_quantity_base: qty,
                purchased_quantity_base: cover.purchased_quantity_base,
                leftover_quantity_base: cover.leftover_quantity_base,
                line_total_minor_units: cover.total_cost_minor_units,
                is_bulk_staple: false,
                carried_over_from_trip_1: false,
                is_in_season: ing.peak_seasons.contains(&plan_month),
                packs: cover.packs,
                storage_tip,
                store_search_url: build_store_search_url(
                    &catalog.search_url_template,
                    &ing.canonical_name,
                ),
            });
        }

        // Sort aisle-grouped: category ASC, then canonical_name ASC
        items.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| a.canonical_name.cmp(&b.canonical_name))
        });

        let subtotal: i32 = items.iter().map(|i| i.line_total_minor_units).sum();
        grand_total += subtotal;

        let label = if w.trip_index == 1 && windows.len() > 1 {
            format!("Trip 1 · Day 1 Bulk + Fresh (Days 1–{})", w.end_day)
        } else if windows.len() == 1 {
            format!("Trip 1 · Full Plan (Days 1–{})", w.end_day)
        } else {
            format!(
                "Trip {} · Day {} Fresh Restock (Days {}–{})",
                w.trip_index, w.start_day, w.start_day, w.end_day
            )
        };

        trips.push(ShoppingTripDto {
            trip_index: w.trip_index,
            label,
            start_day: w.start_day,
            end_day: w.end_day,
            subtotal_minor_units: subtotal,
            items,
        });
    }

    let pantry_used_items = used_pantry_ids
        .into_iter()
        .filter_map(|id| catalog.ingredients.get(&id))
        .map(|ing| PantryStapleDto {
            ingredient_id: ing.id,
            slug: ing.slug.clone(),
            canonical_name: ing.canonical_name.clone(),
            category: ing.category,
            base_unit: ing.base_unit,
        })
        .collect();

    AggregationOutput {
        trips,
        total_cost_minor_units: grand_total,
        pantry_used_items,
    }
}
