-- Named, reusable notification channels (notification-channels S2). The URL of
-- a webhook, Slack or Teams channel carries a secret token, so it is sealed
-- with the master key into url_enc (NULL for email channels); config holds only
-- non-sensitive JSON: the email recipients and the host of the sealed URL.
-- Timestamps use the store's fixed-width UTC layout.
CREATE TABLE notification_channels (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    type       TEXT NOT NULL CHECK (type IN ('email', 'webhook', 'slack', 'teams')),
    config     TEXT NOT NULL DEFAULT '{}',
    url_enc    BLOB,
    enabled    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
