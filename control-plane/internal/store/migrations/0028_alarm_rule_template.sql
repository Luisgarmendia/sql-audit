-- Alarm rules activated from the recommended catalog remember their template.
-- Additive: a nullable column, no existing row is rewritten. A template can be
-- active in one rule at a time.
ALTER TABLE alarm_rules ADD COLUMN template_key TEXT;
CREATE UNIQUE INDEX idx_alarm_rules_template ON alarm_rules (template_key) WHERE template_key IS NOT NULL;
