---
title: 0003 — gRPC with mutual TLS
owner: TBD
sources:
  - proto/audit/v1/audit.proto
  - control-plane/internal/ingest/tls.go
  - control-plane/internal/ingest/ingest.go
  - agent/crates/agent-core/src/client.rs
verified: da83a80
status: current
---

# 0003. gRPC with mutual TLS

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** audit-ingestion (agent ↔ control plane transport), instances-and-certificates (agent identity)

## Context

Agents on many servers report to one platform across untrusted networks. Each agent must be authenticated as itself, not by a shared secret or a claimed identifier, and the payload must be encrypted in transit.

## Decision

From `odd/tasks/sql-audit-platform.md` (A3), verbatim:

> **A3.** Transport: agent → platform over **gRPC with mutual TLS (mTLS)**. Each agent holds a
> client certificate; the platform authenticates every agent by certificate identity.

## Alternatives considered

None recorded in the source decision.

## Consequences

- **Good:** the contract is a gRPC service: `service AuditService` in `proto/audit/v1/audit.proto` (`ReportEvents`, `ReportInventory`, `FetchConfig`, `Heartbeat`, `RenewCertificate`).
- **Good:** the server requires and verifies client certificates: `ingest.ServerTLS` sets `ClientAuth: tls.RequireAndVerifyClientCert` and `MinVersion: tls.VersionTLS13` (`control-plane/internal/ingest/tls.go`).
- **Good:** identity is derived from the verified leaf, never from the request body: `(*Server).identifyCert` calls `ca.ClientIdentity` and rejects a claimed instance that differs from the certificate identity (`control-plane/internal/ingest/ingest.go`).
- **Good:** the agent opens an mTLS channel with its client certificate, key and CA root (`agent/crates/agent-core/src/client.rs`).
- **Bad:** each agent needs a client certificate and the CA root, so certificate issuance, renewal and revocation are part of the system (see 0009).
- **Follow-ups:** a development-only `--insecure` escape hatch exists; see 0008.
