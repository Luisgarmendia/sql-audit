-- Latest SQL Server audit specification state reported by each agent in its
-- heartbeat (evasion detection, drift). One row per agent; every report
-- replaces it. `state` is the JSON document of store.SpecState (server and
-- database specifications, bounded at ingest). Agents that never sent it
-- (older agents) have no row. Timestamps use the store's fixed-width UTC layout.
CREATE TABLE agent_spec_state (
    agent_id     TEXT NOT NULL PRIMARY KEY,
    state        TEXT NOT NULL,
    reported_at  TEXT NOT NULL
);
