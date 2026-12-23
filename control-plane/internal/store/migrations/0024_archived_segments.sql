-- Supplemental cold-archive segments: events that arrived for a UTC day after
-- that day was archived are exported to <day>.late-<seq>.jsonl.gz with their
-- own signed manifest. Same columns and statuses as archived_days, keyed by
-- (day, seq) with seq >= 1.
CREATE TABLE archived_segments (
    day          TEXT NOT NULL,
    seq          INTEGER NOT NULL,
    row_count    INTEGER NOT NULL DEFAULT 0,
    bytes        INTEGER NOT NULL DEFAULT 0,
    sha256       TEXT NOT NULL DEFAULT '',
    path         TEXT NOT NULL DEFAULT '',
    max_rowid    INTEGER NOT NULL DEFAULT 0,
    verified_at  TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL,
    reason       TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (day, seq)
);
