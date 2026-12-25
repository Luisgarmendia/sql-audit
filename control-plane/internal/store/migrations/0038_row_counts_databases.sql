-- Per-database row counts toggle (batch-row-counts S1). Additive: new table
-- and indexes used by the read-time link between access and batch events.
CREATE TABLE row_counts_databases (
    instance_id   TEXT NOT NULL,
    database_name TEXT NOT NULL,
    enabled_at    TEXT NOT NULL,
    enabled_by    TEXT NOT NULL,
    PRIMARY KEY (instance_id, database_name)
) WITHOUT ROWID;

-- BATCH/RPC_COMPLETED events carry the counts; these partial indexes keep
-- batch lookups bounded when most events are access events.
CREATE INDEX IF NOT EXISTS idx_audit_events_batches
    ON audit_events (instance_id, database_name, action, occurred_at)
    WHERE action IN ('BATCH_COMPLETED', 'SENSITIVE_BATCH_COMPLETED', 'RPC_COMPLETED', 'SENSITIVE_RPC_COMPLETED');

CREATE INDEX IF NOT EXISTS idx_audit_events_instance_db_occurred
    ON audit_events (instance_id, database_name, occurred_at);
