-- Sticky revocation of pre-registry (unregistered) certificates (S3). Set by
-- RevokeInstance and never cleared: re-preparing an instance clears
-- revoked_at, but certificates issued before the registry existed cannot be
-- told apart by serial and must stay rejected once their identity was revoked.
ALTER TABLE instances ADD COLUMN legacy_revoked_at TEXT;
UPDATE instances SET legacy_revoked_at = revoked_at WHERE revoked_at IS NOT NULL;
