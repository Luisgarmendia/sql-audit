-- Incident continuation after resolution (alarm reopen suppression S2-S4).
-- cleared_at records the first evaluation where the group stopped breaching
-- after the incident was resolved, so a later breach may reopen it as a new
-- incident. escalated_at records the single "still happening" notification.
-- Additive: existing incidents keep both columns NULL.
ALTER TABLE alarm_incidents ADD COLUMN cleared_at TEXT;
ALTER TABLE alarm_incidents ADD COLUMN escalated_at TEXT;
