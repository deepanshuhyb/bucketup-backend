use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::{
    dto::{BudgetRealityCheckDto, DietType, GeneratePlanRequest, MealSlot, SuggestedSwapDto},
    solver::{
        aggregator::{aggregate_trips, AggregationOutput},
        types::{CatalogRecipe, CatalogSnapshot, MealAssignment, ShoppingWindow},
    },
};

#[allow(clippy::too_many_arguments)]
pub fn optimize_for_budget(
    windows: &[ShoppingWindow],
    meals: &mut Vec<MealAssignment>,
    eligible_ids: &[Uuid],
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
    price_overrides: &BTreeMap<Uuid, i32>,
    excluded_for_slot: &BTreeMap<(i32, MealSlot), BTreeSet<Uuid>>,
    plan_month: i32,
) -> (AggregationOutput, BudgetRealityCheckDto) {
    let mut agg = aggregate_trips(windows, meals, catalog, req, price_overrides, plan_month);

    if agg.total_cost_minor_units <= req.budget_minor_units {
        return (
            agg,
            BudgetRealityCheckDto {
                is_feasible: true,
                minimum_feasible_budget_minor_units: req.budget_minor_units,
                delta_needed_minor_units: 0,
                suggested_swaps: Vec::new(),
            },
        );
    }

    // Cost-down optimization pass: replace priciest unlocked meals with cheaper valid alternatives
    let max_passes = 24;
    for _ in 0..max_passes {
        if agg.total_cost_minor_units <= req.budget_minor_units {
            break;
        }

        // Rank unlocked non-leftover meal indices by estimated recipe cost descending
        let mut unlocked_indices: Vec<(usize, f64)> = meals
            .iter()
            .enumerate()
            .filter(|(_, m)| !m.is_locked && !m.is_batch_leftover)
            .filter_map(|(idx, m)| {
                catalog.recipes.get(&m.recipe_id).map(|r| {
                    (idx, r.estimated_cost_per_serving_minor * (m.servings as f64))
                })
            })
            .collect();

        unlocked_indices.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut improved = false;
        for (idx, current_est_cost) in unlocked_indices {
            let slot = meals[idx].meal_slot;
            let orig_recipe_id = meals[idx].recipe_id;
            let orig_servings = meals[idx].servings;
            let was_batch = meals[idx].is_batch_cooked;
            let day = meals[idx].day;

            let slot_excludes = excluded_for_slot.get(&(day, slot));
            // Track current usage counts and neighbors so cost reduction keeps meal variety
            let mut usage_counts: BTreeMap<Uuid, usize> = BTreeMap::new();
            for m in meals.iter() {
                *usage_counts.entry(m.recipe_id).or_insert(0) += 1;
            }
            let prev_same_slot = meals
                .iter()
                .find(|m| m.day == day - 1 && m.meal_slot == slot)
                .map(|m| m.recipe_id);

            let mut cheaper_candidates: Vec<&CatalogRecipe> = eligible_ids
                .iter()
                .filter_map(|id| catalog.recipes.get(id))
                .filter(|r| r.meal_slot == slot && r.id != orig_recipe_id)
                .filter(|r| prev_same_slot != Some(r.id))
                .filter(|r| {
                    slot_excludes
                        .map(|ex| !ex.contains(&r.id))
                        .unwrap_or(true)
                })
                .filter(|r| (r.estimated_cost_per_serving_minor * (orig_servings as f64)) < current_est_cost)
                .collect();

            cheaper_candidates.sort_by(|a, b| {
                let score_a = a.estimated_cost_per_serving_minor
                    + (*usage_counts.get(&a.id).unwrap_or(&0) as f64) * 400.0;
                let score_b = b.estimated_cost_per_serving_minor
                    + (*usage_counts.get(&b.id).unwrap_or(&0) as f64) * 400.0;
                score_a.total_cmp(&score_b)
            });

            for cand in cheaper_candidates.into_iter().take(3) {
                meals[idx].recipe_id = cand.id;
                let leftover_idx = if was_batch {
                    meals
                        .iter()
                        .position(|m| m.is_batch_leftover && m.day == day + 1)
                } else {
                    None
                };
                if let Some(l_idx) = leftover_idx {
                    meals[l_idx].recipe_id = cand.id;
                }

                let next_agg = aggregate_trips(windows, meals, catalog, req, price_overrides, plan_month);
                if next_agg.total_cost_minor_units < agg.total_cost_minor_units {
                    agg = next_agg;
                    improved = true;
                    break;
                } else {
                    // Revert
                    meals[idx].recipe_id = orig_recipe_id;
                    if let Some(l_idx) = leftover_idx {
                        meals[l_idx].recipe_id = orig_recipe_id;
                    }
                }
            }

            if improved {
                break;
            }
        }

        if !improved {
            break;
        }
    }

    if agg.total_cost_minor_units <= req.budget_minor_units {
        let min_feasible = agg.total_cost_minor_units;
        return (
            agg,
            BudgetRealityCheckDto {
                is_feasible: true,
                minimum_feasible_budget_minor_units: min_feasible,
                delta_needed_minor_units: 0,
                suggested_swaps: Vec::new(),
            },
        );
    }

    let delta = agg.total_cost_minor_units - req.budget_minor_units;
    let suggested_swaps = build_reality_check_suggestions(
        windows,
        meals,
        catalog,
        req,
        price_overrides,
        agg.total_cost_minor_units,
        plan_month,
    );

    let reality = BudgetRealityCheckDto {
        is_feasible: false,
        minimum_feasible_budget_minor_units: agg.total_cost_minor_units,
        delta_needed_minor_units: delta,
        suggested_swaps,
    };

    (agg, reality)
}

fn build_reality_check_suggestions(
    windows: &[ShoppingWindow],
    meals: &[MealAssignment],
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
    price_overrides: &BTreeMap<Uuid, i32>,
    current_total: i32,
    plan_month: i32,
) -> Vec<SuggestedSwapDto> {
    let mut suggestions = Vec::new();

    // Suggestion 1: If NonVeg or Eggetarian, estimate savings by swapping expensive meat/egg meals to Veg/Vegan protein (dal/soya/eggs)
    if matches!(req.diet_type, DietType::NonVeg | DietType::Eggetarian) {
        let mut alt_meals = meals.to_vec();
        let mut changed = false;
        let used_slots: BTreeSet<Uuid> = BTreeSet::new();
        let _ = used_slots;

        for m in &mut alt_meals {
            if m.is_locked || m.is_batch_leftover {
                continue;
            }
            let Some(cur_rec) = catalog.recipes.get(&m.recipe_id) else {
                continue;
            };
            if matches!(cur_rec.diet_type, DietType::NonVeg | DietType::Eggetarian) {
                if let Some(cheapest_veg) = catalog
                    .recipes
                    .values()
                    .filter(|r| {
                        r.meal_slot == m.meal_slot
                            && matches!(r.diet_type, DietType::Vegan | DietType::Veg)
                    })
                    .min_by(|a, b| {
                        a.estimated_cost_per_serving_minor
                            .total_cmp(&b.estimated_cost_per_serving_minor)
                    })
                {
                    if cheapest_veg.estimated_cost_per_serving_minor
                        < cur_rec.estimated_cost_per_serving_minor
                    {
                        m.recipe_id = cheapest_veg.id;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            let alt_agg = aggregate_trips(windows, &alt_meals, catalog, req, price_overrides, plan_month);
            let savings = current_total - alt_agg.total_cost_minor_units;
            if savings > 0 {
                suggestions.push(SuggestedSwapDto {
                    title: "Swap meat/fish dishes for lentils, soya, or eggs".to_string(),
                    description:
                        "Replacing higher-cost meat/fish meals with regional lentil, soya, or egg dishes cuts grocery spend while keeping protein high."
                            .to_string(),
                    estimated_savings_minor_units: savings,
                });
            }
        }
    }

    // Suggestion 2: If prep time cap is strict (<=20 mins), show savings from unlocking 30-40 min home staples
    if req.max_prep_time_mins <= 20 {
        suggestions.push(SuggestedSwapDto {
            title: "Increase max prep time to 35 mins".to_string(),
            description:
                "Unlocks lower-cost bulk rice, dal, and batch-cooked curries instead of quick-cook convenience items."
                    .to_string(),
            estimated_savings_minor_units: ((current_total - req.budget_minor_units) / 2).max(100),
        });
    }

    // Suggestion 3: Enable Cook Once, Eat Twice if off
    if !req.cook_once_eat_twice && req.meals_per_day >= 3 {
        suggestions.push(SuggestedSwapDto {
            title: "Enable 'Cook Once, Eat Twice' batch mode".to_string(),
            description:
                "Doubling dinner for next day's lunch increases ingredient overlap and reduces pack-size waste."
                    .to_string(),
            estimated_savings_minor_units: (current_total / 10).max(100),
        });
    }

    // Fallback suggestion if cost-down pass already exhausted cheaper dishes
    if suggestions.is_empty() {
        suggestions.push(SuggestedSwapDto {
            title: "Mark owned staples in Pantry Check or reduce meals/day".to_string(),
            description:
                "Excluding cooking oil, rice, atta, dal, and spices you already own at home—or switching to 2 main meals/day—brings the cart down toward your target budget."
                    .to_string(),
            estimated_savings_minor_units: (current_total - req.budget_minor_units).min(current_total / 4),
        });
    }

    suggestions
}
