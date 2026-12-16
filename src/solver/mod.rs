pub mod aggregator;
pub mod budget;
pub mod chunker;
pub mod filter;
pub mod packer;
pub mod selector;
pub mod spoilage;
pub mod types;

use std::collections::{BTreeMap, BTreeSet};

use chrono::Datelike;
use uuid::Uuid;

use crate::{
    dto::{
        Appliance, DayMealScheduleDto, GeneratePlanRequest, LockedMealDto, MacroScoreboardDto,
        MealSlot, PlanResponse, PlannedMealDto, RecipeDetailDto, RecipeIngredientLineDto,
        RefreshWeekRequest, RollingWeekSummaryDto, RunItBackRequest, SwapPlanRequest,
    },
    error::ApiError,
    solver::{
        budget::optimize_for_budget,
        chunker::build_shopping_windows,
        filter::filter_recipes,
        selector::{meal_key, select_window_meals, slots_for_meals_per_day},
        spoilage::sequence_window_spoilage_first,
        types::{CatalogSnapshot, MealAssignment, ShoppingWindow},
    },
};

fn attach_rolling_summary_if_needed(resp: &mut PlanResponse, req: &GeneratePlanRequest) {
    if req.days >= 15 && resp.rolling_summary.is_none() {
        let total_weeks = ((req.days + 6) / 7).max(2);
        let trip1_cost = resp.trips.first().map(|t| t.subtotal_minor_units).unwrap_or(0);
        let remaining_budget = (req.budget_minor_units - trip1_cost).max(0);
        let restock_reserve: i32 = resp.trips.iter().skip(1).map(|t| t.subtotal_minor_units).sum();
        resp.rolling_summary = Some(RollingWeekSummaryDto {
            is_rolling_plan: true,
            active_week_number: 1,
            total_weeks,
            remaining_budget_minor_units: remaining_budget,
            projected_restock_reserve_minor_units: restock_reserve,
            next_refresh_day: Some(8),
        });
    }
}

pub fn solve_plan(
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
) -> Result<PlanResponse, ApiError> {
    validate_request(req)?;

    let price_overrides: BTreeMap<Uuid, i32> = req
        .price_overrides
        .iter()
        .map(|o| (o.store_pack_id, o.price_minor_units))
        .collect();

    let locked_map: BTreeMap<(i32, MealSlot), LockedMealDto> = req
        .locked_meals
        .iter()
        .cloned()
        .map(|m| ((m.day, m.meal_slot), m))
        .collect();
    let user_locked_keys: BTreeSet<String> = req
        .locked_meals
        .iter()
        .map(|m| meal_key(m.day, m.meal_slot))
        .collect();

    let excluded_for_slot: BTreeMap<(i32, MealSlot), BTreeSet<Uuid>> = BTreeMap::new();

    let mut resp = run_pipeline(
        catalog,
        req,
        &price_overrides,
        &locked_map,
        &user_locked_keys,
        &excluded_for_slot,
    )?;

    attach_rolling_summary_if_needed(&mut resp, req);

    Ok(resp)
}

/// V2 "Run It Back": repeats previous week's plan with fresh catalog prices and
/// deterministically shuffles ~shuffle_ratio (e.g. 0.30 = 30%) of meals to avoid fatigue.
pub fn run_it_back_plan(
    catalog: &CatalogSnapshot,
    rib_req: &RunItBackRequest,
) -> Result<PlanResponse, ApiError> {
    let mut req = rib_req.constraints.clone();
    validate_request(&req)?;

    let mut price_overrides: BTreeMap<Uuid, i32> = req
        .price_overrides
        .iter()
        .map(|o| (o.store_pack_id, o.price_minor_units))
        .collect();
    for ov in &rib_req.price_overrides {
        price_overrides.insert(ov.store_pack_id, ov.price_minor_units);
    }

    let ratio = rib_req.shuffle_ratio.clamp(0.0, 1.0);
    let total = rib_req.previous_plan_meals.len();
    let shuffle_count = ((total as f64) * ratio).round() as usize;

    let mut locked_map: BTreeMap<(i32, MealSlot), LockedMealDto> = BTreeMap::new();
    let mut excluded_for_slot: BTreeMap<(i32, MealSlot), BTreeSet<Uuid>> = BTreeMap::new();

    if shuffle_count == 0 {
        for m in &rib_req.previous_plan_meals {
            locked_map.insert((m.day, m.meal_slot), m.clone());
        }
    } else {
        // Spread shuffled slots evenly across the plan
        let stride = (total / shuffle_count.max(1)).max(1);
        let mut shuffled = 0usize;
        for (idx, m) in rib_req.previous_plan_meals.iter().enumerate() {
            if shuffled < shuffle_count && idx % stride == 0 {
                excluded_for_slot
                    .entry((m.day, m.meal_slot))
                    .or_default()
                    .insert(m.recipe_id);
                shuffled += 1;
            } else {
                locked_map.insert((m.day, m.meal_slot), m.clone());
            }
        }
    }

    let user_locked_keys: BTreeSet<String> = BTreeSet::new();
    req.locked_meals = locked_map.values().cloned().collect();
    let mut resp = run_pipeline(
        catalog,
        &req,
        &price_overrides,
        &locked_map,
        &user_locked_keys,
        &excluded_for_slot,
    )?;
    attach_rolling_summary_if_needed(&mut resp, &req);
    Ok(resp)
}

/// V2 Rolling Weekly Refresh: generates the next 7-day menu using remaining budget,
/// updated catalog prices, and user-confirmed fridge leftovers.
pub fn refresh_week_plan(
    catalog: &CatalogSnapshot,
    ref_req: &RefreshWeekRequest,
) -> Result<PlanResponse, ApiError> {
    let total_days = ref_req.constraints.days;
    let total_weeks = ((total_days + 6) / 7).max(2);
    let week_num = ref_req.week_number.clamp(2, total_weeks);
    let start_day_offset = (week_num - 1) * 7;
    let remaining_days = (total_days - start_day_offset).clamp(1, 7);

    let mut week_req = ref_req.constraints.clone();
    week_req.days = remaining_days;
    week_req.budget_minor_units = ref_req.remaining_budget_minor_units.max(1);
    week_req.carryover_inventory = ref_req.carryover_inventory.clone();
    if !ref_req.price_overrides.is_empty() {
        week_req.price_overrides = ref_req.price_overrides.clone();
    }
    week_req.locked_meals.clear();

    let mut resp = solve_plan(catalog, &week_req)?;
    let week_cost = resp.scoreboard.total_cost_minor_units;
    let next_remaining = (ref_req.remaining_budget_minor_units - week_cost).max(0);
    let next_refresh_day = if week_num < total_weeks {
        Some(week_num * 7 + 1)
    } else {
        None
    };

    // Shift day numbers & trip labels to reflect Week N inside the 15-30 day plan
    for d in &mut resp.days {
        d.day += start_day_offset;
        for m in &mut d.meals {
            m.day += start_day_offset;
            m.meal_key = meal_key(m.day, m.meal_slot);
        }
    }
    let trips_len = resp.trips.len();
    for (idx, t) in resp.trips.iter_mut().enumerate() {
        t.start_day += start_day_offset;
        t.end_day += start_day_offset;
        t.label = if trips_len == 1 {
            format!("Week {} · Days {}–{}", week_num, t.start_day, t.end_day)
        } else {
            format!(
                "Week {} Trip {} · Days {}–{}",
                week_num,
                idx + 1,
                t.start_day,
                t.end_day
            )
        };
    }

    resp.rolling_summary = Some(RollingWeekSummaryDto {
        is_rolling_plan: true,
        active_week_number: week_num,
        total_weeks,
        remaining_budget_minor_units: next_remaining,
        projected_restock_reserve_minor_units: next_remaining,
        next_refresh_day,
    });

    Ok(resp)
}

pub fn swap_plan(
    catalog: &CatalogSnapshot,
    swap_req: &SwapPlanRequest,
) -> Result<PlanResponse, ApiError> {
    let mut req = swap_req.constraints.clone();
    validate_request(&req)?;

    // Merge overrides from swap payload (takes precedence)
    let mut price_overrides: BTreeMap<Uuid, i32> = req
        .price_overrides
        .iter()
        .map(|o| (o.store_pack_id, o.price_minor_units))
        .collect();
    for ov in &swap_req.price_overrides {
        price_overrides.insert(ov.store_pack_id, ov.price_minor_units);
    }

    let locked_keys: BTreeSet<String> = swap_req.locked_meal_keys.iter().cloned().collect();
    let mut locked_map: BTreeMap<(i32, MealSlot), LockedMealDto> = BTreeMap::new();
    let mut excluded_for_slot: BTreeMap<(i32, MealSlot), BTreeSet<Uuid>> = BTreeMap::new();

    // Preserve all existing meals EXCEPT the targeted swap slot/ingredient so 1-tap swap
    // feels instant and surgical rather than scrambling the entire week.
    for existing in &swap_req.current_plan_meals {
        let key = meal_key(existing.day, existing.meal_slot);
        let is_target_slot = swap_req.swap_target.day == Some(existing.day)
            && swap_req.swap_target.meal_slot == Some(existing.meal_slot);

        let uses_target_ingredient = swap_req
            .swap_target
            .ingredient_id
            .and_then(|ing_id| {
                catalog.recipes.get(&existing.recipe_id).map(|rec| {
                    rec.ingredients
                        .iter()
                        .any(|line| line.ingredient_id == ing_id)
                })
            })
            .unwrap_or(false);

        if is_target_slot || (!locked_keys.contains(&key) && uses_target_ingredient) {
            let ex_set = excluded_for_slot
                .entry((existing.day, existing.meal_slot))
                .or_default();
            ex_set.insert(existing.recipe_id);
            ex_set.extend(swap_req.excluded_recipe_ids.iter().copied());
        } else {
            locked_map.insert((existing.day, existing.meal_slot), existing.clone());
        }
    }

    // Ensure target slot stays unlocked; if target is a Batch 2x Dinner paired with
    // next-day Lunch leftover (not explicitly user-locked), unlock both so swapping
    // replaces the dish across the pair cleanly.
    if let (Some(d), Some(s)) = (swap_req.swap_target.day, swap_req.swap_target.meal_slot) {
        let orig_recipe = swap_req
            .current_plan_meals
            .iter()
            .find(|m| m.day == d && m.meal_slot == s)
            .map(|m| m.recipe_id);

        locked_map.remove(&(d, s));
        excluded_for_slot
            .entry((d, s))
            .or_default()
            .extend(swap_req.excluded_recipe_ids.iter().copied());

        if s == MealSlot::Dinner {
            if let Some(orig_rid) = orig_recipe {
                let next_lunch_key = meal_key(d + 1, MealSlot::Lunch);
                let paired_next_lunch = swap_req.current_plan_meals.iter().any(|m| {
                    m.day == d + 1 && m.meal_slot == MealSlot::Lunch && m.recipe_id == orig_rid
                });
                if paired_next_lunch && !locked_keys.contains(&next_lunch_key) {
                    locked_map.remove(&(d + 1, MealSlot::Lunch));
                    let next_ex = excluded_for_slot
                        .entry((d + 1, MealSlot::Lunch))
                        .or_default();
                    next_ex.insert(orig_rid);
                    next_ex.extend(swap_req.excluded_recipe_ids.iter().copied());
                }
            }
        }
    }

    // Keep constraints aligned
    req.locked_meals = locked_map.values().cloned().collect();

    let mut resp = run_pipeline(
        catalog,
        &req,
        &price_overrides,
        &locked_map,
        &locked_keys,
        &excluded_for_slot,
    )?;
    attach_rolling_summary_if_needed(&mut resp, &req);
    Ok(resp)
}

fn resolve_plan_month(req: &GeneratePlanRequest) -> i32 {
    req.plan_month
        .filter(|m| (1..=12).contains(m))
        .unwrap_or_else(|| chrono::Utc::now().month() as i32)
}

fn run_pipeline(
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
    price_overrides: &BTreeMap<Uuid, i32>,
    locked_map: &BTreeMap<(i32, MealSlot), LockedMealDto>,
    user_locked_keys: &BTreeSet<String>,
    excluded_for_slot: &BTreeMap<(i32, MealSlot), BTreeSet<Uuid>>,
) -> Result<PlanResponse, ApiError> {
    let has_fridge = req.appliances.contains(&Appliance::Fridge);
    let plan_month = resolve_plan_month(req);
    let windows = build_shopping_windows(req.days, has_fridge);

    let filter_res = filter_recipes(catalog, req);
    if filter_res.eligible_recipe_ids.is_empty() {
        return Err(ApiError::BadRequest(
            filter_res
                .diagnostic_hint
                .unwrap_or_else(|| "No recipes matched the selected filters".to_string()),
        ));
    }

    let required_slots = slots_for_meals_per_day(req.meals_per_day);
    let missing_slot = required_slots.iter().find(|&&slot| {
        !filter_res.eligible_recipe_ids.iter().any(|id| {
            catalog
                .recipes
                .get(id)
                .map(|r| r.meal_slot == slot)
                .unwrap_or(false)
        })
    });
    if let Some(slot) = missing_slot {
        return Err(ApiError::BadRequest(format!(
            "No recipes matched the {:?} slot with your current cooking appliances, diet, or prep-time filters. Enable at least one cooking appliance or relax constraints.",
            slot
        )));
    }

    let mut all_meals: Vec<MealAssignment> = Vec::new();
    let mut plan_usage_counts: BTreeMap<Uuid, usize> = BTreeMap::new();

    for w in &windows {
        let selected = select_window_meals(
            w,
            &filter_res.eligible_recipe_ids,
            catalog,
            req,
            locked_map,
            user_locked_keys,
            excluded_for_slot,
            &mut plan_usage_counts,
            plan_month,
        );
        let sequenced = sequence_window_spoilage_first(w, selected, catalog, has_fridge);
        all_meals.extend(sequenced);
    }

    if all_meals.is_empty() {
        return Err(ApiError::BadRequest(
            "Unable to schedule meals with the selected constraints. Please select at least one cooking appliance."
                .to_string(),
        ));
    }

    let (agg, reality) = optimize_for_budget(
        &windows,
        &mut all_meals,
        &filter_res.eligible_recipe_ids,
        catalog,
        req,
        price_overrides,
        excluded_for_slot,
        plan_month,
    );

    let mut warnings = Vec::new();
    if !reality.is_feasible {
        warnings.push(format!(
            "Minimum feasible budget is {} (short by {}).",
            reality.minimum_feasible_budget_minor_units, reality.delta_needed_minor_units
        ));
    }

    let scoreboard = build_scoreboard(
        req,
        &all_meals,
        catalog,
        agg.total_cost_minor_units,
    );
    let days = build_day_schedules(&windows, &all_meals, catalog, req.people, plan_month);

    Ok(PlanResponse {
        currency_code: catalog.currency_code.clone(),
        display_unit_system: catalog.display_unit_system,
        scoreboard,
        trips: agg.trips,
        days,
        pantry_used_items: agg.pantry_used_items,
        budget_reality_check: reality,
        warnings,
        rolling_summary: None,
    })
}

fn validate_request(req: &GeneratePlanRequest) -> Result<(), ApiError> {
    if req.budget_minor_units <= 0 {
        return Err(ApiError::BadRequest(
            "budget_minor_units must be positive".to_string(),
        ));
    }
    if !(1..=12).contains(&req.people) {
        return Err(ApiError::BadRequest(
            "people must be between 1 and 12".to_string(),
        ));
    }
    if !(1..=30).contains(&req.days) {
        return Err(ApiError::BadRequest(
            "days must be between 1 and 30".to_string(),
        ));
    }
    if !(1..=4).contains(&req.meals_per_day) {
        return Err(ApiError::BadRequest(
            "meals_per_day must be between 1 and 4".to_string(),
        ));
    }
    if req.max_prep_time_mins <= 0 {
        return Err(ApiError::BadRequest(
            "max_prep_time_mins must be positive".to_string(),
        ));
    }
    Ok(())
}

fn build_scoreboard(
    req: &GeneratePlanRequest,
    meals: &[MealAssignment],
    catalog: &CatalogSnapshot,
    total_cost_minor_units: i32,
) -> MacroScoreboardDto {
    let total_meal_servings = (meals.len() as i32) * req.people;
    let cost_per_meal = if total_meal_servings > 0 {
        total_cost_minor_units / total_meal_servings
    } else {
        0
    };

    let mut total_kcal = 0.0;
    let mut total_protein = 0.0;
    let mut total_carbs = 0.0;
    let mut total_fat = 0.0;

    for m in meals {
        if let Some(rec) = catalog.recipes.get(&m.recipe_id) {
            total_kcal += rec.kcal_per_serving;
            total_protein += rec.protein_per_serving;
            total_carbs += rec.carbs_per_serving;
            total_fat += rec.fat_per_serving;
        }
    }

    let days_f = req.days.max(1) as f64;
    MacroScoreboardDto {
        total_cost_minor_units,
        budget_minor_units: req.budget_minor_units,
        cost_per_meal_minor_units: cost_per_meal,
        daily_kcal_per_person: (total_kcal / days_f).round() as i32,
        daily_protein_g_per_person: (total_protein / days_f).round() as i32,
        daily_carbs_g_per_person: (total_carbs / days_f).round() as i32,
        daily_fat_g_per_person: (total_fat / days_f).round() as i32,
    }
}

fn build_day_schedules(
    windows: &[ShoppingWindow],
    meals: &[MealAssignment],
    catalog: &CatalogSnapshot,
    people: i32,
    plan_month: i32,
) -> Vec<DayMealScheduleDto> {
    let mut by_day: BTreeMap<i32, Vec<PlannedMealDto>> = BTreeMap::new();

    for m in meals {
        let Some(rec) = catalog.recipes.get(&m.recipe_id) else {
            continue;
        };
        let scale_servings = if m.is_batch_leftover {
            people
        } else {
            m.servings
        };
        let scale = (scale_servings as f64) / (rec.base_servings.max(1) as f64);

        let ingredients = rec
            .ingredients
            .iter()
            .filter_map(|line| {
                catalog.ingredients.get(&line.ingredient_id).map(|ing| {
                    RecipeIngredientLineDto {
                        ingredient_id: ing.id,
                        canonical_name: ing.canonical_name.clone(),
                        base_unit: ing.base_unit,
                        scaled_quantity_base: ((line.quantity_base as f64) * scale).ceil().max(1.0)
                            as i32,
                        is_optional: line.is_optional,
                    }
                })
            })
            .collect();

        let is_seasonal_highlight = rec.ingredients.iter().any(|line| {
            !line.is_optional
                && catalog
                    .ingredients
                    .get(&line.ingredient_id)
                    .map(|ing| ing.peak_seasons.contains(&plan_month))
                    .unwrap_or(false)
        });

        let dto = PlannedMealDto {
            meal_key: meal_key(m.day, m.meal_slot),
            day: m.day,
            meal_slot: m.meal_slot,
            recipe_id: rec.id,
            recipe_name: rec.name.clone(),
            prep_time_mins: rec.prep_time_mins,
            required_appliances: rec.required_appliances.iter().copied().collect(),
            servings: scale_servings,
            is_batch_cooked: m.is_batch_cooked,
            is_batch_leftover: m.is_batch_leftover,
            is_locked: m.is_locked,
            is_seasonal_highlight,
            kcal_per_serving: rec.kcal_per_serving.round() as i32,
            protein_g_per_serving: rec.protein_per_serving.round() as i32,
            recipe_detail: RecipeDetailDto {
                recipe_id: rec.id,
                name: rec.name.clone(),
                prep_time_mins: rec.prep_time_mins,
                required_appliances: rec.required_appliances.iter().copied().collect(),
                scaled_servings: scale_servings,
                ingredients,
                steps: rec.steps.clone(),
            },
        };

        by_day.entry(m.day).or_default().push(dto);
    }

    let mut out = Vec::new();
    for w in windows {
        for day in w.start_day..=w.end_day {
            let mut day_meals = by_day.remove(&day).unwrap_or_default();
            day_meals.sort_by_key(|m| m.meal_slot);
            out.push(DayMealScheduleDto {
                day,
                trip_index: w.trip_index,
                meals: day_meals,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dto::{
            BaseUnit, CarryoverItemDto, DietType, DisplayUnitSystem, IngredientCategory,
            MacroGoal, PriceOverrideDto, RecipeStepDto, StorageType, SwapTargetDto,
        },
        solver::types::{
            CatalogIngredient, CatalogPack, CatalogRecipe, CatalogRecipeIngredient,
        },
    };

    fn uid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn mk_ing(
        id: u128,
        name: &str,
        cat: IngredientCategory,
        storage: StorageType,
        amb: i32,
        fri: i32,
        frz: i32,
        freezable: bool,
        pantry: bool,
    ) -> CatalogIngredient {
        CatalogIngredient {
            id: uid(id),
            slug: name.to_lowercase().replace(' ', "_"),
            canonical_name: name.to_string(),
            category: cat,
            base_unit: BaseUnit::G,
            kcal_per_100: 150.0,
            protein_per_100: 12.0,
            carbs_per_100: 15.0,
            fat_per_100: 4.0,
            is_pantry_staple: pantry,
            allergen_tags: BTreeSet::new(),
            diet_tags: [DietType::Vegan, DietType::Veg, DietType::Eggetarian, DietType::NonVeg]
                .into_iter()
                .collect(),
            peak_seasons: BTreeSet::new(),
            storage_type: storage,
            shelf_life_ambient_days: amb,
            shelf_life_fridge_days: fri,
            shelf_life_freezer_days: frz,
            is_freezable: freezable,
        }
    }

    fn mk_pack(id: u128, ing_id: u128, label: &str, qty: i32, price: i32) -> CatalogPack {
        CatalogPack {
            id: uid(id),
            ingredient_id: uid(ing_id),
            pack_label: label.to_string(),
            pack_quantity_base: qty,
            price_minor_units: price,
            unopened_shelf_life_days: None,
            opened_shelf_life_days: None,
        }
    }

    fn mk_recipe(
        id: u128,
        name: &str,
        slot: MealSlot,
        diet: DietType,
        prep: i32,
        apps: &[Appliance],
        batch: bool,
        ings: &[(u128, i32)],
        cost_est: f64,
    ) -> CatalogRecipe {
        CatalogRecipe {
            id: uid(id),
            slug: name.to_lowercase().replace(' ', "_"),
            name: name.to_string(),
            meal_slot: slot,
            diet_type: diet,
            goal_tags: [MacroGoal::Balanced, MacroGoal::HighProtein]
                .into_iter()
                .collect(),
            prep_time_mins: prep,
            required_appliances: apps.iter().copied().collect(),
            batch_friendly: batch,
            base_servings: 2,
            steps: vec![
                RecipeStepDto {
                    step: 1,
                    text: "Prep ingredients".to_string(),
                    timer_seconds: None,
                },
                RecipeStepDto {
                    step: 2,
                    text: "Cook thoroughly".to_string(),
                    timer_seconds: Some(300),
                },
            ],
            ingredients: ings
                .iter()
                .map(|&(iid, qty)| CatalogRecipeIngredient {
                    ingredient_id: uid(iid),
                    quantity_base: qty,
                    is_optional: false,
                })
                .collect(),
            kcal_per_serving: 450.0,
            protein_per_serving: 28.0,
            carbs_per_serving: 45.0,
            fat_per_serving: 12.0,
            estimated_cost_per_serving_minor: cost_est,
        }
    }

    fn sample_catalog() -> CatalogSnapshot {
        let mut ingredients = BTreeMap::new();
        // 1: Oats (pantry dry staple)
        ingredients.insert(
            uid(1),
            mk_ing(1, "Rolled Oats", IngredientCategory::DryStaple, StorageType::Pantry, 270, 365, 365, false, false),
        );
        // 2: Spinach (chilled 2d, freezable)
        ingredients.insert(
            uid(2),
            mk_ing(2, "Spinach", IngredientCategory::Produce, StorageType::Produce, 1, 2, 60, true, false),
        );
        // 3: Chicken Breast (chilled 2d, freezable, non_veg)
        let mut chicken = mk_ing(3, "Chicken Breast", IngredientCategory::Protein, StorageType::Chilled, 0, 2, 90, true, false);
        chicken.diet_tags = [DietType::NonVeg].into_iter().collect();
        ingredients.insert(uid(3), chicken);
        // 4: Toor Dal (pantry staple)
        ingredients.insert(
            uid(4),
            mk_ing(4, "Toor Dal", IngredientCategory::Protein, StorageType::Pantry, 365, 365, 365, false, true),
        );
        // 5: Potatoes (ambient 14d, fridge 21d)
        ingredients.insert(
            uid(5),
            mk_ing(5, "Potatoes", IngredientCategory::Produce, StorageType::Pantry, 14, 21, 21, false, false),
        );
        // 6: Peanuts (nuts allergen)
        let mut peanuts = mk_ing(6, "Peanuts", IngredientCategory::Protein, StorageType::Pantry, 180, 365, 365, false, false);
        peanuts.allergen_tags.insert("nuts".to_string());
        ingredients.insert(uid(6), peanuts);

        let mut packs_by_ingredient = BTreeMap::new();
        packs_by_ingredient.insert(
            uid(1),
            vec![
                mk_pack(101, 1, "500g Pack", 500, 6000),
                mk_pack(102, 1, "1kg Pack", 1000, 10000),
            ],
        );
        packs_by_ingredient.insert(uid(2), vec![mk_pack(103, 2, "250g Pack", 250, 2500)]);
        packs_by_ingredient.insert(uid(3), vec![mk_pack(104, 3, "500g Pack", 500, 18000)]);
        packs_by_ingredient.insert(uid(4), vec![mk_pack(105, 4, "1kg Pack", 1000, 12000)]);
        packs_by_ingredient.insert(uid(5), vec![mk_pack(106, 5, "1kg Pack", 1000, 3500)]);
        packs_by_ingredient.insert(uid(6), vec![mk_pack(107, 6, "250g Pack", 250, 4000)]);

        let mut recipes = BTreeMap::new();
        recipes.insert(
            uid(10),
            mk_recipe(10, "Oat Porridge", MealSlot::Breakfast, DietType::Vegan, 10, &[Appliance::GasStove], false, &[(1, 120)], 1500.0),
        );
        recipes.insert(
            uid(11),
            mk_recipe(11, "Peanut Oats", MealSlot::Breakfast, DietType::Vegan, 10, &[Appliance::GasStove], false, &[(1, 100), (6, 40)], 1600.0),
        );
        recipes.insert(
            uid(20),
            mk_recipe(20, "Dal & Potato Bowl", MealSlot::Lunch, DietType::Vegan, 25, &[Appliance::GasStove], true, &[(4, 150), (5, 200)], 1200.0),
        );
        recipes.insert(
            uid(21),
            mk_recipe(21, "Spinach Dal", MealSlot::Lunch, DietType::Vegan, 25, &[Appliance::GasStove], true, &[(4, 150), (2, 150)], 1400.0),
        );
        recipes.insert(
            uid(30),
            mk_recipe(30, "Chicken Spinach Skillet", MealSlot::Dinner, DietType::NonVeg, 25, &[Appliance::GasStove], true, &[(3, 300), (2, 150)], 9000.0),
        );
        recipes.insert(
            uid(31),
            mk_recipe(31, "Potato Dal Dinner", MealSlot::Dinner, DietType::Vegan, 25, &[Appliance::GasStove], true, &[(4, 150), (5, 200)], 1200.0),
        );
        recipes.insert(
            uid(40),
            mk_recipe(40, "Roasted Potatoes Snack", MealSlot::Snack, DietType::Vegan, 15, &[Appliance::GasStove], false, &[(5, 150)], 600.0),
        );

        CatalogSnapshot {
            region_id: uid(900),
            store_id: uid(901),
            store_name: "Blinkit".to_string(),
            search_url_template: "https://blinkit.com/s/?q={query}".to_string(),
            currency_code: "INR".to_string(),
            display_unit_system: DisplayUnitSystem::Metric,
            ingredients,
            packs_by_ingredient,
            recipes,
        }
    }

    fn base_request(days: i32, has_fridge: bool) -> GeneratePlanRequest {
        let mut appliances = vec![Appliance::GasStove];
        if has_fridge {
            appliances.push(Appliance::Fridge);
            appliances.push(Appliance::Freezer);
        }
        GeneratePlanRequest {
            budget_minor_units: 200_000,
            people: 2,
            days,
            meals_per_day: 3,
            region_id: uid(900),
            store_id: uid(901),
            diet_type: DietType::NonVeg,
            goal: MacroGoal::HighProtein,
            allergies: vec!["nuts".to_string()],
            excluded_ingredient_ids: vec![],
            appliances,
            pantry_ingredient_ids: vec![],
            max_prep_time_mins: 30,
            cook_once_eat_twice: false,
            price_overrides: vec![],
            locked_meals: vec![],
            carryover_inventory: vec![],
            plan_month: Some(1),
        }
    }

    #[test]
    fn test_chunking_fridge_vs_no_fridge() {
        let w14_fridge = build_shopping_windows(14, true);
        assert_eq!(w14_fridge.len(), 2);
        assert_eq!((w14_fridge[0].start_day, w14_fridge[0].end_day), (1, 7));
        assert_eq!((w14_fridge[1].start_day, w14_fridge[1].end_day), (8, 14));

        let w30_fridge = build_shopping_windows(30, true);
        assert_eq!(w30_fridge.len(), 5);
        assert!(w30_fridge.iter().all(|w| w.duration_days <= 7 && w.duration_days >= 4));

        let w7_no_fridge = build_shopping_windows(7, false);
        assert_eq!(w7_no_fridge.len(), 2);
        assert_eq!((w7_no_fridge[0].duration_days, w7_no_fridge[1].duration_days), (4, 3));
    }

    #[test]
    fn test_hard_filter_allergies_diet_and_no_fridge_shelf_life() {
        let cat = sample_catalog();
        let req_fridge = base_request(7, true);
        let res = filter_recipes(&cat, &req_fridge);
        // Peanut Oats (id 11) must be excluded due to "nuts" allergy
        assert!(!res.eligible_recipe_ids.contains(&uid(11)));
        assert!(res.eligible_recipe_ids.contains(&uid(30)));

        // Without fridge, Chicken (0 ambient days) and Spinach (1 ambient day < 2) are excluded
        let req_no_fridge = base_request(7, false);
        let res_no = filter_recipes(&cat, &req_no_fridge);
        assert!(!res_no.eligible_recipe_ids.contains(&uid(30)));
        assert!(!res_no.eligible_recipe_ids.contains(&uid(21)));
        assert!(res_no.eligible_recipe_ids.contains(&uid(20)));
    }

    #[test]
    fn test_pack_size_dp_minimum_cost_and_leftover_math() {
        let packs = vec![
            mk_pack(1, 1, "500g Pack", 500, 6000),
            mk_pack(2, 1, "1kg Pack", 1000, 10000),
        ];
        // Need 600g: 1kg Pack (10000) is cheaper than 2x 500g (12000), leftover = 400g
        let cover = packer::pack_ingredient(600, &packs, &BTreeMap::new());
        assert_eq!(cover.total_cost_minor_units, 10000);
        assert_eq!(cover.purchased_quantity_base, 1000);
        assert_eq!(cover.leftover_quantity_base, 400);
    }

    #[test]
    fn test_price_override_changes_pack_choice_and_total() {
        let packs = vec![
            mk_pack(1, 1, "500g Pack", 500, 6000),
            mk_pack(2, 1, "1kg Pack", 1000, 10000),
        ];
        let mut overrides = BTreeMap::new();
        // Override 500g pack to 4000 -> 2x 500g = 8000 < 1kg (10000) for 600g?
        // Actually 2x 500g = 1000g for 8000!
        overrides.insert(uid(1), 4000);
        let cover = packer::pack_ingredient(600, &packs, &overrides);
        assert_eq!(cover.total_cost_minor_units, 8000);
        assert!(cover.packs[0].is_price_overridden);
    }

    #[test]
    fn test_pantry_subtraction_and_bulk_rollover_no_double_counting() {
        let cat = sample_catalog();
        let mut req = base_request(14, true);
        // Mark Toor Dal (id 4) as already in pantry
        req.pantry_ingredient_ids = vec![uid(4)];

        let plan = solve_plan(&cat, &req).expect("plan should solve");
        assert_eq!(plan.trips.len(), 2);
        // Toor Dal must not be purchased on any trip
        for t in &plan.trips {
            assert!(!t.items.iter().any(|i| i.ingredient_id == uid(4)));
        }
        assert!(plan.pantry_used_items.iter().any(|p| p.ingredient_id == uid(4)));

        // Rolled Oats (id 1) is a bulk pantry staple: bought on Trip 1, carried over on Trip 2 at 0 cost
        let trip1_oats = plan.trips[0].items.iter().find(|i| i.ingredient_id == uid(1)).expect("oats on trip 1");
        assert!(!trip1_oats.carried_over_from_trip_1);
        assert!(trip1_oats.line_total_minor_units > 0);

        let trip2_oats = plan.trips[1].items.iter().find(|i| i.ingredient_id == uid(1)).expect("oats on trip 2");
        assert!(trip2_oats.carried_over_from_trip_1);
        assert_eq!(trip2_oats.line_total_minor_units, 0);
    }

    #[test]
    fn test_spoilage_first_and_freeze_badge_emission() {
        let cat = sample_catalog();
        let mut req = base_request(7, true);
        req.diet_type = DietType::NonVeg;
        // Lock Chicken Spinach Skillet on Day 4 so its 2-day chilled life crosses Day 2 -> Day 4
        req.locked_meals = vec![LockedMealDto {
            day: 4,
            meal_slot: MealSlot::Dinner,
            recipe_id: uid(30),
        }];
        let plan = solve_plan(&cat, &req).expect("plan should solve");

        let has_freeze_tip = plan.trips[0]
            .items
            .iter()
            .any(|i| i.storage_tip.as_ref().and_then(|t| t.freeze_day).is_some());
        assert!(has_freeze_tip, "expected freeze tip on multi-day perishable");
    }

    #[test]
    fn test_no_fridge_batch_cooking_safety_guard() {
        let cat = sample_catalog();
        let chicken_rec = cat.recipes.get(&uid(30)).unwrap();
        let potato_dal = cat.recipes.get(&uid(31)).unwrap();

        assert!(filter::is_batch_safe(chicken_rec, &cat, true));
        assert!(!filter::is_batch_safe(chicken_rec, &cat, false));
        // Cooked overnight leftovers require a fridge even for shelf-stable raw ingredients
        assert!(!filter::is_batch_safe(potato_dal, &cat, false));
        assert!(filter::is_batch_safe(potato_dal, &cat, true));
    }

    #[test]
    fn test_budget_reality_check_triggers_with_delta_and_swaps() {
        let cat = sample_catalog();
        let mut req = base_request(7, true);
        req.budget_minor_units = 5_000; // Impossible budget (₹50 for 7 days)
        let plan = solve_plan(&cat, &req).expect("plan should return reality check");

        assert!(!plan.budget_reality_check.is_feasible);
        assert!(plan.budget_reality_check.delta_needed_minor_units > 0);
        assert_eq!(
            plan.budget_reality_check.minimum_feasible_budget_minor_units,
            plan.scoreboard.total_cost_minor_units
        );
        assert!(!plan.budget_reality_check.suggested_swaps.is_empty());
    }

    #[test]
    fn test_swap_preserves_locked_meals_and_updates_slot() {
        let cat = sample_catalog();
        let req = base_request(3, true);
        let plan = solve_plan(&cat, &req).expect("initial plan");

        let d1_dinner = plan.days[0]
            .meals
            .iter()
            .find(|m| m.meal_slot == MealSlot::Dinner)
            .expect("dinner");
        let d1_breakfast = plan.days[0]
            .meals
            .iter()
            .find(|m| m.meal_slot == MealSlot::Breakfast)
            .expect("breakfast");

        let current_meals: Vec<LockedMealDto> = plan
            .days
            .iter()
            .flat_map(|d| &d.meals)
            .map(|m| LockedMealDto {
                day: m.day,
                meal_slot: m.meal_slot,
                recipe_id: m.recipe_id,
            })
            .collect();

        let swap_req = SwapPlanRequest {
            constraints: req,
            current_plan_meals: current_meals,
            locked_meal_keys: vec![d1_breakfast.meal_key.clone()],
            swap_target: SwapTargetDto {
                day: Some(1),
                meal_slot: Some(MealSlot::Dinner),
                ingredient_id: None,
            },
            excluded_recipe_ids: vec![],
            price_overrides: vec![PriceOverrideDto {
                store_pack_id: uid(102),
                price_minor_units: 9500,
            }],
        };

        let swapped = swap_plan(&cat, &swap_req).expect("swap should succeed");
        let new_d1_dinner = swapped.days[0]
            .meals
            .iter()
            .find(|m| m.meal_slot == MealSlot::Dinner)
            .unwrap();
        let new_d1_breakfast = swapped.days[0]
            .meals
            .iter()
            .find(|m| m.meal_slot == MealSlot::Breakfast)
            .unwrap();

        assert_eq!(new_d1_breakfast.recipe_id, d1_breakfast.recipe_id);
        assert_ne!(new_d1_dinner.recipe_id, d1_dinner.recipe_id);
    }

    #[test]
    fn test_30_day_solver_latency_under_200ms() {
        let cat = sample_catalog();
        let mut req = base_request(30, true);
        req.people = 4;
        req.meals_per_day = 4;
        req.cook_once_eat_twice = true;

        let start = std::time::Instant::now();
        let plan = solve_plan(&cat, &req).expect("30-day plan should solve");
        let elapsed = start.elapsed();

        assert_eq!(plan.days.len(), 30);
        assert!(plan.rolling_summary.as_ref().map(|r| r.is_rolling_plan).unwrap_or(false));
        assert!(
            elapsed.as_millis() < 200,
            "30-day solver took {:?}, exceeding 200ms target",
            elapsed
        );
    }

    #[test]
    fn test_clear_my_fridge_carryover_reduces_trip1_spend() {
        let cat = sample_catalog();
        let req_plain = base_request(7, true);
        let plan_plain = solve_plan(&cat, &req_plain).unwrap();

        let mut req_carry = req_plain.clone();
        // Provide 2000g Potatoes + 2000g Rolled Oats already in fridge/pantry carryover
        req_carry.carryover_inventory = vec![
            CarryoverItemDto { ingredient_id: uid(5), quantity_base: 2000 },
            CarryoverItemDto { ingredient_id: uid(1), quantity_base: 2000 },
        ];
        let plan_carry = solve_plan(&cat, &req_carry).unwrap();
        assert!(plan_carry.scoreboard.total_cost_minor_units < plan_plain.scoreboard.total_cost_minor_units);
    }

    #[test]
    fn test_run_it_back_shuffles_subset_and_refresh_week_runs() {
        let cat = sample_catalog();
        let mut req = base_request(14, true);
        req.budget_minor_units = 400_000;
        let plan = solve_plan(&cat, &req).unwrap();

        let prev_meals: Vec<LockedMealDto> = plan
            .days
            .iter()
            .flat_map(|d| &d.meals)
            .map(|m| LockedMealDto {
                day: m.day,
                meal_slot: m.meal_slot,
                recipe_id: m.recipe_id,
            })
            .collect();

        let rib = run_it_back_plan(
            &cat,
            &RunItBackRequest {
                constraints: req.clone(),
                previous_plan_meals: prev_meals,
                shuffle_ratio: 0.30,
                price_overrides: vec![],
            },
        )
        .unwrap();
        assert_eq!(rib.days.len(), 14);

        let refreshed = refresh_week_plan(
            &cat,
            &RefreshWeekRequest {
                constraints: req,
                week_number: 2,
                remaining_budget_minor_units: 200_000,
                carryover_inventory: vec![],
                price_overrides: vec![],
            },
        )
        .unwrap();
        assert_eq!(refreshed.days.len(), 7);
        assert_eq!(refreshed.days[0].day, 8);
        assert_eq!(refreshed.rolling_summary.unwrap().active_week_number, 2);
    }

    #[test]
    fn test_no_cooking_appliances_returns_bad_request() {
        let cat = sample_catalog();
        let mut req = base_request(7, false);
        req.appliances = vec![];
        let err = solve_plan(&cat, &req).unwrap_err();
        match err {
            ApiError::BadRequest(msg) => assert!(!msg.is_empty()),
            other => panic!("expected BadRequest, got {other:?}"),
        }
    }

    #[test]
    fn test_seasonal_produce_prioritization() {
        let mut cat = sample_catalog();
        // Spinach (id 2) peaks in Winter (month 1); Potatoes (id 5) peak in Summer (month 7)
        cat.ingredients.get_mut(&uid(2)).unwrap().peak_seasons = [1].into_iter().collect();
        cat.ingredients.get_mut(&uid(5)).unwrap().peak_seasons = [7].into_iter().collect();

        let mut req_winter = base_request(3, true);
        req_winter.plan_month = Some(1);
        let plan_winter = solve_plan(&cat, &req_winter).unwrap();

        let spinach_item = plan_winter.trips[0].items.iter().find(|i| i.ingredient_id == uid(2));
        assert!(spinach_item.map(|i| i.is_in_season).unwrap_or(false));
    }
}
