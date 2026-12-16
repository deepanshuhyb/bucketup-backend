use std::{collections::HashMap, fs, path::PathBuf};

use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use bucketup_backend::{config::AppConfig, db, models::RecipeStepJson};

#[derive(Debug, Deserialize)]
struct RegionsSeedFile {
    regions: Vec<RegionSeed>,
}

#[derive(Debug, Deserialize)]
struct RegionSeed {
    slug: String,
    country_code: String,
    sub_region: String,
    currency_code: String,
    display_unit_system: String,
    #[serde(default = "default_true")]
    is_active: bool,
    stores: Vec<StoreSeed>,
}

#[derive(Debug, Deserialize)]
struct StoreSeed {
    slug: String,
    name: String,
    search_url_template: String,
    #[serde(default = "default_true")]
    is_active: bool,
}

#[derive(Debug, Deserialize)]
struct IngredientsSeedFile {
    ingredients: Vec<IngredientSeed>,
}

#[derive(Debug, Deserialize)]
struct IngredientSeed {
    slug: String,
    canonical_name: String,
    category: String,
    base_unit: String,
    kcal_per_100: f64,
    protein_per_100: f64,
    carbs_per_100: f64,
    fat_per_100: f64,
    is_pantry_staple: bool,
    allergen_tags: Vec<String>,
    diet_tags: Vec<String>,
    peak_seasons: Vec<i32>,
    storage_type: String,
    shelf_life_ambient_days: i32,
    shelf_life_fridge_days: i32,
    shelf_life_freezer_days: i32,
    is_freezable: bool,
}

#[derive(Debug, Deserialize)]
struct StorePacksSeedFile {
    store_packs: Vec<StorePackSeed>,
}

#[derive(Debug, Deserialize)]
struct StorePackSeed {
    store_slug: String,
    ingredient_slug: String,
    pack_label: String,
    pack_quantity_base: i32,
    price_minor_units: i32,
    #[serde(default)]
    unopened_shelf_life_days: Option<i32>,
    #[serde(default)]
    opened_shelf_life_days: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct RecipesSeedFile {
    recipes: Vec<RecipeSeed>,
}

#[derive(Debug, Deserialize)]
struct RecipeSeed {
    slug: String,
    name: String,
    meal_slot: String,
    diet_type: String,
    goal_tags: Vec<String>,
    prep_time_mins: i32,
    required_appliances: Vec<String>,
    batch_friendly: bool,
    base_servings: i32,
    instructions_json: Vec<RecipeStepJson>,
    ingredients: Vec<RecipeIngredientSeed>,
}

#[derive(Debug, Deserialize)]
struct RecipeIngredientSeed {
    ingredient_slug: String,
    quantity_base: i32,
    #[serde(default)]
    is_optional: bool,
}

fn default_true() -> bool {
    true
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &PathBuf) -> T {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("failed reading {path:?}: {e}"));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("failed parsing {path:?}: {e}"))
}

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    let cfg = AppConfig::from_env().expect("invalid configuration");
    let pool = db::create_pool(&cfg.database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    sqlx::migrate!("./db/migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations");

    let seed_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("db/seed");
    seed_all(&pool, &seed_dir)
        .await
        .expect("failed to seed database");

    println!("Seed data applied cleanly.");
}

async fn seed_all(pool: &PgPool, seed_dir: &PathBuf) -> Result<(), sqlx::Error> {
    let regions_file: RegionsSeedFile = read_json(&seed_dir.join("regions.json"));
    let ingredients_file: IngredientsSeedFile = read_json(&seed_dir.join("ingredients.json"));

    let mut tx = pool.begin().await?;

    let mut region_ids: HashMap<String, Uuid> = HashMap::new();
    let mut store_ids: HashMap<(String, String), Uuid> = HashMap::new();

    for r in &regions_file.regions {
        let region_id = sqlx::query_scalar::<_, Uuid>(
            r#"
            INSERT INTO regions (slug, country_code, sub_region, currency_code, display_unit_system, is_active)
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (slug) DO UPDATE SET
                country_code = EXCLUDED.country_code,
                sub_region = EXCLUDED.sub_region,
                currency_code = EXCLUDED.currency_code,
                display_unit_system = EXCLUDED.display_unit_system,
                is_active = EXCLUDED.is_active
            RETURNING id
            "#,
        )
        .bind(&r.slug)
        .bind(&r.country_code)
        .bind(&r.sub_region)
        .bind(&r.currency_code)
        .bind(&r.display_unit_system)
        .bind(r.is_active)
        .fetch_one(&mut *tx)
        .await?;

        region_ids.insert(r.slug.clone(), region_id);

        for st in &r.stores {
            let store_id = sqlx::query_scalar::<_, Uuid>(
                r#"
                INSERT INTO stores (region_id, slug, name, search_url_template, is_active)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (region_id, slug) DO UPDATE SET
                    name = EXCLUDED.name,
                    search_url_template = EXCLUDED.search_url_template,
                    is_active = EXCLUDED.is_active
                RETURNING id
                "#,
            )
            .bind(region_id)
            .bind(&st.slug)
            .bind(&st.name)
            .bind(&st.search_url_template)
            .bind(st.is_active)
            .fetch_one(&mut *tx)
            .await?;

            store_ids.insert((r.slug.clone(), st.slug.clone()), store_id);
        }
    }

    let mut ingredient_ids: HashMap<String, Uuid> = HashMap::new();
    for ing in &ingredients_file.ingredients {
        let ing_id = sqlx::query_scalar::<_, Uuid>(
            r#"
            INSERT INTO ingredients (
                slug, canonical_name, category, base_unit,
                kcal_per_100, protein_per_100, carbs_per_100, fat_per_100,
                is_pantry_staple, allergen_tags, diet_tags, peak_seasons,
                storage_type, shelf_life_ambient_days, shelf_life_fridge_days,
                shelf_life_freezer_days, is_freezable
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
            ON CONFLICT (slug) DO UPDATE SET
                canonical_name = EXCLUDED.canonical_name,
                category = EXCLUDED.category,
                base_unit = EXCLUDED.base_unit,
                kcal_per_100 = EXCLUDED.kcal_per_100,
                protein_per_100 = EXCLUDED.protein_per_100,
                carbs_per_100 = EXCLUDED.carbs_per_100,
                fat_per_100 = EXCLUDED.fat_per_100,
                is_pantry_staple = EXCLUDED.is_pantry_staple,
                allergen_tags = EXCLUDED.allergen_tags,
                diet_tags = EXCLUDED.diet_tags,
                peak_seasons = EXCLUDED.peak_seasons,
                storage_type = EXCLUDED.storage_type,
                shelf_life_ambient_days = EXCLUDED.shelf_life_ambient_days,
                shelf_life_fridge_days = EXCLUDED.shelf_life_fridge_days,
                shelf_life_freezer_days = EXCLUDED.shelf_life_freezer_days,
                is_freezable = EXCLUDED.is_freezable
            RETURNING id
            "#,
        )
        .bind(&ing.slug)
        .bind(&ing.canonical_name)
        .bind(&ing.category)
        .bind(&ing.base_unit)
        .bind(ing.kcal_per_100)
        .bind(ing.protein_per_100)
        .bind(ing.carbs_per_100)
        .bind(ing.fat_per_100)
        .bind(ing.is_pantry_staple)
        .bind(&ing.allergen_tags)
        .bind(&ing.diet_tags)
        .bind(&ing.peak_seasons)
        .bind(&ing.storage_type)
        .bind(ing.shelf_life_ambient_days)
        .bind(ing.shelf_life_fridge_days)
        .bind(ing.shelf_life_freezer_days)
        .bind(ing.is_freezable)
        .fetch_one(&mut *tx)
        .await?;

        ingredient_ids.insert(ing.slug.clone(), ing_id);
    }

    for r in &regions_file.regions {
        if !r.is_active {
            continue;
        }
        let region_id = region_ids[&r.slug];
        let r_dir = seed_dir.join("regions").join(&r.slug);

        let packs_file: StorePacksSeedFile = read_json(&r_dir.join("store_packs.json"));
        for pk in &packs_file.store_packs {
            let store_id = store_ids[&(r.slug.clone(), pk.store_slug.clone())];
            let ing_id = ingredient_ids[&pk.ingredient_slug];

            sqlx::query(
                r#"
                INSERT INTO store_packs (
                    store_id, ingredient_id, pack_label, pack_quantity_base,
                    price_minor_units, unopened_shelf_life_days, opened_shelf_life_days,
                    last_updated_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, now())
                ON CONFLICT (store_id, ingredient_id, pack_label) DO UPDATE SET
                    pack_quantity_base = EXCLUDED.pack_quantity_base,
                    price_minor_units = EXCLUDED.price_minor_units,
                    unopened_shelf_life_days = EXCLUDED.unopened_shelf_life_days,
                    opened_shelf_life_days = EXCLUDED.opened_shelf_life_days,
                    last_updated_at = now()
                "#,
            )
            .bind(store_id)
            .bind(ing_id)
            .bind(&pk.pack_label)
            .bind(pk.pack_quantity_base)
            .bind(pk.price_minor_units)
            .bind(pk.unopened_shelf_life_days)
            .bind(pk.opened_shelf_life_days)
            .execute(&mut *tx)
            .await?;
        }

        let recipes_file: RecipesSeedFile = read_json(&r_dir.join("recipes.json"));
        for rec in &recipes_file.recipes {
            let steps_json = sqlx::types::Json(rec.instructions_json.clone());
            let recipe_id = sqlx::query_scalar::<_, Uuid>(
                r#"
                INSERT INTO recipes (
                    region_id, slug, name, meal_slot, diet_type, goal_tags,
                    prep_time_mins, required_appliances, batch_friendly,
                    base_servings, instructions_json
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                ON CONFLICT (region_id, slug) DO UPDATE SET
                    name = EXCLUDED.name,
                    meal_slot = EXCLUDED.meal_slot,
                    diet_type = EXCLUDED.diet_type,
                    goal_tags = EXCLUDED.goal_tags,
                    prep_time_mins = EXCLUDED.prep_time_mins,
                    required_appliances = EXCLUDED.required_appliances,
                    batch_friendly = EXCLUDED.batch_friendly,
                    base_servings = EXCLUDED.base_servings,
                    instructions_json = EXCLUDED.instructions_json
                RETURNING id
                "#,
            )
            .bind(region_id)
            .bind(&rec.slug)
            .bind(&rec.name)
            .bind(&rec.meal_slot)
            .bind(&rec.diet_type)
            .bind(&rec.goal_tags)
            .bind(rec.prep_time_mins)
            .bind(&rec.required_appliances)
            .bind(rec.batch_friendly)
            .bind(rec.base_servings)
            .bind(steps_json)
            .fetch_one(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM recipe_ingredients WHERE recipe_id = $1")
                .bind(recipe_id)
                .execute(&mut *tx)
                .await?;

            for line in &rec.ingredients {
                let ing_id = ingredient_ids[&line.ingredient_slug];
                sqlx::query(
                    r#"
                    INSERT INTO recipe_ingredients (recipe_id, ingredient_id, quantity_base, is_optional)
                    VALUES ($1, $2, $3, $4)
                    "#,
                )
                .bind(recipe_id)
                .bind(ing_id)
                .bind(line.quantity_base)
                .bind(line.is_optional)
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    tx.commit().await?;
    Ok(())
}
