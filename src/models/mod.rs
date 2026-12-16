use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct RegionRow {
    pub id: Uuid,
    pub slug: String,
    pub country_code: String,
    pub sub_region: String,
    pub currency_code: String,
    pub display_unit_system: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct StoreRow {
    pub id: Uuid,
    pub region_id: Uuid,
    pub slug: String,
    pub name: String,
    pub search_url_template: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct IngredientRow {
    pub id: Uuid,
    pub slug: String,
    pub canonical_name: String,
    pub category: String,
    pub base_unit: String,
    pub kcal_per_100: f64,
    pub protein_per_100: f64,
    pub carbs_per_100: f64,
    pub fat_per_100: f64,
    pub is_pantry_staple: bool,
    pub allergen_tags: Vec<String>,
    pub diet_tags: Vec<String>,
    pub peak_seasons: Vec<i32>,
    pub storage_type: String,
    pub shelf_life_ambient_days: i32,
    pub shelf_life_fridge_days: i32,
    pub shelf_life_freezer_days: i32,
    pub is_freezable: bool,
}

#[derive(Debug, Clone, FromRow)]
pub struct StorePackRow {
    pub id: Uuid,
    pub store_id: Uuid,
    pub ingredient_id: Uuid,
    pub pack_label: String,
    pub pack_quantity_base: i32,
    pub price_minor_units: i32,
    pub unopened_shelf_life_days: Option<i32>,
    pub opened_shelf_life_days: Option<i32>,
    pub last_updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecipeStepJson {
    pub step: i32,
    pub text: String,
    #[serde(default)]
    pub timer_seconds: Option<i32>,
}

#[derive(Debug, Clone, FromRow)]
pub struct RecipeRow {
    pub id: Uuid,
    pub region_id: Uuid,
    pub slug: String,
    pub name: String,
    pub meal_slot: String,
    pub diet_type: String,
    pub goal_tags: Vec<String>,
    pub prep_time_mins: i32,
    pub required_appliances: Vec<String>,
    pub batch_friendly: bool,
    pub base_servings: i32,
    pub instructions_json: sqlx::types::Json<Vec<RecipeStepJson>>,
}

#[derive(Debug, Clone, FromRow)]
pub struct RecipeIngredientRow {
    pub recipe_id: Uuid,
    pub ingredient_id: Uuid,
    pub quantity_base: i32,
    pub is_optional: bool,
}
