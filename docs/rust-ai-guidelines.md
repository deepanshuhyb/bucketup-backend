# Rust Backend Guidelines (`bucketup-backend`)

All AI-assisted and human edits in `bucketup-backend` must follow these four rules to keep velocity high and prevent schema drift:

1. **`.clone()` Freely**
   - Clone `String`, `Uuid`, and small DTO/catalog structs rather than introducing complex lifetime annotations (`'a`) for zero-copy optimization.
   - Solver payloads are small; clarity and borrow-checker simplicity beat micro-optimizations.

2. **Use `sqlx::query_as` Over `query!` Macros Early On**
   - Avoid compile-time `sqlx::query!` / `query_as!` macros while the schema evolves, because they require a live database or offline `.sqlx` metadata cache on every build.
   - Use parameterized `sqlx::query_as::<_, ModelRow>(...)` with `#[derive(sqlx::FromRow)]`.

3. **Auto-Export TypeScript Types With `ts-rs`**
   - Annotate every API request/response struct and enum under `src/dto/` with `#[derive(ts_rs::TS)]` and `#[ts(export, export_to = "../bindings/")]`.
   - After editing DTOs, regenerate bindings and sync to `bucketup-web`:
     ```bash
     cargo test export_bindings
     ./scripts/sync-types.sh
     ```

4. **Mandatory Unit Tests for Solver Math**
   - The Rust compiler guarantees types, not grocery arithmetic. Every solver rule must have deterministic `cargo test` coverage:
     - Timeline chunking (fridge vs. no-fridge)
     - Diet hierarchy, appliance subset, allergy/blacklist & shelf-life hard filters
     - No-fridge batch-cooking overnight safety guard
     - Spoilage-first chronological ordering & freeze-badge emission
     - Pantry subtraction & bulk staple multi-trip rollover
     - Pack-size minimum-cost cover & leftover calculation
     - Client price overrides & Budget Reality Check delta/swaps
     - Locked-meal preservation across `POST /api/v1/plan/swap`
