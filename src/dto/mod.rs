use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DisplayUnitSystem {
    Metric,
    UsCustomary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum IngredientCategory {
    Produce,
    Protein,
    Dairy,
    DryStaple,
    Spice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum BaseUnit {
    G,
    Ml,
    Count,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StorageType {
    Pantry,
    Chilled,
    Produce,
    Frozen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MealSlot {
    Breakfast,
    Lunch,
    Snack,
    Dinner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DietType {
    Vegan,
    Veg,
    Eggetarian,
    NonVeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MacroGoal {
    HighProtein,
    HighCarb,
    WeightLoss,
    Balanced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Appliance {
    Fridge,
    Freezer,
    GasStove,
    Induction,
    PressureCooker,
    Microwave,
    AirFryer,
    Oven,
    ElectricKettle,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct HealthResponse {
    pub status: String,
    pub db_ok: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct StoreDto {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub search_url_template: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RegionDto {
    pub id: Uuid,
    pub slug: String,
    pub country_code: String,
    pub sub_region: String,
    pub currency_code: String,
    pub display_unit_system: DisplayUnitSystem,
    pub stores: Vec<StoreDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RegionsResponse {
    pub regions: Vec<RegionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct PantryStapleDto {
    pub ingredient_id: Uuid,
    pub slug: String,
    pub canonical_name: String,
    pub category: IngredientCategory,
    pub base_unit: BaseUnit,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct PantryStaplesResponse {
    pub region_id: Uuid,
    pub staples: Vec<PantryStapleDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RegionalIngredientsResponse {
    pub region_id: Uuid,
    pub ingredients: Vec<PantryStapleDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct PriceOverrideDto {
    pub store_pack_id: Uuid,
    pub price_minor_units: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct LockedMealDto {
    pub day: i32,
    pub meal_slot: MealSlot,
    pub recipe_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct CarryoverItemDto {
    pub ingredient_id: Uuid,
    pub quantity_base: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct GeneratePlanRequest {
    pub budget_minor_units: i32,
    pub people: i32,
    pub days: i32,
    pub meals_per_day: i32,
    pub region_id: Uuid,
    pub store_id: Uuid,
    pub diet_type: DietType,
    pub goal: MacroGoal,
    pub allergies: Vec<String>,
    pub excluded_ingredient_ids: Vec<Uuid>,
    pub appliances: Vec<Appliance>,
    pub pantry_ingredient_ids: Vec<Uuid>,
    pub max_prep_time_mins: i32,
    pub cook_once_eat_twice: bool,
    #[serde(default)]
    pub price_overrides: Vec<PriceOverrideDto>,
    #[serde(default)]
    pub locked_meals: Vec<LockedMealDto>,
    #[serde(default)]
    pub carryover_inventory: Vec<CarryoverItemDto>,
    #[serde(default)]
    pub plan_month: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RunItBackRequest {
    pub constraints: GeneratePlanRequest,
    pub previous_plan_meals: Vec<LockedMealDto>,
    pub shuffle_ratio: f64,
    #[serde(default)]
    pub price_overrides: Vec<PriceOverrideDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RefreshWeekRequest {
    pub constraints: GeneratePlanRequest,
    pub week_number: i32,
    pub remaining_budget_minor_units: i32,
    #[serde(default)]
    pub carryover_inventory: Vec<CarryoverItemDto>,
    #[serde(default)]
    pub price_overrides: Vec<PriceOverrideDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RollingWeekSummaryDto {
    pub is_rolling_plan: bool,
    pub active_week_number: i32,
    pub total_weeks: i32,
    pub remaining_budget_minor_units: i32,
    pub projected_restock_reserve_minor_units: i32,
    pub next_refresh_day: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct SwapTargetDto {
    pub day: Option<i32>,
    pub meal_slot: Option<MealSlot>,
    pub ingredient_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct SwapPlanRequest {
    pub constraints: GeneratePlanRequest,
    pub current_plan_meals: Vec<LockedMealDto>,
    pub locked_meal_keys: Vec<String>,
    pub swap_target: SwapTargetDto,
    #[serde(default)]
    pub excluded_recipe_ids: Vec<Uuid>,
    #[serde(default)]
    pub price_overrides: Vec<PriceOverrideDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct MacroScoreboardDto {
    pub total_cost_minor_units: i32,
    pub budget_minor_units: i32,
    pub cost_per_meal_minor_units: i32,
    pub daily_kcal_per_person: i32,
    pub daily_protein_g_per_person: i32,
    pub daily_carbs_g_per_person: i32,
    pub daily_fat_g_per_person: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct SelectedPackDto {
    pub store_pack_id: Uuid,
    pub pack_label: String,
    pub pack_quantity_base: i32,
    pub count: i32,
    pub unit_price_minor_units: i32,
    pub is_price_overridden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct StorageTipDto {
    pub message: String,
    pub use_by_day: i32,
    pub freeze_day: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct TripGroceryItemDto {
    pub ingredient_id: Uuid,
    pub canonical_name: String,
    pub category: IngredientCategory,
    pub base_unit: BaseUnit,
    pub required_quantity_base: i32,
    pub purchased_quantity_base: i32,
    pub leftover_quantity_base: i32,
    pub line_total_minor_units: i32,
    pub is_bulk_staple: bool,
    pub carried_over_from_trip_1: bool,
    pub is_in_season: bool,
    pub packs: Vec<SelectedPackDto>,
    pub storage_tip: Option<StorageTipDto>,
    pub store_search_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct ShoppingTripDto {
    pub trip_index: i32,
    pub label: String,
    pub start_day: i32,
    pub end_day: i32,
    pub subtotal_minor_units: i32,
    pub items: Vec<TripGroceryItemDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RecipeIngredientLineDto {
    pub ingredient_id: Uuid,
    pub canonical_name: String,
    pub base_unit: BaseUnit,
    pub scaled_quantity_base: i32,
    pub is_optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RecipeStepDto {
    pub step: i32,
    pub text: String,
    pub timer_seconds: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct RecipeDetailDto {
    pub recipe_id: Uuid,
    pub name: String,
    pub prep_time_mins: i32,
    pub required_appliances: Vec<Appliance>,
    pub scaled_servings: i32,
    pub ingredients: Vec<RecipeIngredientLineDto>,
    pub steps: Vec<RecipeStepDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct PlannedMealDto {
    pub meal_key: String,
    pub day: i32,
    pub meal_slot: MealSlot,
    pub recipe_id: Uuid,
    pub recipe_name: String,
    pub prep_time_mins: i32,
    pub required_appliances: Vec<Appliance>,
    pub servings: i32,
    pub is_batch_cooked: bool,
    pub is_batch_leftover: bool,
    pub is_locked: bool,
    pub is_seasonal_highlight: bool,
    pub kcal_per_serving: i32,
    pub protein_g_per_serving: i32,
    pub recipe_detail: RecipeDetailDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct DayMealScheduleDto {
    pub day: i32,
    pub trip_index: i32,
    pub meals: Vec<PlannedMealDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct SuggestedSwapDto {
    pub title: String,
    pub description: String,
    pub estimated_savings_minor_units: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct BudgetRealityCheckDto {
    pub is_feasible: bool,
    pub minimum_feasible_budget_minor_units: i32,
    pub delta_needed_minor_units: i32,
    pub suggested_swaps: Vec<SuggestedSwapDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub struct PlanResponse {
    pub currency_code: String,
    pub display_unit_system: DisplayUnitSystem,
    pub scoreboard: MacroScoreboardDto,
    pub trips: Vec<ShoppingTripDto>,
    pub days: Vec<DayMealScheduleDto>,
    pub pantry_used_items: Vec<PantryStapleDto>,
    pub budget_reality_check: BudgetRealityCheckDto,
    pub warnings: Vec<String>,
    pub rolling_summary: Option<RollingWeekSummaryDto>,
}
