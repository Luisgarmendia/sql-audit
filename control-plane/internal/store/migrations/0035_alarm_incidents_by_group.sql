-- The cleanup of covered events asks for the other incidents of a group.
CREATE INDEX idx_alarm_incidents_rule_group ON alarm_incidents (rule_id, group_key, opened_at);
