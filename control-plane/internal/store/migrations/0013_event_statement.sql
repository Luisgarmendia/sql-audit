-- Statement text of the audited operation, as captured by the engine and
-- truncated by the agent (at most 4096 UTF-8 bytes plus a marker). NULL for
-- events stored before this migration or without a statement (S4).
ALTER TABLE audit_events ADD COLUMN statement TEXT;
