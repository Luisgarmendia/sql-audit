-- Grouped audit list performance (v0.1.69). Additive: only indexes.
-- Window order matches occurred_at DESC, sequence_no DESC, id DESC used by the
-- bounded grouped scan.
CREATE INDEX IF NOT EXISTS idx_audit_events_occurred_seq_id
    ON audit_events (occurred_at DESC, sequence_no DESC, id DESC);

-- Split-statement candidate lookup by instance, session and timestamp: the
-- three equalities match the part-record queries, while leaving occurred_at
-- after the unconstrained session_id keeps range scans on principal reports
-- using their dedicated index.
CREATE INDEX IF NOT EXISTS idx_audit_events_instance_occurred_session
    ON audit_events (instance_id, session_id, occurred_at);
