-- Alarm rules with a condition: the events each incident was evaluated over, so
-- that a resolved incident never alerts them again and any other event does.
-- Additive: a new table, no existing row changes.
CREATE TABLE alarm_incident_events (
    incident_id TEXT NOT NULL,
    event_id    TEXT NOT NULL,
    PRIMARY KEY (incident_id, event_id)
) WITHOUT ROWID;
