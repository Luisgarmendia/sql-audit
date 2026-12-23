-- Alert catalog: first login of a principal from a client host, and statements
-- over a row count. Additive: nullable columns, new tables and indexes; no
-- existing row is rewritten.
ALTER TABLE alarm_rules ADD COLUMN first_seen TEXT;
ALTER TABLE alarm_rules ADD COLUMN rows_over INTEGER;

-- What each first-seen rule has learnt, kept apart from the events so that
-- retention does not make a pair new again. principal and client_host are
-- lowercased; alert marks the pairs first seen after the learning period.
CREATE TABLE alarm_first_seen (
    rule_id     TEXT NOT NULL,
    principal   TEXT NOT NULL,
    client_host TEXT NOT NULL,
    event_id    TEXT NOT NULL,
    first_at    TEXT NOT NULL,
    last_at     TEXT NOT NULL,
    alert       INTEGER NOT NULL CHECK (alert IN (0, 1)),
    PRIMARY KEY (rule_id, principal, client_host)
) WITHOUT ROWID;
CREATE INDEX idx_alarm_first_seen_alert ON alarm_first_seen (rule_id, first_at) WHERE alert = 1;
CREATE INDEX idx_alarm_first_seen_last ON alarm_first_seen (rule_id, last_at);
-- Activation learns the stored logins before started_at in short steps;
-- next_at is the time the next step starts at, NULL once all are learnt.
CREATE TABLE alarm_first_seen_state (
    rule_id    TEXT PRIMARY KEY,
    started_at TEXT NOT NULL,
    next_at    TEXT
);

-- Row counts exist only in raw. Both indexes hold just the events that carry
-- one above zero; raw is parsed only when it names a "..._rows" key. The
-- expression must stay identical to eventRowsSQL.
CREATE INDEX idx_audit_events_rows ON audit_events (occurred_at, (CASE WHEN instr(raw, '_rows"') = 0 THEN 0 WHEN json_valid(raw) THEN max(CAST(coalesce(json_extract(raw, '$.affected_rows'), 0) AS INTEGER), CAST(coalesce(json_extract(raw, '$.response_rows'), 0) AS INTEGER)) ELSE 0 END))
    WHERE (CASE WHEN instr(raw, '_rows"') = 0 THEN 0 WHEN json_valid(raw) THEN max(CAST(coalesce(json_extract(raw, '$.affected_rows'), 0) AS INTEGER), CAST(coalesce(json_extract(raw, '$.response_rows'), 0) AS INTEGER)) ELSE 0 END) > 0;
CREATE INDEX idx_audit_events_rows_instance ON audit_events (instance_id)
    WHERE (CASE WHEN instr(raw, '_rows"') = 0 THEN 0 WHEN json_valid(raw) THEN max(CAST(coalesce(json_extract(raw, '$.affected_rows'), 0) AS INTEGER), CAST(coalesce(json_extract(raw, '$.response_rows'), 0) AS INTEGER)) ELSE 0 END) > 0;
