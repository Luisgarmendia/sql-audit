-- Agent self-logs shipped over mTLS (S2). One row per log line, bounded by
-- age and per-instance count (see store.PruneAgentLogs). id is a sortable
-- timestamp-prefixed string so it is portable across SQLite and PostgreSQL;
-- timestamps use the store's fixed-width UTC layout for received_at.
CREATE TABLE agent_logs (
    id                TEXT PRIMARY KEY,
    instance_id       TEXT NOT NULL,
    timestamp_unix_ms INTEGER NOT NULL,
    level             TEXT NOT NULL,
    target            TEXT NOT NULL,
    message           TEXT NOT NULL,
    received_at       TEXT NOT NULL
);

CREATE INDEX idx_agent_logs_instance_id ON agent_logs (instance_id, id);
CREATE INDEX idx_agent_logs_timestamp ON agent_logs (timestamp_unix_ms);
CREATE INDEX idx_agent_logs_received ON agent_logs (received_at);
