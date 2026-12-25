-- v0.1.52: scheduled reports, maintenance windows and report delivery source.
-- The delivery history CHECK is rebuilt to allow the new 'report' source;
-- existing rows are preserved.

CREATE TABLE notification_deliveries_new (
    id         TEXT PRIMARY KEY,
    channel_id TEXT REFERENCES notification_channels (id) ON DELETE SET NULL,
    source     TEXT NOT NULL CHECK (source IN ('alarm', 'health', 'test', 'report')),
    source_id  TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL CHECK (status IN ('sent', 'failed', 'suppressed')),
    category   TEXT NOT NULL DEFAULT '',
    message    TEXT NOT NULL DEFAULT '',
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

INSERT INTO notification_deliveries_new
    (id, channel_id, source, source_id, status, category, message, attempts, created_at)
SELECT id, channel_id, source, source_id, status, category, message, attempts, created_at
FROM notification_deliveries;

DROP TABLE notification_deliveries;
ALTER TABLE notification_deliveries_new RENAME TO notification_deliveries;
CREATE INDEX idx_notification_deliveries_created ON notification_deliveries (created_at);
CREATE INDEX idx_notification_deliveries_channel ON notification_deliveries (channel_id, created_at);
CREATE INDEX idx_notification_deliveries_status ON notification_deliveries (status, created_at);

-- Scheduled report definitions. principal/preset are optional selectors for
-- the principal and risk report kinds; instance_id applies to instance and
-- risk reports.
CREATE TABLE report_schedules (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('principal', 'instance', 'risk')),
    instance_id TEXT,
    range       TEXT NOT NULL CHECK (range IN ('24h', '7d', '30d', 'all')),
    cadence     TEXT NOT NULL CHECK (cadence IN ('daily', 'weekly')),
    weekday     INTEGER CHECK (weekday BETWEEN 0 AND 6),
    time_of_day TEXT NOT NULL,
    format      TEXT NOT NULL CHECK (format IN ('csv', 'pdf')),
    channel_ids TEXT NOT NULL DEFAULT '[]',
    enabled     INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run_at TEXT,
    last_status TEXT NOT NULL DEFAULT '',
    last_file   TEXT NOT NULL DEFAULT '',
    principal   TEXT NOT NULL DEFAULT '',
    preset      TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    created_by  TEXT NOT NULL DEFAULT '',
    updated_at  TEXT NOT NULL,
    CHECK ((cadence = 'weekly' AND weekday IS NOT NULL) OR (cadence = 'daily' AND weekday IS NULL))
);

-- Planned maintenance windows. instance_id NULL means all instances. The
-- window is active on [starts_at, ends_at).
CREATE TABLE maintenance_windows (
    id          TEXT PRIMARY KEY,
    instance_id TEXT,
    starts_at   TEXT NOT NULL,
    ends_at     TEXT NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    created_by  TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    CHECK (ends_at > starts_at)
);
CREATE INDEX idx_maintenance_windows_active ON maintenance_windows (starts_at, ends_at);
