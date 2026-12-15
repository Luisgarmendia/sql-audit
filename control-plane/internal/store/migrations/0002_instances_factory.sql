-- T14 agent factory: provisioning metadata, audit categories and the SQL
-- password sealed with AES-256-GCM (sql_password_enc is NULL when none).
ALTER TABLE instances ADD COLUMN environment TEXT NOT NULL DEFAULT '';
ALTER TABLE instances ADD COLUMN sql_username TEXT NOT NULL DEFAULT '';
ALTER TABLE instances ADD COLUMN sql_password_enc BLOB;
ALTER TABLE instances ADD COLUMN categories TEXT NOT NULL DEFAULT '';
ALTER TABLE instances ADD COLUMN updated_at TEXT NOT NULL DEFAULT '';
