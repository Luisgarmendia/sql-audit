-- Agent reading mode (v0.1.58): how the agent reads each audit path
-- (per_file, whole_pattern or full_scan_fallback). Empty means unknown.
-- Additive: existing rows keep ''.
ALTER TABLE agent_audit_health ADD COLUMN reading_mode TEXT NOT NULL DEFAULT '';
