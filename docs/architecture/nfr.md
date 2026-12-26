---
title: Non-functional requirements
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - control-plane/cmd/controld/*.go
  - control-plane/internal/config/*.go
  - control-plane/internal/api/*.go
  - control-plane/internal/auth/*.go
  - control-plane/internal/backup/*.go
  - control-plane/internal/ca/*.go
  - control-plane/internal/ingest/*.go
  - control-plane/internal/store/*.go
  - agent/crates/agent-core/src/*.rs
  - agent/crates/agent-bin/src/*.rs
verified: 1769dc3
status: current
---

# Non-functional requirements

Only values the code or configuration fixes are listed. Every row is a default, a hard limit
or a timeout observed in the named source; nothing here is a service-level objective. Values
without a source stay `TBD (owner: ...)` and are repeated under Open questions.

## Limits, defaults and timeouts

| Area | Value | Kind | Enforced at | Source |
|---|---|---|---|---|
| gRPC receive message | 4 MiB | hard limit | `grpc.MaxRecvMsgSize` | `control-plane/cmd/controld/server.go:67` |
| Agent report batch | at most 4 MiB encoded, always at least one event | hard limit | `fit_batch` before `ReportEvents` | `agent/crates/agent-core/src/client.rs:42` |
| Events per store transaction | 500 | batching | `eventBatchSize` | `control-plane/internal/ingest/ingest.go:33` |
| Agent config refresh | 60 s | default pushed to agents | `configRefreshSeconds` | `control-plane/internal/ingest/ingest.go:42` |
| Agent liveness touch | 30 s | throttle | `touchInterval` | `control-plane/internal/ingest/ingest.go:45` |
| Agent online window | 2 min since last seen | definition | `agentOnlineWindow` | `control-plane/internal/api/handler.go:70` |
| Agent heartbeat | 30 s | interval | `HEARTBEAT_INTERVAL` | `agent/crates/agent-core/src/client.rs:38` |
| Agent connect timeouts | 5 s connect, 3 s address connect, 30 s request | timeout | `CONNECT_TIMEOUT`, `ADDRESS_CONNECT_TIMEOUT`, `REQUEST_TIMEOUT` | `agent/crates/agent-core/src/client.rs:33` |
| gRPC keepalive | idle 15 min, ping 2 min, timeout 20 s, enforcement min 20 s | server policy | `grpcKeepaliveParams`, `grpcKeepaliveEnforcement` | `control-plane/cmd/controld/server.go:55` |
| HTTP timeouts | header 10 s, read 60 s, idle 120 s | timeout | `defaultHTTPTimeouts` | `control-plane/cmd/controld/server.go:19` |
| HTTP header cap | 64 KiB | hard limit | `maxHeaderBytes` | `control-plane/cmd/controld/server.go:26` |
| Shutdown grace | 15 s | timeout | `shutdownTimeout` | `control-plane/cmd/controld/server.go:48` |
| JSON request body | 64 KiB | hard limit | `maxCreateBodyBytes` | `control-plane/internal/api/factory.go:23` |
| Agent disk buffer | 64 MiB default, bounded on disk | default cap | `DEFAULT_BUFFER_MAX_BYTES`; `DiskBuffer` | `agent/crates/agent-bin/src/config.rs:17`; `agent/crates/agent-core/src/buffer.rs` |
| Audit poll interval | 5 s | default | `DEFAULT_POLL_SECONDS` | `agent/crates/agent-bin/src/config.rs:18` |
| SQL Server port | 1433 | default | `DEFAULT_SQL_PORT` | `agent/crates/agent-bin/src/config.rs:20` |
| Captured statement | 4096 UTF-8 bytes plus `" [truncated]"` when cut | hard limit | `STATEMENT_MAX_BYTES`, `truncate_statement` | `agent/crates/agent-core/src/sqlserver_map.rs:37` |
| Inventory refresh | 6 h | interval | `INVENTORY_INTERVAL` | `agent/crates/agent-core/src/sqlserver_inventory.rs:16` |
| Inventory message | 500 tables | batch size | `INVENTORY_BATCH_TABLES` | `agent/crates/agent-core/src/sqlserver_inventory.rs:18` |
| Inventory read timeout | 30 s | timeout | `INVENTORY_TIMEOUT` | `agent/crates/agent-core/src/sqlserver_inventory.rs:22` |
| Inventory snapshot caps | 50 000 tables, 2 000 000 columns | hard limit | `maxInventoryTables`, `maxInventoryColumns` | `control-plane/internal/ingest/ingest.go:37` |
| Event page | 50 default, 500 maximum | limit | `DefaultEventLimit`, `MaxEventLimit` | `control-plane/internal/store/query.go:43` |
| Grouped event children | at most 100 returned per group; `children_total` keeps the real count | limit | `MaxGroupChildren` | `control-plane/internal/store/event_groups.go` |
| Grouped event scan window | 5000 minimum, 20000 maximum matching events per page: `min(max(5000, (offset+limit)*4), 20000)`, newest first with `LIMIT cap+1` to detect truncation | query bound | `MinGroupScanEvents`, `MaxGroupScanEvents`, `groupScanCap` | `control-plane/internal/store/event_groups.go` |
| Detail statement parts | at most 64 parts and 256 KiB joined SQL | hard limit | `MaxStatementParts`, `MaxJoinedStatementBytes` | `control-plane/internal/store/event_parts.go` |
| Grouped batch/access context | per instance/database: batches in the window range newest first plus up to 24 h lookahead nearest first; each phase at most `max(2000, 2 * window events)` rows capped at 20000; 5000 candidate access rows per instance/database window for detail | query bound | `batchLoadLimitFor`, `batchLinkLookahead`, `loadBatchEventsFor`, `linkedAccessEventsForTargets` | `control-plane/internal/store/link.go` |
| Desktop audit read timeout | 20 s for flat/grouped audit event reads and snapshot events (other desktop calls keep their own timeouts) | timeout | `AUDIT_READ_TIMEOUT` | `desktop/src/api.rs:25` |
| Event retention | 90 days default; `0` keeps forever; checked every 1 h; 5000 rows per delete | default and batching | `retentionDaysDefault`, `retentionIntervalDefault`, `retentionBatchSize` | `control-plane/internal/config/config.go:127`; `control-plane/cmd/controld/retention.go:13` |
| Expired session purge | 10 min | interval | `sessionPurgeInterval` | `control-plane/cmd/controld/sessions.go:11` |
| Directory session lifetime | 8 h default, 1 h to 720 h accepted | default and limit | `defaultSessionHours`, `maxSessionHours` | `control-plane/internal/api/login.go:17`; `control-plane/internal/api/ldap_settings.go:16` |
| Backup size | no fixed size limit; bounded by available disk space, built on disk in 1 MiB chunks | disk bound | streaming build in private staging directory | `control-plane/internal/api/storage.go`; `control-plane/internal/backup/stream.go:15` |
| Backup passphrase | 12 to 1024 characters | limit | `MinPassphraseLen`, `MaxPassphraseLen` | `control-plane/internal/backup/crypt.go` |
| Backup KDF | argon2id, t=3, m=64 MiB, p=4 | cost | `defaultTime`, `defaultMemKiB`, `defaultThreads` | `control-plane/internal/backup/crypt.go` |
| Restore KDF acceptance | t up to 4, m up to 256 MiB, p up to 8 | hard limit | decrypt bounds | `control-plane/internal/backup/crypt.go` |
| Backup staging cleanup | directories older than 1 h | cleanup | `backupStagingMaxAge` | `control-plane/internal/api/storage.go:263` |
| SQLite connection | busy timeout 15 s, WAL, `synchronous=NORMAL`, foreign keys on | pragmas | `store.Open` DSN | `control-plane/internal/store/store.go:60` |
| Agent client certificate | 90 days | lifetime | `clientLeafLifetime` | `control-plane/internal/ca/ca.go:54` |
| Server certificate | 1 year | lifetime | `serverLeafLifetime` | `control-plane/internal/ca/ca.go:58` |
| CA root certificate | 10 years | lifetime | root template | `control-plane/internal/ca/ca.go:121` |
| Server certificate check | every 24 h, renew within 30 days | interval and window | `serverCertCheckInterval`, `serverRenewWindow` | `control-plane/cmd/controld/servertls.go:18`; `control-plane/internal/ca/servercerts.go:21` |
| Agent certificate renewal | check every 24 h plus up to 1 h jitter, renew within 30 days, 30 s RPC timeout | interval and window | `RENEWAL_CHECK_INTERVAL`, `RENEWAL_CHECK_JITTER`, `RENEWAL_WINDOW`, `RENEWAL_TIMEOUT` | `agent/crates/agent-core/src/renewal.rs:21` |
| LDAP operations | 10 s | timeout | `ldapTimeout` | `control-plane/internal/auth/ldap.go:19` |
| Failed-login floor | 750 ms | timing floor | `defaultLoginFailureDelay` | `control-plane/internal/api/handler.go:89` |
| Login throttle | 5 failures per user, 20 per IP; lock 5 min doubling to 30 min; 50 000 tracked keys | limit | `ThrottleUserMaxFailures`, `ThrottleIPMaxFailures`, `throttleBaseLock`, `throttleMaxLock`, `throttleMaxEntries` | `control-plane/internal/auth/throttle.go:8` |
| Admin token | at least 32 characters; 32 random bytes generated | limit | `AdminTokenMinLen`, `adminTokenBytes` | `control-plane/internal/config/admintoken.go:17` |
| Alarm rule evaluation | 30 s | default interval | `rulesDefault` | `control-plane/internal/config/config.go:118` |
| SMTP defaults | port 587, `starttls`, from = user | default | SMTP validation | `control-plane/internal/config/config.go:211` |

## Not established

| Area | Target | Owner |
|---|---|---|
| Availability SLO | TBD | TBD (owner: operations) |
| Latency p95 of API endpoints | TBD | TBD (owner: platform team) |
| Throughput and scale limits (agents, events per day) | TBD | TBD (owner: platform team) |
| Backup RPO / RTO | TBD | TBD (owner: operations) |
| CPU and memory footprint | TBD | TBD (owner: platform team) |
| Supported operating systems and versions | TBD | TBD (owner: platform team) |
| Log retention and rotation | TBD | TBD (owner: operations) |

## Open questions

- What CPU and memory budget must `controld` and the agent stay within? No measurement or
  target exists in the repository.
- What availability SLO applies? Nothing in the code or config states one; the service
  manager only restarts a crashed process (`control-plane/internal/svc/platform_windows.go`).
- What latency target applies to `/api` reads? No benchmark or target exists in the
  repository.
- How many agents and events per day must one `controld` handle? `odd/tasks/sql-audit-platform.md`
  states a design target of 20–200 servers, but no code or config enforces or measures it.
- What RPO/RTO do backups promise? The backup is a point-in-time `VACUUM INTO` snapshot
  (`control-plane/internal/api/storage.go`), but no schedule or target is defined.
- What are the supported OS versions, and is the GPUI desktop console supported on every
  server OS? The build uses `#[cfg(windows)]`/`#[cfg(unix)]` branches, but no support matrix
  is recorded.
- Who confirms the 90-day retention default and the log rotation policy? The retention
  default is a product default (`control-plane/internal/config/config.go:127`), not a
  compliance decision.
