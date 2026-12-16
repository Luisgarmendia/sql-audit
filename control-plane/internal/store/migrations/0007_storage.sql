-- Storage retention settings. The daemon seeds retention_days from its
-- configured default on first run; no rows are seeded in SQL.
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
