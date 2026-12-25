-- Audit baseline snapshot and its history (v0.1.49).
-- Additive: new tables, no existing row changes.
CREATE TABLE baseline_items (
    instance_id   TEXT NOT NULL,
    section       TEXT NOT NULL,
    database_name TEXT NOT NULL DEFAULT '',
    key           TEXT NOT NULL,
    value         TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (instance_id, section, database_name, key)
) WITHOUT ROWID;

CREATE TABLE baseline_changes (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    instance_id   TEXT NOT NULL,
    section       TEXT NOT NULL,
    database_name TEXT NOT NULL DEFAULT '',
    key           TEXT NOT NULL,
    before        TEXT,
    after         TEXT,
    detected_at   TEXT NOT NULL
);

CREATE INDEX idx_baseline_changes_instance_detected
    ON baseline_changes (instance_id, detected_at, id);
CREATE INDEX idx_baseline_changes_detected
    ON baseline_changes (detected_at);

-- Changes covered by a baseline-alert incident; a resolved incident never
-- counts its covered changes again (same rule as alarm_incident_events).
CREATE TABLE alarm_incident_changes (
    incident_id TEXT NOT NULL,
    change_id   INTEGER NOT NULL,
    PRIMARY KEY (incident_id, change_id)
) WITHOUT ROWID;

CREATE INDEX idx_alarm_incident_changes_change ON alarm_incident_changes (change_id);
