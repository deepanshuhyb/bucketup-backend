use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use crate::{
    db::LoadedRegionCatalog,
    dto::{
        Appliance, BaseUnit, DietType, DisplayUnitSystem, IngredientCategory, MacroGoal, MealSlot,
        RecipeStepDto, StorageType,
    },
    models::{IngredientRow, RecipeIngredientRow, RecipeRow, StorePackRow},
};

#[derive(Debug, Clone)]
pub struct CatalogIngredient {
    pub id: Uuid,
    pub slug: String,
    pub canonical_name: String,
    pub category: IngredientCategory,
    pub base_unit: BaseUnit,
    pub kcal_per_100: f64,
    pub protein_per_100: f64,
    pub carbs_per_100: f64,
    pub fat_per_100: f64,
    pub is_pantry_staple: bool,
    pub allergen_tags: BTreeSet<String>,
    pub diet_tags: BTreeSet<DietType>,
    pub peak_seasons: BTreeSet<i32>,
    pub storage_type: StorageType,
    pub shelf_life_ambient_days: i32,
    pub shelf_life_fridge_days: i32,
    pub shelf_life_freezer_days: i32,
    pub is_freezable: bool,
}

#[derive(Debug, Clone)]
pub struct CatalogPack {
    pub id: Uuid,
    pub ingredient_id: Uuid,
    pub pack_label: String,
    pub pack_quantity_base: i32,
    pub price_minor_units: i32,
    pub unopened_shelf_life_days: Option<i32>,
    pub opened_shelf_life_days: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct CatalogRecipeIngredient {
    pub ingredient_id: Uuid,
    pub quantity_base: i32,
    pub is_optional: bool,
}

#[derive(Debug, Clone)]
pub struct CatalogRecipe {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub meal_slot: MealSlot,
    pub diet_type: DietType,
    pub goal_tags: BTreeSet<MacroGoal>,
    pub prep_time_mins: i32,
    pub required_appliances: BTreeSet<Appliance>,
    pub batch_friendly: bool,
    pub base_servings: i32,
    pub steps: Vec<RecipeStepDto>,
    pub ingredients: Vec<CatalogRecipeIngredient>,
    pub kcal_per_serving: f64,
    pub protein_per_serving: f64,
    pub carbs_per_serving: f64,
    pub fat_per_serving: f64,
    pub estimated_cost_per_serving_minor: f64,
}

#[derive(Debug, Clone)]
pub struct CatalogSnapshot {
    pub region_id: Uuid,
    pub store_id: Uuid,
    pub store_name: String,
    pub search_url_template: String,
    pub currency_code: String,
    pub display_unit_system: DisplayUnitSystem,
    pub ingredients: BTreeMap<Uuid, CatalogIngredient>,
    pub packs_by_ingredient: BTreeMap<Uuid, Vec<CatalogPack>>,
    pub recipes: BTreeMap<Uuid, CatalogRecipe>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingWindow {
    pub trip_index: i32,
    pub start_day: i32,
    pub end_day: i32,
    pub duration_days: i32,
}

#[derive(Debug, Clone)]
pub struct MealAssignment {
    pub day: i32,
    pub trip_index: i32,
    pub meal_slot: MealSlot,
    pub recipe_id: Uuid,
    pub servings: i32,
    pub is_batch_cooked: bool,
    pub is_batch_leftover: bool,
    pub is_locked: bool,
}

impl CatalogSnapshot {
    pub fn from_loaded(loaded: LoadedRegionCatalog) -> Self {
        let mut ingredients = BTreeMap::new();
        for row in loaded.ingredients {
            let ing = convert_ingredient(row);
            ingredients.insert(ing.id, ing);
        }

        let mut packs_by_ingredient: BTreeMap<Uuid, Vec<CatalogPack>> = BTreeMap::new();
        for pk in loaded.store_packs {
            packs_by_ingredient
                .entry(pk.ingredient_id)
                .or_default()
                .push(convert_pack(pk));
        }
        for packs in packs_by_ingredient.values_mut() {
            packs.sort_by(|a, b| {
                a.pack_quantity_base
                    .cmp(&b.pack_quantity_base)
                    .then_with(|| a.price_minor_units.cmp(&b.price_minor_units))
            });
        }

        let mut ing_by_recipe: BTreeMap<Uuid, Vec<RecipeIngredientRow>> = BTreeMap::new();
        for ri in loaded.recipe_ingredients {
            ing_by_recipe.entry(ri.recipe_id).or_default().push(ri);
        }

        let mut recipes = BTreeMap::new();
        for rec_row in loaded.recipes {
            let lines = ing_by_recipe.remove(&rec_row.id).unwrap_or_default();
            let rec = convert_recipe(rec_row, lines, &ingredients, &packs_by_ingredient);
            recipes.insert(rec.id, rec);
        }

        let display_unit_system = match loaded.region.display_unit_system.as_str() {
            "us_customary" => DisplayUnitSystem::UsCustomary,
            _ => DisplayUnitSystem::Metric,
        };

        Self {
            region_id: loaded.region.id,
            store_id: loaded.store.id,
            store_name: loaded.store.name,
            search_url_template: loaded.store.search_url_template,
            currency_code: loaded.region.currency_code,
            display_unit_system,
            ingredients,
            packs_by_ingredient,
            recipes,
        }
    }
}

fn convert_ingredient(row: IngredientRow) -> CatalogIngredient {
    CatalogIngredient {
        id: row.id,
        slug: row.slug,
        canonical_name: row.canonical_name,
        category: parse_category(&row.category),
        base_unit: parse_base_unit(&row.base_unit),
        kcal_per_100: row.kcal_per_100,
        protein_per_100: row.protein_per_100,
        carbs_per_100: row.carbs_per_100,
        fat_per_100: row.fat_per_100,
        is_pantry_staple: row.is_pantry_staple,
        allergen_tags: row
            .allergen_tags
            .into_iter()
            .map(|s| s.to_lowercase())
            .collect(),
        diet_tags: row
            .diet_tags
            .iter()
            .filter_map(|s| parse_diet_type(s))
            .collect(),
        peak_seasons: row.peak_seasons.into_iter().collect(),
        storage_type: parse_storage_type(&row.storage_type),
        shelf_life_ambient_days: row.shelf_life_ambient_days,
        shelf_life_fridge_days: row.shelf_life_fridge_days,
        shelf_life_freezer_days: row.shelf_life_freezer_days,
        is_freezable: row.is_freezable,
    }
}

fn convert_pack(row: StorePackRow) -> CatalogPack {
    CatalogPack {
        id: row.id,
        ingredient_id: row.ingredient_id,
        pack_label: row.pack_label,
        pack_quantity_base: row.pack_quantity_base,
        price_minor_units: row.price_minor_units,
        unopened_shelf_life_days: row.unopened_shelf_life_days,
        opened_shelf_life_days: row.opened_shelf_life_days,
    }
}

fn convert_recipe(
    row: RecipeRow,
    lines: Vec<RecipeIngredientRow>,
    ingredients: &BTreeMap<Uuid, CatalogIngredient>,
    packs_by_ingredient: &BTreeMap<Uuid, Vec<CatalogPack>>,
) -> CatalogRecipe {
    let base_servings = row.base_servings.max(1);
    let mut kcal = 0.0;
    let mut protein = 0.0;
    let mut carbs = 0.0;
    let mut fat = 0.0;
    let mut total_cost = 0.0;

    let mut converted_lines = Vec::with_capacity(lines.len());
    for line in lines {
        if let Some(ing) = ingredients.get(&line.ingredient_id) {
            let factor = (line.quantity_base as f64) / 100.0;
            kcal += ing.kcal_per_100 * factor;
            protein += ing.protein_per_100 * factor;
            carbs += ing.carbs_per_100 * factor;
            fat += ing.fat_per_100 * factor;

            if let Some(packs) = packs_by_ingredient.get(&line.ingredient_id) {
                if let Some(cheapest_unit) = packs
                    .iter()
                    .map(|p| (p.price_minor_units as f64) / (p.pack_quantity_base as f64))
                    .reduce(f64::min)
                {
                    total_cost += cheapest_unit * (line.quantity_base as f64);
                }
            }
        }
        converted_lines.push(CatalogRecipeIngredient {
            ingredient_id: line.ingredient_id,
            quantity_base: line.quantity_base,
            is_optional: line.is_optional,
        });
    }

    let inv_servings = 1.0 / (base_servings as f64);
    let steps = row
        .instructions_json
        .0
        .into_iter()
        .map(|s| RecipeStepDto {
            step: s.step,
            text: s.text,
            timer_seconds: s.timer_seconds,
        })
        .collect();

    CatalogRecipe {
        id: row.id,
        slug: row.slug,
        name: row.name,
        meal_slot: parse_meal_slot(&row.meal_slot),
        diet_type: parse_diet_type(&row.diet_type).unwrap_or(DietType::NonVeg),
        goal_tags: row
            .goal_tags
            .iter()
            .filter_map(|s| parse_macro_goal(s))
            .collect(),
        prep_time_mins: row.prep_time_mins,
        required_appliances: row
            .required_appliances
            .iter()
            .filter_map(|s| parse_appliance(s))
            .collect(),
        batch_friendly: row.batch_friendly,
        base_servings,
        steps,
        ingredients: converted_lines,
        kcal_per_serving: kcal * inv_servings,
        protein_per_serving: protein * inv_servings,
        carbs_per_serving: carbs * inv_servings,
        fat_per_serving: fat * inv_servings,
        estimated_cost_per_serving_minor: total_cost * inv_servings,
    }
}

pub fn parse_category(raw: &str) -> IngredientCategory {
    match raw {
        "produce" => IngredientCategory::Produce,
        "protein" => IngredientCategory::Protein,
        "dairy" => IngredientCategory::Dairy,
        "spice" => IngredientCategory::Spice,
        _ => IngredientCategory::DryStaple,
    }
}

pub fn parse_base_unit(raw: &str) -> BaseUnit {
    match raw {
        "ml" => BaseUnit::Ml,
        "count" => BaseUnit::Count,
        _ => BaseUnit::G,
    }
}

pub fn parse_storage_type(raw: &str) -> StorageType {
    match raw {
        "chilled" => StorageType::Chilled,
        "produce" => StorageType::Produce,
        "frozen" => StorageType::Frozen,
        _ => StorageType::Pantry,
    }
}

pub fn parse_meal_slot(raw: &str) -> MealSlot {
    match raw {
        "breakfast" => MealSlot::Breakfast,
        "lunch" => MealSlot::Lunch,
        "snack" => MealSlot::Snack,
        _ => MealSlot::Dinner,
    }
}

pub fn parse_diet_type(raw: &str) -> Option<DietType> {
    match raw {
        "vegan" => Some(DietType::Vegan),
        "veg" => Some(DietType::Veg),
        "eggetarian" => Some(DietType::Eggetarian),
        "non_veg" => Some(DietType::NonVeg),
        _ => None,
    }
}

pub fn parse_macro_goal(raw: &str) -> Option<MacroGoal> {
    match raw {
        "high_protein" => Some(MacroGoal::HighProtein),
        "high_carb" => Some(MacroGoal::HighCarb),
        "weight_loss" => Some(MacroGoal::WeightLoss),
        "balanced" => Some(MacroGoal::Balanced),
        _ => None,
    }
}

pub fn parse_appliance(raw: &str) -> Option<Appliance> {
    match raw {
        "fridge" => Some(Appliance::Fridge),
        "freezer" => Some(Appliance::Freezer),
        "gas_stove" => Some(Appliance::GasStove),
        "induction" => Some(Appliance::Induction),
        "pressure_cooker" => Some(Appliance::PressureCooker),
        "microwave" => Some(Appliance::Microwave),
        "air_fryer" => Some(Appliance::AirFryer),
        "oven" => Some(Appliance::Oven),
        "electric_kettle" => Some(Appliance::ElectricKettle),
        _ => None,
    }
}
