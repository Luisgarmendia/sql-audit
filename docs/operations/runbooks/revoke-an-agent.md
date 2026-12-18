---
title: Runbook - revoke an agent
owner: TBD
sources:
  - control-plane/internal/api/factory.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/ingest/tls.go
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/ingest/renewal.go
  - control-plane/internal/ca/ca.go
  - control-plane/internal/factory/prepare.go
  - control-plane/cmd/controld/main.go
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-bin/src/runner.rs
verified: da83a80
status: current
---

# Revoke an agent

Revoking an agent marks its instance and every unrevoked client certificate of that identity
as revoked in the control plane's certificate registry
(`control-plane/internal/store/certificates.go:RevokeInstance`). Nothing is pushed to the
agent and no CRL is written: the revocation takes effect on the agent's next RPC or event
batch because the gRPC service checks the registry every time
(`control-plane/internal/ingest/tls.go:checkCert`).

The certificate and instance lifecycles are owned by
[instances and certificates](../../features/instances-and-certificates/README.md) and
[its states document](../../features/instances-and-certificates/states.md); this runbook is
the procedure.

## When to use it

- A database server is decommissioned or its agent is removed permanently.
- The agent host or `client.key` may be compromised and the agent must stop reporting.
- Credentials must be replaced before an agent is reinstalled
  ([reinstall an agent](reinstall-an-agent.md)).

Do not use revocation to pause an agent temporarily: the agent keeps running and retrying
with backoff, and re-enabling it requires issuing a new certificate.

## Prerequisites

- Admin access. `POST /api/instances/{id}/revoke` uses the `accessInstances` policy, which is
  admin-only for this sub-path (`control-plane/internal/api/auth.go:accessInstances`;
  `control-plane/internal/api/factory.go:handleCertificates`). Use the admin bearer token
  (`<data-dir>/admin.token` or `CONTROLD_ADMIN_TOKEN`, [configuration](../config.md)) or an
  admin session.
- The instance id (`GET /api/instances`).
- A reason of at most 200 runes (`maxRevokeReasonRunes`).

## Procedure

1. Inspect the instance's certificates:

   ```sh
   curl -sS "http://127.0.0.1:8080/api/instances/<id>/certificates" \
     -H "Authorization: Bearer $SQLAUDIT_ADMIN_TOKEN"
   ```

   The response is `certificatesResponse`: `instance_id`, `revoked`, `revoked_at`,
   `revoked_reason`, and `certificates` (each with `serial`, `kind`, `identity`,
   `not_before`, `not_after`, `issued_at`, `revoked_at`, `revoked_reason`)
   (`control-plane/internal/api/factory.go:handleCertificates`).

2. Revoke:

   ```sh
   curl -sS -X POST "http://127.0.0.1:8080/api/instances/<id>/revoke" \
     -H "Authorization: Bearer $SQLAUDIT_ADMIN_TOKEN" \
     -H "Content-Type: application/json" \
     -d '{"reason": "host decommissioned"}'
   ```

   - The method must be `POST` (otherwise `405` with `Allow: POST`); the body must be
     `application/json`; `reason` is trimmed and required, at most 200 runes
     (`reason is required`, `reason must be at most 200 characters`).
   - An unknown instance answers `404 instance not found`.
   - Success answers `200` with the refreshed `certificatesResponse`.

3. If the agent must also be removed from the database server, uninstall it there
   ([reinstall an agent](reinstall-an-agent.md), "Roll back or escape"). Revocation itself
   does not touch the host.

## What revocation does

In one transaction (`control-plane/internal/store/certificates.go:RevokeInstance`):

- `instances.revoked_at` and `revoked_reason` are set, but only when the instance is not
  already revoked; a second revoke keeps the first timestamp and reason.
- `instances.legacy_revoked_at` is set when NULL. It is sticky: no code clears it
  (migration `control-plane/internal/store/migrations/0010_legacy_revoked.sql`).
- Every not-yet-revoked client certificate with this identity gets `revoked_at` and
  `revoked_reason`.

There is no certificate revocation list. The CA certificate carries the CRL-signing key
usage (`KeyUsageCRLSign`, `control-plane/internal/ca/ca.go:create`), but nothing generates,
stores or serves a CRL, and the TLS handshake does not consult one. Enforcement is only the
registry lookup in `checkCert`, which runs before every RPC and again before every stored
`ReportEvents` batch (`store.CertificateStatus`, at most two primary-key lookups, no cache):

- Agent RPC: `PermissionDenied client certificate revoked`
  (`control-plane/internal/ingest/tls.go:checkCert`).
- An already open `ReportEvents` stream stops at the next batch, not in the middle of one
  (`control-plane/internal/ingest/ingest.go:ReportEvents`).
- Certificate renewal: `PermissionDenied certificate renewal denied: identity revoked`
  (`control-plane/internal/ingest/renewal.go:RenewCertificate`;
  `store.RecordRenewedClientCert` refuses revoked instances).
- The agent is not stopped or deleted. The reporter logs `report session failed; events stay
  buffered` and reconnects with exponential backoff from 1 s up to 60 s
  (`agent/crates/agent-core/src/client.rs:Reporter::run`,
  `agent/crates/agent-bin/src/runner.rs`); events fill the bounded on-disk buffer, then
  collection applies backpressure (`agent/crates/agent-bin/src/runner.rs:collect`).
- The displayed agent presence does not change at revoke: it is derived from `last_seen_at`
  with a 2-minute window
  (`control-plane/internal/api/handler.go:isAgentOnline`, see
  [states](../../features/instances-and-certificates/states.md)).
- Old serials stay revoked. Issuing a new certificate does not un-revoke them.

## Verify

- `GET /api/instances/{id}/certificates` returns `"revoked": true` with `revoked_at`,
  `revoked_reason`, and `revoked_at` on each client certificate entry
  (`handleCertificates`).
- The `controld` log contains `revoked client certificate rejected` with `agent_id` and
  `serial` (once per serial and remote address, `checkCert`).
- The agent log contains `report session failed; events stay buffered` with `retry_in_ms`
  (`client.rs:Reporter::run`).
- `agent-bin status` only shows the service state and the last heartbeat; it does not show
  revocation (`agent/crates/agent-bin/src/install.rs:status`).

## Roll back or escape

There is no un-revoke endpoint. To re-enable an agent:

1. Issue a new certificate: download a new bundle or installer (`GET
   /api/instances/{id}/agent-bundle` / `/agent-installer`, which runs
   `control-plane/internal/factory/prepare.go:prepareMaterial`), or run
   `controld issue-agent --instance-id <id> --out <new-dir>`
   (`control-plane/cmd/controld/main.go:issueAgent` -> `ca.WriteAgentFiles`). Recording a
   client certificate clears `instances.revoked_at` and `revoked_reason` in the same
   transaction as the insert (`store.RecordCertificate`).
2. Install the new files on the agent host and restart the agent
   ([reinstall an agent](reinstall-an-agent.md)).

`legacy_revoked_at` is never cleared, so certificates of that identity that are not in the
registry stay rejected. Renewal cannot re-enable a revoked agent: `RecordRenewedClientCert`
refuses and never clears either mark (`control-plane/internal/store/renewal.go`).

## Known failure modes

| Symptom | Cause | What to do |
|---|---|---|
| `404 instance not found` | Wrong instance id (`RevokeInstance` returns `sql.ErrNoRows`) | Check `GET /api/instances` |
| `400 reason is required` | Missing or blank reason (`handleCertificates`) | Send a non-blank reason |
| `400 reason must be at most 200 characters` | Reason over 200 runes | Shorten it |
| `405 method not allowed` with `Allow: POST` | Used GET/PATCH | Use `POST` |
| `401 unauthorized` / `403 forbidden` | No token / viewer role (`api/auth.go:authenticate`) | Use an admin token or session |
| Agent keeps reconnecting after revoke | Expected: the service keeps retrying with backoff (`client.rs:Reporter::run`) | Stop or uninstall the agent on the host |
| Revocation has no visible effect | The certificate identity differs from the revoked instance id | Check `identity` in `GET .../certificates`; the identity is the instance id (`ca.ClientIdentity`) |
| An old certificate is rejected although the instance is re-enabled | `legacy_revoked_at` is sticky (`0010_legacy_revoked.sql`) | Issue a certificate recorded in the registry |
| Revoked certificate still completes a TLS handshake | No CRL is used; only the control plane's registry check rejects it (`checkCert`) | Do not rely on the handshake as proof |

The certificate errors are also listed in [errors](../errors.md).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Should `POST /api/instances/{id}/revoke` also stop or remove the agent, or mark the agent
  row? `TBD (owner: control-plane maintainer)`.
- Is an un-revoke endpoint intended, or is re-issuing a certificate the only supported
  path? `TBD (owner: control-plane maintainer)`.
