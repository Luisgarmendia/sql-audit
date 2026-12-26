---
title: gRPC audit API (AuditService)
owner: TBD
sources:
  - proto/audit/v1/**
verified: 9f718a2
status: current
---

# gRPC audit API (`audit.v1.AuditService`)

The Rust agent and the Go control plane share one contract: `audit.v1.AuditService`, declared in [`proto/audit/v1/audit.proto`](../../proto/audit/v1/audit.proto) (audit.proto:147). This page documents that contract.

It is written by hand from the proto, not generated: no tool emits it today. It stays true through its front matter: `sources: proto/audit/v1/**` and `verified` make `docs-check` report this document as stale as soon as a file under `proto/audit/v1/` changes after the verified commit. A proto change is therefore fixed by re-reading the proto and updating the affected tables, never by editing generated output.

## Service

| Property | Value |
|---|---|
| Proto package | `audit.v1` (audit.proto:4) |
| Service | `AuditService`, the only service in the file (audit.proto:147) |
| Go package option | `github.com/sqlaudit/control-plane/internal/pb/audit/v1;auditv1` (audit.proto:8) |
| Server implementation | `control-plane/internal/ingest.Server` (control-plane/internal/ingest/ingest.go:47) |
| Server registration | `pb.RegisterAuditServiceServer` in `control-plane/cmd/controld/main.go:279` |
| Client implementation | `AuditServiceClient` in `agent/crates/agent-core/src/client.rs:8` |

### Transport and identity

Every RPC runs over mutual TLS in production: the server presents its own certificate and requires a verified client certificate (control-plane/internal/ingest/tls.go:22-41), with TLS 1.3 as the minimum version (control-plane/internal/ingest/tls.go:39). The agent channel is mTLS-only and refuses an endpoint that is not `https://` (agent/crates/agent-core/src/client.rs:1-5, 258-263, 696-698). Plaintext exists only behind the explicit development switch `ingest.AllowInsecure()` (control-plane/internal/ingest/ingest.go:72-75, control-plane/cmd/controld/main.go:255-257).

The identity of every request is the client certificate's identity, extracted by `ca.ClientIdentity` (control-plane/internal/ingest/tls.go:68-73). A request that claims an `instance_id` different from that identity is refused with `PermissionDenied` and the message `instance id does not match client certificate identity` (control-plane/internal/ingest/tls.go:131-136, control-plane/internal/ingest/ingest.go:106-109). In insecure mode there is no identity and any claim is accepted (control-plane/internal/ingest/tls.go:59-63, 131-136).

Errors shared by every RPC, before the handler runs:

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `Unauthenticated` | `client certificate required` | No TLS, or no verified chain, and insecure mode is off. | control-plane/internal/ingest/tls.go:59-67 |
| `Unauthenticated` | `invalid client certificate identity` | The verified certificate has no usable identity. | control-plane/internal/ingest/tls.go:68-73 |
| `PermissionDenied` | `client certificate revoked` | The certificate serial, or the identity, is revoked. | control-plane/internal/ingest/tls.go:92-97 |
| `Internal` | `certificate status check failed` | The revocation lookup failed. | control-plane/internal/ingest/tls.go:87-91 |
| `PermissionDenied` | `instance id does not match client certificate identity` | The claimed `instance_id` differs from the certificate identity. | control-plane/internal/ingest/tls.go:131-136; control-plane/internal/ingest/ingest.go:106-109 |

The server accepts messages up to 4 MiB (control-plane/cmd/controld/server.go:66-74), and the agent keeps a whole `ReportEvents` batch under the same 4 MiB budget (agent/crates/agent-core/src/client.rs:40-42, 739-740).

## Methods

| RPC | Request | Response | Direction | Server |
|---|---|---|---|---|
| `ReportEvents` | `stream AuditEvent` | `ReportSummary` | client-streaming | control-plane/internal/ingest/ingest.go:155 |
| `ReportInventory` | `stream InventoryBatch` | `ReportInventorySummary` | client-streaming | control-plane/internal/ingest/ingest.go:251 |
| `ReportBaseline` | `stream BaselineBatch` | `BaselineSummary` | client-streaming | control-plane ingest handler (T2); older control planes answer `Unimplemented` |
| `FetchConfig` | `FetchConfigRequest` | `AuditConfig` | unary | control-plane/internal/ingest/ingest.go:361 |
| `Heartbeat` | `HeartbeatRequest` | `HeartbeatResponse` | unary | control-plane/internal/ingest/ingest.go:400 |
| `RenewCertificate` | `RenewCertificateRequest` | `RenewCertificateResponse` | unary | control-plane/internal/ingest/renewal.go:42 |
| `GetAgentUpdateInfo` | `GetAgentUpdateInfoRequest` | `GetAgentUpdateInfoResponse` | unary | control-plane/internal/ingest/update.go:48 |
| `DownloadAgentUpdate` | `DownloadAgentUpdateRequest` | `stream DownloadAgentUpdateResponse` | server-streaming | control-plane/internal/ingest/update.go:72 |

### `ReportEvents`

```proto
rpc ReportEvents(stream AuditEvent) returns (ReportSummary);   // audit.proto:150
```

**Direction:** client-streaming. The agent streams `AuditEvent` messages and receives one `ReportSummary` when it half-closes the stream (audit.proto:150; send at control-plane/internal/ingest/ingest.go:244).

**Purpose:** persist the agent's buffered audit events and acknowledge them. The server implements it at control-plane/internal/ingest/ingest.go:155.

```mermaid
sequenceDiagram
    participant A as Agent Reporter
    participant S as ingest.Server
    A->>S: mTLS channel, ReportEvents stream
    loop transactions of at most 500 events
        A->>S: AuditEvent
    end
    S-->>A: ReportSummary {accepted, rejected}
```

**Behaviour**

- Events are stored in transactions of at most 500 events (`eventBatchSize`, control-plane/internal/ingest/ingest.go:33); a batch is flushed when full and once more at end of stream (control-plane/internal/ingest/ingest.go:228-236).
- `received_at` is stamped by the control plane with its own clock; the value in `AuditEvent.received_at` is not used (control-plane/internal/ingest/ingest.go:128, 134-136).
- An event is invalid, and counted as rejected, when `id`, `instance_id` or `action` is empty, `occurred_at` is absent, or `engine`/`category` is unspecified or unknown (control-plane/internal/ingest/ingest.go:128-133).
- An event whose `instance_id` is empty or differs from the certificate identity is rejected individually: it is skipped, counted in `ReportSummary.rejected`, and the rest of the stream is stored (control-plane/internal/ingest/ingest.go:211-220). The summary is still returned normally, so the agent advances its cursor (control-plane/internal/ingest/ingest.go:147-154).
- Re-delivered events count as accepted, not rejected; the store reports them as duplicates (control-plane/internal/ingest/ingest.go:144-145, 186-188).
- Recovered events (`recovered = true`) are deduplicated by the per-instance multiset of source key against existing rows; only occurrences beyond the stored count are inserted, with `recovered = 1` (migration `0046_event_recovery.sql`, control-plane/internal/store/store.go:235).
- The server re-checks certificate revocation before each batch is stored, so a stream that outlives its certificate stops at its next flush (control-plane/internal/ingest/ingest.go:174-180; control-plane/internal/ingest/tls.go:81-85).
- The agent sends one batch per call, capped by `batch_size` and by the 4 MiB budget (`fit_batch`), and requires `accepted + rejected` to equal the number sent; otherwise nothing is acknowledged (agent/crates/agent-core/src/client.rs:731-758). Rejected events are acknowledged and dropped from the buffer too (agent/crates/agent-core/src/client.rs:751-759).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `Internal` | `store event failed` | The store transaction failed. | control-plane/internal/ingest/ingest.go:181-185 |
| `Internal` | `record agent liveness failed` | Refreshing the agent's last-seen time failed after accepted events. | control-plane/internal/ingest/ingest.go:190-197 |

### `ReportInventory`

```proto
rpc ReportInventory(stream InventoryBatch) returns (ReportInventorySummary);   // audit.proto:153
```

**Direction:** client-streaming. The agent streams inventory chunks and receives one summary (audit.proto:153; send at control-plane/internal/ingest/ingest.go:356).

**Purpose:** accumulate one database's table inventory and replace the stored snapshot for that instance and database in a single transaction, only when the final batch says `complete` (control-plane/internal/ingest/ingest.go:247-250, 350-353).

**Behaviour**

- `instance_id` and `database_name` are required and must not change during the stream (control-plane/internal/ingest/ingest.go:278-296).
- No batch may follow one with `complete = true` (control-plane/internal/ingest/ingest.go:298-300), and a stream that ends without it is rejected (control-plane/internal/ingest/ingest.go:343).
- A snapshot is capped at 50,000 tables and 2,000,000 columns (control-plane/internal/ingest/ingest.go:36-39); the per-snapshot limits can be overridden with `WithInventoryLimits` (control-plane/internal/ingest/ingest.go:79-88).
- Any error or incomplete stream leaves the previous snapshot untouched (control-plane/internal/ingest/ingest.go:247-250).
- The agent batches at most 500 tables per `InventoryBatch` and keeps each message under 4 MiB (agent/crates/agent-core/src/sqlserver_inventory.rs:17-21), every 6 hours (agent/crates/agent-core/src/sqlserver_inventory.rs:15-16).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `InvalidArgument` | `instance_id is required` | The first batch has an empty instance id. | control-plane/internal/ingest/ingest.go:278-280 |
| `PermissionDenied` | `instance id does not match client certificate identity` | The claimed instance id differs from the certificate identity. | control-plane/internal/ingest/ingest.go:281-283; control-plane/internal/ingest/ingest.go:106-109 |
| `PermissionDenied` | `instance id must not change within an inventory stream` | A later batch changes the instance id. | control-plane/internal/ingest/ingest.go:286-288 |
| `InvalidArgument` | `database_name is required` | A batch has an empty database name. | control-plane/internal/ingest/ingest.go:290-292 |
| `InvalidArgument` | `database_name must not change within an inventory stream` | A later batch changes the database name. | control-plane/internal/ingest/ingest.go:295-297 |
| `InvalidArgument` | `inventory batch after complete` | A batch follows the final one. | control-plane/internal/ingest/ingest.go:298-300 |
| `ResourceExhausted` | `inventory snapshot has too many tables` | The table cap was exceeded. | control-plane/internal/ingest/ingest.go:303 |
| `ResourceExhausted` | `inventory snapshot has too many columns` | The column cap was exceeded. | control-plane/internal/ingest/ingest.go:309 |
| `InvalidArgument` | `inventory stream has no batches` | The stream carried no batch. | control-plane/internal/ingest/ingest.go:340 |
| `InvalidArgument` | `inventory stream ended before the final batch` | No batch had `complete = true`. | control-plane/internal/ingest/ingest.go:343 |
| `Internal` | `store inventory failed` | The replace transaction failed. | control-plane/internal/ingest/ingest.go:350-353 |

### `ReportBaseline`

```proto
rpc ReportBaseline(stream BaselineBatch) returns (BaselineSummary);
```

**Direction:** client-streaming. The agent streams baseline batches and receives one
`BaselineSummary` when it half-closes the stream.

**Purpose:** report a read-only baseline snapshot of server and per-database
configuration, permissions, role membership, logins and database principals. The
control plane keeps the latest snapshot and diffs complete snapshots (T2).

**Behaviour**

- The agent reads at startup (after the first config/heartbeat cycle, like inventory)
  and every 6 hours (`BASELINE_INTERVAL`, `agent/crates/agent-core/src/sqlserver_baseline.rs`).
  The read uses the agent login and never changes server state.
- Any query failure aborts the whole snapshot; nothing is sent and the read is retried
  on the next cycle, so missing data is never reported as removed.
- Batches carry at most 500 items each, in deterministic group order (server sections,
  then each online database in name order). `complete = true` is set only on the final
  batch of the snapshot. An empty snapshot sends one complete `server_config` batch
  with no items.
- A snapshot is capped at 50,000 items; each key is at most 256 UTF-8 bytes and each
  value at most 1,000 UTF-8 bytes. Values and keys are never truncated: exceeding any
  cap aborts the snapshot for that cycle and is logged as a warning.
- Failures are logged and retried on the next cycle; an `Unimplemented` response from an
  older control plane is logged once at info and skipped. Baseline reporting never
  blocks event delivery or inventory reporting.

**Sections and item encodings**

Every value is compact JSON object text with the fields shown. Keys are deterministic
and unique per row within their section (and database).

| Section | `database_name` | One item per | Key | Value JSON fields |
|---|---|---|---|---|
| `server_config` | empty | `sys.configurations` row | option `name` | `value`, `value_in_use`, `is_dynamic`, `is_advanced` (numbers may be `null`) |
| `server_permissions` | empty | `sys.server_permissions` row | JSON tuple `[grantee, class, permission, major_id, minor_id]` | `grantee`, `class`, `permission`, `state`, `grantor` (`null` when absent) |
| `server_roles` | empty | `sys.server_role_members` row | JSON tuple `[role, member]` | `role`, `member` |
| `logins` | empty | `sys.server_principals` row (`type <> 'R'`) | login `name` | `name`, `type`, `disabled`, `default_database` |
| `databases` | empty | `sys.databases` row | database `name` | `name`, `state`, `trustworthy`, `db_chaining`, `auto_close`, `recovery`, `owner`, `read_only` |
| `db_permissions` | online database | `sys.database_permissions` row | JSON tuple `[grantee, class, permission, major_id, minor_id]` | `grantee`, `class`, `permission`, `state`, `grantor` (`null` when absent); optional `schema`, `object`, `column` |
| `db_roles` | online database | `sys.database_role_members` row | JSON tuple `[role, member]` | `role`, `member` |
| `db_principals` | online database | `sys.database_principals` row | principal `name` | `name`, `type`, `default_schema`, `owner`, `is_fixed_role` |

The permission key deliberately omits `state` and `grantor`, so a `GRANT`→`DENY` change is
one item change (same key, before and after values) rather than a removal plus an addition.
For `db_permissions` rows whose `class` is `OBJECT_OR_COLUMN`, the value also carries
optional `schema` and `object` when `major_id` resolves in the current database's
`sys.objects`/`sys.schemas`, and `column` when `minor_id > 0` resolves in `sys.columns`; a
missing object or column omits the optional field instead of failing the snapshot. The key
format stays unchanged.

**Method-specific errors** (control plane contract, implemented in T2)

| Code | Message | Cause |
|---|---|---|
| `InvalidArgument` | `instance_id is required` | The first batch has an empty instance id. |
| `PermissionDenied` | `instance id does not match client certificate identity` | The claimed instance id differs from the certificate identity. |
| `InvalidArgument` | invalid/unknown section, missing `database_name` for `db_*`, or batch after `complete` | The stream does not follow the contract. |
| `ResourceExhausted` | baseline snapshot has too many items | More than 50,000 items in the snapshot. |
| `ResourceExhausted` | key or value exceeds its byte limit | An item key exceeds 256 or value exceeds 1,000 UTF-8 bytes. |
| `InvalidArgument` | incomplete stream | The stream ended without a final batch with `complete = true`; the previous snapshot stays. |

### `FetchConfig`

```proto
rpc FetchConfig(FetchConfigRequest) returns (AuditConfig);   // audit.proto:155
```

**Direction:** unary request/response (audit.proto:155).

**Purpose:** tell an agent what to audit and which exclusions to apply (audit.proto:101). Implemented at control-plane/internal/ingest/ingest.go:361-388.

**Behaviour**

- The response echoes `instance_id` from the request (control-plane/internal/ingest/ingest.go:383).
- `categories` is the fixed list `CATEGORY_LOGIN`, `CATEGORY_PERMISSION`, `CATEGORY_DDL`, in that order; it is not read from per-instance configuration (control-plane/internal/ingest/ingest.go:384).
- `exclusions` is the effective set: enabled global rules plus instance rules, read from the store (control-plane/internal/ingest/ingest.go:359-360, 372-379).
- `config_refresh_seconds` is always 60 (`configRefreshSeconds`, control-plane/internal/ingest/ingest.go:42, 386). The agent clamps it: 60 s when unset or non-positive, never below 10 s (agent/crates/agent-core/src/exclusions.rs:32-47).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `InvalidArgument` | `instance_id is required` | The request has an empty instance id. | control-plane/internal/ingest/ingest.go:362-364 |
| `PermissionDenied` | `instance id does not match client certificate identity` | The claimed instance id differs from the certificate identity. | control-plane/internal/ingest/ingest.go:369-371; control-plane/internal/ingest/ingest.go:106-109 |
| `Internal` | `load exclusions failed` | Reading the effective exclusions failed. | control-plane/internal/ingest/ingest.go:373-376 |

### `Heartbeat`

```proto
rpc Heartbeat(HeartbeatRequest) returns (HeartbeatResponse);   // audit.proto:156
```

**Direction:** unary request/response (audit.proto:156).

**Purpose:** mark the agent online and record its version (control-plane/internal/ingest/ingest.go:398-400). The agent id is the certificate identity, or the instance id in insecure mode (control-plane/internal/ingest/ingest.go:390-396, 412).

**Behaviour**

- The server upserts the agent with `instance_id`, `agent_version` and the current time (control-plane/internal/ingest/ingest.go:412-413). The agent sends `crate::VERSION` as `agent_version` (agent/crates/agent-core/src/client.rs:711-720).
- `config_changed` is always `false` today (control-plane/internal/ingest/ingest.go `Heartbeat`). `apply_update_version` is the agent's operator-set update target (`POST /api/agents/{id}/update`) when the reported `agent_version` is strictly older than it (`version.StrictlyNewer`) and the target equals the version of the currently served binary, and empty otherwise (a stale stored target is never sent); a heartbeat reporting a version equal to or newer than the target clears the target (control-plane/internal/store/agents.go `ResolveAgentUpdateTarget`). The agent refreshes its config when the flag is true (agent/crates/agent-core/src/client.rs:811-817), and heartbeats every 30 s by default (agent/crates/agent-core/src/client.rs:36-38).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `InvalidArgument` | `instance_id is required` | The request has an empty instance id. | control-plane/internal/ingest/ingest.go:402-404 |
| `PermissionDenied` | `instance id does not match client certificate identity` | The claimed instance id differs from the certificate identity. | control-plane/internal/ingest/ingest.go:409-411; control-plane/internal/ingest/ingest.go:106-109 |
| `Internal` | `record heartbeat failed` | Upserting the agent or resolving its update target failed. | control-plane/internal/ingest/ingest.go:413-416 |

### `RenewCertificate`

```proto
rpc RenewCertificate(RenewCertificateRequest) returns (RenewCertificateResponse);   // audit.proto:157
```

**Direction:** unary request/response (audit.proto:157).

**Purpose:** issue a fresh client certificate for the identity of the certificate that authenticates the call (control-plane/internal/ingest/renewal.go:37-41). The agent generates a new local key and a CSR for it (agent/crates/agent-core/src/client.rs:576, 585), validates the response against that key and its identity (agent/crates/agent-core/src/client.rs:604), and installs the renewed pair (agent/crates/agent-core/src/client.rs:611).

**Behaviour**

- The identity is taken only from the presented certificate, never from the CSR; a CSR naming another identity is rejected (control-plane/internal/ingest/renewal.go:37-55).
- Renewal requires a verified client certificate even in insecure mode (control-plane/internal/ingest/renewal.go:50-54).
- The response's `not_after_unix` is computed from the issued certificate, not from request data (control-plane/internal/ingest/renewal.go:72-82, 107-119).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `Unimplemented` | `certificate renewal is not configured` | The server was built without a renewal signer. | control-plane/internal/ingest/renewal.go:43-45 |
| `Unauthenticated` | `client certificate required for certificate renewal` | No verified client certificate (for example insecure mode). | control-plane/internal/ingest/renewal.go:50-54 |
| `PermissionDenied` | `certificate renewal denied: identity revoked` | The identity is revoked. | control-plane/internal/ingest/renewal.go:58-60 |
| `ResourceExhausted` | `certificate renewal rate limit exceeded; retry later` | The renewal rate limit was hit. | control-plane/internal/ingest/renewal.go:61-63 |
| `InvalidArgument` | `invalid certificate request` | The CSR failed validation. | control-plane/internal/ingest/renewal.go:64-66 |
| `Internal` | `certificate renewal failed` | Signing, recording or parsing the issued certificate failed. | control-plane/internal/ingest/renewal.go:67-76 |

The agent logs these statuses by category and keeps its current certificate (agent/crates/agent-core/src/client.rs:643-692).

### `GetAgentUpdateInfo`

```proto
rpc GetAgentUpdateInfo(GetAgentUpdateInfoRequest) returns (GetAgentUpdateInfoResponse);   // audit.proto:184
```

**Direction:** unary request/response (audit.proto:184).

**Purpose:** describe the agent binary this control plane serves for agent self-update (audit.proto:147-159). Implemented at control-plane/internal/ingest/update.go:48.

**Behaviour**

- Uses the same agent authentication as every other RPC, over the existing mTLS channel: no new port or credential (`identify`, control-plane/internal/ingest/update.go:49-51).
- The served file is the agent binary path set with `ingest.WithAgentBinary`; `cmd/controld` resolves it from the host installation to an absolute path at startup and logs it (control-plane/cmd/controld/agent_update.go `resolveAgentBinary`).
- On success `available` is true, `version` is the version the served file itself reports when run with `--version` (bounded by a 10 s timeout, cached per file size, modification time and sha256; control-plane/internal/version/served.go), never `version.Current()`, and `sha256`/`size` are the lowercase hex digest and length of the exact bytes read, not of a directory entry (control-plane/internal/ingest/update.go `GetAgentUpdateInfo`). When the version cannot be obtained the response is `available` false with no version, and the reason is logged.
- A missing or unreadable file fails with `Unavailable` naming the path; it never returns an empty success (control-plane/internal/ingest/update.go:39-42, 59-62).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `Unavailable` | `agent binary unavailable: <path>: <cause>` | The agent binary is missing or unreadable. | control-plane/internal/ingest/update.go:39-42, 59-62 |
| `Unavailable` | `agent binary is not configured` | No agent binary path was set on the server. | control-plane/internal/ingest/update.go:36-38 |

### `DownloadAgentUpdate`

```proto
rpc DownloadAgentUpdate(DownloadAgentUpdateRequest) returns (stream DownloadAgentUpdateResponse);   // audit.proto:185
```

**Direction:** server-streaming (audit.proto:185).

**Purpose:** stream the agent binary described by `GetAgentUpdateInfo` (audit.proto:161-169). Implemented at control-plane/internal/ingest/update.go:72.

**Behaviour**

- Uses the same agent authentication as every other RPC (`identify`, control-plane/internal/ingest/update.go:73-75).
- Every chunk is at most 1 MiB (`agentUpdateChunkSize`, control-plane/internal/ingest/update.go:19, 81-90).
- Concatenating every chunk of one stream yields the exact file: no header, trailer or padding is added (control-plane/internal/ingest/update.go:83-99), so the agent can compare length and sha256 against the info response.
- A file that becomes unreadable mid-stream ends the stream with `Unavailable` naming the path; chunks already sent are not retracted (control-plane/internal/ingest/update.go:94-97).

**Method-specific errors**

| Code | Message | Cause | Evidence |
|---|---|---|---|
| `Unavailable` | `agent binary unavailable: <path>: <cause>` | The agent binary is missing or unreadable. | control-plane/internal/ingest/update.go:39-42, 94-97 |
| `Unavailable` | `agent binary is not configured` | No agent binary path was set on the server. | control-plane/internal/ingest/update.go:36-38 |

## Messages

### `AuditEvent`

The canonical, engine-independent audit event (audit.proto:29-30).

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `id` | `string` | singular | Event identifier. Required: empty is invalid. | audit.proto:31; control-plane/internal/ingest/ingest.go:131, 135 |
| 2 | `occurred_at` | `google.protobuf.Timestamp` | singular (message) | Source time in UTC. Required. | audit.proto:32-33; control-plane/internal/ingest/ingest.go:131 |
| 3 | `received_at` | `google.protobuf.Timestamp` | singular (message) | Ingest time in UTC, set by the control plane, not the agent. The server overwrites it with its own clock. | audit.proto:34-35; control-plane/internal/ingest/ingest.go:135 |
| 4 | `instance_id` | `string` | singular | Instance the event came from; must match the certificate identity (non-empty in insecure mode). | audit.proto:36; control-plane/internal/ingest/ingest.go:211-220 |
| 5 | `database_name` | `optional string` | optional | Database name. Absent means server level. | audit.proto:37-38 |
| 6 | `engine` | `Engine` | singular | Source engine. `ENGINE_UNSPECIFIED` is rejected. | audit.proto:39; control-plane/internal/ingest/ingest.go:112-116, 131-133 |
| 7 | `category` | `Category` | singular | Normalized category. `CATEGORY_UNSPECIFIED` is rejected. | audit.proto:40; control-plane/internal/ingest/ingest.go:118-123, 131-133 |
| 8 | `action` | `string` | singular | Normalized action, e.g. `LOGIN_FAILED`, `CREATE_TABLE`. Required. | audit.proto:41-42; control-plane/internal/ingest/ingest.go:131 |
| 9 | `principal` | `string` | singular | Login principal, carried to `store.Event.Principal`. | audit.proto:43; control-plane/internal/ingest/ingest.go:137 |
| 10 | `client_host` | `optional string` | optional | Client host, carried to `store.Event.ClientHost`. | audit.proto:44; control-plane/internal/ingest/ingest.go:137 |
| 11 | `object_name` | `optional string` | optional | Object name, carried to `store.Event.ObjectName`. | audit.proto:45; control-plane/internal/ingest/ingest.go:137 |
| 12 | `success` | `bool` | singular | Whether the audited action succeeded. | audit.proto:46; control-plane/internal/ingest/ingest.go:138 |
| 13 | `severity` | `string` | singular | Free-form severity, carried to `store.Event.Severity`. | audit.proto:47; control-plane/internal/ingest/ingest.go:138 |
| 14 | `session_id` | `string` | singular | Engine session id, carried to `store.Event.SessionID`. | audit.proto:48; control-plane/internal/ingest/ingest.go:138 |
| 15 | `sequence_no` | `uint64` | singular | Ordering and deduplication key within an instance. | audit.proto:49-50; control-plane/internal/ingest/ingest.go:139 |
| 16 | `raw` | `string` | singular | Original engine payload as JSON. | audit.proto:51-52; control-plane/internal/ingest/ingest.go:139 |
| 17 | `application_name` | `optional string` | optional | Client application name. | audit.proto:53-54; control-plane/internal/ingest/ingest.go:139 |
| 18 | `statement` | `optional string` | optional | Statement text captured by the engine: at most 4096 UTF-8 bytes, cut on a character boundary, with ` [truncated]` appended only when cut; absent when there was no statement. | audit.proto:55-58; agent/crates/agent-core/src/sqlserver_map.rs:35-55 |
| 19 | `recovered` | `bool` | singular | True only for events emitted by the agent's safe recovery pass (`<cursor file>.recover`); false for normal events and for old agents (wire default). Stored as `audit_events.recovered = 1`; excluded from alarm evaluation, `after_failures` and first-seen learning. | audit.proto:59-62; control-plane/internal/ingest/ingest.go:196; control-plane/internal/store/store.go:118-153 |

`optional` is proto3 explicit presence: an absent optional field and an empty string are distinguishable on the wire.

### `ReportSummary`

Acknowledges a `ReportEvents` stream (audit.proto:61-62).

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `accepted` | `uint64` | singular | Events stored plus events recognised as duplicates. | audit.proto:63; control-plane/internal/ingest/ingest.go:187, 244 |
| 2 | `rejected` | `uint64` | singular | Events not stored: invalid, identity-rejected or store-rejected. | audit.proto:64; control-plane/internal/ingest/ingest.go:189, 213, 218, 224, 244 |

The agent treats a summary as valid only when `accepted + rejected` equals the number of events it sent (agent/crates/agent-core/src/client.rs:745-749).

### Inventory messages

`InventoryBatch` is one chunk of a database table-inventory snapshot (audit.proto:67-68).

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `instance_id` | `string` | singular | Instance of the snapshot; required and constant per stream. | audit.proto:69; control-plane/internal/ingest/ingest.go:278-288 |
| 2 | `database_name` | `string` | singular | Database of the snapshot; required and constant per stream. | audit.proto:70; control-plane/internal/ingest/ingest.go:290-297 |
| 3 | `tables` | `InventoryTable` | repeated | Tables in this chunk. | audit.proto:71; control-plane/internal/ingest/ingest.go:313-332 |
| 4 | `complete` | `bool` | singular | Marks the final batch of the snapshot. | audit.proto:72; control-plane/internal/ingest/ingest.go:298-300, 343 |

`InventoryTable` is one table (audit.proto:75-76): `schema_name` (1, `string`), `table_name` (2, `string`) and `columns` (3, `repeated InventoryColumn`) (audit.proto:77-79), copied into `store.InventoryTable` (control-plane/internal/ingest/ingest.go:327-331).

`InventoryColumn` is one column with its native SQL Server classification when present, empty fields otherwise (audit.proto:82-83), copied into `store.InventoryColumn` (control-plane/internal/ingest/ingest.go:317-324):

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `name` | `string` | singular | Column name. | audit.proto:85; control-plane/internal/ingest/ingest.go:317 |
| 2 | `ordinal` | `int32` | singular | Column position. | audit.proto:86; control-plane/internal/ingest/ingest.go:318 |
| 3 | `data_type` | `string` | singular | SQL data type. | audit.proto:87; control-plane/internal/ingest/ingest.go:319 |
| 4 | `nullable` | `bool` | singular | Whether the column is nullable. | audit.proto:88; control-plane/internal/ingest/ingest.go:320 |
| 5 | `is_computed` | `bool` | singular | Whether the column is computed. | audit.proto:89; control-plane/internal/ingest/ingest.go:321 |
| 6 | `sensitivity_label` | `string` | singular | Native classification label, empty when none. | audit.proto:90; control-plane/internal/ingest/ingest.go:322 |
| 7 | `sensitivity_information_type` | `string` | singular | Native information type, empty when none. | audit.proto:91; control-plane/internal/ingest/ingest.go:323 |
| 8 | `sensitivity_rank` | `string` | singular | Native sensitivity rank, empty when none. | audit.proto:92; control-plane/internal/ingest/ingest.go:324 |

`ReportInventorySummary` acknowledges one database snapshot (audit.proto:95-96): `tables` (1, `uint64`) and `columns` (2, `uint64`) are the totals accepted for the snapshot (audit.proto:97-98; control-plane/internal/ingest/ingest.go:356).

### Baseline messages

`BaselineBatch` is one chunk of a baseline snapshot:

| # | Field | Type | Cardinality | Carries |
|---|---|---|---|---|
| 1 | `instance_id` | `string` | singular | Instance of the snapshot; required and constant per stream. |
| 2 | `section` | `string` | singular | One of `server_config`, `server_permissions`, `server_roles`, `logins`, `databases`, `db_permissions`, `db_roles`, `db_principals`. |
| 3 | `database_name` | `string` | singular | Database for `db_*` sections; empty for server-level sections. |
| 4 | `items` | `BaselineItem` | repeated | At most 500 items in one message. |
| 5 | `complete` | `bool` | singular | True only on the final batch of the complete snapshot. |

`BaselineItem` carries `key` (1, `string`: deterministic, unique per row within
section/database, at most 256 UTF-8 bytes) and `value` (2, `string`: compact JSON as
listed under `ReportBaseline`, at most 1,000 UTF-8 bytes).
`BaselineSummary` acknowledges the snapshot with `items` (1, `int64`): the number of
items accepted across all batches.

### `AuditConfig` and `ExclusionRule`

`AuditConfig` tells an agent what to audit (audit.proto:101-102).

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `instance_id` | `string` | singular | Echo of the request's instance id. | audit.proto:103; control-plane/internal/ingest/ingest.go:383 |
| 2 | `categories` | `Category` | repeated | Categories to audit. Today fixed to `CATEGORY_LOGIN`, `CATEGORY_PERMISSION`, `CATEGORY_DDL`. | audit.proto:104; control-plane/internal/ingest/ingest.go:384 |
| 3 | `exclusions` | `ExclusionRule` | repeated | Effective exclusion rules (enabled global plus instance). | audit.proto:105-106; control-plane/internal/ingest/ingest.go:372-379 |
| 4 | `config_refresh_seconds` | `int32` | singular | How often to refresh the config, in seconds. The server sends 60. | audit.proto:107-108; control-plane/internal/ingest/ingest.go:42, 386 |

`ExclusionRule` drops matching events at the agent (audit.proto:111-112):

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `id` | `string` | singular | Rule identifier from the store. | audit.proto:113; control-plane/internal/ingest/ingest.go:379 |
| 2 | `field` | `string` | singular | One of `principal`, `database`, `action`, `object`, `client_host`, `application`. | audit.proto:114-115; agent/crates/agent-core/src/exclusions.rs:250-259 |
| 3 | `pattern` | `string` | singular | Case-insensitive glob: `*` matches any run of characters, `?` exactly one. | audit.proto:116-117; agent/crates/agent-core/src/exclusions.rs:114 |

> Inferred: the `field` comment is the contract, but the matching semantics (which SQL Server column each field tests, case-insensitivity, NULL as `''`) are implemented only on the agent side, so the two must be kept aligned by review.

### Request and response messages

`FetchConfigRequest` (audit.proto:120-122): `instance_id` (1, `string`), required by the server (control-plane/internal/ingest/ingest.go:362-364).

`HeartbeatRequest` (audit.proto:124-127): `instance_id` (1, `string`), required (control-plane/internal/ingest/ingest.go:402-404); `agent_version` (2, `string`), stored with the agent (control-plane/internal/ingest/ingest.go:412-413).

`HeartbeatRequest.audit_health` (3, `repeated AuditHealth`): one entry per audit path the agent reads, sent on every heartbeat; empty from older agents and from non-SQL sources. The control plane replaces the agent's stored rows in `agent_audit_health` on each heartbeat, and older control planes skip the unknown field. `AuditHealth` fields (all optional ones are absent when the agent could not measure them):

| Field | Number | Meaning |
|---|---|---|
| `path` | 1 | `fn_get_audit_file` pattern the agent reads. |
| `audit_name` | 2 | `sys.server_audits.name` of the audit writing to that path; empty when no audit matches. |
| `enabled` | 3 | `sys.server_audits.is_state_enabled`. |
| `status_desc` | 4 | `sys.dm_server_audit_status.status_desc` (e.g. `STARTED`). Absent without `VIEW SERVER STATE`. |
| `newest_event_unix_ms` | 5 | `event_time` (UTC, milliseconds since the Unix epoch) of the newest record SQL Server wrote, cached from the last poll. Absent until a record has been seen. |
| `lag_seconds` | 6 | Seconds between the heartbeat and `newest_event_unix_ms` (never negative). Absent when 5 is absent. |
| `disk_free_bytes` | 7 | Free bytes of the audit folder's drive, measured by SQL Server (`sys.dm_os_enumerate_fixed_drives`, SQL Server 2017+, needs `VIEW SERVER STATE`), so it describes the SQL host even when the agent is remote. Matched by drive letter; absent for UNC paths, unlisted drives, older versions or missing permission. |
| `disk_total_bytes` | 8 | Reserved for a future total-size measurement; not set today. |
| `last_error_code` | 9 | SQL Server error number of the last failed read (e.g. `33224`, no files match). Absent when the error has no number or the last poll succeeded. Degraded exclusions never set it. |
| `last_error_message` | 10 | Redacted text (at most 512 characters) of the last failed read; when the heartbeat's catalog query fails and the poll has no error, that failure. Absent after a successful poll. Degraded exclusions use `degraded_message` and informational reading notices use `notice`; neither sets it. |
| `audit_files` | 11 | Number of audit files the last successful folder listing returned; 0 when unknown (for example when the server cannot list the folder). |
| `oldest_file_unix_ms` | 12 | Oldest usable file time (UTC, milliseconds since the Unix epoch) among the listed files, 0 when none is usable; never a 1601 value. Uses `creation_time` when its year is >= 2000 (Windows). On Linux when `creation_time` is the 1601 placeholder, it derives the time from the file name's `_<ticks>.sqlaudit` suffix (100 ns ticks since 1601 -> Unix ms); if the name has no parsable in-range timestamp, it falls back to the usable `last_write_time` (a conservative estimate, so coverage looks slightly shorter and the warning comes early); with neither it is 0 and no coverage reason is produced. |
| `total_file_bytes` | 13 | Sum of `size_in_bytes` over the listed files; 0 when unknown. |
| `max_file_size_bytes` | 14 | `sys.server_file_audits.max_file_size` (stored in MB) converted to bytes by multiplying by 1024 * 1024; 0 when unknown or the audit is not a file audit. |
| `max_rollover_files` | 15 | `sys.server_file_audits.max_rollover_files` of the matching audit; 0 when unknown or the audit is not a file audit. |
| `degraded_message` | 16 | Why some exclusion rules are not applied, at most 512 characters: how many rules apply, the SQL Server cause and when the full set will be retried. Empty when all rules apply. Warning-level: the platform maps it to `exclusions_degraded`, never to the critical `read_error` of `last_error_*`; older agents that put the text in `last_error_message` still show `read_error`. |
| `file_progress` | 17 | `repeated FileProgress`: rows delivered per audit file since the agent started, from `raw.file_name`. At most 200 files per path, busiest first then newest, files with 0 rows omitted; bounded in memory. The platform compares it with stored events per file for reconciliation (counts cover only reported files, are capped and are in-memory since start). |
| `reading_mode` | 18 | `ReadingMode`: how the path is being read at this heartbeat; unspecified when unknown (including older agents). `READING_MODE_PER_FILE` (1) is normal incremental reading with one position per audit file. `READING_MODE_WHOLE_PATTERN` (2) is one position over the whole pattern because the folder listing was unavailable. `READING_MODE_FULL_SCAN_FALLBACK` (3) means an incremental read failed and the agent scanned every file in that poll; it is reported until the next clean poll resets it to `READING_MODE_PER_FILE` (or `READING_MODE_WHOLE_PATTERN` while listing is unavailable). A failed poll keeps the previous mode. |
| `notice` | 19 | Informational reading notices, at most 512 UTF-8 bytes: unreadable-record count since the agent started, other non-error notices and a path never read. Absent or empty when none. Kept separate from `last_error_code`/`last_error_message`, which are reserved for real read errors; the control plane stores it in `agent_audit_health.notice` and maps it to warn `audit_notice`. Older agents may still put notice text in `last_error_message` (with no code), which shows `read_error`. |

`ReadingMode` enum (`audit.proto:301-310`): `READING_MODE_UNSPECIFIED` (0), `READING_MODE_PER_FILE` (1), `READING_MODE_WHOLE_PATTERN` (2), `READING_MODE_FULL_SCAN_FALLBACK` (3). The control plane stores the values as `per_file`, `whole_pattern` and `full_scan_fallback`, and unknown/unrecognized values as `""`.

`FileProgress` (audit.proto:361-364): `file_name` (1, `string`): audit file path from `raw.file_name`; `rows_delivered` (2, `uint64`): events delivered from that file since the agent process started (reset on restart).

The coverage facts come from the per-poll folder listing already done to read files (`sys.dm_os_enumerate_filesystem` facts: path, size, creation time, last write time); no extra file IO is done. The oldest file time uses `creation_time` when usable, else the filename timestamp, else `last_write_time`, and never reports a 1601 placeholder. `max_file_size_bytes` (the catalog's MB value multiplied by 1024 * 1024) and `max_rollover_files` come from `sys.server_file_audits` joined in the health catalog query; a missing audit, a non-file audit or a NULL leaves both zero. The catalog queries run on a separate agent connection with a 10 s limit and never touch the polling connection or cursor; a failure is reported in `last_error_*`, not as an RPC error. The audit enabled flag needs no extra permission; `status_desc`, `disk_free_bytes` and the file listing need `VIEW SERVER STATE`. The exclusion rules are retried in full 10 minutes after degrading, then doubling to at most 60 minutes; the message says how many apply, the cause and the next retry time.

`HeartbeatRequest.audit_spec_state` (4, `AuditSpecState`): the audit configuration SQL Server actually has, for drift detection. The agent reads the catalogs on the first heartbeat and then every 10th (about 5 minutes) on the health connection and re-sends the cached value on the other heartbeats; absent from older agents, non-SQL sources and before the first collection. The control plane compares it with the expected configuration (drift), and older control planes skip the unknown field. The agent reports facts only.

| Message | Fields |
| --- | --- |
| `AuditSpecState` | `server_specs` (1, `repeated ServerAuditSpec`), `database_specs` (2, `repeated DatabaseAuditSpec`), `config_error_code` (3, optional `int32`), `config_error_message` (4, optional `string`, redacted, at most 512 characters), `truncated` (5, `bool`: the report is incomplete, so a missing specification proves nothing; set when more than 200 databases exist or master/a database could not be read for a non-permission reason; controld also sets it when it cuts a list at its caps). |
| `ServerAuditSpec` | `name` (1), `enabled` (2, `is_state_enabled`), `action_groups` (3, `audit_action_name` of each detail). Every server specification is listed, the `SqlAuditPlatform*` ones first. |
| `DatabaseAuditSpec` | `database` (1), `name` (2), `enabled` (3), `details` (4, `repeated DatabaseAuditSpecDetail`). Only specifications named `SqlAuditPlatform*`, from every online database (excluding `tempdb`, at most 200 databases) the login can access. |
| `DatabaseAuditSpecDetail` | `audit_action_name` (1), `class` (2, `OBJECT`, `SCHEMA` or `DATABASE`), `schema` (3, empty for `DATABASE`), `object` (4, empty unless `OBJECT`). |

`config_error_*` is set when the server catalog cannot be read, or when reading a database failed with a permission error (SQL Server 229, 262, 297, 300 or 916); the specs are then empty or partial. Offline databases and other per-database failures are skipped and mark the state `truncated`. A collection is bounded at 60 s; failures never fail the heartbeat.

`HeartbeatResponse` (audit.proto:129-132): `config_changed` (1, `bool`), true when the agent should call `FetchConfig` again (audit.proto:130-131). The server leaves it false today. `apply_update_version` (2, `string`): the version the agent should apply from its staged update, empty when none; set only when the reported `agent_version` is strictly older than the agent's update target (control-plane/internal/ingest/ingest.go `Heartbeat`).

`RenewCertificateRequest` (audit.proto:134-137): `csr_pem` (1, `bytes`), a CSR signed by a locally generated agent key (audit.proto:134-136).

`RenewCertificateResponse` (audit.proto:139-145):

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `certificate_pem` | `bytes` | singular | The renewed client certificate, PEM. | audit.proto:141; control-plane/internal/ingest/renewal.go:78-80 |
| 2 | `chain_pem` | `bytes` | singular | The certificate chain, PEM. | audit.proto:142; control-plane/internal/ingest/renewal.go:78-81 |
| 3 | `not_after_unix` | `int64` | singular | `NotAfter` of the issued certificate in UTC Unix seconds. | audit.proto:143-144; control-plane/internal/ingest/renewal.go:72-82, 107-119 |

### Agent update messages

`GetAgentUpdateInfoRequest` and `DownloadAgentUpdateRequest` are empty messages (audit.proto:148, 162): the agent is identified by its certificate.

`GetAgentUpdateInfoResponse` (audit.proto:150-159):

| # | Field | Type | Cardinality | Carries | Evidence |
|---|---|---|---|---|---|
| 1 | `available` | `bool` | singular | True when the control plane can serve an agent binary. | audit.proto:155; control-plane/internal/ingest/update.go:64 |
| 2 | `version` | `string` | singular | Version reported by the served binary itself (`--version`), not the control plane's `version.Current()`. | audit.proto:156; control-plane/internal/ingest/update.go `GetAgentUpdateInfo` |
| 3 | `sha256` | `string` | singular | Lowercase hex SHA-256 of the exact served bytes. | audit.proto:157; control-plane/internal/ingest/update.go:66 |
| 4 | `size` | `uint64` | singular | Length of the served bytes. | audit.proto:158; control-plane/internal/ingest/update.go:67 |

`DownloadAgentUpdateResponse` (audit.proto:164-169): `data` (1, `bytes`) is one chunk of the binary, at most 1 MiB; concatenating every chunk of a stream yields the exact file (audit.proto:164-168; control-plane/internal/ingest/update.go:19, 72-100).

## Enums

`Engine` is the database engine an event originated from (audit.proto:10-11):

| Name | Number | Store string | Evidence |
|---|---|---|---|
| `ENGINE_UNSPECIFIED` | 0 | — (rejected) | audit.proto:12; control-plane/internal/ingest/ingest.go:112-116, 131-133 |
| `ENGINE_SQL_SERVER` | 1 | `sql_server` | audit.proto:13; control-plane/internal/ingest/ingest.go:113 |
| `ENGINE_POSTGRES` | 2 | `postgres` | audit.proto:14; control-plane/internal/ingest/ingest.go:114 |
| `ENGINE_MYSQL` | 3 | `mysql` | audit.proto:15; control-plane/internal/ingest/ingest.go:115 |
| `ENGINE_ORACLE` | 4 | `oracle` | audit.proto:16; control-plane/internal/ingest/ingest.go:116 |

`Category` is the normalized audit event category (audit.proto:19-20):

| Name | Number | Store string | Evidence |
|---|---|---|---|
| `CATEGORY_UNSPECIFIED` | 0 | — (rejected) | audit.proto:21; control-plane/internal/ingest/ingest.go:118-123, 131-133 |
| `CATEGORY_LOGIN` | 1 | `login` | audit.proto:22; control-plane/internal/ingest/ingest.go:119 |
| `CATEGORY_DDL` | 2 | `ddl` | audit.proto:23; control-plane/internal/ingest/ingest.go:120 |
| `CATEGORY_DML` | 3 | `dml` | audit.proto:24; control-plane/internal/ingest/ingest.go:121 |
| `CATEGORY_PERMISSION` | 4 | `permission` | audit.proto:25; control-plane/internal/ingest/ingest.go:122 |
| `CATEGORY_ADMIN` | 5 | `admin` | audit.proto:26; control-plane/internal/ingest/ingest.go:123 |

On the gRPC wire proto3 encodes enums as numbers. At the storage and JSON edges they become strings, as required by the repository rules (control-plane/internal/ingest/ingest.go:112-123; [engineering standards](../engineering-standards.md), §4).

## buf module layout

| File | Content |
|---|---|
| `proto/buf.yaml` | `version: v2`; one module with `path: .` (the module root is `proto/`); `lint.use: STANDARD`; `breaking.use: FILE` (proto/buf.yaml:1-9). |
| `proto/buf.gen.yaml` | `version: v2`; local plugins `protoc-gen-go` and `protoc-gen-go-grpc`, both writing to `../control-plane/internal/pb` with `paths=source_relative` (proto/buf.gen.yaml:1-8). |

The package `audit.v1` lives at `proto/audit/v1/audit.proto` (audit.proto:4), which is the layout `STANDARD` lint expects. The `go_package` option points at the generated Go package (audit.proto:8).

Consumers of the generated stubs:

- **Go (control plane):** `buf generate` writes `audit.pb.go` and `audit_grpc.pb.go` under `control-plane/internal/pb/audit/v1/` (proto/buf.gen.yaml:3-8). `controld` registers the ingest server on them (control-plane/cmd/controld/main.go:278-279), and `ingest.Server` implements the service interface (control-plane/internal/ingest/ingest.go:47).
- **Rust (agent):** there is no buf plugin for Rust. `build.rs` runs `tonic_build::compile_protos("../../../proto/audit/v1/audit.proto")` with a vendored `protoc` (agent/crates/agent-core/build.rs:3-10), and the generated module is included as `pb` (agent/crates/agent-core/src/lib.rs:42-45). The reporter consumes it as `AuditServiceClient` (agent/crates/agent-core/src/client.rs:8-10).

Generated Go files are never edited by hand ([engineering standards](../engineering-standards.md), §4).

## Compatibility rules

The contract evolves additively and backward-compatibly only (docs/engineering-standards.md §4; `proto/buf.yaml:7-9`):

- Add fields, messages or enum values. Never remove, renumber, retype or reuse a field number; mark retired numbers `reserved`. No field is `reserved` today.
- A breaking change requires a new package version, `audit/v2`, never an edit to `v1`.
- `buf lint` (`STANDARD`) and `buf breaking` (`FILE`) must pass before merge.
- A new engine must not need a contract change beyond additive enum/value support.
- Enums are serialized as strings at the API/JSON/storage edges, not as numbers.
- `optional` labels are part of the contract because they carry presence. Keep them: an absent `database_name` means server level, which is not the same as an empty string.

> Inferred: dropping an `optional` label changes presence semantics even though the field number stays the same, so it is not an additive change; the `FILE` breaking check is the gate that catches it.

## Open questions

- Owner of this document: TBD (owner: repository maintainer).
- `Postgres`, `MySQL` and `Oracle` engine values exist in the contract (audit.proto:14-16) and are mapped by ingest (control-plane/internal/ingest/ingest.go:114-116), but the agent only produces SQL Server events (agent/crates/agent-core/src/sqlserver_map.rs). Whether other engines are planned is TBD (owner: product).
