-- Cold archive bookkeeping: one row per UTC day exported to the archive
-- destination. status is 'verified' (file written and re-read OK, rows not yet
-- removed from audit_events), 'archived' (rows removed) or 'failed' (reason
-- says why; the day is retried by the next retention run). max_rowid is the
-- highest audit_events rowid included in the export, so rows that arrive for
-- an archived day later are never deleted without being archived.
-- Timestamps use the store's fixed-width UTC layout.
CREATE TABLE archived_days (
    day          TEXT NOT NULL PRIMARY KEY,
    row_count    INTEGER NOT NULL DEFAULT 0,
    bytes        INTEGER NOT NULL DEFAULT 0,
    sha256       TEXT NOT NULL DEFAULT '',
    path         TEXT NOT NULL DEFAULT '',
    max_rowid    INTEGER NOT NULL DEFAULT 0,
    verified_at  TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL,
    reason       TEXT NOT NULL DEFAULT ''
);
