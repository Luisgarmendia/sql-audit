-- Canonical schema (ADR A6). Portable across SQLite and PostgreSQL.
-- Timestamps are TEXT in RFC 3339 UTC.

CREATE TABLE instances (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    engine        TEXT NOT NULL,
    host          TEXT NOT NULL,
    port          INTEGER NOT NULL,
    created_at    TEXT NOT NULL
);

CREATE TABLE agents (
    id            TEXT PRIMARY KEY,
    instance_id   TEXT NOT NULL REFERENCES instances (id),
    version       TEXT NOT NULL DEFAULT '',
    cert_serial   TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL DEFAULT 'offline',
    last_seen_at  TEXT,
    created_at    TEXT NOT NULL
);

CREATE INDEX idx_agents_instance_id ON agents (instance_id);

-- No foreign key on instance_id: ingest must not fail or slow down on high-volume writes.
CREATE TABLE audit_events (
    id             TEXT PRIMARY KEY,
    occurred_at    TEXT NOT NULL,
    received_at    TEXT NOT NULL,
    instance_id    TEXT NOT NULL,
    database_name  TEXT,
    engine         TEXT NOT NULL,
    category       TEXT NOT NULL,
    action         TEXT NOT NULL,
    principal      TEXT NOT NULL,
    client_host    TEXT,
    object_name    TEXT,
    success        INTEGER NOT NULL CHECK (success IN (0, 1)),
    severity       TEXT NOT NULL,
    session_id     TEXT NOT NULL,
    sequence_no    BIGINT NOT NULL,
    raw            TEXT NOT NULL
);

CREATE INDEX idx_audit_events_instance_id ON audit_events (instance_id);
CREATE INDEX idx_audit_events_category_action ON audit_events (category, action);
-- Dedup key within an instance.
CREATE UNIQUE INDEX idx_audit_events_instance_sequence ON audit_events (instance_id, sequence_no);

CREATE TABLE alarm_rules (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    filter            TEXT NOT NULL,
    group_by          TEXT NOT NULL,
    threshold         INTEGER NOT NULL CHECK (threshold > 0),
    window_seconds    INTEGER NOT NULL CHECK (window_seconds > 0),
    notify_channel    TEXT NOT NULL,
    notify_target     TEXT NOT NULL,
    enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at        TEXT NOT NULL
);

CREATE TABLE alarm_incidents (
    id                TEXT PRIMARY KEY,
    rule_id           TEXT NOT NULL REFERENCES alarm_rules (id),
    group_key         TEXT NOT NULL,
    status            TEXT NOT NULL,
    event_count       INTEGER NOT NULL,
    opened_at         TEXT NOT NULL,
    last_event_at     TEXT NOT NULL,
    closed_at         TEXT
);

CREATE INDEX idx_alarm_incidents_rule_id ON alarm_incidents (rule_id);
