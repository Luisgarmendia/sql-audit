-- TOTP MFA enrollments for directory (LDAP) login sessions (v0.1.64).
-- Additive: existing auth_sessions, api_tokens and admin_audit are unchanged.
CREATE TABLE mfa_enrollments (
    username TEXT PRIMARY KEY,
    secret TEXT NOT NULL,
    pending INTEGER NOT NULL DEFAULT 0,
    recovery_hashes TEXT NOT NULL DEFAULT '[]',
    last_step INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    confirmed_at TEXT
);
