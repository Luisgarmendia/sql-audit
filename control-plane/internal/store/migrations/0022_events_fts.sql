-- Full-text search over event text (external-content FTS5 index on
-- audit_events). audit_events has an implicit integer rowid (its primary key
-- is the TEXT id), which is the FTS document id. This migration only creates
-- the table and triggers: it does not index existing rows. Existing rows are
-- indexed in the background by controld, in bounded rowid ranges.
--
-- Coverage invariant: a row is in the index iff rowid <= search.fts_built_upto
-- or rowid > search.fts_build_target. Rows above the target (inserted after
-- this migration) are indexed by the triggers; rows up to the target are
-- indexed by the builder, which advances built_upto in the same transaction.
-- The triggers apply the same test so the index never sees a delete for a
-- document it does not hold.
CREATE VIRTUAL TABLE audit_events_fts USING fts5(
    principal, action, client_host, object_name, database_name, application_name, statement,
    content='audit_events', content_rowid='rowid',
    tokenize='unicode61 remove_diacritics 0'
);

INSERT INTO settings (key, value) VALUES
    ('search.fts_build_target', CAST((SELECT COALESCE(MAX(rowid), 0) FROM audit_events) AS TEXT)),
    ('search.fts_built_upto', '0'),
    ('search.fts_state', CASE WHEN EXISTS (SELECT 1 FROM audit_events) THEN 'building' ELSE 'ready' END)
ON CONFLICT (key) DO NOTHING;

CREATE TRIGGER audit_events_fts_ai AFTER INSERT ON audit_events
WHEN new.rowid > COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_build_target'), 0)
  OR new.rowid <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_built_upto'), 0)
BEGIN
    INSERT INTO audit_events_fts (rowid, principal, action, client_host, object_name, database_name, application_name, statement)
    VALUES (new.rowid, new.principal, new.action, new.client_host, new.object_name, new.database_name, new.application_name, new.statement);
END;

CREATE TRIGGER audit_events_fts_ad AFTER DELETE ON audit_events
WHEN old.rowid > COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_build_target'), 0)
  OR old.rowid <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_built_upto'), 0)
BEGIN
    INSERT INTO audit_events_fts (audit_events_fts, rowid, principal, action, client_host, object_name, database_name, application_name, statement)
    VALUES ('delete', old.rowid, old.principal, old.action, old.client_host, old.object_name, old.database_name, old.application_name, old.statement);
END;

CREATE TRIGGER audit_events_fts_au_del AFTER UPDATE OF principal, action, client_host, object_name, database_name, application_name, statement ON audit_events
WHEN old.rowid > COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_build_target'), 0)
  OR old.rowid <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_built_upto'), 0)
BEGIN
    INSERT INTO audit_events_fts (audit_events_fts, rowid, principal, action, client_host, object_name, database_name, application_name, statement)
    VALUES ('delete', old.rowid, old.principal, old.action, old.client_host, old.object_name, old.database_name, old.application_name, old.statement);
END;

CREATE TRIGGER audit_events_fts_au_ins AFTER UPDATE OF principal, action, client_host, object_name, database_name, application_name, statement ON audit_events
WHEN new.rowid > COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_build_target'), 0)
  OR new.rowid <= COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'search.fts_built_upto'), 0)
BEGIN
    INSERT INTO audit_events_fts (rowid, principal, action, client_host, object_name, database_name, application_name, statement)
    VALUES (new.rowid, new.principal, new.action, new.client_host, new.object_name, new.database_name, new.application_name, new.statement);
END;
