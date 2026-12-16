use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use bucketup_backend::{config::AppConfig, db};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriceCheckDecision {
    Approved {
        new_price: i32,
        pct_delta_bps: i32,
    },
    FlaggedAnomaly {
        reason: String,
    },
}

/// Sanity-check guardrail for price updates:
/// - Rejects NULL or <= 0 prices
/// - Flags >50% spike or drop relative to previous verified price
pub fn evaluate_price_candidate(prev_price: i32, candidate_price: Option<i32>) -> PriceCheckDecision {
    let Some(new_price) = candidate_price else {
        return PriceCheckDecision::FlaggedAnomaly {
            reason: "null_price".to_string(),
        };
    };
    if new_price <= 0 {
        return PriceCheckDecision::FlaggedAnomaly {
            reason: format!("non_positive_price ({new_price})"),
        };
    }
    if prev_price <= 0 {
        return PriceCheckDecision::Approved {
            new_price,
            pct_delta_bps: 0,
        };
    }

    let delta_ratio = ((new_price - prev_price).abs() as f64) / (prev_price as f64);
    if delta_ratio > 0.50 {
        return PriceCheckDecision::FlaggedAnomaly {
            reason: format!(
                "anomaly_delta_{:.1}% (prev={prev_price}, new={new_price})",
                delta_ratio * 100.0
            ),
        };
    }

    let pct_delta_bps = (((new_price - prev_price) as f64 / prev_price as f64) * 10_000.0).round() as i32;
    PriceCheckDecision::Approved {
        new_price,
        pct_delta_bps,
    }
}

#[derive(Debug, Serialize)]
struct SyncSummary {
    run_id: Uuid,
    total_checked: usize,
    promoted_count: i32,
    flagged_count: i32,
    dry_run: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct PackCandidateRow {
    id: Uuid,
    price_minor_units: i32,
    pack_label: String,
}

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    let dry_run = std::env::args().any(|a| a == "--dry-run");
    let cfg = AppConfig::from_env().expect("invalid configuration");
    let pool = db::create_pool(&cfg.database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    sqlx::migrate!("./db/migrations")
        .run(&pool)
        .await
        .expect("failed to run migrations");

    let summary = run_price_sync(&pool, dry_run)
        .await
        .expect("price sync failed");

    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
}

async fn run_price_sync(pool: &PgPool, dry_run: bool) -> Result<SyncSummary, sqlx::Error> {
    let mut tx = pool.begin().await?;

    let run_id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO price_sync_runs (source, status) VALUES ('weekly_catalog_sync', 'running') RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await?;

    let packs = sqlx::query_as::<_, PackCandidateRow>(
        "SELECT id, price_minor_units, pack_label FROM store_packs ORDER BY id ASC",
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut promoted = 0i32;
    let mut flagged = 0i32;

    for (idx, pk) in packs.iter().enumerate() {
        // Deterministic simulated feed: minor ±2% market drift on most packs,
        // and inject a synthetic anomaly on index 0 when testing guardrails? Keep real DB clean:
        // apply bounded deterministic ±0%..3% drift so valid prices promote smoothly.
        let candidate_price = if idx % 17 == 16 {
            Some(pk.price_minor_units) // unchanged
        } else {
            let step_pct = match idx % 5 {
                0 => 1.01,
                1 => 0.99,
                2 => 1.02,
                3 => 0.98,
                _ => 1.00,
            };
            Some(((pk.price_minor_units as f64) * step_pct).round().max(1.0) as i32)
        };

        let _label = &pk.pack_label;
        match evaluate_price_candidate(pk.price_minor_units, candidate_price) {
            PriceCheckDecision::Approved {
                new_price,
                pct_delta_bps,
            } => {
                let pct = (pct_delta_bps as f64) / 100.0;
                sqlx::query(
                    r#"
                    INSERT INTO price_staging (run_id, store_pack_id, prev_price_minor_units, new_price_minor_units, pct_delta, status)
                    VALUES ($1, $2, $3, $4, $5, 'approved')
                    "#,
                )
                .bind(run_id)
                .bind(pk.id)
                .bind(pk.price_minor_units)
                .bind(new_price)
                .bind(pct)
                .execute(&mut *tx)
                .await?;

                if !dry_run && new_price != pk.price_minor_units {
                    sqlx::query(
                        "UPDATE store_packs SET price_minor_units = $1, last_updated_at = now() WHERE id = $2",
                    )
                    .bind(new_price)
                    .bind(pk.id)
                    .execute(&mut *tx)
                    .await?;
                }
                promoted += 1;
            }
            PriceCheckDecision::FlaggedAnomaly { reason } => {
                sqlx::query(
                    r#"
                    INSERT INTO price_staging (run_id, store_pack_id, prev_price_minor_units, new_price_minor_units, pct_delta, status, flag_reason)
                    VALUES ($1, $2, $3, $4, NULL, 'flagged_anomaly', $5)
                    "#,
                )
                .bind(run_id)
                .bind(pk.id)
                .bind(pk.price_minor_units)
                .bind(candidate_price)
                .bind(reason)
                .execute(&mut *tx)
                .await?;
                flagged += 1;
            }
        }
    }

    sqlx::query(
        r#"
        UPDATE price_sync_runs
        SET completed_at = now(), status = 'completed', flagged_count = $1, promoted_count = $2
        WHERE id = $3
        "#,
    )
    .bind(flagged)
    .bind(promoted)
    .bind(run_id)
    .execute(&mut *tx)
    .await?;

    if dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }

    Ok(SyncSummary {
        run_id,
        total_checked: packs.len(),
        promoted_count: promoted,
        flagged_count: flagged,
        dry_run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_price_sync_guardrail_rejects_zero_null_and_spikes() {
        assert!(matches!(
            evaluate_price_candidate(10_000, None),
            PriceCheckDecision::FlaggedAnomaly { .. }
        ));
        assert!(matches!(
            evaluate_price_candidate(10_000, Some(0)),
            PriceCheckDecision::FlaggedAnomaly { .. }
        ));
        // >50% spike (10_000 -> 16_000 = +60%)
        assert!(matches!(
            evaluate_price_candidate(10_000, Some(16_000)),
            PriceCheckDecision::FlaggedAnomaly { .. }
        ));
        // >50% drop (10_000 -> 4_000 = -60%)
        assert!(matches!(
            evaluate_price_candidate(10_000, Some(4_000)),
            PriceCheckDecision::FlaggedAnomaly { .. }
        ));
        // Valid +10% update
        assert!(matches!(
            evaluate_price_candidate(10_000, Some(11_000)),
            PriceCheckDecision::Approved { new_price: 11_000, .. }
        ));
    }
}
