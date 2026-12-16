-- Query performance at hundreds of thousands of audit events. Additive:
-- existing rows and tables are untouched. Fails: partial index for failed
-- events; categories/ranges for filtered views; occurred order for pagination.
CREATE INDEX IF NOT EXISTS idx_audit_events_occurred ON audit_events (occurred_at DESC, sequence_no DESC);
CREATE INDEX IF NOT EXISTS idx_audit_events_instance_occurred ON audit_events (instance_id, occurred_at DESC, sequence_no DESC);
CREATE INDEX IF NOT EXISTS idx_audit_events_failed ON audit_events (occurred_at) WHERE success = 0;
CREATE INDEX IF NOT EXISTS idx_audit_events_category_occurred ON audit_events (category, occurred_at);
