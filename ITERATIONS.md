# bucketup-backend — Architecture & Iteration Ledger

- **Role:** backend
- **Stack:** Rust, Axum, Tokio, SQLx, PostgreSQL, Serde, ts-rs
- **Companion Repo:** https://github.com/deepanshuhyb/bucketup-web
- **Current Milestone:** M5
- **Latest Iteration:** IT-008
- **Last Updated:** 2026-12-17 01:41

---

## Current Snapshot

### Architecture & Key Modules
<!-- SNAPSHOT_ARCHITECTURE_START -->
- Axum + Tokio + SQLx stateless REST API (`src/main.rs`, `src/routes/mod.rs`, `src/db/mod.rs`) with 5-minute TTL in-memory `CatalogCache`
- 7-stage deterministic Rust solver (`src/solver/`: `chunker`, `filter`, `selector`, `spoilage`, `aggregator`, `packer`, `budget`) with seasonal produce prioritization (`plan_month`)
- PostgreSQL 16 schema (`0001_initial_schema.sql`, `0002_price_sync.sql`) + 9 curated regional seed datasets across India, USA, and EU
- Auto-exported TypeScript DTO bindings via `ts-rs` (`bindings/` -> synced to `bucketup-web/src/types/generated/`)
<!-- SNAPSHOT_ARCHITECTURE_END -->

### Active Contracts, Schemas & Endpoints
<!-- SNAPSHOT_CONTRACTS_START -->
- `GET /api/v1/health` — liveness + PostgreSQL ping
- `GET /api/v1/regions` — active regions & nested stores (9 regions across IN, US, EU)
- `GET /api/v1/pantry-staples?region_id=...` — regional pantry staples
- `GET /api/v1/ingredients?region_id=...` — all regional ingredients for blacklist & Clear My Fridge search
- `POST /api/v1/plan/generate` — deterministic meal + trip-split solver (supports `carryover_inventory`, `rolling_summary`, `plan_month`)
- `POST /api/v1/plan/swap` — locked-meal preserving 1-tap swap
- `POST /api/v1/plan/run-it-back` — repeat previous week with configurable dish shuffle ratio
- `POST /api/v1/plan/refresh-week` — rolling Week 2+ refresh for 15–30 day plans
<!-- SNAPSHOT_CONTRACTS_END -->

### Run, Build & Test Commands
<!-- SNAPSHOT_MODULES_START -->
- `cargo run --bin migrate` — apply PostgreSQL migrations
- `python3 db/seed/scripts/validate_seed.py` — validate seed integrity
- `cargo run --bin seed` — load regional seed data
- `./scripts/sync-types.sh` — regenerate `ts-rs` bindings and sync to `bucketup-web`
- `cargo test` — run unit, rate-limit & binding export tests
- `docker build -t bucketup-backend .` — multi-stage release container (`fly.toml` ready)
<!-- SNAPSHOT_MODULES_END -->

---

## Iteration Log

<!-- ITERATION_LOG_START -->
### [IT-008] 2026-12-17 01:41 · `major` · `M5` — Fix solver meal variety, batch swaps, no-fridge safety, 0-appliance guard, and rolling week state
- **Summary:** Fixed overnight Cook Once Eat Twice safety to require a refrigerator and corrected non-fridge spoilage messages, rejected 0-appliance empty meal slots with 400 BadRequest, added progressive whole-plan anti-repetition scoring in selector.rs and budget.rs, fixed Batch 2x dinner swaps and user_locked_keys flags, preserved rolling_summary across swaps/Run It Back, and offset Week 2+ days/trip labels in refresh_week_plan.
- **Files:** `src/solver/filter.rs`, `src/solver/spoilage.rs`, `src/solver/budget.rs`, `src/solver/selector.rs`, `src/solver/mod.rs`
- **Cross-Repo Impact:** Direct fix for bucketup-web Meal Plan, Grocery Checklist, SetupWizard Step 4, and Rolling Week banner flows.
- **Verification:** cargo test --no-fail-fast (52 lib + 1 price_sync = 53 passed); live 30d Tamil Nadu plan + Batch swap verification (25 unique dishes across 90 meals, rolling_summary preserved)

### [IT-007] 2026-12-17 00:57 · `major` · `M5` — Add seasonal produce solver boost, catalog cache, and 9-region IN/US/EU seeds
- **Summary:** Added plan_month seasonal produce scoring (+12.0 per in-season ingredient) and is_in_season/is_seasonal_highlight DTO fields, a 5-minute TTL RwLock CatalogCache in AppState, and 6 new regional seed datasets (in_mh, in_ka, us_west, eu_de, eu_fr, eu_it) expanding the catalog to 9 active regions.
- **Files:** `src/dto/mod.rs`, `src/solver/types.rs`, `src/solver/selector.rs`, `src/solver/aggregator.rs`, `src/solver/budget.rs`, `src/solver/mod.rs`, `src/routes/mod.rs`, `src/main.rs`, `db/seed/regions.json`, `db/seed/regions/in_mh/`, `db/seed/regions/in_ka/`, `db/seed/regions/us_west/`, `db/seed/regions/eu_de/`, `db/seed/regions/eu_fr/`, `db/seed/regions/eu_it/`
- **Cross-Repo Impact:** Synced 39 TypeScript binding files (plan_month, is_in_season, is_seasonal_highlight) to bucketup-web/src/types/generated/.
- **Verification:** validate_seed.py (PASS, 0 errors across 9 regions); cargo run --bin seed (applied); cargo test --no-fail-fast (51 lib + 1 price_sync = 52 passed); live POST /api/v1/plan/generate across all 9 regions (200 OK)

### [IT-006] 2026-12-17 00:53 · `major` · `M4` — Add price-sync staging pipeline, Clear My Fridge carryover, Run It Back, and Rolling Week APIs
- **Summary:** Added 0002_price_sync.sql (price_sync_runs, price_staging), src/bin/price_sync.rs with >50%/zero/null anomaly guardrails, Clear My Fridge carryover prioritization & Trip 1 deduction, and POST /api/v1/plan/run-it-back + /plan/refresh-week endpoints.
- **Files:** `db/migrations/0002_price_sync.sql`, `src/bin/price_sync.rs`, `src/dto/mod.rs`, `src/solver/selector.rs`, `src/solver/aggregator.rs`, `src/solver/mod.rs`, `src/routes/mod.rs`
- **Cross-Repo Impact:** Synced 39 TypeScript binding files (CarryoverItemDto, RunItBackRequest, RefreshWeekRequest, RollingWeekSummaryDto) to bucketup-web/src/types/generated/.
- **Verification:** cargo run --bin migrate (applied), cargo run --bin price_sync -- --dry-run (2390 packs checked, 0 anomalies), cargo test --no-fail-fast (50 lib + 1 price_sync = 51 passed)

### [IT-005] 2026-12-17 00:46 · `major` · `M3` — Add production Dockerfile, Fly.io config, and per-IP rate limiting on /plan/*
- **Summary:** Added multi-stage Rust release Dockerfile, fly.toml with /api/v1/health checks, and an in-memory per-IP token-bucket rate limiter (60 req/min) on /api/v1/plan/generate and /api/v1/plan/swap.
- **Files:** `Dockerfile`, `fly.toml`, `src/rate_limit.rs`, `src/lib.rs`, `src/routes/mod.rs`
- **Cross-Repo Impact:** None (existing /plan/* contracts unchanged; returns 429 rate_limited on burst).
- **Verification:** cargo test --no-fail-fast (44 passed), cargo build --release (succeeded)

### [IT-004] 2026-12-17 00:42 · `minor` · `M2` — Add GET /api/v1/ingredients endpoint for frontend blacklist search
- **Summary:** Added list_regional_ingredients query, RegionalIngredientsResponse DTO with ts-rs export, and GET /api/v1/ingredients route so the Setup Wizard Never-Suggest search queries real regional catalog items.
- **Files:** `src/db/mod.rs`, `src/dto/mod.rs`, `src/routes/mod.rs`, `bindings/RegionalIngredientsResponse.ts`
- **Cross-Repo Impact:** Synced RegionalIngredientsResponse.ts to bucketup-web/src/types/generated/.
- **Verification:** cargo test --no-fail-fast (44 passed), cargo build --release (succeeded)

### [IT-003] 2026-12-17 00:35 · `major` · `M1` — Implement 7-stage deterministic Rust planning engine and live /plan/generate + /plan/swap APIs
- **Summary:** Built RegionCatalogSnapshot loader and pure-Rust deterministic solver modules (chunking, hard filtering, overlap scoring, spoilage-first sequencing, bulk rollover, min-cost pack DP, budget optimization + Reality Check), wired both POST endpoints, and verified 43 unit/binding tests plus live 30-day integration benchmarks (<20ms).
- **Files:** `src/db/mod.rs`, `src/dto/mod.rs`, `src/lib.rs`, `src/routes/mod.rs`, `src/solver/mod.rs`, `src/solver/types.rs`, `src/solver/chunker.rs`, `src/solver/filter.rs`, `src/solver/selector.rs`, `src/solver/spoilage.rs`, `src/solver/aggregator.rs`, `src/solver/packer.rs`, `src/solver/budget.rs`
- **Cross-Repo Impact:** Synced updated ts-rs bindings (Ord derives) to bucketup-web/src/types/generated/.
- **Verification:** cargo test (43 passed), live release API tests: in_up 14d (5.7ms), in_up 30d (16.3ms), in_tn 14d (11.2ms), us_midwest 14d (4.8ms), swap (4.0ms)

### [IT-002] 2026-12-17 00:29 · `major` · `M0` — Scaffold Rust API, Postgres schema, ts-rs bindings, and 3 starter region seeds
- **Summary:** Implemented initial Axum server, 6-table PostgreSQL schema with base-unit and minor-unit constraints, ts-rs DTO exports, CI workflow, seed validator, and 3 curated starter regions (in_up, in_tn, us_midwest).
- **Files:** `Cargo.toml`, `docker-compose.yml`, `db/migrations/0001_initial_schema.sql`, `db/seed/regions.json`, `db/seed/ingredients.json`, `db/seed/scripts/validate_seed.py`, `src/dto/mod.rs`, `src/db/mod.rs`, `src/routes/mod.rs`, `src/bin/migrate.rs`, `src/bin/seed.rs`, `scripts/sync-types.sh`, `.github/workflows/ci.yml`
- **Cross-Repo Impact:** Exported 34 TypeScript binding files into bucketup-web/src/types/generated/.
- **Verification:** validate_seed.py (PASS: 0 errors), cargo run --bin seed (3 regions, 52 recipes each), cargo test (33 passed), live curl smoke test on /health, /regions, /pantry-staples (200 OK)

### [IT-001] 2026-12-17 00:19 · `major` · `M0` — Initialize repository & iteration ledger
- **Summary:** Created `ITERATIONS.md` living architecture and iteration log for `bucketup-backend`.
- **Files:** `ITERATIONS.md`, `AGENTS.md`
- **Cross-Repo Impact:** Linked companion repo: `https://github.com/deepanshuhyb/bucketup-web`.
- **Verification:** `iteration_log.py check --repo .` (passed)
