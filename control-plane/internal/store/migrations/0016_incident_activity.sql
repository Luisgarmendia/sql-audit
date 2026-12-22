-- Incident activity (alarm triage S5): who acknowledged/resolved an incident
-- and when, plus team notes. Additive: existing incidents keep every new
-- column NULL; timestamps use the store's fixed-width UTC layout.
ALTER TABLE alarm_incidents ADD COLUMN acknowledged_by TEXT;
ALTER TABLE alarm_incidents ADD COLUMN acknowledged_at TEXT;
ALTER TABLE alarm_incidents ADD COLUMN resolved_by TEXT;
ALTER TABLE alarm_incidents ADD COLUMN resolved_at TEXT;

CREATE TABLE incident_notes (
    id          TEXT PRIMARY KEY,
    incident_id TEXT NOT NULL REFERENCES alarm_incidents (id) ON DELETE CASCADE,
    author      TEXT NOT NULL,
    text        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

CREATE INDEX idx_incident_notes_incident_id ON incident_notes (incident_id, created_at);
