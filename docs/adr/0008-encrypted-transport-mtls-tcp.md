---
title: 0008 — Encrypted transport: mTLS over TCP
owner: TBD
sources:
  - control-plane/internal/ingest/tls.go
  - control-plane/cmd/controld/servertls.go
  - control-plane/internal/config/config.go
  - agent/crates/agent-core/src/client.rs
verified: da83a80
status: current
---

# 0008. Encrypted transport: mTLS over TCP

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** audit-ingestion (transport), instances-and-certificates (agent certificates)

## Context

Audit events cross untrusted networks and must not be lost. The transport has to be encrypted, reliable and firewall-friendly, and an unreliable datagram channel would silently drop the data the platform exists to keep.

## Decision

From `odd/tasks/sql-audit-platform.md` (A8), verbatim:

> **A8.** Transport is always encrypted with **mutual TLS**. Default is **mTLS over TCP**
> (gRPC / HTTP2), firewall-friendly on a single port — this is the v1 channel. **QUIC** is a
> deferred optional alternative for lossy/high-latency WAN links (still reliable), not in v1.
> Plain UDP / DTLS is **rejected** for audit
> data because it does not guarantee delivery and audit events must not be lost; the agent's
> on-disk buffer (S8) covers disconnection.

## Alternatives considered

| Option | Why not |
|---|---|
| QUIC | Deferred optional alternative for lossy/high-latency WAN links, not in v1, per the decision. No QUIC transport exists in the code. |
| Plain UDP / DTLS | Rejected for audit data: no delivery guarantee, and audit events must not be lost, per the decision. No UDP transport exists in the code. |

## Consequences

- **Good:** the default is enforced mTLS. The server requires and verifies client certificates with TLS 1.3 as the minimum (`control-plane/internal/ingest/tls.go`), and `reloadingServerTLS` keeps that posture while allowing server-certificate renewal without a restart (`control-plane/cmd/controld/servertls.go`).
- **Good:** the agent refuses non-encrypted endpoints: `ClientError` reads "endpoint must use https:// (mTLS is mandatory)" (`agent/crates/agent-core/src/client.rs`).
- **Bad:** a development escape hatch exists. `--insecure` serves plaintext gRPC with no mTLS or agent authentication; it is off by default, only settable by the explicit flag (not an environment variable), and logs a warning (`control-plane/internal/config/config.go`, `control-plane/cmd/controld/main.go`).
- **Good:** the on-disk buffer (S8) covers disconnection instead of an unreliable transport, as the decision states.
- **Follow-ups:** none recorded.
