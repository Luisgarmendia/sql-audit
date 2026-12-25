-- Audit resilience (T2): coverage facts and degraded exclusions on the latest
-- audit health, delivered rows per audit file for reconciliation, and the
-- per-instance SHA-256 integrity seal chain. Additive: legacy health rows keep
-- the new columns NULL.

ALTER TABLE agent_audit_health ADD COLUMN audit_files INTEGER;
ALTER TABLE agent_audit_health ADD COLUMN oldest_file_unix_ms INTEGER;
ALTER TABLE agent_audit_health ADD COLUMN total_file_bytes INTEGER;
ALTER TABLE agent_audit_health ADD COLUMN max_file_size_bytes INTEGER;
ALTER TABLE agent_audit_health ADD COLUMN max_rollover_files INTEGER;
ALTER TABLE agent_audit_health ADD COLUMN degraded_message TEXT;

CREATE TABLE agent_file_counts (
    instance_id    TEXT NOT NULL,
    file_name      TEXT NOT NULL,
    rows_delivered INTEGER NOT NULL,
    updated_at     TEXT NOT NULL,
    PRIMARY KEY (instance_id, file_name)
) WITHOUT ROWID;

CREATE TABLE integrity_seals (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_id  TEXT NOT NULL,
    period_start TEXT NOT NULL,
    period_end   TEXT NOT NULL,
    event_count  INTEGER NOT NULL,
    prev_hash    TEXT NOT NULL,
    hash         TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    UNIQUE (instance_id, period_start, period_end)
);

-- Supports reconciliation counts and seal period scans by instance and receive time.
CREATE INDEX IF NOT EXISTS idx_audit_events_instance_received
    ON audit_events (instance_id, received_at);
