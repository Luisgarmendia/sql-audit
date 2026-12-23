-- Last audit health status of each agent seen by the health monitor (S5), so a
-- controld restart does not repeat notifications. status is ok, warn or
-- critical; changed_at is when the status last changed and notified_at when a
-- notification for it was last delivered (NULL when none was sent, e.g. channel
-- none). Timestamps use the store's fixed-width UTC layout.
CREATE TABLE agent_health_state (
    agent_id    TEXT PRIMARY KEY,
    status      TEXT NOT NULL,
    changed_at  TEXT NOT NULL,
    notified_at TEXT
);
