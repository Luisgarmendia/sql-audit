---
title: Glossary
owner: TBD
sources:
  - docs/features/audit-ingestion/README.md
  - docs/features/audit-log/README.md
  - docs/features/alarms/README.md
  - docs/features/instances-and-certificates/README.md
  - docs/features/inventory-tracking/README.md
  - docs/features/storage-and-retention/README.md
  - docs/security/auth.md
  - docs/operations/config.md
  - docs/architecture/deployment.md
  - proto/audit/v1/audit.proto
  - agent/crates/agent-core/src/sqlserver_map.rs
verified: 36208cc
status: current
---

# Glossary

The domain terms used by the SQL Audit Platform documentation and code, grouped
by first letter. Each entry gives the meaning in one to three lines and, where a
document owns the detail, a link to it. Names of flags, environment variables,
routes, tables and messages are reproduced exactly as the code declares them.

## A

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Admin token** | Break-glass bearer token for the HTTP API. It is resolved from `CONTROLD_ADMIN_TOKEN`, else from the file at `--admin-token-file` (default `<data-dir>/admin.token`), else generated and written on first run. It authenticates as principal `admin`, method `admin_token`, and never expires ([Authentication and authorization](security/auth.md)). | A session token, which is created by directory login and expires. | `control-plane/internal/config/admintoken.go:AdminToken` |
| **Agent** | The Rust program (`agent-bin` over `agent-core`) installed on a SQL Server host. It is the only SQL Server reader: it collects audit rows, normalizes and buffers them, and reports them to `controld` over mTLS gRPC ([Audit ingestion](features/audit-ingestion/README.md)). | `controld`, the server side. | `agent/crates/agent-bin/src/main.rs`, `agent/crates/agent-core` |
| **Agent bundle** | ZIP downloaded from `GET /api/instances/{id}/agent-bundle`; it carries the agent binary, `agent.conf`, `client.crt`, `client.key`, `ca.crt`, `setup-sql-audit.sql` and a README ([Instances and certificates](features/instances-and-certificates/README.md)). | The installer, a self-contained executable rather than a ZIP of files. | `control-plane/internal/factory/prepare.go:PrepareAgent` |
| **Alarm filter** | The matching part of an alarm rule, decoded, validated and compiled into SQL conditions over stored audit events ([Alarms](features/alarms/README.md)). | An exclusion rule, which keeps events out of the log instead of selecting them. | `control-plane/internal/store/alarm_filter.go` |
| **Alarm incident** | One incident per alarm rule and group, opened when the group reaches the threshold in the window, refreshed while it keeps breaching and resolved after a quiet window ([Alarms states](features/alarms/states.md)). | An alarm rule, which is the definition; an incident is one occurrence. | `control-plane/internal/store/alarms.go`, `control-plane/internal/rules/engine.go:evaluateRule` |
| **Alarm rule** | A filter plus `group_by`, threshold, sliding window and notification action (`log`, `webhook`, `email` or `slack`), evaluated every `--rules-interval` (default `30s`) ([Alarms](features/alarms/README.md)). | An alarm incident. | `AlarmRule`, `control-plane/internal/store/alarms.go:49` |
| **Audit action** | The normalized action name of an audit event, for example `SELECT`, `LOGIN_FAILED` or `CREATE_TABLE`, mapped from SQL Server `action_id` and `class_type`; an unmapped id keeps the raw id and a missing one becomes `UNKNOWN` ([Audit ingestion data](features/audit-ingestion/data.md)). | Audit category, the broader class. | `agent/crates/agent-core/src/sqlserver_map.rs:action_names` |
| **Audit category** | The normalized class of an audit event: `login`, `ddl`, `dml`, `permission` or `admin`. The agent's `CATEGORIES` setting selects which SQL Server rows it reads ([Audit ingestion data](features/audit-ingestion/data.md)). | Audit action, the specific operation. | `proto/audit/v1/audit.proto:Category`, `agent/crates/agent-core/src/sqlserver_map.rs` |
| **Audit event** | The canonical, engine-independent `audit.v1.AuditEvent`: one normalized SQL Server Audit row with id, source time, instance, database, category, action, principal, statement and more, stored in `audit_events` ([gRPC audit API](api/grpc-audit.md)). | A raw SQL Server audit file row, which is the input. | `proto/audit/v1/audit.proto:AuditEvent`, `control-plane/internal/store/store.go:InsertBatch` |
| **Audit log** | The read side of the audit trail: listing, searching, filtering and paginating `audit_events`, the per-instance and per-database views, and the exclusion rules ([Audit log](features/audit-log/README.md)). | The audit trail as a whole, which also includes ingestion. | `control-plane/internal/store/query.go`, `control-plane/internal/store/exclusions.go` |

## B

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Backup** | Encrypted `.sqlbackup` archive of the control-plane database, the CA and the master key, created by `POST /api/backup` with argon2id key derivation and AES-256-GCM, and restored with `controld restore-backup` ([Backup and restore](operations/runbooks/backup-and-restore.md)). | A database file copy; the archive is encrypted and carries the CA and master key too. | `control-plane/internal/backup/crypt.go:Encrypt`, `control-plane/cmd/controld/restore.go:restoreBackupCommand` |
| **Buffer** | The agent's durable FIFO of unreported events (`DiskBuffer`/`AsyncBuffer`): fsynced appends, atomic ack, torn-tail recovery and backpressure. `BUFFER_PATH` defaults to `audit-buffer.dat` ([Audit ingestion](features/audit-ingestion/README.md)). | The cursor, which records how far the source was read. | `agent/crates/agent-core/src/buffer.rs` |

## C

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Certificate** | An X.509 credential issued by the internal CA: agent client certificates are ECDSA P-256, valid 90 days with identity = instance id; the `controld` server certificate is valid one year ([Instances and certificates](features/instances-and-certificates/README.md)). | The master key, which protects the CA private key. | `control-plane/internal/ca/ca.go:IssueClientCert`, `control-plane/internal/ca/servercerts.go` |
| **Certificate authority (CA)** | The control plane's internal CA that signs agent and server certificates and keeps the registry of issued serials; its private key is protected by the master key ([Threat model](security/threat-model.md)). | A public CA. | `control-plane/internal/ca` |
| **Control plane** | The server side of the platform: the `controld` daemon with its embedded SQLite store, HTTP API, web UI and internal CA. Agents report to it and operators query it ([C4 context](architecture/c4-context.md)). | The agent, which runs on the database host. | `control-plane/` |
| **controld** | The Go daemon of the control plane. It serves the agent-facing mTLS gRPC ingest service, the HTTP API and the embedded web UI, and owns the SQLite database, the CA and the master key ([Deployment](architecture/deployment.md)). | The agent binary. | `control-plane/cmd/controld/main.go` |
| **Cursor** | The agent's persisted read position in the SQL Server audit files (event time, file name, offset, sequence number) plus a per-instance sequence counter, stored next to the buffer as `<buffer>.cursor` ([Audit ingestion](features/audit-ingestion/README.md)). | The buffer, which holds events not yet acknowledged. | `agent/crates/agent-core/src/sqlserver_cursor.rs` |

## D

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Data directory** | `--data-dir` / `CONTROLD_DATA_DIR`; it holds the CA, certificates, master key and admin token, and the database for the service. It defaults to `controld-data`, or the platform service directory ([Configuration](operations/config.md)). | The database path `--db-path`, which can point elsewhere in a foreground run. | `control-plane/internal/config/config.go:load`, `control-plane/internal/svc/plan.go:DefaultDataDir` |
| **Database** | Two senses, both used: a SQL Server database whose audit events and inventory the platform records, and the control plane's embedded SQLite database (`controld.db`). The context decides ([Audit log data](features/audit-log/data.md), [Storage and retention data](features/storage-and-retention/data.md)). | - | `control-plane/internal/store/store.go:Open`, `agent/crates/agent-core/src/sqlserver_inventory.rs` |
| **Database audit specification** | The SQL Server object bound to the `SqlAuditPlatform` server audit; the instance's generated `server-spec` script creates it for the configured categories (followed tables and procedures are bookmarks over the server audit, not per-table specifications) ([Inventory tracking](features/inventory-tracking/README.md)). | The server audit, which is the server-level object. | `control-plane/internal/factory/scripts.go:GenerateScript` |

## E

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Exclusion rule** | A stored rule in `exclusion_rules` (with an `enabled` flag) that the agent fetches over `FetchConfig` and compiles to `NOT (...)` predicates, so matching SQL Server rows are never reported. Writes are admin-only ([Audit log](features/audit-log/README.md)). | An alarm filter, which selects events for alerting. | `control-plane/internal/store/exclusions.go`, `agent/crates/agent-core/src/exclusions.rs` |

## F

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Followed table** | A SQL Server table or stored procedure registered as an audit bookmark in `followed_tables` with kind `table` or `procedure`, an optional label and a derived coverage status (`pending`/`covered`), event count and last event time; `actions` is only a legacy column kept for compatibility ([Inventory tracking](features/inventory-tracking/README.md)). | An inventory table, which is only a catalogue snapshot. | `control-plane/internal/store/followed.go:UpsertFollowedTable` |

## H

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Heartbeat** | The agent RPC every 30 s that keeps its session and liveness current (`last_seen_at`); the dashboard derives online state from that timestamp ([Audit ingestion](features/audit-ingestion/README.md)). | The certificate renewal, which is separate. | `agent/crates/agent-core/src/client.rs:HEARTBEAT_INTERVAL`, `control-plane/internal/api/handler.go:isAgentOnline` |
| **Host installer** | The Windows setup executable `sqlaudit-platform-setup-<version>.exe` (setup stub plus payload) built by `make host-installer`; it installs `controld` as the `SqlAuditPlatformControl` service and drops the desktop console and agent binaries ([Deployment](architecture/deployment.md)). | The agent installer. | `control-plane/internal/packhost/packhost.go:Assemble`, `desktop/src/bin/platform_setup` |

## I

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Installer (agent installer)** | The per-OS, self-contained agent package from `GET /api/instances/{id}/agent-installer`: a Windows setup stub with a ZIP and trailer, or a Linux self-extracting `.run`; it runs `agent-bin install` ([Instances and certificates](features/instances-and-certificates/README.md)). | The bundle, which is a plain ZIP of files. | `control-plane/internal/factory/installer.go:PrepareInstaller` |
| **Instance** | The control plane's record of one SQL Server instance (an `instances` row): id, name, host, port, audit path, categories and SQL authentication. Its id is the agent's certificate identity and `INSTANCE_ID` ([Instances and certificates](features/instances-and-certificates/README.md)). | A SQL Server instance as the database engine itself; the record describes one. | `control-plane/internal/factory/register.go:Register`, `control-plane/internal/store/instances.go` |
| **Inventory** | The SQL Server catalog snapshot per database (tables, columns and native classifications) that the agent streams every 6 hours and `controld` stores in `inventory_tables`/`inventory_columns`, replacing a database's snapshot atomically ([Inventory tracking](features/inventory-tracking/README.md)). | A followed table, which is an operator choice on top of the inventory. | `agent/crates/agent-core/src/sqlserver_inventory.rs:read_all_inventories`, `control-plane/internal/store/inventory.go:ReplaceInventory` |

## M

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Master key** | The 32-byte key (`CONTROLD_MASTER_KEY`, or generated into the data directory) that protects the CA private key and stored secrets with AES-256-GCM; on Windows the generated file is DPAPI-protected as `master.key.dpapi`, elsewhere `master.key` ([Data classification](security/data-classification.md)). | The admin token, which is an API credential. | `control-plane/internal/config/masterkey.go:MasterKey`, `control-plane/internal/store/seal.go:SealSecret` |
| **Migration** | A versioned SQL file under `control-plane/internal/store/migrations`, applied once in its own transaction and recorded in `schema_migrations`; the runner has no down path ([Storage and retention data](features/storage-and-retention/data.md)). | A backup restore, which replaces data rather than evolving the schema. | `control-plane/internal/store/migrate.go:migrate` |
| **Mutual TLS (mTLS)** | The agent-facing transport contract: the server presents its CA-issued certificate and requires a verified client certificate, with TLS 1.3 and no plaintext mode for agents ([Authentication and authorization](security/auth.md)). | HTTP bearer-token authentication, used by operators. | `control-plane/internal/ingest/tls.go:ServerTLS`, `agent/crates/agent-core/src/client.rs:open_channel` |

## N

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Notifier** | The delivery channel of an alarm rule: `log`, `webhook`, `email` or `slack`; the email notifier reads the live SMTP settings ([Alarms](features/alarms/README.md)). | A notification action stored on the rule, which names one of these channels. | `control-plane/internal/rules/notify.go` |

## R

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Renewal** | Agent certificate renewal from a key and CSR generated locally, triggered when 30 days or less remain; the server requires the CSR CN to equal the authenticated identity and records at most one renewal per identity per 24 hours ([Instances and certificates](features/instances-and-certificates/README.md)). | Re-issuing on registration, which also mints a certificate. | `agent/crates/agent-core/src/renewal.rs:RENEWAL_WINDOW`, `control-plane/internal/ingest/renewal.go:RenewCertificate` |
| **Retention** | The scheduled deletion of audit events older than `--retention-days` (default 90; `0` keeps them forever) every `--retention-interval` (default `1h`) ([Storage and retention](features/storage-and-retention/README.md)). | Backup, which preserves a copy instead of deleting. | `control-plane/cmd/controld/retention.go:runRetentionLoop`, `control-plane/internal/store/storage.go:DeleteEventsBefore` |
| **Revocation** | Marking an instance's certificates revoked; ingest then rejects the agent with `PermissionDenied` `client certificate revoked`, before every RPC and every `ReportEvents` batch ([Revoke an agent](operations/runbooks/revoke-an-agent.md)). | Renewal, which never clears a revocation. | `control-plane/internal/store/certificates.go:RevokeInstance`, `control-plane/internal/ingest/tls.go:checkCert` |
| **Role** | The operator's authorization level: `admin` or `viewer` (the only two). Admin passes every route; viewer passes only where the route policy allows ([Authentication and authorization](security/auth.md)). | A SQL Server database role or a directory group; groups map to these two roles. | `control-plane/internal/auth/auth.go:RoleAdmin`, `RoleViewer` |

## S

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **Server audit** | The SQL Server server-level audit object `SqlAuditPlatform` created by the generated server-audit script; its audit files are what the agent reads through `sys.fn_get_audit_file` ([Inventory tracking](features/inventory-tracking/README.md)). | A database audit specification, which is bound to it. | `control-plane/internal/factory/scripts.go:GenerateScript` (`auditName`) |
| **Session** | An operator login session: a random bearer token returned to the client at login and stored in `auth_sessions` only as its SHA-256, with a role and `expires_at` ([Access control](features/access-control/README.md)). | The admin token, which has no expiry. | `control-plane/internal/store/sessions.go`, `control-plane/internal/auth/auth.go:HashToken` |
| **Sensitivity classification** | SQL Server's native column classification (`sys.sensitivity_classifications`, `class = 1`) read into the inventory; the audit log's `label` filter matches it as well as a followed table's label ([Inventory tracking](features/inventory-tracking/README.md)). | A followed table's operator label. | `agent/crates/agent-core/src/sqlserver_inventory.rs:classifications_sql`, `control-plane/internal/store/query.go:EventFilter` |

## W

| Term | Meaning | Not to be confused with | In code |
|---|---|---|---|
| **WAL** | SQLite write-ahead log mode, used by the control-plane database: the `<db>-wal` file plus the transient `-shm` file while it is open; checkpoints run on close and during retention ([Storage and retention](features/storage-and-retention/README.md)). | The agent's on-disk buffer. | `control-plane/internal/store/store.go:60`, `control-plane/internal/store/storage.go:StorageStats` |
