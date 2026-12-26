-- Informational reading notices (unreadable audit records, never-read path and
-- other non-error notices) separated from the real read error columns.
-- Additive: existing rows keep ''.
ALTER TABLE agent_audit_health ADD COLUMN notice TEXT NOT NULL DEFAULT '';
