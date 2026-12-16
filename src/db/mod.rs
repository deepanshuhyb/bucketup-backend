use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

use crate::models::{
    IngredientRow, RecipeIngredientRow, RecipeRow, RegionRow, StorePackRow, StoreRow,
};

pub async fn create_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(10)
        .connect(database_url)
        .await
}

pub async fn check_db(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT 1").execute(pool).await.map(|_| ())
}

pub async fn list_active_regions(pool: &PgPool) -> Result<Vec<RegionRow>, sqlx::Error> {
    sqlx::query_as::<_, RegionRow>(
        r#"
        SELECT id, slug, country_code, sub_region, currency_code, display_unit_system, is_active
        FROM regions
        WHERE is_active = true
        ORDER BY country_code ASC, sub_region ASC
        "#,
    )
    .fetch_all(pool)
    .await
}

pub async fn list_active_stores(pool: &PgPool) -> Result<Vec<StoreRow>, sqlx::Error> {
    sqlx::query_as::<_, StoreRow>(
        r#"
        SELECT id, region_id, slug, name, search_url_template, is_active
        FROM stores
        WHERE is_active = true
        ORDER BY name ASC
        "#,
    )
    .fetch_all(pool)
    .await
}

pub async fn region_exists(pool: &PgPool, region_id: Uuid) -> Result<bool, sqlx::Error> {
    let row = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM regions WHERE id = $1 AND is_active = true)",
    )
    .bind(region_id)
    .fetch_one(pool)
    .await?;
    Ok(row)
}

pub async fn list_regional_ingredients(
    pool: &PgPool,
    region_id: Uuid,
) -> Result<Vec<IngredientRow>, sqlx::Error> {
    sqlx::query_as::<_, IngredientRow>(
        r#"
        SELECT DISTINCT
            i.id,
            i.slug,
            i.canonical_name,
            i.category,
            i.base_unit,
            i.kcal_per_100,
            i.protein_per_100,
            i.carbs_per_100,
            i.fat_per_100,
            i.is_pantry_staple,
            i.allergen_tags,
            i.diet_tags,
            i.peak_seasons,
            i.storage_type,
            i.shelf_life_ambient_days,
            i.shelf_life_fridge_days,
            i.shelf_life_freezer_days,
            i.is_freezable
        FROM ingredients i
        INNER JOIN store_packs sp ON sp.ingredient_id = i.id
        INNER JOIN stores s ON s.id = sp.store_id
        WHERE s.region_id = $1
          AND s.is_active = true
        ORDER BY i.canonical_name ASC
        "#,
    )
    .bind(region_id)
    .fetch_all(pool)
    .await
}

pub async fn list_regional_pantry_staples(
    pool: &PgPool,
    region_id: Uuid,
) -> Result<Vec<IngredientRow>, sqlx::Error> {
    sqlx::query_as::<_, IngredientRow>(
        r#"
        SELECT DISTINCT
            i.id,
            i.slug,
            i.canonical_name,
            i.category,
            i.base_unit,
            i.kcal_per_100,
            i.protein_per_100,
            i.carbs_per_100,
            i.fat_per_100,
            i.is_pantry_staple,
            i.allergen_tags,
            i.diet_tags,
            i.peak_seasons,
            i.storage_type,
            i.shelf_life_ambient_days,
            i.shelf_life_fridge_days,
            i.shelf_life_freezer_days,
            i.is_freezable
        FROM ingredients i
        INNER JOIN store_packs sp ON sp.ingredient_id = i.id
        INNER JOIN stores s ON s.id = sp.store_id
        WHERE s.region_id = $1
          AND s.is_active = true
          AND i.is_pantry_staple = true
        ORDER BY i.category ASC, i.canonical_name ASC
        "#,
    )
    .bind(region_id)
    .fetch_all(pool)
    .await
}

#[derive(Debug, Clone)]
pub struct LoadedRegionCatalog {
    pub region: RegionRow,
    pub store: StoreRow,
    pub ingredients: Vec<IngredientRow>,
    pub store_packs: Vec<StorePackRow>,
    pub recipes: Vec<RecipeRow>,
    pub recipe_ingredients: Vec<RecipeIngredientRow>,
}

pub async fn load_region_catalog(
    pool: &PgPool,
    region_id: Uuid,
    store_id: Uuid,
) -> Result<Option<LoadedRegionCatalog>, sqlx::Error> {
    let region = sqlx::query_as::<_, RegionRow>(
        r#"
        SELECT id, slug, country_code, sub_region, currency_code, display_unit_system, is_active
        FROM regions
        WHERE id = $1 AND is_active = true
        "#,
    )
    .bind(region_id)
    .fetch_optional(pool)
    .await?;

    let Some(region) = region else {
        return Ok(None);
    };

    let store = sqlx::query_as::<_, StoreRow>(
        r#"
        SELECT id, region_id, slug, name, search_url_template, is_active
        FROM stores
        WHERE id = $1 AND region_id = $2 AND is_active = true
        "#,
    )
    .bind(store_id)
    .bind(region_id)
    .fetch_optional(pool)
    .await?;

    let Some(store) = store else {
        return Ok(None);
    };

    let store_packs = sqlx::query_as::<_, StorePackRow>(
        r#"
        SELECT id, store_id, ingredient_id, pack_label, pack_quantity_base,
               price_minor_units, unopened_shelf_life_days, opened_shelf_life_days, last_updated_at
        FROM store_packs
        WHERE store_id = $1
        ORDER BY ingredient_id ASC, pack_quantity_base ASC
        "#,
    )
    .bind(store_id)
    .fetch_all(pool)
    .await?;

    let ingredients = sqlx::query_as::<_, IngredientRow>(
        r#"
        SELECT DISTINCT
            i.id, i.slug, i.canonical_name, i.category, i.base_unit,
            i.kcal_per_100, i.protein_per_100, i.carbs_per_100, i.fat_per_100,
            i.is_pantry_staple, i.allergen_tags, i.diet_tags, i.peak_seasons,
            i.storage_type, i.shelf_life_ambient_days, i.shelf_life_fridge_days,
            i.shelf_life_freezer_days, i.is_freezable
        FROM ingredients i
        WHERE i.id IN (SELECT ingredient_id FROM store_packs WHERE store_id = $1)
           OR i.id IN (
               SELECT ri.ingredient_id
               FROM recipe_ingredients ri
               INNER JOIN recipes r ON r.id = ri.recipe_id
               WHERE r.region_id = $2
           )
        ORDER BY i.canonical_name ASC
        "#,
    )
    .bind(store_id)
    .bind(region_id)
    .fetch_all(pool)
    .await?;

    let recipes = sqlx::query_as::<_, RecipeRow>(
        r#"
        SELECT id, region_id, slug, name, meal_slot, diet_type, goal_tags,
               prep_time_mins, required_appliances, batch_friendly, base_servings, instructions_json
        FROM recipes
        WHERE region_id = $1
        ORDER BY meal_slot ASC, name ASC
        "#,
    )
    .bind(region_id)
    .fetch_all(pool)
    .await?;

    let recipe_ingredients = sqlx::query_as::<_, RecipeIngredientRow>(
        r#"
        SELECT ri.recipe_id, ri.ingredient_id, ri.quantity_base, ri.is_optional
        FROM recipe_ingredients ri
        INNER JOIN recipes r ON r.id = ri.recipe_id
        WHERE r.region_id = $1
        ORDER BY ri.recipe_id ASC, ri.ingredient_id ASC
        "#,
    )
    .bind(region_id)
    .fetch_all(pool)
    .await?;

    Ok(Some(LoadedRegionCatalog {
        region,
        store,
        ingredients,
        store_packs,
        recipes,
        recipe_ingredients,
    }))
}
