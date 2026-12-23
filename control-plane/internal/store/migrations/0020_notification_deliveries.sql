-- Alarm rules choose notification channels (notification-channels S8) and every
-- send is recorded (S7). Additive: the legacy alarm_rules.notify_channel and
-- notify_target columns stay for one version, but are no longer read for delivery.
--
-- rule_channels links a rule to its channels. Deleting a rule removes its links;
-- a channel referenced by a rule cannot be deleted (S3), so channel_id has no cascade.
CREATE TABLE rule_channels (
    rule_id    TEXT NOT NULL REFERENCES alarm_rules (id) ON DELETE CASCADE,
    channel_id TEXT NOT NULL REFERENCES notification_channels (id),
    PRIMARY KEY (rule_id, channel_id)
);
CREATE INDEX idx_rule_channels_channel ON rule_channels (channel_id);

-- notification_deliveries is the delivery history, purged after 30 days. The
-- message is the bounded, safe Result.Message, never a raw error. History
-- outlives a deleted channel (channel_id becomes NULL).
CREATE TABLE notification_deliveries (
    id         TEXT PRIMARY KEY,
    channel_id TEXT REFERENCES notification_channels (id) ON DELETE SET NULL,
    source     TEXT NOT NULL CHECK (source IN ('alarm', 'health', 'test')),
    source_id  TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL CHECK (status IN ('sent', 'failed', 'suppressed')),
    category   TEXT NOT NULL DEFAULT '',
    message    TEXT NOT NULL DEFAULT '',
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE INDEX idx_notification_deliveries_created ON notification_deliveries (created_at);
CREATE INDEX idx_notification_deliveries_channel ON notification_deliveries (channel_id, created_at);
CREATE INDEX idx_notification_deliveries_status ON notification_deliveries (status, created_at);
