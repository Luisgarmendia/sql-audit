-- Followed objects gain a kind: 'table' (the default, every existing row) or
-- 'procedure'. Following is a platform bookmark over the general audit, so
-- tables no longer need a per-database audit specification.
ALTER TABLE followed_tables ADD COLUMN object_type TEXT NOT NULL DEFAULT 'table'
    CHECK (object_type IN ('table', 'procedure'));
