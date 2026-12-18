---
title: 0009 — Internal certificate authority
owner: TBD
sources:
  - control-plane/internal/ca/**
  - control-plane/internal/factory/**
  - control-plane/cmd/controld/main.go
verified: da83a80
status: current
---

# 0009. Internal certificate authority

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** instances-and-certificates, audit-ingestion (agent identity)

## Context

Every agent needs a unique identity on the wire, and an operator managing certificates by hand across a fleet would eventually install the wrong key or reuse an identity. The platform itself can mint and track them.

## Decision

From `odd/tasks/sql-audit-platform.md` (A9), verbatim:

> **A9.** The internal CA mints one client certificate per agent and holds the root; the
> operator never handles certificates manually. Agent identity on the wire = its certificate.

## Alternatives considered

None recorded in the source decision.

## Consequences

- **Good:** the CA is internal and owns the root. `control-plane/internal/ca/ca.go` documents that it "mints the controld server certificate and one client certificate per agent"; identity lives in the subject CN and a URI SAN `sqlaudit://agent/<id>` (`CA.IssueClientCert`, `CA.ClientIdentity`).
- **Good:** the CA key is encrypted at rest with AES-256-GCM under a master key (`CA.LoadOrCreate`, `seal`/`open` in `control-plane/internal/ca/ca.go`), matching S13.
- **Good:** every issuance is recorded: `ca.Recorder` is satisfied by the store, `issued_certificates` is migration 0009, and ingest checks the leaf serial before accepting a stream.
- **Good:** the operator gets a ready bundle instead of certificate files: `control-plane/internal/factory/prepare.go` packages the agent binary, `agent.conf` and the minted certificate, and `controld issue-agent` covers the CLI path.
- **Bad:** the operator still owns the master key and the data directory. A wrong or lost master key makes the CA key unreadable (`CA.LoadOrCreate` returns `ErrWrongMasterKey`), and the CA is never regenerated over half an existing state (`control-plane/internal/ca/ca.go`).
- **Follow-ups:** renewal exists on both sides: the `RenewCertificate` RPC (`proto/audit/v1/audit.proto`), the agent's CSR flow (`agent/crates/agent-core/src/renewal.rs`) and the CA's CSR issuance (`CA.IssueClientCertFromCSR`).
