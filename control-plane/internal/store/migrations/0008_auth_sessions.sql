-- Directory-login sessions. Only the SHA-256 of the opaque bearer token is
-- stored; timestamps use the store's fixed-width UTC layout so they sort and
-- compare as text.
CREATE TABLE auth_sessions (
    token_hash   TEXT PRIMARY KEY,
    username     TEXT NOT NULL,
    display_name TEXT NOT NULL,
    role         TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    expires_at   TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);
CREATE INDEX idx_auth_sessions_expires ON auth_sessions (expires_at);
