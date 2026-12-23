-- Principal reports: an exact principal is searched case-insensitively in a
-- time range. Additive: only an index; no existing table or row changes.
CREATE INDEX idx_audit_events_principal_occurred ON audit_events (lower(principal), occurred_at);
