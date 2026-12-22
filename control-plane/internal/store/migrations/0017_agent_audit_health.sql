-- Latest audit health reported by each agent in its heartbeat (S4). One row per
-- agent and audit path; every report replaces the agent's rows, so paths no
-- longer reported disappear. Optional measurements are NULL when the agent could
-- not take them. Timestamps use the store's fixed-width UTC layout.
CREATE TABLE agent_audit_health (
    agent_id            TEXT NOT NULL,
    path                TEXT NOT NULL,
    audit_name          TEXT NOT NULL DEFAULT '',
    enabled             INTEGER,
    status_desc         TEXT,
    newest_event_at     TEXT,
    lag_seconds         INTEGER,
    disk_free_bytes     INTEGER,
    disk_total_bytes    INTEGER,
    last_error_code     INTEGER,
    last_error_message  TEXT,
    reported_at         TEXT NOT NULL,
    PRIMARY KEY (agent_id, path)
);
