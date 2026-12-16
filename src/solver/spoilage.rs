use std::collections::BTreeMap;

use uuid::Uuid;

use crate::{
    dto::{MealSlot, StorageTipDto},
    solver::{
        filter::chilled_or_ambient_days,
        types::{CatalogIngredient, CatalogSnapshot, MealAssignment, ShoppingWindow},
    },
};

fn recipe_min_shelf_life(
    recipe_id: Uuid,
    catalog: &CatalogSnapshot,
    has_fridge: bool,
) -> i32 {
    let Some(recipe) = catalog.recipes.get(&recipe_id) else {
        return 365;
    };
    recipe
        .ingredients
        .iter()
        .filter(|l| !l.is_optional)
        .filter_map(|l| catalog.ingredients.get(&l.ingredient_id))
        .map(|ing| chilled_or_ambient_days(ing, has_fridge))
        .min()
        .unwrap_or(365)
}

/// Reorders days inside a shopping window from shortest ingredient shelf life to longest.
/// Skips reordering if any meal in the window is locked or batch-paired across days,
/// and for unlocked non-batch windows sorts days strictly by min chilled shelf life ascending.
pub fn sequence_window_spoilage_first(
    window: &ShoppingWindow,
    meals: Vec<MealAssignment>,
    catalog: &CatalogSnapshot,
    has_fridge: bool,
) -> Vec<MealAssignment> {
    let has_locked_or_batch = meals
        .iter()
        .any(|m| m.is_locked || m.is_batch_cooked || m.is_batch_leftover);

    if has_locked_or_batch {
        // Reorder only non-locked, non-batch slots within their own slot bucket across days
        let mut by_slot: BTreeMap<MealSlot, Vec<MealAssignment>> = BTreeMap::new();
        let mut fixed = Vec::new();
        for m in meals {
            if m.is_locked || m.is_batch_cooked || m.is_batch_leftover {
                fixed.push(m);
            } else {
                by_slot.entry(m.meal_slot).or_default().push(m);
            }
        }
        let mut out = fixed;
        for (_slot, mut list) in by_slot {
            let mut days: Vec<i32> = list.iter().map(|m| m.day).collect();
            days.sort_unstable();
            list.sort_by_key(|m| recipe_min_shelf_life(m.recipe_id, catalog, has_fridge));
            for (m, target_day) in list.iter_mut().zip(days.into_iter()) {
                m.day = target_day;
            }
            out.extend(list);
        }
        out.sort_by(|a, b| a.day.cmp(&b.day).then_with(|| a.meal_slot.cmp(&b.meal_slot)));
        return out;
    }

    // Group by day, compute min shelf life per day, and sort day buckets ascending
    let mut by_day: BTreeMap<i32, Vec<MealAssignment>> = BTreeMap::new();
    for m in meals {
        by_day.entry(m.day).or_default().push(m);
    }

    let mut day_buckets: Vec<(i32, i32, Vec<MealAssignment>)> = by_day
        .into_iter()
        .map(|(orig_day, day_meals)| {
            let min_life = day_meals
                .iter()
                .map(|m| recipe_min_shelf_life(m.recipe_id, catalog, has_fridge))
                .min()
                .unwrap_or(365);
            (min_life, orig_day, day_meals)
        })
        .collect();

    day_buckets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = Vec::new();
    for (idx, (_min_life, _orig_day, mut day_meals)) in day_buckets.into_iter().enumerate() {
        let new_day = window.start_day + (idx as i32);
        for m in &mut day_meals {
            m.day = new_day;
        }
        out.extend(day_meals);
    }

    out.sort_by(|a, b| a.day.cmp(&b.day).then_with(|| a.meal_slot.cmp(&b.meal_slot)));
    let _ = window;
    out
}

/// Emit explicit storage/freeze tip when an ingredient spans beyond its chilled shelf-life
/// inside a shopping window and the user has a freezer + ingredient is freezable.
pub fn compute_storage_tip(
    ing: &CatalogIngredient,
    first_use_day: i32,
    last_use_day: i32,
    window_start_day: i32,
    has_fridge: bool,
    has_freezer: bool,
) -> Option<StorageTipDto> {
    let chilled_limit = chilled_or_ambient_days(ing, has_fridge);
    let span_from_trip_day = last_use_day - window_start_day + 1;

    if span_from_trip_day <= chilled_limit {
        return None;
    }

    let use_by_day = window_start_day + chilled_limit - 1;
    if has_freezer && ing.is_freezable {
        let message = if first_use_day <= use_by_day {
            format!(
                "Use portion by Day {} · Freeze remaining for Day {}",
                use_by_day, last_use_day
            )
        } else {
            format!("Freeze on Day {} · Thaw for Day {}", window_start_day, first_use_day)
        };
        Some(StorageTipDto {
            message,
            use_by_day,
            freeze_day: Some(window_start_day),
        })
    } else if has_fridge {
        Some(StorageTipDto {
            message: format!("Keep chilled · Best used by Day {}", use_by_day),
            use_by_day,
            freeze_day: None,
        })
    } else {
        Some(StorageTipDto {
            message: format!("No fridge · Keep cool & use by Day {}", use_by_day),
            use_by_day,
            freeze_day: None,
        })
    }
}
