-- Rule evaluation resolves the newest incident of a group ignoring ASCII case
-- for folding rules. Additive: only an expression index; no existing table or
-- row changes.
CREATE INDEX idx_alarm_incidents_rule_lower_group ON alarm_incidents (rule_id, lower(group_key), opened_at, id);
