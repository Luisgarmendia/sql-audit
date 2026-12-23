-- Combined exclusion rules: a rule with two or more conditions keeps them as
-- JSON in conditions and leaves field and pattern empty, so nothing reads it as
-- a one-condition rule. Also the machine name and who changed each rule.
-- SQLite cannot alter a CHECK constraint, so the table is rebuilt.
CREATE TABLE exclusion_rules_new (
    id           TEXT PRIMARY KEY,
    scope        TEXT NOT NULL CHECK (scope IN ('global', 'instance')),
    instance_id  TEXT REFERENCES instances (id),
    field        TEXT NOT NULL CHECK (field IN ('', 'principal', 'database', 'action', 'object', 'client_host', 'application', 'host_name')),
    pattern      TEXT NOT NULL,
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    note         TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    conditions   TEXT NOT NULL DEFAULT '',
    created_by   TEXT NOT NULL DEFAULT '',
    updated_by   TEXT NOT NULL DEFAULT '',
    CHECK ((scope = 'global' AND instance_id IS NULL) OR (scope = 'instance' AND instance_id IS NOT NULL)),
    CHECK ((field = '' AND pattern = '' AND conditions <> '') OR (field <> '' AND conditions = ''))
);

INSERT INTO exclusion_rules_new (id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at)
SELECT id, scope, instance_id, field, pattern, enabled, note, created_at, updated_at
FROM exclusion_rules ORDER BY rowid;

DROP TABLE exclusion_rules;
ALTER TABLE exclusion_rules_new RENAME TO exclusion_rules;
CREATE INDEX idx_exclusion_rules_instance_id ON exclusion_rules (instance_id);

-- One row per create, update and delete; rule is the rule as it was left (or,
-- for a delete, as it was).
CREATE TABLE exclusion_rule_changes (
    rule_id TEXT NOT NULL,
    action  TEXT NOT NULL CHECK (action IN ('create', 'update', 'delete')),
    actor   TEXT NOT NULL,
    at      TEXT NOT NULL,
    rule    TEXT NOT NULL
);

-- The machine name SQL Server reports is only in raw. It gets a real column so
-- that previews and suggestions do not parse raw on every read (a virtual column
-- does: its index is not used as covering). Existing rows are filled here once;
-- new rows by the trigger. The index starts with occurred_at so it does not
-- replace the instance indexes of other queries.
ALTER TABLE audit_events ADD COLUMN host_name TEXT;
UPDATE audit_events SET host_name = json_extract(raw, '$.host_name')
WHERE instr(raw, '"host_name"') > 0 AND json_valid(raw);
CREATE TRIGGER audit_events_host_name_ai AFTER INSERT ON audit_events
WHEN instr(NEW.raw, '"host_name"') > 0 AND json_valid(NEW.raw)
BEGIN
    UPDATE audit_events SET host_name = json_extract(NEW.raw, '$.host_name') WHERE rowid = NEW.rowid;
END;
CREATE INDEX idx_audit_events_host ON audit_events (occurred_at, host_name, instance_id);
