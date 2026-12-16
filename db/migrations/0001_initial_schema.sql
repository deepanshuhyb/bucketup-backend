-- 0001_initial_schema.sql
-- Strict base-unit normalization: weight -> g, volume -> ml, discrete -> count
-- Prices stored strictly as integer minor units (paise/cents)

CREATE EXTENSION IF NOT EXISTS pgcrypto;

CREATE TABLE regions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug TEXT NOT NULL UNIQUE,
    country_code CHAR(2) NOT NULL,
    sub_region TEXT NOT NULL,
    currency_code CHAR(3) NOT NULL,
    display_unit_system TEXT NOT NULL DEFAULT 'metric'
        CHECK (display_unit_system IN ('metric', 'us_customary')),
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_regions_country_subregion UNIQUE (country_code, sub_region)
);

CREATE TABLE stores (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    region_id UUID NOT NULL REFERENCES regions(id) ON DELETE CASCADE,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    search_url_template TEXT NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT true,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_stores_region_slug UNIQUE (region_id, slug)
);

CREATE TABLE ingredients (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug TEXT NOT NULL UNIQUE,
    canonical_name TEXT NOT NULL,
    category TEXT NOT NULL
        CHECK (category IN ('produce', 'protein', 'dairy', 'dry_staple', 'spice')),
    base_unit TEXT NOT NULL
        CHECK (base_unit IN ('g', 'ml', 'count')),
    kcal_per_100 DOUBLE PRECISION NOT NULL CHECK (kcal_per_100 >= 0),
    protein_per_100 DOUBLE PRECISION NOT NULL CHECK (protein_per_100 >= 0),
    carbs_per_100 DOUBLE PRECISION NOT NULL CHECK (carbs_per_100 >= 0),
    fat_per_100 DOUBLE PRECISION NOT NULL CHECK (fat_per_100 >= 0),
    is_pantry_staple BOOLEAN NOT NULL DEFAULT false,
    allergen_tags TEXT[] NOT NULL DEFAULT '{}',
    diet_tags TEXT[] NOT NULL DEFAULT '{}',
    peak_seasons INTEGER[] NOT NULL DEFAULT '{}',
    storage_type TEXT NOT NULL
        CHECK (storage_type IN ('pantry', 'chilled', 'produce', 'frozen')),
    shelf_life_ambient_days INTEGER NOT NULL CHECK (shelf_life_ambient_days >= 0),
    shelf_life_fridge_days INTEGER NOT NULL CHECK (shelf_life_fridge_days >= 0),
    shelf_life_freezer_days INTEGER NOT NULL CHECK (shelf_life_freezer_days >= 0),
    is_freezable BOOLEAN NOT NULL DEFAULT false,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE store_packs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    store_id UUID NOT NULL REFERENCES stores(id) ON DELETE CASCADE,
    ingredient_id UUID NOT NULL REFERENCES ingredients(id) ON DELETE CASCADE,
    pack_label TEXT NOT NULL,
    pack_quantity_base INTEGER NOT NULL CHECK (pack_quantity_base > 0),
    price_minor_units INTEGER NOT NULL CHECK (price_minor_units > 0),
    unopened_shelf_life_days INTEGER NULL
        CHECK (unopened_shelf_life_days IS NULL OR unopened_shelf_life_days >= 0),
    opened_shelf_life_days INTEGER NULL
        CHECK (opened_shelf_life_days IS NULL OR opened_shelf_life_days >= 0),
    last_updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_store_packs_store_ing_label UNIQUE (store_id, ingredient_id, pack_label)
);

CREATE TABLE recipes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    region_id UUID NOT NULL REFERENCES regions(id) ON DELETE CASCADE,
    slug TEXT NOT NULL,
    name TEXT NOT NULL,
    meal_slot TEXT NOT NULL
        CHECK (meal_slot IN ('breakfast', 'lunch', 'dinner', 'snack')),
    diet_type TEXT NOT NULL
        CHECK (diet_type IN ('vegan', 'veg', 'eggetarian', 'non_veg')),
    goal_tags TEXT[] NOT NULL DEFAULT '{}',
    prep_time_mins INTEGER NOT NULL CHECK (prep_time_mins > 0),
    required_appliances TEXT[] NOT NULL DEFAULT '{}',
    batch_friendly BOOLEAN NOT NULL DEFAULT false,
    base_servings INTEGER NOT NULL CHECK (base_servings > 0),
    instructions_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_recipes_region_slug UNIQUE (region_id, slug)
);

CREATE TABLE recipe_ingredients (
    recipe_id UUID NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    ingredient_id UUID NOT NULL REFERENCES ingredients(id) ON DELETE RESTRICT,
    quantity_base INTEGER NOT NULL CHECK (quantity_base > 0),
    is_optional BOOLEAN NOT NULL DEFAULT false,
    PRIMARY KEY (recipe_id, ingredient_id)
);

CREATE INDEX idx_stores_region_active
    ON stores(region_id) WHERE is_active = true;

CREATE INDEX idx_ingredients_pantry
    ON ingredients(is_pantry_staple) WHERE is_pantry_staple = true;

CREATE INDEX idx_store_packs_store_ing
    ON store_packs(store_id, ingredient_id);

CREATE INDEX idx_store_packs_ing
    ON store_packs(ingredient_id);

CREATE INDEX idx_recipes_region_diet_prep
    ON recipes(region_id, diet_type, prep_time_mins);

CREATE INDEX idx_recipe_ingredients_ing
    ON recipe_ingredients(ingredient_id);
