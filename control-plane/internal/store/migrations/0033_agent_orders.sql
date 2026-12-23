-- Remote agent actions and complete database list. Additive only: '' means the
-- agent predates the actions.
ALTER TABLE agents ADD COLUMN supported_actions TEXT NOT NULL DEFAULT '';
ALTER TABLE agents ADD COLUMN os TEXT NOT NULL DEFAULT '';
ALTER TABLE agents ADD COLUMN started_at TEXT;

-- Orders are kept as the record of who asked for what and when. Expiry is
-- derived from expires_at when read.
CREATE TABLE agent_orders (
    id               TEXT PRIMARY KEY,
    agent_id         TEXT NOT NULL,
    action           TEXT NOT NULL,
    requested_by     TEXT NOT NULL,
    created_at       TEXT NOT NULL,
    expires_at       TEXT NOT NULL,
    received_at      TEXT,
    done_at          TEXT,
    agent_started_at TEXT
);
CREATE INDEX idx_agent_orders_agent ON agent_orders (agent_id, created_at);

-- Last complete list of sys.databases each agent reported.
CREATE TABLE database_status (
    instance_id   TEXT NOT NULL,
    database_name TEXT NOT NULL,
    status        TEXT NOT NULL,
    reported_at   TEXT NOT NULL,
    PRIMARY KEY (instance_id, database_name)
);
