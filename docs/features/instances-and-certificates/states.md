---
title: Instances and certificates — states
owner: TBD
sources:
  - control-plane/internal/store/agents.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/ca/ca.go
  - control-plane/internal/ca/servercerts.go
  - control-plane/internal/ingest/tls.go
  - control-plane/internal/ingest/renewal.go
  - control-plane/internal/api/factory.go
  - control-plane/internal/api/handler.go
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
verified: e66b5fc
status: current
---

# States

Four lifecycles are visible in the code: the agent row and its derived presence,
the issued client certificate, the instance's revocation state, and the gRPC
server certificate. Only revocation is stored explicitly; presence and expiry
are derived at read time.

## Agent

`agents.status` is written as `online` on every heartbeat or accepted batch and
is never written back to `offline`. Presence is computed by the API from
`last_seen_at` with a 2-minute window (`agentOnlineWindow`,
`control-plane/internal/api/handler.go:70`, `isAgentOnline`).

```mermaid
stateDiagram-v2
    [*] --> unseen
    unseen --> online: Heartbeat (UpsertAgent) or first accepted batch (TouchAgent)
    online --> online: Heartbeat or accepted batch, last_seen_at = now
    online --> stale: now - last_seen_at > 2 min (derived, nothing written)
    stale --> online: next Heartbeat or accepted batch
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `unseen` | `online` | `Heartbeat` RPC | mTLS identity, `checkClaim` | `ingest.go:Server.Heartbeat` → `store.UpsertAgent` |
| `online` | `online` | `Heartbeat` RPC | same | `store.UpsertAgent` |
| `online` | `online` | first accepted event of a batch | at most once per 30 s (`touchInterval`, `ingest.go:45`) | `ingest.go:ReportEvents` → `store.TouchAgent` |
| `online` | `stale` | wall clock | `now - last_seen_at > agentOnlineWindow` | `isAgentOnline`, `handler.go:isAgentOnline` |
| `stale` | `online` | `Heartbeat` or accepted batch | — | as above |

`agents.version` changes only on `Heartbeat` (`UpsertAgent`); `TouchAgent` keeps
it. `POST /api/instances/{id}/revoke` does not change the agent row: the API and
`GET /api/agents` report `revoked` from `instances.revoked_at`
(`store/query.go:ListAgents`).

## Issued client certificate

Each row of `issued_certificates` is one certificate. A row is `active` while
`revoked_at` is NULL and `not_after` is in the future; renewal adds a new row
and leaves the old one untouched.

```mermaid
stateDiagram-v2
    [*] --> active: RecordCertificate or RecordRenewedClientCert
    active --> active: renewal records a new serial, this row is unchanged
    active --> revoked: RevokeInstance (revoked_at, revoked_reason)
    active --> expired: now >= not_after (derived, no column)
    revoked --> [*]
    expired --> [*]
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | `active` | bundle/installer/`issue-agent` issuance | CA identity valid, recording succeeds | `ca.signAndRecord` → `store.RecordCertificate` |
| `[*]` | `active` | agent renewal | presented certificate valid, CSR valid, not revoked, < 1 renewal per 24 h | `ingest.RenewCertificate` → `ca.IssueClientCertFromCSR` → `store.RecordRenewedClientCert` |
| `active` | `active` | renewal | `renewal_needed`: 30 days or less remain (`RENEWAL_WINDOW`) | `agent/crates/agent-core/src/renewal.rs:renewal_needed`, `client.rs:renew_certificate_if_needed` |
| `active` | `revoked` | `POST /api/instances/{id}/revoke` | instance exists | `api/factory.go:handleCertificates` → `store.RevokeInstance` |
| `active` | `expired` | wall clock | `now >= not_after` | not coded; TLS rejects the expired certificate during the handshake |

The registry lookup has no expiry branch: `store.CertificateStatus` returns
`Known: true, Revoked: false` for an expired but unrevoked serial
(`control-plane/internal/store/certificates.go:CertificateStatus`).

The agent-side renewal state machine (retry cadence, file staging) is
documented in [audit ingestion states](../audit-ingestion/states.md#agent-certificate);
this document owns the server-side registry states.

## Instance revocation

`instances.revoked_at`/`revoked_reason` are the current revocation;
`instances.legacy_revoked_at` is a second, sticky mark for pre-registry
certificates.

```mermaid
stateDiagram-v2
    [*] --> active
    active --> revoked: POST /api/instances/{id}/revoke
    revoked --> active: a new client certificate is recorded
    revoked --> revoked: revoke again (first time and reason kept)
```

Separately, the same revoke request sets `legacy_revoked_at` on the instance
(`UPDATE ... WHERE legacy_revoked_at IS NULL`); that mark is never cleared by
any code, so it survives a re-enable (migration 0010, backfilled from
`revoked_at`).

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `active` | `revoked` | revoke request | `revoked_at IS NULL` | `store.RevokeInstance` (`UPDATE ... WHERE revoked_at IS NULL`) |
| `revoked` | `active` | bundle, installer or `issue-agent` records a client cert | recording succeeds | `store.RecordCertificate` clears `revoked_at`/`revoked_reason` |
| `revoked` | `revoked` | revoke again | already revoked | `RevokeInstance` leaves the original timestamp and reason |

The revoke request body is `{"reason": "..."}`, trimmed, required and at most
200 runes (`reason is required`, `reason must be at most 200 characters`,
`control-plane/internal/api/factory.go:handleCertificates`).

## gRPC server certificate

Managed by `ca.ServerCerts` in the data directory as `server.crt`/`server.key`;
rechecked every 24 hours while `controld` runs
(`control-plane/cmd/controld/servertls.go:serverCertCheckInterval`).

```mermaid
stateDiagram-v2
    [*] --> missing
    missing --> current: issue (reason "missing")
    current --> current: check: valid, SANs match, issued by this CA
    current --> renewed: expires within 30 days
    current --> renewed: SANs differ from configured hosts
    current --> renewed: not issued by the current CA
    renewed --> current: new pair loaded, served without restart
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `missing` | `current` | startup or 24 h check | no `server.crt`/`server.key` | `ca.ensureServerCert` (`reasonMissing`) |
| `current` | `renewed` | 24 h check | `now + 30 days > not_after` | `ca.ensureServerCert` (`reasonExpiring`) |
| `current` | `renewed` | 24 h check | SANs differ from `serverHosts` | `ca.ensureServerCert` (`reasonSANMismatch`) |
| `current` | `renewed` | 24 h check | `CheckSignatureFrom` the current CA fails | `ca.ensureServerCert` (`reasonForeignCA`) |

When only one of `server.crt`/`server.key` exists, the check fails with
`incomplete server certificate state in <dir>` instead of transitioning
(`ca.ensureServerCert`). Every server certificate issuance is recorded in the
registry like a client one, with `kind = 'server'` and the comma-joined hosts as
`identity` (`ca.IssueServerCert`).

With custom `--tls-cert`/`--tls-key` paths the automatic renewal does not apply
and `controld` logs that the files must be replaced and the daemon restarted
(`control-plane/cmd/controld/main.go:run`).

## Findings

- `agents.cert_serial` is declared in migration 0001 but never written or read
  by any code. The registry is keyed by `issued_certificates.identity`, so the
  column carries no information.
- `agents.status` only ever moves to `online`. The DDL default `offline` applies
  before the first contact, after which the stored value stays `online` forever;
  the real presence signal is the derived 2-minute window. A stale stored
  `status` is therefore misleading to anything reading the table directly.
- Expiry is not a stored state anywhere. `issued_certificates` keeps expired
  certificates as `Known` and unrevoked; rejection on expiry happens in the TLS
  handshake, not in `CertificateStatus`.
- Revoking an instance revokes only client certificates
  (`kind = 'client'`, `store.RevokeInstance`); the server certificate of the
  control plane is unaffected.
- The bundle/installer path records the certificate (and clears the instance's
  revocation) before the archive is written; a later write failure leaves a
  recorded certificate whose key was never delivered. The `issue-agent` path
  does the opposite order and is all-or-nothing
  (`ca.WriteAgentFiles`). See [flows](flows.md).
- The 24-hour renewal rate limit is shared with admin issuance: the count in
  `store.RecordRenewedClientCert` counts every client certificate row of the
  identity with `issued_at` in the window, not only renewals, so a bundle or
  installer issued in the previous 24 hours also answers
  `ResourceExhausted` to a renewal attempt.

## Open questions

- Should `CertificateStatus` reject expired serials explicitly instead of
  relying on the TLS layer? `TBD (owner: control-plane maintainer)`.
- Should `agents.status` be maintained (for example set `offline` by a sweep),
  or be dropped in favour of the derived value? `TBD (owner: control-plane maintainer)`.
