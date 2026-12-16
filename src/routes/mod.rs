use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{Query, State},
    middleware,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use sqlx::PgPool;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{
    db,
    dto::{
        BaseUnit, DisplayUnitSystem, GeneratePlanRequest, HealthResponse, IngredientCategory,
        PantryStapleDto, PantryStaplesResponse, PlanResponse, RefreshWeekRequest, RegionDto,
        RegionalIngredientsResponse, RegionsResponse, RunItBackRequest, StoreDto, SwapPlanRequest,
    },
    error::ApiError,
    rate_limit::{rate_limit_middleware, RateLimiter},
    solver::{self, types::CatalogSnapshot},
};

#[derive(Debug, Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub catalog_cache: Arc<RwLock<BTreeMap<(Uuid, Uuid), (Instant, CatalogSnapshot)>>>,
}

impl AppState {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            catalog_cache: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }
}

async fn get_cached_snapshot(
    state: &AppState,
    region_id: Uuid,
    store_id: Uuid,
) -> Result<CatalogSnapshot, ApiError> {
    const TTL: Duration = Duration::from_secs(300);
    {
        let guard = state.catalog_cache.read().await;
        if let Some((fetched_at, snap)) = guard.get(&(region_id, store_id)) {
            if fetched_at.elapsed() < TTL {
                return Ok(snap.clone());
            }
        }
    }

    let loaded = db::load_region_catalog(&state.pool, region_id, store_id)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "Active region {} or store {} not found",
                region_id, store_id
            ))
        })?;

    let snapshot = CatalogSnapshot::from_loaded(loaded);
    let mut guard = state.catalog_cache.write().await;
    guard.insert((region_id, store_id), (Instant::now(), snapshot.clone()));
    Ok(snapshot)
}

#[derive(Debug, Deserialize)]
pub struct PantryQuery {
    pub region_id: Uuid,
}

pub fn build_router(state: AppState) -> Router {
    let limiter = RateLimiter::new(60, Duration::from_secs(60));

    let plan_routes = Router::new()
        .route("/api/v1/plan/generate", post(generate_plan))
        .route("/api/v1/plan/swap", post(swap_plan))
        .route("/api/v1/plan/run-it-back", post(run_it_back))
        .route("/api/v1/plan/refresh-week", post(refresh_week))
        .route_layer(middleware::from_fn_with_state(
            limiter,
            rate_limit_middleware,
        ));

    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/regions", get(get_regions))
        .route("/api/v1/pantry-staples", get(get_pantry_staples))
        .route("/api/v1/ingredients", get(get_regional_ingredients))
        .merge(plan_routes)
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    let db_ok = db::check_db(&state.pool).await.is_ok();
    Json(HealthResponse {
        status: if db_ok { "ok" } else { "degraded" }.to_string(),
        db_ok,
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

async fn get_regions(State(state): State<AppState>) -> Result<Json<RegionsResponse>, ApiError> {
    let regions = db::list_active_regions(&state.pool).await?;
    let stores = db::list_active_stores(&state.pool).await?;

    let mut stores_by_region: BTreeMap<Uuid, Vec<StoreDto>> = BTreeMap::new();
    for store in stores {
        stores_by_region
            .entry(store.region_id)
            .or_default()
            .push(StoreDto {
                id: store.id,
                slug: store.slug,
                name: store.name,
                search_url_template: store.search_url_template,
            });
    }

    let mut result = Vec::with_capacity(regions.len());
    for region in regions {
        let display_unit_system = match region.display_unit_system.as_str() {
            "us_customary" => DisplayUnitSystem::UsCustomary,
            _ => DisplayUnitSystem::Metric,
        };
        let region_stores = stores_by_region.remove(&region.id).unwrap_or_default();
        result.push(RegionDto {
            id: region.id,
            slug: region.slug,
            country_code: region.country_code,
            sub_region: region.sub_region,
            currency_code: region.currency_code,
            display_unit_system,
            stores: region_stores,
        });
    }

    Ok(Json(RegionsResponse { regions: result }))
}

async fn get_pantry_staples(
    State(state): State<AppState>,
    Query(query): Query<PantryQuery>,
) -> Result<Json<PantryStaplesResponse>, ApiError> {
    if !db::region_exists(&state.pool, query.region_id).await? {
        return Err(ApiError::NotFound(format!(
            "Active region {} not found",
            query.region_id
        )));
    }

    let rows = db::list_regional_pantry_staples(&state.pool, query.region_id).await?;
    let staples = rows
        .into_iter()
        .map(|row| PantryStapleDto {
            ingredient_id: row.id,
            slug: row.slug,
            canonical_name: row.canonical_name,
            category: parse_category(&row.category),
            base_unit: parse_base_unit(&row.base_unit),
        })
        .collect();

    Ok(Json(PantryStaplesResponse {
        region_id: query.region_id,
        staples,
    }))
}

async fn get_regional_ingredients(
    State(state): State<AppState>,
    Query(query): Query<PantryQuery>,
) -> Result<Json<RegionalIngredientsResponse>, ApiError> {
    if !db::region_exists(&state.pool, query.region_id).await? {
        return Err(ApiError::NotFound(format!(
            "Active region {} not found",
            query.region_id
        )));
    }

    let rows = db::list_regional_ingredients(&state.pool, query.region_id).await?;
    let ingredients = rows
        .into_iter()
        .map(|row| PantryStapleDto {
            ingredient_id: row.id,
            slug: row.slug,
            canonical_name: row.canonical_name,
            category: parse_category(&row.category),
            base_unit: parse_base_unit(&row.base_unit),
        })
        .collect();

    Ok(Json(RegionalIngredientsResponse {
        region_id: query.region_id,
        ingredients,
    }))
}

async fn generate_plan(
    State(state): State<AppState>,
    Json(payload): Json<GeneratePlanRequest>,
) -> Result<Json<PlanResponse>, ApiError> {
    let snapshot = get_cached_snapshot(&state, payload.region_id, payload.store_id).await?;
    let plan = solver::solve_plan(&snapshot, &payload)?;
    Ok(Json(plan))
}

async fn swap_plan(
    State(state): State<AppState>,
    Json(payload): Json<SwapPlanRequest>,
) -> Result<Json<PlanResponse>, ApiError> {
    let snapshot = get_cached_snapshot(
        &state,
        payload.constraints.region_id,
        payload.constraints.store_id,
    )
    .await?;
    let plan = solver::swap_plan(&snapshot, &payload)?;
    Ok(Json(plan))
}

async fn run_it_back(
    State(state): State<AppState>,
    Json(payload): Json<RunItBackRequest>,
) -> Result<Json<PlanResponse>, ApiError> {
    let snapshot = get_cached_snapshot(
        &state,
        payload.constraints.region_id,
        payload.constraints.store_id,
    )
    .await?;
    let plan = solver::run_it_back_plan(&snapshot, &payload)?;
    Ok(Json(plan))
}

async fn refresh_week(
    State(state): State<AppState>,
    Json(payload): Json<RefreshWeekRequest>,
) -> Result<Json<PlanResponse>, ApiError> {
    let snapshot = get_cached_snapshot(
        &state,
        payload.constraints.region_id,
        payload.constraints.store_id,
    )
    .await?;
    let plan = solver::refresh_week_plan(&snapshot, &payload)?;
    Ok(Json(plan))
}

fn parse_category(raw: &str) -> IngredientCategory {
    match raw {
        "produce" => IngredientCategory::Produce,
        "protein" => IngredientCategory::Protein,
        "dairy" => IngredientCategory::Dairy,
        "spice" => IngredientCategory::Spice,
        _ => IngredientCategory::DryStaple,
    }
}

fn parse_base_unit(raw: &str) -> BaseUnit {
    match raw {
        "ml" => BaseUnit::Ml,
        "count" => BaseUnit::Count,
        _ => BaseUnit::G,
    }
}
