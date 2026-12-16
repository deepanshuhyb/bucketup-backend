use std::collections::BTreeSet;

use uuid::Uuid;

use crate::{
    dto::{Appliance, DietType, GeneratePlanRequest},
    solver::types::{CatalogIngredient, CatalogRecipe, CatalogSnapshot},
};

pub fn diet_allows(user_diet: DietType, recipe_diet: DietType) -> bool {
    match user_diet {
        DietType::Vegan => recipe_diet == DietType::Vegan,
        DietType::Veg => matches!(recipe_diet, DietType::Vegan | DietType::Veg),
        DietType::Eggetarian => matches!(
            recipe_diet,
            DietType::Vegan | DietType::Veg | DietType::Eggetarian
        ),
        DietType::NonVeg => true,
    }
}

/// Effective shelf life in days considering user's fridge/freezer and store pack metadata.
pub fn effective_shelf_life_days(
    ing: &CatalogIngredient,
    catalog: &CatalogSnapshot,
    has_fridge: bool,
    has_freezer: bool,
) -> i32 {
    let mut best = ing.shelf_life_ambient_days;
    if has_fridge {
        best = best.max(ing.shelf_life_fridge_days);
    }
    if has_freezer && ing.is_freezable {
        best = best.max(ing.shelf_life_freezer_days);
    }

    if let Some(packs) = catalog.packs_by_ingredient.get(&ing.id) {
        for pk in packs {
            if let Some(unopened) = pk.unopened_shelf_life_days {
                best = best.max(unopened);
            }
        }
    }

    best
}

/// Non-freezer chilled/ambient life used for spoilage-first ordering inside a window.
pub fn chilled_or_ambient_days(ing: &CatalogIngredient, has_fridge: bool) -> i32 {
    if has_fridge {
        ing.shelf_life_fridge_days.max(ing.shelf_life_ambient_days)
    } else {
        ing.shelf_life_ambient_days
    }
}

/// Safety guard: without a fridge, batch-cooked leftovers stored overnight are only allowed
/// if every required ingredient has ambient shelf life >= 2 days.
pub fn is_batch_safe(
    recipe: &CatalogRecipe,
    catalog: &CatalogSnapshot,
    has_fridge: bool,
) -> bool {
    if !recipe.batch_friendly {
        return false;
    }
    if has_fridge {
        return true;
    }
    recipe.ingredients.iter().all(|line| {
        if line.is_optional {
            return true;
        }
        catalog
            .ingredients
            .get(&line.ingredient_id)
            .map(|ing| ing.shelf_life_ambient_days >= 2)
            .unwrap_or(false)
    })
}

pub struct FilterResult {
    pub eligible_recipe_ids: Vec<Uuid>,
    pub diagnostic_hint: Option<String>,
}

pub fn filter_recipes(
    catalog: &CatalogSnapshot,
    req: &GeneratePlanRequest,
) -> FilterResult {
    let user_appliances: BTreeSet<Appliance> = req.appliances.iter().copied().collect();
    let has_fridge = user_appliances.contains(&Appliance::Fridge);
    let has_freezer = user_appliances.contains(&Appliance::Freezer);
    let allergies: BTreeSet<String> = req.allergies.iter().map(|a| a.to_lowercase()).collect();
    let excluded_ings: BTreeSet<Uuid> = req.excluded_ingredient_ids.iter().copied().collect();

    let mut eligible = Vec::new();
    let mut blocked_by_diet = 0;
    let mut blocked_by_time = 0;
    let mut blocked_by_appliances = 0;
    let mut blocked_by_allergy_or_exclude = 0;
    let mut blocked_by_shelf_life = 0;

    for (id, recipe) in &catalog.recipes {
        if !diet_allows(req.diet_type, recipe.diet_type) {
            blocked_by_diet += 1;
            continue;
        }
        if recipe.prep_time_mins > req.max_prep_time_mins {
            blocked_by_time += 1;
            continue;
        }
        if !recipe.required_appliances.is_subset(&user_appliances) {
            blocked_by_appliances += 1;
            continue;
        }

        let mut bad_allergy = false;
        let mut bad_shelf = false;
        let mut missing_pack = false;

        for line in &recipe.ingredients {
            if line.is_optional {
                continue;
            }
            let Some(ing) = catalog.ingredients.get(&line.ingredient_id) else {
                missing_pack = true;
                break;
            };
            if !catalog.packs_by_ingredient.contains_key(&line.ingredient_id) {
                missing_pack = true;
                break;
            }
            if excluded_ings.contains(&ing.id)
                || !ing.allergen_tags.is_disjoint(&allergies)
            {
                bad_allergy = true;
                break;
            }
            if effective_shelf_life_days(ing, catalog, has_fridge, has_freezer) < 2 {
                bad_shelf = true;
                break;
            }
        }

        if missing_pack {
            continue;
        }
        if bad_allergy {
            blocked_by_allergy_or_exclude += 1;
            continue;
        }
        if bad_shelf {
            blocked_by_shelf_life += 1;
            continue;
        }

        eligible.push(*id);
    }

    let diagnostic_hint = if eligible.is_empty() {
        Some(format!(
            "No recipes matched your filters (diet_filtered={}, prep_time_filtered={}, appliance_filtered={}, allergy_or_blacklist={}, shelf_life_without_fridge={}). Try increasing max prep time or enabling more appliances.",
            blocked_by_diet,
            blocked_by_time,
            blocked_by_appliances,
            blocked_by_allergy_or_exclude,
            blocked_by_shelf_life
        ))
    } else {
        None
    };

    FilterResult {
        eligible_recipe_ids: eligible,
        diagnostic_hint,
    }
}
