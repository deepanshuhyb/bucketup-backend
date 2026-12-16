-- 0002_price_sync.sql
-- Decoupled price-sync staging & anomaly guardrail audit tables (M4)

CREATE TABLE price_sync_runs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    completed_at TIMESTAMPTZ NULL,
    source TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'running'
        CHECK (status IN ('running', 'completed', 'failed')),
    flagged_count INTEGER NOT NULL DEFAULT 0,
    promoted_count INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE price_staging (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    run_id UUID NOT NULL REFERENCES price_sync_runs(id) ON DELETE CASCADE,
    store_pack_id UUID NOT NULL REFERENCES store_packs(id) ON DELETE CASCADE,
    prev_price_minor_units INTEGER NOT NULL,
    new_price_minor_units INTEGER NULL,
    pct_delta DOUBLE PRECISION NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'flagged_anomaly', 'rejected')),
    flag_reason TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_price_staging_run_status
    ON price_staging(run_id, status);
