#!/usr/bin/env python3
"""Strict integrity, nutrition, diet-safety, and coverage validator for BucketUp seed JSON files."""

from __future__ import annotations

import argparse
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

VALID_CATEGORIES = {"produce", "protein", "dairy", "dry_staple", "spice"}
VALID_BASE_UNITS = {"g", "ml", "count"}
VALID_STORAGE_TYPES = {"pantry", "chilled", "produce", "frozen"}
VALID_MEAL_SLOTS = {"breakfast", "lunch", "dinner", "snack"}
VALID_DIET_TYPES = {"vegan", "veg", "eggetarian", "non_veg"}
VALID_GOALS = {"high_protein", "high_carb", "weight_loss", "balanced"}
VALID_APPLIANCES = {
    "fridge",
    "freezer",
    "gas_stove",
    "induction",
    "pressure_cooker",
    "microwave",
    "air_fryer",
    "oven",
    "electric_kettle",
}


def load_json(path: Path) -> object:
    with path.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def validate_seed(seed_dir: Path) -> tuple[list[str], list[str], dict]:
    errors: list[str] = []
    warnings: list[str] = []

    regions_file = seed_dir / "regions.json"
    ingredients_file = seed_dir / "ingredients.json"
    region_files_dir = seed_dir / "regions"

    if not regions_file.is_file() or not ingredients_file.is_file():
        return [f"Missing regions.json or ingredients.json in {seed_dir}"], [], {}

    regions_data = load_json(regions_file)
    ingredients_data = load_json(ingredients_file)

    region_by_slug: dict[str, dict] = {}
    store_by_key: dict[tuple[str, str], dict] = {}
    stores_by_region: dict[str, list[str]] = defaultdict(list)

    for r in regions_data.get("regions", []):
        slug = r["slug"]
        if slug in region_by_slug:
            errors.append(f"Duplicate region slug: {slug}")
        region_by_slug[slug] = r
        for st in r.get("stores", []):
            key = (slug, st["slug"])
            if key in store_by_key:
                errors.append(f"Duplicate store {key}")
            if "{query}" not in st.get("search_url_template", ""):
                errors.append(f"Store {key} search_url_template missing '{{query}}'")
            store_by_key[key] = st
            if st.get("is_active", True):
                stores_by_region[slug].append(st["slug"])

    ing_by_slug: dict[str, dict] = {}
    for ing in ingredients_data.get("ingredients", []):
        slug = ing["slug"]
        if slug in ing_by_slug:
            errors.append(f"Duplicate ingredient slug: {slug}")
        if ing["category"] not in VALID_CATEGORIES:
            errors.append(f"Ingredient {slug}: invalid category '{ing['category']}'")
        if ing["base_unit"] not in VALID_BASE_UNITS:
            errors.append(f"Ingredient {slug}: invalid base_unit '{ing['base_unit']}'")
        if ing["storage_type"] not in VALID_STORAGE_TYPES:
            errors.append(f"Ingredient {slug}: invalid storage_type '{ing['storage_type']}'")

        amb = ing["shelf_life_ambient_days"]
        fri = ing["shelf_life_fridge_days"]
        frz = ing["shelf_life_freezer_days"]
        if amb < 0 or fri < 0 or frz < 0:
            errors.append(f"Ingredient {slug}: negative shelf life")
        if fri < amb:
            errors.append(f"Ingredient {slug}: fridge shelf life ({fri}) < ambient ({amb})")
        if ing.get("is_freezable") and frz < fri:
            errors.append(f"Ingredient {slug}: freezable item has freezer ({frz}) < fridge ({fri})")

        kcal = float(ing["kcal_per_100"])
        p = float(ing["protein_per_100"])
        c = float(ing["carbs_per_100"])
        f = float(ing["fat_per_100"])
        expected_kcal = 4.0 * p + 4.0 * c + 9.0 * f
        if kcal > 50 and abs(kcal - expected_kcal) > max(30.0, 0.25 * expected_kcal):
            errors.append(
                f"Ingredient {slug}: kcal_per_100={kcal} diverges from 4P+4C+9F={expected_kcal:.1f}"
            )
        if not set(ing.get("diet_tags", [])).issubset(VALID_DIET_TYPES):
            errors.append(f"Ingredient {slug}: invalid diet_tags {ing.get('diet_tags')}")

        ing_by_slug[slug] = ing

    stats: dict[str, dict] = {}
    for r_slug, r_obj in region_by_slug.items():
        if not r_obj.get("is_active", True):
            continue
        r_dir = region_files_dir / r_slug
        packs_file = r_dir / "store_packs.json"
        recipes_file = r_dir / "recipes.json"
        if not packs_file.is_file() or not recipes_file.is_file():
            errors.append(f"Region {r_slug}: missing store_packs.json or recipes.json in {r_dir}")
            continue

        packs_data = load_json(packs_file)
        recipes_data = load_json(recipes_file)

        stocked_by_store: dict[str, set[str]] = defaultdict(set)
        all_region_ings: set[str] = set()
        seen_pack_labels: set[tuple[str, str, str]] = set()

        for pk in packs_data.get("store_packs", []):
            st_slug = pk["store_slug"]
            ing_slug = pk["ingredient_slug"]
            if (r_slug, st_slug) not in store_by_key:
                errors.append(f"Region {r_slug}: pack references unknown store '{st_slug}'")
                continue
            if ing_slug not in ing_by_slug:
                errors.append(f"Region {r_slug}: pack references unknown ingredient '{ing_slug}'")
                continue
            if pk["pack_quantity_base"] <= 0 or pk["price_minor_units"] <= 0:
                errors.append(f"Region {r_slug}: pack {st_slug}/{ing_slug} non-positive qty/price")
            pk_key = (st_slug, ing_slug, pk["pack_label"])
            if pk_key in seen_pack_labels:
                errors.append(f"Region {r_slug}: duplicate pack {pk_key}")
            seen_pack_labels.add(pk_key)
            stocked_by_store[st_slug].add(ing_slug)
            all_region_ings.add(ing_slug)

        if not (150 <= len(all_region_ings) <= 200):
            errors.append(
                f"Region {r_slug}: ingredient count {len(all_region_ings)} outside required 150-200 range"
            )

        for st_slug in stores_by_region[r_slug]:
            missing_ings = all_region_ings - stocked_by_store[st_slug]
            if missing_ings:
                errors.append(
                    f"Region {r_slug} store {st_slug}: missing store_packs for {len(missing_ings)} ingredients (e.g. {sorted(missing_ings)[:5]})"
                )

        recipes_list = recipes_data.get("recipes", [])
        if not (50 <= len(recipes_list) <= 70):
            errors.append(
                f"Region {r_slug}: recipe count {len(recipes_list)} outside required 50-70 range"
            )

        seen_recipe_slugs: set[str] = set()
        slot_diet_counts: Counter[tuple[str, str]] = Counter()

        for rec in recipes_list:
            rec_slug = rec["slug"]
            if rec_slug in seen_recipe_slugs:
                errors.append(f"Region {r_slug}: duplicate recipe slug '{rec_slug}'")
            seen_recipe_slugs.add(rec_slug)

            slot = rec["meal_slot"]
            diet = rec["diet_type"]
            if slot not in VALID_MEAL_SLOTS:
                errors.append(f"Region {r_slug} recipe {rec_slug}: invalid meal_slot '{slot}'")
            if diet not in VALID_DIET_TYPES:
                errors.append(f"Region {r_slug} recipe {rec_slug}: invalid diet_type '{diet}'")
            if not set(rec.get("goal_tags", [])).issubset(VALID_GOALS):
                errors.append(f"Region {r_slug} recipe {rec_slug}: invalid goal_tags")
            if not set(rec.get("required_appliances", [])).issubset(VALID_APPLIANCES):
                errors.append(
                    f"Region {r_slug} recipe {rec_slug}: invalid appliances {rec.get('required_appliances')}"
                )
            if rec["prep_time_mins"] <= 0 or rec["base_servings"] <= 0:
                errors.append(f"Region {r_slug} recipe {rec_slug}: non-positive prep_time/servings")

            steps = rec.get("instructions_json", [])
            if len(steps) < 2:
                errors.append(f"Region {r_slug} recipe {rec_slug}: fewer than 2 instruction steps")

            ing_lines = rec.get("ingredients", [])
            if not ing_lines:
                errors.append(f"Region {r_slug} recipe {rec_slug}: no ingredients")
            for line in ing_lines:
                islug = line["ingredient_slug"]
                if islug not in ing_by_slug:
                    errors.append(
                        f"Region {r_slug} recipe {rec_slug}: unknown ingredient '{islug}'"
                    )
                    continue
                if islug not in all_region_ings:
                    errors.append(
                        f"Region {r_slug} recipe {rec_slug}: ingredient '{islug}' has no store_packs in {r_slug}"
                    )
                if line["quantity_base"] <= 0:
                    errors.append(
                        f"Region {r_slug} recipe {rec_slug}: non-positive quantity for '{islug}'"
                    )
                if not line.get("is_optional", False):
                    ing_diets = set(ing_by_slug[islug].get("diet_tags", []))
                    if diet not in ing_diets:
                        errors.append(
                            f"Region {r_slug} recipe {rec_slug} (diet={diet}) uses incompatible ingredient '{islug}' (diet_tags={sorted(ing_diets)})"
                        )

            slot_diet_counts[(slot, diet)] += 1

        # Verify minimal slot availability under cumulative diet hierarchy
        for slot in VALID_MEAL_SLOTS:
            vegan_cnt = slot_diet_counts[(slot, "vegan")]
            veg_cnt = vegan_cnt + slot_diet_counts[(slot, "veg")]
            egg_cnt = veg_cnt + slot_diet_counts[(slot, "eggetarian")]
            nonveg_cnt = egg_cnt + slot_diet_counts[(slot, "non_veg")]
            if vegan_cnt < 2:
                errors.append(f"Region {r_slug} slot {slot}: only {vegan_cnt} vegan recipes (need >=2)")
            if veg_cnt < 4:
                errors.append(f"Region {r_slug} slot {slot}: only {veg_cnt} veg-compatible recipes (need >=4)")
            if nonveg_cnt < 6:
                warnings.append(f"Region {r_slug} slot {slot}: only {nonveg_cnt} total recipes")

        stats[r_slug] = {
            "ingredients": len(all_region_ings),
            "stores": len(stores_by_region[r_slug]),
            "store_packs": len(packs_data.get("store_packs", [])),
            "recipes": len(recipes_list),
            "slot_diet_breakdown": {f"{k[0]}:{k[1]}": v for k, v in sorted(slot_diet_counts.items())},
        }

    return errors, warnings, stats


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate BucketUp curated regional seed data.")
    parser.add_argument(
        "--seed-dir",
        default=str(Path(__file__).resolve().parent.parent),
        help="Path to db/seed directory",
    )
    parser.add_argument("--json", action="store_true", help="Print JSON report")
    args = parser.parse_args()

    errors, warnings, stats = validate_seed(Path(args.seed_dir))
    report = {
        "status": "pass" if not errors else "fail",
        "error_count": len(errors),
        "warning_count": len(warnings),
        "errors": errors,
        "warnings": warnings,
        "stats": stats,
    }
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"Seed validation: {report['status'].upper()} ({len(errors)} errors, {len(warnings)} warnings)")
        for r, s in stats.items():
            print(f"  [{r}] ingredients={s['ingredients']} stores={s['stores']} packs={s['store_packs']} recipes={s['recipes']}")
        for e in errors:
            print(f"  ERROR: {e}")
        for w in warnings:
            print(f"  WARN:  {w}")

    return 0 if not errors else 2


if __name__ == "__main__":
    sys.exit(main())
