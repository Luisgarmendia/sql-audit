# Architecture

This document describes the proposed architecture of the centralized SQL audit platform. An agent written in Rust runs on each SQL server and ships audit events to a central control plane. The control plane is a self-contained, cross-platform desktop app (Wails, Go) that embeds storage, the alarm/rules engine, the UI, and an agent factory with an internal CA. Agents and the control plane communicate over mTLS on TCP (gRPC/HTTP2).

```mermaid
---
title: Arquitectura propuesta: auditoría SQL centralizada
---
flowchart LR
  subgraph g_servers["Servers SQL (N)"]
    n_sql[("Instancia SQL<br/><small>SQL Server / otro</small>")]
    n_agent["Agente<br/><small>Rust</small>"]
  end
  subgraph g_core["App de escritorio (plano de control, autosuficiente)"]
    n_ingest["Colector / Ingesta<br/><small>gRPC + mTLS</small>"]
    n_store[("Almacén embebido<br/><small>SQLite / DuckDB</small>")]
    n_rules("Motor de alarmas")
    n_api["UI de escritorio"]
    n_factory("Fábrica de agentes + CA")
  end
  subgraph g_out["Salidas"]
    n_notify>"Notificaciones"]
    n_admin(["Operador"])
  end
  n_sql ==>|"Expone logs de auditoría"| n_agent
  n_agent -.->|"Envía eventos (seguro, con buffer)"| n_ingest
  n_ingest ==>|"Persiste eventos"| n_store
  n_store ==>|"Alimenta evaluación de recurrencia"| n_rules
  n_rules -.->|"Dispara alarmas"| n_notify
  n_api -->|"Consulta vistas de auditoría"| n_store
  n_api -->|"Envía configuración de auditoría"| n_agent
  n_admin -->|"Opera y configura"| n_api
  n_factory --o|"Entrega agente pre-configurado + certificado"| n_agent
```

See `odd/tasks/sql-audit-platform.md` for the complete specs, ADRs and tasks.

## SMTP (email notifications)

- SMTP is configured in the UI under **Ajustes** (`GET/PUT /api/settings/smtp`, `POST /api/settings/smtp/test`); changes apply live without restarting `controld`.
- The `--smtp-*` flags and `CONTROLD_SMTP_*` environment variables only **seed** the settings on the first start, when nothing is stored yet. After an upgrade from a build that read SMTP only from flags/env, the first start re-seeds once from them; from then on the stored settings always win.
- Clearing the settings in the UI sticks across restarts: flags/env are not re-applied.
- The SMTP password is stored encrypted with the master key and is never returned by the API.
- **Master key at rest.** Order: `CONTROLD_MASTER_KEY` (base64, 32 bytes) → on Windows `master.key.dpapi` → legacy plain `master.key` → generate. On Windows the key is protected with DPAPI (`CryptProtectData`, machine scope so the LocalSystem service and local admins can unprotect it, entropy = fixed app tag + data-dir path), so a copy of the data directory on another machine (or another path) cannot decrypt the CA key. A plain `master.key` found on Windows is migrated automatically: `master.key.dpapi` is written atomically, verified to unprotect to the same key, and only then the plain file is deleted. If `master.key.dpapi` cannot be unprotected, `controld` refuses to start (it never generates a replacement key, which would orphan the CA key and stored secrets); restore from a backup or set `CONTROLD_MASTER_KEY`. Other platforms keep a plain `master.key` (mode 0600). Encrypted `.sqlbackup` files carry the raw key as the `master.key` entry (never the machine-bound `.dpapi` file); `restore-backup` re-protects it for the target machine on Windows (plain 0600 elsewhere) and removes any stale counterpart file.
- If the stored settings cannot be read at startup (for example a transient database error or a wrong master key), email delivery stays disabled, `GET` reports `"load_error": true`, and `PUT`/`test` answer 503 until `controld` is restarted after fixing the cause; an explicit clear is still allowed.

## Backup (encrypted)

- `POST /api/backup` with `{"passphrase":"..."}` (12–1024 characters) returns `sqlaudit-backup-<UTC yyyyMMdd-HHmmss>.sqlbackup`. The former unencrypted `GET` download no longer exists (405), because the archive holds the CA key and `master.key`.
- The `.sqlbackup` file is the backup ZIP sealed with AES-256-GCM. The key comes from the passphrase through argon2id (t=3, m=64 MiB, p=4). The header (magic `SQLAUDIT-BACKUP\x00`, version 1, KDF id, random salt, KDF cost parameters, nonce) is authenticated as GCM additional data, so the cost can be raised later without breaking old files. Restore runs the KDF only for exactly those parameters or for values up to t=4, m=256 MiB, p=8 (future versions), so a hostile header cannot force an expensive derivation.
- The ZIP is built and encrypted in memory, so the backup size is bounded by available RAM: when `controld.db` plus WAL exceeds 1 GiB the endpoint answers 413 `{"error":"database too large for an in-memory backup; stop the service and copy the data directory"}`. The consistent database snapshot (`VACUUM INTO`) is the one plaintext copy on disk: it goes to a private `backup-staging-*` directory (0700) inside the data directory, next to `controld.db` and with the same ACL, never to `%TEMP%`. It is removed as soon as it has been read into the ZIP, also on every error path; staging directories older than 1 h (left by a crash) are removed before each backup. Request bodies with data after the JSON object are rejected with 400.
- `controld restore-backup <file> [--data-dir D] [--force]` reads the passphrase from `--passphrase-file`, then `CONTROLD_BACKUP_PASSPHRASE`, then a no-echo prompt on a terminal. A wrong passphrase or modified file fails before anything is written. Legacy plain `.zip` backups still restore, with a warning that they contain unencrypted keys; passing a passphrase (file or env) with a plain `.zip` is an error ("this backup is not encrypted; do not pass a passphrase").
- Restore is staged: files are written and fsynced into a hidden sibling directory of the data dir, then renamed into place. An existing data directory is first moved to `<dir>.pre-restore-<UTC yyyyMMdd-HHmmss>` (the path is printed); on any failure the staging directory is removed and the original is untouched.
- The passphrase is never logged or stored; losing it makes the backup unrecoverable.

## Authentication and roles

Every `/api` route except `POST /api/auth/login` requires `Authorization: Bearer <token>`; the static UI is public. Two kinds of token are accepted:

- **Admin token** (`CONTROLD_ADMIN_TOKEN` / token file): break-glass, always role `admin`, method `admin_token`. It keeps working when the directory is down or unconfigured.
- **Session token** from directory login: 32 random bytes (`crypto/rand`), base64url. Only its SHA-256 is stored (`auth_sessions`, migration 0008) with user, role, created, expires and last_seen. `GET /api/auth/me` returns the caller and `method` (`ldap` or `admin_token`); `POST /api/auth/logout` revokes the session. Expired sessions are rejected and deleted on use, and `controld` purges them every 10 minutes.

**Directory login (AD/LDAP).** `GET/PUT /api/settings/ldap` (admin only) store the settings in the `settings` table under `ldap.*`; the bind password is sealed with the master key (AAD `sqlaudit-ldap-bind-password-v1`) and never returned (`bind_password_set` only). Changing `url` or `bind_dn` without a new `bind_password` is rejected, like SMTP. Only `ldaps://` or `ldap://` + StartTLS is accepted; `insecure_skip_verify` skips certificate verification only, and `ca_pem` adds a trusted CA. `POST /api/settings/ldap/test` checks an account against the saved settings, even while login is disabled.

`POST /api/auth/login` strips `DOMAIN\` and `@realm`, escapes the name with `ldap.EscapeFilter`, searches the user with the service account, binds as the user DN (an empty password is rejected before any bind), then maps the role with an `LDAP_MATCHING_RULE_IN_CHAIN` (`1.2.840.113556.1.4.1941`) membership test: admin group, else viewer group, else 403. Unknown user and wrong password return the same 401. Dial, bind and search time out after 10 s. Without enabled settings login returns 503. The LDAP client is the `auth.Directory` interface, replaced by a fake in tests.

**Throttling.** Failures are counted per username and per client IP (the TCP peer address; `X-Forwarded-For` is not trusted). Five failures lock a username for 5 minutes, doubling per further lockout up to 30 minutes. The per-IP threshold is 20 failures within the window (same 5 → 30 minute backoff) so one NAT or proxy address is not locked by a few users' typos. A locked key gets 429 with `Retry-After` and never reaches the directory. A success clears the username counter. Each throttle tracks at most 50,000 keys: at the cap it evicts unlocked keys, oldest last failure first; if every key is locked, new keys are not tracked but the login still fails normally. Failed logins (unknown user, bad password, not in group, locked) are padded to a floor of 750 ms by default, chosen to cover a typical directory bind so unknown and known users look alike; it is the `api.WithLoginFailureDelay` option (no extra LDAP bind is made, so no account lockout side effects). Cancelling the request closes the LDAP connection. A user search that overflows its size limit (ambiguous filter) is treated as invalid credentials and counted; only connectivity errors return 502. Success, failure, lockout and logout are logged with username, client IP and reason, never the password.

**Roles.** `admin` may do everything. `viewer` may only `GET` read endpoints; it gets 403 `{"error":"forbidden"}` on every non-GET and on backup, all `/api/settings/*`, agent bundle/installer downloads and generated script bodies. The policy is declared per route in `(*server).routes`, which builds both the mux and the policy table, and `TestEveryRouteHasReviewedPolicy` fails when a route has no reviewed entry. Unknown patterns fail closed to admin only.

## Certificate registry and revocation

Every certificate the internal CA issues (agent client certificates from the bundle/installer endpoints and `controld issue-agent`, and the gRPC server certificate) is recorded in the `issued_certificates` table (migration 0009): serial (lowercase hex), kind (`client`|`server`), identity (instance id, or the comma-joined SANs for the server certificate), `not_before`, `not_after`, `issued_at`, and nullable `revoked_at`/`revoked_reason`. The CA's issue functions take a `ca.Recorder` (satisfied by `*store.Store`) and fail without returning key material when it is nil or recording fails, so no issuance path can skip the registry. `controld issue-agent` defaults `--data-dir` (env `CONTROLD_DATA_DIR`) to the platform service data directory `run`/`service` use (Windows `C:\ProgramData\SQL Audit Platform\platform`) and `--db-path` (env `CONTROLD_DB_PATH`) to `<data-dir>/controld.db`. It opens that database without creating it and requires the instance to exist (`GetInstance`) before touching the CA or writing files; a missing database or unknown instance is a non-zero exit with nothing written. `ca.WriteAgentFiles` is all-or-nothing: it stages and syncs the files under temporary names, renames them into place (removing the ones already renamed if a rename fails), and only then records the certificate; if recording fails the installed files are removed again (a rollback failure is reported with the leftover paths). A failure therefore never leaves a registered certificate whose key was not delivered, nor files that block a retry; the factory validates the instance id before issuing for the same reason.

- **Server certificate renewal.** `EnsureServerCert` keeps the existing gRPC server certificate unless it expires within 30 days, its SANs (DNS names and IPs, compared as sets) differ from the configured hosts (loopback, hostname, advertise/gRPC host), or it was not issued by the current CA; then it reissues it, records it in the registry (`kind=server`) and logs the reason, serial and new `not_after`. Files are written atomically as on first issue (key, then certificate), and nothing is written when recording fails. controld checks again every 24 hours while running; after a renewal the gRPC server presents the new certificate to new connections without a restart (`tls.Config.GetCertificate` reads an atomic pointer). Hot reload applies only to the default `<data-dir>/server.crt`/`server.key`; with custom `--tls-cert`/`--tls-key` paths controld logs a warning and the operator must replace the files and restart.
- `POST /api/instances/{id}/revoke` `{"reason":"..."}` (admin only; reason required, trimmed, at most 200 characters) marks the instance revoked and revokes all its active client certificates in one transaction; it answers 200 with the instance's certificate list. `GET /api/instances/{id}/certificates` (admin only) lists the registry entries. Both live under the `/api/instances/` pattern, whose `accessInstances` policy denies viewers every sub-path except `scripts`.
- `instances` gains `revoked_at`/`revoked_reason`. The instance and agent lists carry additive `revoked` and `revoked_at` fields.
- **Check on ingest.** `identify()` looks up the leaf serial on every Heartbeat, FetchConfig and ReportEvents stream start, before any write. A revoked serial gets `PermissionDenied` (logged once per connection with the identity and serial, never key material). A serial that is not in the registry (issued before this change) is accepted only if its identity was never revoked and is logged once per serial as `unregistered certificate` (in-memory set, capped at 4096 entries). The check is one primary-key lookup (two for an unknown serial) with no cache, so a revocation applies to the next call and across processes. A `ReportEvents` stream repeats the check (`checkCert`) before every batch is stored, so a revocation also stops an already-open stream: the batch is dropped and the stream ends with `PermissionDenied`.
- Recording a new client certificate for a revoked instance (re-preparing its bundle/installer, or `issue-agent`) clears the instance's `revoked_at` in the same transaction; the old serials stay revoked. Legacy revocation is sticky: `RevokeInstance` also sets `instances.legacy_revoked_at` (migration 0010, backfilled from existing `revoked_at`) and nothing ever clears it, so unregistered pre-registry certificates of a once-revoked identity stay `PermissionDenied` even after a re-prepare, while registered serials follow their own revoked/cleared state.

## Table inventory

The agent reads table inventory from SQL Server read-only: every online user database (`database_id > 4`, `state = 0`) contributes its `sys.tables`, `sys.schemas`, `sys.columns` and native `sys.sensitivity_classifications` (empty classification fields when the server does not support the view). It sends one snapshot per database over the client-streaming `ReportInventory` RPC after the first config/heartbeat cycle and every 6 hours, in messages of at most 500 tables with `complete=true` only on the final batch; an `Unimplemented` control plane is logged once at info and failed sends are logged without payloads and retried on the next cycle.

`controld` authenticates the stream with the same client certificate identity, revocation and unregistered-legacy checks as every other RPC, verifies the claimed `instance_id` on every batch, caps a snapshot at 50,000 tables and 2,000,000 columns, and accumulates it in memory. Only a clean stream ending with a `complete` final batch transactionally replaces the rows for that instance+database in `inventory_tables` (instance, database, schema, table, updated_at; migration 0011) and `inventory_columns` (the same key plus column name, ordinal, data type, nullable, computed flag and native classification fields); an aborted or invalid stream leaves the previous snapshot untouched.

Inventory read endpoints (viewer allowed): `GET /api/inventories/databases` returns each stored database snapshot with its table/column counts and `updated_at`, sorted by instance and database; `GET /api/inventories/tables?instance_id=&database_name=` returns the tables and columns ordered by schema, table and ordinal, each with its `followed` entry (or `null`). Both require `instance_id`/`database_name` where applicable and answer 400 when missing.

**Followed tables.** `followed_tables` (migration 0012) stores one row per instance, database, schema and table with the selected actions as an uppercase sorted CSV subset of SELECT, INSERT, UPDATE, DELETE, a trimmed platform label of at most 64 runes (default empty) and created/updated timestamps. `GET/POST/DELETE /api/followed-tables` list (viewer), upsert (admin; strict JSON, table must exist in the stored inventory else 404 `table not found in inventory`) and delete (admin; 404 when absent) followed tables. `GET /api/followed-tables/script?instance_id=&database_name=` is admin only and returns a deterministic `text/plain` T-SQL script that idempotently creates or updates the `sqlaudit_tables` DATABASE AUDIT SPECIFICATION in that database, adding each followed table's actions (`ADD (… ON [schema].[table] BY public)`) against the `SqlAuditPlatform` server audit; it answers 404 `no followed tables` when none are followed. `GET /api/events` accepts an optional `object` parameter for an exact case-insensitive `object_name` match combined with the existing filters. The UI follows in later tasks.
