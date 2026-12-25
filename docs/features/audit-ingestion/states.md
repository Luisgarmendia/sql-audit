---
title: Audit ingestion — states
owner: TBD
sources:
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/buffer.rs
  - agent/crates/agent-core/src/renewal.rs
  - agent/crates/agent-bin/src/runner.rs
  - control-plane/internal/ingest/**
  - control-plane/internal/store/agents.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/factory/scripts.go
verified: 60577a0
status: current
---

# States

Three lifecycles are real state machines in this feature: the agent's
connection to `controld`, the on-disk event buffer, and the agent certificate.
The SQL poll loop and the per-RPC streams have no persistent state of their own
and are covered in [flows](flows.md).

## Agent connection

The `Reporter` owns the connection lifecycle: `Reporter::run` retries a
`Reporter::session` with bounded exponential backoff
(`agent/crates/agent-core/src/client.rs:Reporter::run`,
`Backoff::next_delay`).

```mermaid
stateDiagram-v2
    [*] --> Connecting
    Connecting --> Connected: mTLS channel and Heartbeat succeed
    Connecting --> Backoff: connect, TLS or heartbeat error
    Connected --> Connected: Heartbeat, FetchConfig, inventory, flush and ack
    Connected --> Backoff: heartbeat, flush or buffer error
    Connected --> [*]: shutdown
    Backoff --> Connecting: delay elapsed
    Backoff --> [*]: shutdown while sleeping
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | `Connecting` | agent starts | shutdown not requested | `Reporter::run` |
| `Connecting` | `Connected` | channel opened and `Heartbeat` returned | endpoint starts with `https://`, TLS files readable | `Reporter::connect` |
| `Connecting` | `Backoff` | connect, TLS or heartbeat error | — | `Reporter::run` catches `session`'s error |
| `Connected` | `Connected` | `Heartbeat` | 30 s since the last one | `Reporter::session` |
| `Connected` | `Connected` | `FetchConfig` | 60 s since the last one, or `config_changed` | `Reporter::session`, `refresh_config` |
| `Connected` | `Connected` | inventory snapshot | 6 h since the last one | `Reporter::session`, `report_inventory` |
| `Connected` | `Connected` | flush and ack | buffer non-empty and summary accounts for the batch | `Reporter::flush_once` |
| `Connected` | `Backoff` | any error from heartbeat, flush or buffer | — | `Reporter::session` returns `Err` |
| `Connected` | `[*]` | shutdown requested | — | `Reporter::session` returns `Ok` |
| `Backoff` | `Connecting` | delay elapsed | shutdown not requested | `Backoff::next_delay`, `sleep_or_stop` |
| `Backoff` | `[*]` | shutdown requested | — | `sleep_or_stop` |

The backoff starts at 1 s, doubles per failed session and stops at 60 s
(`agent/crates/agent-bin/src/runner.rs:run`); a successful send resets it
(`flush_once` returns a non-zero count, `Reporter::session` calls
`backoff.reset`). `refresh_config` failures do not leave `Connected`: the last
known exclusions stay in force and the refresh is retried after 60 s
(`Reporter::refresh_config`).

### Control-plane view of the same connection

`controld` records liveness in `agents.last_seen_at`; it never stores an
offline status. `UpsertAgent` and `TouchAgent` always write `online`
(`control-plane/internal/store/agents.go`), and the API derives the rest with a
2-minute window (`agentOnlineWindow`, `isAgentOnline`,
`control-plane/internal/api/handler.go`).

```mermaid
stateDiagram-v2
    [*] --> Online: UpsertAgent or TouchAgent
    Online --> Online: Heartbeat or accepted event
    Online --> Offline: derived only, last_seen_at older than 2 min
    Offline --> Online: next Heartbeat or accepted event
```

`Offline` is computed at read time and is not a stored state; the row's
`status` column stays `online`.

## Event buffer

`DiskBuffer` is the durable queue between collection and reporting
(`agent/crates/agent-core/src/buffer.rs`). A batch is either written whole or
not at all, and the buffer never drops events to make room.

```mermaid
stateDiagram-v2
    [*] --> Opened: open, torn tail truncated
    Opened --> Empty: no records
    Opened --> Buffered: recovered records
    Empty --> Buffered: append
    Buffered --> Buffered: append fits
    Buffered --> Full: append does not fit, nothing written
    Full --> Buffered: ack frees bytes
    Buffered --> Empty: ack all
    Buffered --> Fatal: corrupt record on read
    Fatal --> [*]: collector task ends
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | `Opened` | buffer opened | torn tail, if any, is truncated first | `DiskBuffer::open` |
| `Opened` | `Empty` / `Buffered` | recovery scan | no records / records recovered | `DiskBuffer::open` |
| `Empty` / `Buffered` | `Buffered` | `append(batch)` | encoded batch fits in the remaining byte budget | `DiskBuffer::append` |
| `Buffered` | `Full` | `append(batch)` | needed bytes exceed the available budget; nothing is written | `DiskBuffer::append` returns `BufferError::Full` |
| `Full` | `Buffered` | `ack(n)` | server summary accounted for the batch | `DiskBuffer::ack`, called by `Reporter::flush_once` |
| `Buffered` | `Empty` | `ack(all)` | — | `DiskBuffer::ack` |
| `Buffered` | `Fatal` | `peek` / `ack` decode failure | corrupt record | `BufferError::Corrupt` |
| any state | `Fatal` | `append(batch)` | batch is larger than the whole capacity | `BufferError::TooLarge` |

While `Full`, `runner::collect` holds the batch and retries `append` every
500 ms; it does not pull more rows from the source and does not commit the SQL
cursor (`agent/crates/agent-bin/src/runner.rs:collect`). "Offline" is not a
buffer state: the buffer keeps filling while the connection is in `Backoff`.

## Agent certificate

The agent renews its own client certificate. The check runs at the start of a
session and on every session-loop iteration, at most once per 24-25 h
(`agent/crates/agent-core/src/renewal.rs:renewal_check_delay`,
`agent/crates/agent-core/src/client.rs:check_renewal`).

```mermaid
stateDiagram-v2
    [*] --> Waiting
    Waiting --> Due: check runs, first session, restart or 24-25 h elapsed
    Due --> Waiting: more than 30 days remain
    Due --> Requesting: 30 days or less remain, or already expired
    Requesting --> Installed: RPC ok, response valid, files installed
    Installed --> Waiting: new not_after, next check in 24-25 h
    Requesting --> Waiting: any failure, old pair kept, next check in 24-25 h
    Waiting --> Expired: not_after passed
    Expired --> [*]: mTLS handshake fails, no renewal path
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `Waiting` | `Due` | scheduled check | connected session and `next_check` reached | `RenewalState::due`, `check_renewal` |
| `Due` | `Waiting` | certificate read | `renewal_needed` is false (more than 30 days remain) | `renewal_needed` |
| `Due` | `Requesting` | certificate read | 30 days or less remain, or expiry is in the past | `renewal.rs:renewal_needed`, `generate_csr` |
| `Requesting` | `Installed` | `RenewCertificate` response | identity, SAN, public key and `not_after_unix` all match | `validate_renewal_response`, `install_renewal` |
| `Installed` | `Waiting` | files replaced | — | `install_renewal`, `RenewalState::schedule_next` |
| `Requesting` | `Waiting` | any error | old key and certificate are kept | `log_renewal_error`, `log_renewal_status` |
| `Waiting` | `Expired` | wall clock | `not_after` passed | `renewal_needed` returns true, but see findings |

Server-side outcome of one `RenewCertificate` call
(`control-plane/internal/ingest/renewal.go:Server.RenewCertificate`,
`control-plane/internal/store/renewal.go:RecordRenewedClientCert`):

| Outcome | gRPC code and message | Cause |
|---|---|---|
| Issued and recorded | `OK` with `certificate_pem`, `chain_pem`, `not_after_unix` | CSR valid, identity not revoked, no renewal in the last 24 h |
| Not configured | `Unimplemented`, `certificate renewal is not configured` | `renewSigner` is nil |
| No verified identity | `Unauthenticated`, `client certificate required for certificate renewal` | Insecure mode |
| Revoked | `PermissionDenied`, `certificate renewal denied: identity revoked` | `instances.revoked_at` or `legacy_revoked_at` set |
| Rate limited | `ResourceExhausted`, `certificate renewal rate limit exceeded; retry later` | A client certificate for the identity was issued in the last 24 h |
| Bad CSR | `InvalidArgument`, `invalid certificate request` | CSR validation failed |
| Other failure | `Internal`, `certificate renewal failed` | Signing, recording or parsing the issued certificate failed |

## Findings

- **Expired certificates cannot renew.** `Reporter::session` calls
  `connect()` (the mTLS handshake) before `check_renewal`, and every RPC
  requires a verified client certificate
  (`control-plane/internal/ingest/tls.go:identifyCert`). `renewal_needed`
  treats an already-expired certificate as due, but the handshake fails first,
  so the `Expired` state has no outgoing renewal path and needs an operator to
  re-issue the certificate.
- **A failed renewal waits a full day.** `check_renewal` calls
  `schedule_next` after every attempt, successful or not, so a transient RPC or
  install error is retried in 24-25 h, not immediately; the log messages say
  "will retry next cycle".
- **The server can record a certificate the agent never installs.** The
  registry insert happens during the RPC, before the agent validates and
  installs the files. If the local install then fails, a retry within 24 h is
  rate limited (`RecordRenewedClientCert`), and the agent keeps the old pair
  until the next scheduled check.
- **The stored agent status has no offline transition.** `agents.status` is
  always written as `online` (`control-plane/internal/store/agents.go`);
  online/offline is derived from `last_seen_at` at read time
  (`control-plane/internal/api/handler.go:isAgentOnline`). The status column is
  therefore not a lifecycle, unlike the API view.
- **`Full` has no overflow transition by design.** The collector waits
  indefinitely for an ack; the SQL cursor stays at the last committed position
  while SQL Server keeps writing. The audit is created with `MAXSIZE` 256 MB
  and `MAX_ROLLOVER_FILES` 50 by default
  (`control-plane/internal/factory/scripts.go`), so a long stall can outlive
  the retained audit files. The buffer never drops events, which is the stated
  intent (`agent/crates/agent-core/src/buffer.rs:1-12`); the platform's health
  coverage reasons warn once the last delivered lag reaches half the audit
  folder's coverage window (`coverage_at_risk`) and become critical at the full
  window (`coverage_exceeded`), also while the agent is offline.
- **A fatal collector error does not stop the process.** `runner::run` awaits
  `shutdown` before it joins `collect_task`; if `collect` returns `Err` (for
  example `BufferError::TooLarge` or a cursor write failure), the reporter
  keeps running and the agent stays up until the operator stops it, and only
  then does `collect_task.await` surface the error
  (`agent/crates/agent-bin/src/runner.rs:run`). `Fatal` is terminal for the
  collector, not for the process.
- **Rejected events are acked.** `flush_once` removes the whole batch when
  `accepted + rejected` equals the batch size, including events the server
  rejected, so `Buffered -> Empty` does not always mean "stored"
  (`agent/crates/agent-core/src/client.rs:Reporter::flush_once`).
