-- Registry of every certificate the internal CA issues (S2) and instance-level
-- revocation (S3). serial is the lowercase hex of the certificate serial;
-- timestamps use the store's fixed-width UTC layout. Additive: instances that
-- exist before this migration are not revoked, and certificates issued before
-- it are simply absent from the registry ("unregistered").
CREATE TABLE issued_certificates (
    serial         TEXT PRIMARY KEY,
    kind           TEXT NOT NULL,
    identity       TEXT NOT NULL,
    not_before     TEXT NOT NULL,
    not_after      TEXT NOT NULL,
    issued_at      TEXT NOT NULL,
    revoked_at     TEXT,
    revoked_reason TEXT
);
CREATE INDEX idx_issued_certificates_identity ON issued_certificates (identity, issued_at);
ALTER TABLE instances ADD COLUMN revoked_at TEXT;
ALTER TABLE instances ADD COLUMN revoked_reason TEXT;
