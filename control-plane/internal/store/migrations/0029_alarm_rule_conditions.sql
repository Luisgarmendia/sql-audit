-- Alarm rule conditions of the alert catalog: successful logins after failures
-- and events outside a weekly schedule, each a JSON object. Additive: nullable
-- columns, no existing row is rewritten; NULL means the rule has no condition.
ALTER TABLE alarm_rules ADD COLUMN after_failures TEXT;
ALTER TABLE alarm_rules ADD COLUMN outside_schedule TEXT;
