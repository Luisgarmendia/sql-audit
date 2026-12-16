-- Central noise-exclusion rules, managed in the console and later pushed to
-- agents. Additive: existing data and tables are untouched.
-- Pattern semantics (enforced by the application): case-insensitive glob with
-- '*' (any run) and '?' (one character); no regex.
CREATE TABLE exclusion_rules (
    id           TEXT PRIMARY KEY,
    scope        TEXT NOT NULL CHECK (scope IN ('global', 'instance')),
    instance_id  TEXT REFERENCES instances (id),
    field        TEXT NOT NULL CHECK (field IN ('principal', 'database', 'action', 'object', 'client_host', 'application')),
    pattern      TEXT NOT NULL,
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    note         TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    CHECK ((scope = 'global' AND instance_id IS NULL) OR (scope = 'instance' AND instance_id IS NOT NULL))
);

CREATE INDEX idx_exclusion_rules_instance_id ON exclusion_rules (instance_id);

-- Filled once agents report the client application name.
ALTER TABLE audit_events ADD COLUMN application_name TEXT;
