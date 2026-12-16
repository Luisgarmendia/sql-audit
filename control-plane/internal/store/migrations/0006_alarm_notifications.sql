-- Alarm notification silence windows and per-incident notification tracking.
-- Additive: existing rules get no silence (0) and existing incidents keep
-- notified_at NULL.
ALTER TABLE alarm_rules ADD COLUMN silence_minutes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE alarm_incidents ADD COLUMN notified_at TEXT;
