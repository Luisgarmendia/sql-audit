---
title: Data classification
owner: TBD
sources:
  - control-plane/internal/store/**
  - control-plane/internal/store/migrations/0047_console_security.sql
  - control-plane/internal/store/migrations/0048_mfa.sql
  - control-plane/internal/auth/totp.go
  - control-plane/internal/api/mfa.go
  - control-plane/internal/config/**
  - control-plane/internal/backup/**
  - control-plane/internal/ca/**
  - control-plane/internal/api/storage.go
  - control-plane/internal/api/ldap_settings.go
  - control-plane/internal/api/settings.go
  - control-plane/internal/factory/**
  - control-plane/cmd/controld/**
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/buffer.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - agent/crates/agent-bin/src/config.rs
  - web/src/lib/auth.svelte.js
  - desktop/src/auth.rs
  - desktop/src/api.rs
  - proto/audit/v1/audit.proto
verified: c748dff
status: current
---

# Data classification

Classes used below (from the document template): **public** · **internal** · **personal (PII)** · **restricted** (credentials, keys, or data whose disclosure grants access).

The platform handles audit data copied from SQL Server, the credentials used to read it, the keys that protect the control plane, and operator identity data. The control plane's embedded SQLite database is not encrypted as a whole (`store.Open` sets WAL, `synchronous=NORMAL`, `busy_timeout` and foreign keys, no encryption layer); individual secrets are sealed with the master key. Protection therefore rests on file-system permissions plus the API's token and role checks.

## Where statement text travels

```mermaid
flowchart LR
    S["SQL Server audit file, statement text"] --> B[("agent audit-buffer.dat")]
    B -->|"ReportEvents over mTLS"| E[("audit_events.statement and .raw")]
    E -->|"GET /api/events, /api/events/{id} (statement, joined_statement, parts, group children)"| U["Browser or desktop session"]
    E -->|"POST /api/backup snapshot"| K[(".sqlbackup archive")]
```

The agent reads the engine's statement text, truncates it to at most 4096 UTF-8 bytes (`proto/audit/v1/audit.proto:AuditEvent.statement`) and the control plane stores it verbatim in `audit_events.statement` and untruncated in `.raw` (`control-plane/internal/store/store.go:Event`). Read responses expose the stored `statement` plus, at read time, reconstructed full SQL in `joined_statement` and `parts[].statement` (detail), and in grouped list statement/child summaries: split-statement runs and batch parent/child contexts are joined from `raw` up to 64 parts / 256 KiB, so the full untruncated text of a statement reaches the same authenticated `accessReadOnly` callers. No field-level redaction or masking exists on this path.

> Inferred: statement text can contain literal values from the audited SQL (for example a password or a personal identifier embedded in a statement), so its effective sensitivity can be higher than the event's own metadata.

## Inventory

| Data | Class | Where it lives | Who can read it | Protection in code | Retention |
|---|---|---|---|---|---|
| Audit events: `statement`, `joined_statement`, `parts[].statement`, `group` child statements, `raw`, `principal`, `client_host`, `object_name`, `database_name`, `application_name` | personal (PII); may embed restricted literals | `audit_events` in `controld.db`, API responses (including grouped parents/children and reconstructed full SQL), backups | any authenticated role via `GET /api/events` and `GET /api/events/{id}` (`accessReadOnly`), archive consult (`admin`); the OS account running `controld`; anyone who can read the database file | Bearer token + role policy; stored as received, no redaction; SQLite file unencrypted | default 90 days (`retention_days`, `DefaultRetentionDays`); `0` keeps forever; deleted in batches by `runRetentionOnce` |
| Events buffered by the agent | personal (PII) | `audit-buffer.dat` on the agent host (`BUFFER_PATH`) | the agent service account and local administrators | plaintext protobuf records (`agent/crates/agent-core/src/buffer.rs`); bounded at 64 MiB by default (`BUFFER_MAX_BYTES`) | until acknowledged by `controld` |
| SQL Server login password for an agent | restricted | `instances.sql_password_enc`; rendered in plaintext into the agent bundle's `agent.conf`; agent memory | control-plane admins (bundle download); SYSTEM and Administrators on the agent host; the agent process | sealed AES-256-GCM with the master key, AAD `sqlaudit-sql-password-v1` (`control-plane/internal/factory/secret.go`); never returned by the API (`createdInstanceResponse` has no password field); `Secret` values are redacted in agent logs | until the operator rotates it |
| Agent TLS private key (`client.key`) | restricted | agent bundle and install directory | the agent service account; SYSTEM/Administrators (Windows) or the service user (Linux) | archive entry mode `0600` (`control-plane/internal/factory/prepare.go`); Windows installer runs `icacls` restricting it to `S-1-5-18` and `S-1-5-32-544`; systemd installer uses `install -m 0600` | 90-day client certificate; replaced on renewal |
| Control-plane TLS private key (`server.key`) | restricted | `<data-dir>/server.key` | the `controld` service account and local administrators | written `0600` (`ca.ensureServerCert`); renewed within 30 days of expiry | replaced on server-certificate renewal |
| Internal CA private key | restricted | `<data-dir>/ca.key.enc` | anyone holding the master key and the data directory | AES-256-GCM under the master key, AAD `sqlaudit-ca-key-v1`, file `0600`; never written in plaintext (`control-plane/internal/ca/ca.go`) | CA certificate valid 10 years |
| Archive signing key (Ed25519) | restricted | `<data-dir>/archive-signing.key.enc` | anyone holding the master key and the data directory | 32-byte seed sealed AES-256-GCM under the master key, AAD `sqlaudit-archive-signing-key-v1`, file `0600`, generated once (temp file, fsync, link into place) and never overwritten (`control-plane/internal/archive/key.go`); included in `.sqlbackup` backups (optional entry, regenerated at start when absent); only the public key (PEM) is exportable, via `GET /api/settings/archive/public-key` | lifetime of the deployment; a regenerated key cannot verify archives signed by the lost one |
| Archived audit days (`<dest>/<YYYY>/<YYYY-MM-DD>.jsonl.gz`, `.manifest.json`, `.manifest.sig`) | restricted | operator-chosen archive folder (local or UNC) | anyone with read access to the folder | plain gzip JSON lines (the same data as `audit_events`, including statement text); integrity by SHA-256 + Ed25519 manifest signature, not encryption: protect the folder with file-system/share permissions | kept until the operator removes them |
| Certificates `ca.crt`, `server.crt`, `client.crt` | internal | data directory, agent install directory | anyone who can read the files | public-key material only, written `0644` | client leaf 90 days, server leaf 1 year, CA 10 years |
| Master key | restricted | `CONTROLD_MASTER_KEY`, or `master.key.dpapi` (Windows) / `master.key` (`0600`) | the service account and local administrators | DPAPI machine scope plus data-directory entropy on Windows (`masterkey_windows.go`); `0600` elsewhere; never logged | lifetime of the deployment; copied into backups |
| Backup passphrase | restricted | not stored | whoever the operator tells | `CONTROLD_BACKUP_PASSPHRASE`, `--passphrase-file`, or a no-echo prompt (`control-plane/cmd/controld/restore.go`) | never persisted |
| Backup archive (`.sqlbackup`) | restricted | wherever the operator saves the download or scheduled destination | anyone with the passphrase and the file | AES-256-GCM with an argon2id key (t=3, m=64 MiB, p=4) in streaming format version 2 (1 MiB authenticated chunks with unique nonces and AAD over header, chunk index and final flag, plus a final empty chunk; legacy version 1 decrypt accepted); contains `controld.db`, `ca.crt`, `ca.key.enc`, `archive-signing.key.enc` (when present), `master.key` (when stored in the data directory) and a manifest; encrypted at rest, `Cache-Control: no-store` on the HTTP response (transport security follows the configured HTTP TLS/loopback policy) | TBD (owner: operator) |
| Backup staging files (plaintext snapshot and ZIP) | restricted | `<data-dir>/backup-staging-*/controld.db` and `backup.zip` while a backup runs | the `controld` service account and local administrators | directory `0700`, files `0600`, never in `%TEMP%`; snapshot deleted once the ZIP is built and the whole staging directory removed after use and on every error path; stale directories older than 1 h removed before each backup (`BuildBackupArchive`, `writeBackupZip`, `removeStaleBackupStaging`) | transient (only while a backup runs) |
| Backup/restore temporary files | restricted | `<data-dir>/backup-staging-*/backup-*.sqlbackup` (manual ciphertext temp), `<destination>/.sqlaudit-backup-*.tmp` (scheduled ciphertext temp), system temp `sqlaudit-restore-*.zip` (decrypted restore ZIP) | the `controld` service account / operator running the restore and local administrators | files `0600`, removed after use and on failure; the restore temp is removed on exit (`handleBackup`, `writeBackupAtomic`, `restoreBackupCommand`) | transient |
| LDAP bind password | restricted | `settings.ldap.bind_password_enc` | the `controld` process; admins see only `bind_password_set` | sealed with the master key, AAD `sqlaudit-ldap-bind-password-v1` (`control-plane/internal/store/ldap.go`); never returned by `GET /api/settings/ldap` | until changed in the UI |
| TOTP MFA secret (keyed by normalized directory username) | restricted | `mfa_enrollments.secret`; returned in clear only by `POST /api/auth/mfa/enroll` | the `controld` process; the enrolling directory user sees it once; `GET /api/auth/mfa` returns only `enrolled`/`pending` | sealed with the master key, AES-256-GCM, AAD `sqlaudit-mfa-secret-v1:<username>` (`control-plane/internal/store/mfa.go:SealSecret`); never logged or returned again; included in `.sqlbackup` archives | until MFA is disabled or `controld mfa-reset` deletes the row; a pending enrollment is replaced on re-enroll |
| MFA recovery codes | restricted | client side once at enrollment; server stores only hashes in `mfa_enrollments.recovery_hashes` | the enrolling directory user sees 10 codes once; `controld` holds only hashes | 10 unique single-use 5-byte codes (10 uppercase hex characters); stored as lowercase hex SHA-256 of the trimmed, uppercased code (`control-plane/internal/auth/totp.go:HashRecoveryCode`); matched in constant time and removed on first successful login (`ConsumeMFARecoveryHash`); never listed or logged | each code until used; hashes until MFA is disabled or reset |
| MFA replay state | internal | `mfa_enrollments.last_step` | the `controld` process | last accepted 30-second TOTP step; a code at or before it is rejected | lifetime of the enrollment |
| SMTP password | restricted | `settings.smtp.password_enc` | the `controld` process | sealed with the master key, AAD `sqlaudit-smtp-password-v1` (`control-plane/internal/store/settings.go`); never returned by the API | until changed in the UI |
| Admin bearer token | restricted | `CONTROLD_ADMIN_TOKEN`, or `admin.token` (`0600`) | the service account; the desktop console reads the token file | not stored in the database; compared as SHA-256 in constant time (`api.resolvePrincipal`); file created `0600` exclusively | until the operator rotates it |
| Directory session tokens | restricted | client: `sessionStorage` key `sqlaudit.token` (web) or memory (desktop); server: `auth_sessions.token_hash` | the browser page's scripts / the desktop process; the `controld` process holds only hashes; admins see only a derived session id | only the hex SHA-256 is stored (`auth.HashToken`); `401` clears it in the client; `POST /api/auth/logout` deletes it; admins can list sessions and revoke by the first 16 hex characters of SHA-256(token_hash) (`GET/DELETE /api/auth/sessions`, full hash/token never exposed) | `session_hours` (default 8, at most 720 through the settings API); expired rows purged every 10 minutes |
| Scoped API tokens | restricted | client: caller memory/config; server: `api_tokens.token_hash`; API returns the secret only on create and rotate | the holder of the secret; `controld` holds only the hash; admins list metadata without secret/hash | 32 random bytes with prefix `sqlaudit_pat_`; stored as hex SHA-256 (`token_hash`); metadata (`id`, `name`, `scope`, `created_by`, `created_at`, `expires_at`, `revoked_at`, `last_used_at`) is visible to admins; `scope` `read`→viewer, `admin`→admin; expiry optional; revoked/expired rejected with 401; rotation replaces the hash; never logged or audited | rows persist until database removal (no deletion/purge path); optional `expires_at`; `revoked_at` stops use immediately |
| Admin action audit trail | internal; actor may be personal (PII) | `admin_audit` | admins only via `GET /api/auth/audit`; the OS account running `controld` | records only `at`, `actor` (admin token label `token de administrador`, session display name/username or API token name), `method`, URL `path` and `status`; never query strings, headers, bodies or secrets; fail-open insert | 90 days and newest 10,000, pruned every 10 minutes |
| Directory identity (username, display name, role) | personal (PII) | `auth_sessions`; `controld` logs | the `controld` process and its log readers | role policy on `/api/auth/me`; login logs include username and client IP | with the session |
| Certificate registry (serial, identity, kind, validity, revocation) | internal | `issued_certificates` | admins via `GET /api/instances/{id}/certificates` | no secrets; revocation state is authoritative for ingest | no deletion path in the store, kept indefinitely |
| Instance, inventory, followed-table, alarm and exclusion metadata (host, port, schema/table/column names, sensitivity labels, labels, rules) | internal | SQLite tables (`instances`, `inventory_*`, `followed_tables`, `alarm_rules`, `exclusions`) | viewers can read the instance list, inventory, followed tables, alarm rules and incidents; admins can write | token + role policy; not encrypted | until deleted by the operator |
| Alarm recipient address (`notify_target`) | personal (PII) | `alarm_rules.notify_target`, incident notifications | any authenticated role can read alarm rules | role policy; sent over SMTP; only email targets remain: legacy webhook/Slack/Teams URL targets are cleared at startup once a linked channel holds them (`notify.legacy_targets_cleared`), so downgrading below 0.1.33 after that loses legacy rule targets | until the rule is deleted |
| Notification channel URL (webhook, Slack, Teams) | restricted | `notification_channels.url_enc` | the `controld` process; admins see only `url_host` and `url_set` | sealed with the master key, AAD `sqlaudit-notify-channel-url-v1:<channel id>` (`control-plane/internal/store/notification_channels.go`); never returned by the API, logged or put in delivery errors; the legacy plaintext copies in `alarm_rules.notify_target` and `health.notify_target` are removed in this release | until the channel is updated or deleted |
| Notification delivery history | internal | `notification_deliveries` | admins only (`/api/notification-deliveries`) | holds only the safe delivery result (category, bounded message), never a URL, token or SMTP server text | 30 days, purged by the retention job |
| Notification channel recipients | personal (PII) | `notification_channels.config` | admins only (`/api/notification-channels` is admin-only) | role policy; sent over SMTP | until the channel is deleted |
| The embedded database file `controld.db` (plus `-wal`/`-shm`) | restricted (aggregates every row above) | `--db-path`, default `controld.db` (service: `<data-dir>/controld.db`) | the `controld` service account and local administrators | data directory `0700` on Unix (`control-plane/internal/svc/platform_unix.go`); file ACL on Windows is `TBD (owner: deployment)`; no database encryption | until the file is removed |
| Logs | internal | service log output (`slog`) | operators with log access | secrets are documented as never logged; login lines carry username and client IP | TBD (owner: operator) |
| Web UI assets | public | embedded in `controld` (`control-plane/internal/api/static`) | anyone who can reach the HTTP port | served without authentication by design | as shipped |
| Agent executables and setup stubs | internal | `--agent-binary-dir` (default `<data-dir>/agent-bin`) | the service account; admins through the installer download | bundle and installer downloads are admin-only | as shipped |

## Handling notes

- The master key is the root of trust for the CA key, the SQL password of every instance, and the LDAP, SMTP and TOTP MFA secrets. When the master key is stored in the data directory, the backup contains it together with the encrypted CA key, so the backup passphrase is the only thing separating an archive from those secrets (`BuildBackupArchive` in `control-plane/internal/api/storage.go`). `mfa_enrollments` is inside `controld.db`, so a `.sqlbackup` archive carries the sealed secrets and recovery hashes together with the master key.
- Backup creation stages the plaintext snapshot and ZIP only in the private data-directory staging directory while a backup runs; the saved schedule/destination `.sqlbackup` files are encrypted at rest with the version 2 chunked AES-256-GCM format. Restore streams decryption to a `0600` system-temp file removed on exit, but then reads the extracted ZIP entries into memory to verify the manifest, so restore needs RAM proportional to the archive contents.
- The agent bundle and installer are credential-bearing artifacts: they carry `client.key` and an `agent.conf` with the SQL password. Their download is admin-only, but the protection of a downloaded ZIP is the operator's.
- The reviewed code paths do not log a token, password or key: the admin token, master key, backup passphrase and bind passwords carry explicit "never logged" contracts (`config.AdminToken`, `config.MasterKey`, `store.SealSecret`), and login lines log only username, client IP and reason. Scoped API token secrets are returned only by create/rotate, stored only as SHA-256, and never appear in token lists, audit rows or logs; the admin audit trail stores no query string, header, body or secret. The TOTP secret and the 10 recovery codes are returned in clear only by `POST /api/auth/mfa/enroll`; login logs record `reason=mfa_required`/`mfa_invalid` but never the TOTP or recovery code.

## Open questions

- Who owns this document? `TBD (owner: project maintainer)`.
- Which compliance regime applies (for example GDPR retention limits) and what the official retention policy for events, logs and backups is? `TBD (owner: organization)`.
- How long should downloaded agent bundles and backup archives be kept, and where? `TBD (owner: operator)`.
- Is storing the agent `SQL_PASSWORD` in `agent.conf` acceptable, given it is protected only by file permissions? `TBD (owner: security maintainer)`.
- What is the effective Windows ACL of the data directory when `controld` runs as a service? `TBD (owner: deployment)`.
