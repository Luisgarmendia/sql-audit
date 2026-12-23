-- Counting a rule's events asks, per event, whether an incident covers it.
CREATE INDEX idx_alarm_incident_events_event ON alarm_incident_events (event_id);
