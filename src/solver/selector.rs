use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::{
    dto::{Appliance, GeneratePlanRequest, LockedMealDto, MacroGoal, MealSlot},
    solver::{
        filter::is_batch_safe,
        types::{CatalogRecipe, CatalogSnapshot, MealAssignment, ShoppingWindow},
    },
};

pub fn slots_for_meals_per_day(meals_per_day: i32) -> Vec<MealSlot> {
    match meals_per_day {
        1 => vec![MealSlot::Dinner],
        2 => vec![MealSlot::Breakfast, MealSlot::Dinner],
        3 => vec![MealSlot::Breakfast, MealSlot::Lunch, MealSlot::Dinner],
        _ => vec![
            MealSlot::Breakfast,
            MealSlot::Lunch,
            MealSlot::Snack,
            MealSlot::Dinner,
        ],
    }
}

pub fn meal_key(day: i32, slot: MealSlot) -> String {
    let slot_str = match slot {
        MealSlot::Breakfast => "breakfast",
        MealSlot::Lunch => "lunch",
        MealSlot::Snack => "snack",
        MealSlot::Dinner => "dinner",
    };
    format!("d{day}_{slot_str}")
}

pub fn score_recipe(
    recipe: &CatalogRecipe,
    catalog: &CatalogSnapshot,
    goal: MacroGoal,
    window_ingredients: &BTreeSet<Uuid>,
    recent_recipes: &BTreeSet<Uuid>,
    pantry_ids: &BTreeSet<Uuid>,
    carryover_ids: &BTreeSet<Uuid>,
    plan_month: i32,
) -> f64 {
    let cost = recipe.estimated_cost_per_serving_minor.max(10.0);
    let goal_score = match goal {
        MacroGoal::HighProtein => (recipe.protein_per_serving / cost) * 500.0 + recipe.protein_per_serving * 0.4,
        MacroGoal::HighCarb => recipe.carbs_per_serving * 0.6 + (1000.0 / cost),
        MacroGoal::WeightLoss => {
            let kcal = recipe.kcal_per_serving.max(100.0);
            (recipe.protein_per_serving / kcal) * 400.0 + (450.0 / kcal) * 15.0
        }
        MacroGoal::Balanced => {
            let tag_bonus = if recipe.goal_tags.contains(&MacroGoal::Balanced) {
                8.0
            } else {
                0.0
            };
            tag_bonus + (recipe.protein_per_serving * 0.25) + (800.0 / cost)
        }
    };

    let tag_fit = if recipe.goal_tags.contains(&goal) {
        10.0
    } else {
        0.0
    };

    // Maximize non-pantry ingredient overlap within the same shopping window
    let non_pantry: Vec<Uuid> = recipe
        .ingredients
        .iter()
        .filter(|l| !l.is_optional && !pantry_ids.contains(&l.ingredient_id))
        .map(|l| l.ingredient_id)
        .collect();

    let overlap_score = if non_pantry.is_empty() {
        0.0
    } else {
        let shared = non_pantry
            .iter()
            .filter(|id| window_ingredients.contains(id))
            .count();
        (shared as f64 / non_pantry.len() as f64) * 28.0
    };

    let repeat_penalty = if recent_recipes.contains(&recipe.id) {
        -45.0
    } else {
        0.0
    };

    // Clear My Fridge: strongly prioritize recipes consuming leftover fridge inventory
    let carryover_hits = recipe
        .ingredients
        .iter()
        .filter(|l| !l.is_optional && carryover_ids.contains(&l.ingredient_id))
        .count();
    let carryover_bonus = (carryover_hits as f64) * 35.0;

    // Seasonal produce prioritization (M5)
    let seasonal_hits = recipe
        .ingredients
        .iter()
        .filter(|l| !l.is_optional)
        .filter(|l| {
            catalog
                .ingredients
                .get(&l.ingredient_id)
                .map(|ing| ing.peak_seasons.contains(&plan_month))
                .unwrap_or(false)
        })
        .count();
    let seasonal_bonus = (seasonal_hits as f64) * 12.0;

    goal_score + tag_fit + overlap_score + carryover_bonus + seasonal_bonus + repeat_penalty
}

#[allow(clippy::too_many_arguments)]
pub fn select_window_meals(
    window: &ShoppingWindow,
    eligible_ids: &[Uuid],
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
    locked_map: &BTreeMap<(i32, MealSlot), LockedMealDto>,
    excluded_for_slot: &BTreeMap<(i32, MealSlot), BTreeSet<Uuid>>,
    prior_recent: &mut BTreeSet<Uuid>,
    plan_month: i32,
) -> Vec<MealAssignment> {
    let slots = slots_for_meals_per_day(req.meals_per_day);
    let has_fridge = req.appliances.contains(&Appliance::Fridge);
    let pantry_ids: BTreeSet<Uuid> = req.pantry_ingredient_ids.iter().copied().collect();
    let carryover_ids: BTreeSet<Uuid> = req
        .carryover_inventory
        .iter()
        .filter(|c| c.quantity_base > 0)
        .map(|c| c.ingredient_id)
        .collect();

    let mut assignments: BTreeMap<(i32, MealSlot), MealAssignment> = BTreeMap::new();
    let mut window_ingredients: BTreeSet<Uuid> = BTreeSet::new();

    // 1. Pre-pin locked meals inside this window
    for day in window.start_day..=window.end_day {
        for &slot in &slots {
            if let Some(locked) = locked_map.get(&(day, slot)) {
                if let Some(rec) = catalog.recipes.get(&locked.recipe_id) {
                    for line in &rec.ingredients {
                        window_ingredients.insert(line.ingredient_id);
                    }
                    assignments.insert(
                        (day, slot),
                        MealAssignment {
                            day,
                            trip_index: window.trip_index,
                            meal_slot: slot,
                            recipe_id: rec.id,
                            servings: req.people,
                            is_batch_cooked: false,
                            is_batch_leftover: false,
                            is_locked: true,
                        },
                    );
                }
            }
        }
    }

    let has_lunch_and_dinner = slots.contains(&MealSlot::Lunch) && slots.contains(&MealSlot::Dinner);

    // 2. Fill remaining slots deterministically day-by-day
    for day in window.start_day..=window.end_day {
        let mut today_used: BTreeSet<Uuid> = BTreeSet::new();
        for &slot in &slots {
            if let Some(existing) = assignments.get(&(day, slot)) {
                today_used.insert(existing.recipe_id);
            }
        }

        for &slot in &slots {
            if assignments.contains_key(&(day, slot)) {
                continue;
            }

            let can_batch_pair = req.cook_once_eat_twice
                && has_lunch_and_dinner
                && slot == MealSlot::Dinner
                && day < window.end_day
                && !assignments.contains_key(&(day + 1, MealSlot::Lunch));

            let slot_excludes = excluded_for_slot.get(&(day, slot));
            let mut candidates: Vec<&CatalogRecipe> = eligible_ids
                .iter()
                .filter_map(|id| catalog.recipes.get(id))
                .filter(|r| r.meal_slot == slot)
                .filter(|r| {
                    slot_excludes
                        .map(|ex| !ex.contains(&r.id))
                        .unwrap_or(true)
                })
                .collect();

            if candidates.is_empty() {
                // Relax slot_excludes if user cycled through every dish
                candidates = eligible_ids
                    .iter()
                    .filter_map(|id| catalog.recipes.get(id))
                    .filter(|r| r.meal_slot == slot)
                    .collect();
            }

            // Prefer batch-safe recipes when pairing dinner -> next-day lunch
            if can_batch_pair {
                let batch_candidates: Vec<&CatalogRecipe> = candidates
                    .iter()
                    .copied()
                    .filter(|r| is_batch_safe(r, catalog, has_fridge))
                    .collect();
                if !batch_candidates.is_empty() {
                    candidates = batch_candidates;
                }
            }

            let best = candidates.into_iter().max_by(|a, b| {
                let mut recent_a = prior_recent.clone();
                recent_a.extend(today_used.iter().copied());
                let sa = score_recipe(a, catalog, req.goal, &window_ingredients, &recent_a, &pantry_ids, &carryover_ids, plan_month);
                let sb = score_recipe(b, catalog, req.goal, &window_ingredients, &recent_a, &pantry_ids, &carryover_ids, plan_month);
                sa.total_cmp(&sb).then_with(|| b.id.cmp(&a.id))
            });

            if let Some(chosen) = best {
                for line in &chosen.ingredients {
                    window_ingredients.insert(line.ingredient_id);
                }
                today_used.insert(chosen.id);
                prior_recent.insert(chosen.id);

                let batch_paired = can_batch_pair && is_batch_safe(chosen, catalog, has_fridge);
                assignments.insert(
                    (day, slot),
                    MealAssignment {
                        day,
                        trip_index: window.trip_index,
                        meal_slot: slot,
                        recipe_id: chosen.id,
                        servings: if batch_paired { req.people * 2 } else { req.people },
                        is_batch_cooked: batch_paired,
                        is_batch_leftover: false,
                        is_locked: false,
                    },
                );

                if batch_paired {
                    assignments.insert(
                        (day + 1, MealSlot::Lunch),
                        MealAssignment {
                            day: day + 1,
                            trip_index: window.trip_index,
                            meal_slot: MealSlot::Lunch,
                            recipe_id: chosen.id,
                            servings: req.people,
                            is_batch_cooked: false,
                            is_batch_leftover: true,
                            is_locked: false,
                        },
                    );
                }
            }
        }

        // Keep recent window sliding (~2 days)
        if day > window.start_day + 1 {
            prior_recent.clear();
            for prev_day in (day - 1)..=day {
                for &slot in &slots {
                    if let Some(m) = assignments.get(&(prev_day, slot)) {
                        prior_recent.insert(m.recipe_id);
                    }
                }
            }
        }
    }

    assignments.into_values().collect()
}
