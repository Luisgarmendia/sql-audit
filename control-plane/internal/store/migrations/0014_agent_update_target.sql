-- Operator-chosen update target of an agent (auto-update S34). Additive only:
-- existing columns and rows are untouched; '' means no target.
ALTER TABLE agents ADD COLUMN update_target TEXT NOT NULL DEFAULT '';
