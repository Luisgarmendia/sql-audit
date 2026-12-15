-- T14 all-in-one agent bundle: where the SQL Server audit files live and how the
-- agent authenticates to SQL Server (windows|sql). Additive; existing rows keep
-- the previous behaviour (SQL authentication, no audit path).
ALTER TABLE instances ADD COLUMN audit_path TEXT NOT NULL DEFAULT '';
ALTER TABLE instances ADD COLUMN sql_auth TEXT NOT NULL DEFAULT 'sql';
