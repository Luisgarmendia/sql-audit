---
title: Threat model
owner: TBD
sources:
  - control-plane/internal/ingest/**
  - control-plane/internal/ca/**
  - control-plane/internal/auth/**
  - control-plane/internal/api/**
  - control-plane/internal/config/**
  - control-plane/internal/backup/**
  - control-plane/internal/store/certificates.go
  - control-plane/internal/store/renewal.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/api_tokens.go
  - control-plane/internal/store/admin_audit.go
  - control-plane/internal/store/mfa.go
  - control-plane/internal/store/migrations/0047_console_security.sql
  - control-plane/internal/store/migrations/0048_mfa.sql
  - control-plane/internal/rules/notify.go
  - control-plane/cmd/controld/**
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - agent/crates/agent-bin/src/config.rs
  - proto/audit/v1/audit.proto
verified: c748dff
status: current
---

# Threat model

Scope: the `controld` control plane and the Rust agent, as implemented in this repository. Assets, credentials and their storage are catalogued in [data classification](data-classification.md); roles and tokens are described in [authentication](auth.md).

## Assets

- Agent certificate identities and the internal CA that issues them.
- The master key and everything sealed with it (CA key, SQL passwords, LDAP/SMTP passwords).
- Audit events, including statement text.
- Operator sessions, scoped API tokens and the admin token.
- TOTP MFA enrollments: sealed TOTP secrets and recovery-code hashes.
- The admin action audit trail.
- Backup archives, which contain the database, the CA key and the master key.

## Trust boundaries and entry points

```mermaid
flowchart LR
    subgraph AH["Agent host"]
        AG["agent-bin"]
        AB[("audit-buffer.dat")]
        ACFG["agent.conf, client.key, client.crt"]
    end
    subgraph CP["Control-plane host"]
        G["gRPC ingest"]
        A["HTTP API and web UI"]
        D[("controld.db")]
        K["internal CA and master key"]
    end
    subgraph OC["Operator clients"]
        W["Browser"]
        P["Desktop console"]
    end
    SQL[("SQL Server")]
    L[("AD/LDAP")]
    M[("SMTP")]
    B[("Backup archive")]
    SQL --> AG
    ACFG --> AG
    AG --> AB
    AG -->|"mTLS, TLS 1.3"| G
    G --> D
    W -->|"Bearer token"| A
    P -->|"Bearer token"| A
    A --> D
    A --> L
    A -->|"alarm email"| M
    K -->|"signs client certificates"| ACFG
    D -->|"passphrase-encrypted"| B
    K --> B
```

Entry points, with their defaults:

| Entry point | Default / configuration | Grounding |
|---|---|---|
| gRPC ingest | `127.0.0.1:9443` (`CONTROLD_GRPC_ADDR` / `--grpc-addr`) | `control-plane/internal/config/config.go:load` |
| HTTP API and web UI | `127.0.0.1:8080` (`CONTROLD_HTTP_ADDR` / `--http-addr`); a non-loopback bind requires `--http-tls-cert`/`--http-tls-key` | `config.ValidateHTTPConfig` |
| Browser UI | static files under `/`, public | `control-plane/internal/api/auth.go:authenticate` |
| Desktop console | HTTP client to the API, default `http://127.0.0.1:8080` | `desktop/src/api.rs:DEFAULT_API_BASE` |
| AD/LDAP | outbound from `controld` | `control-plane/internal/auth/ldap.go` |
| SMTP | outbound from `controld` | `control-plane/internal/rules/notify.go` |
| SQL Server | outbound from the agent | `agent/crates/agent-core/src/sqlserver.rs` |
| Local data directory | CA, keys, database | `control-plane/cmd/controld/main.go:run` |
| Backup / restore | `POST /api/backup`, `controld restore-backup` | `control-plane/internal/api/storage.go`, `control-plane/cmd/controld/restore.go` |

## STRIDE by boundary

S Spoofing · T Tampering · R Repudiation · I Information disclosure · D Denial of service · E Elevation of privilege.

| Boundary | Threat | Example | Control in code | Residual gap |
|---|---|---|---|---|
| Agent → gRPC | S | Connection with no client certificate | `tls.RequireAndVerifyClientCert` with the CA in `--tls-ca` (`ingest.ServerTLS`); `identifyCert` requires a verified chain | A stolen `client.key` impersonates the agent until its serial is revoked |
| Agent → gRPC | S, T, E | Agent claims another instance id | `checkClaim`: claimed `instance_id` must equal the certificate identity, else `PermissionDenied instance id does not match client certificate identity` | None observed |
| Agent → gRPC | E | Revoked certificate keeps streaming | `checkCert` before every RPC and before every `ReportEvents` batch; `PermissionDenied client certificate revoked` | Depends on the operator revoking the instance |
| Agent → gRPC | T | Replayed or duplicated events | Unique `id` and `(instance_id, sequence_no)`; duplicates counted as accepted; `received_at` set by the server | No per-event signature beyond the TLS channel |
| Agent → gRPC | R | Disputed event origin | Server logs identity, accepted/duplicates/rejected; registry records issued serials | Log retention is TBD (owner: operator) |
| Agent → gRPC | I | Events read on the wire | TLS 1.3 minimum | None observed |
| Agent → gRPC | D | Oversized streams | 4 MiB gRPC receive limit (`grpcMaxRecvMsgSize`); inventory caps 50,000 tables / 2,000,000 columns; keepalive parameters | No per-agent request rate limit |
| Client → HTTP API | S | Stolen or guessed bearer token | Admin token compared in constant time; API tokens and sessions stored as SHA-256 hashes; revoked/expired API tokens and expired sessions rejected; admin can list and revoke active sessions; directory sessions can require a TOTP second factor (secret sealed with the master key, replay step rejected, recovery codes hashed and single-use) | MFA is optional and directory-only: the admin token (break-glass) and API tokens bypass it; no token binding; a stolen token works until expiry or revocation; API token expiry is optional; session revocation is a manual admin action |
| Client → HTTP API | S | MFA bypass, replay or recovery-code reuse | TOTP codes are 6-digit HMAC-SHA1 over 30 s with ±1 step constant-time verification and a matched step must be greater than `last_step`; recovery codes are 10 single-use SHA-256 hashes consumed on first use; enrollment/confirm/disable require an LDAP session (401/403 otherwise); secrets are sealed with master key AAD `sqlaudit-mfa-secret-v1:<username>` | No policy forces enrollment; admin token and API tokens cannot enroll and skip MFA; `controld mfa-reset` clears an enrollment with local data-directory access; no per-user alerting on MFA changes |
| Client → HTTP API | R | Admin mutation disputed or repudiated | `admin_audit` records `at`, `actor`, `method`, URL `path` and final `status` for admin-role mutations; query strings, bodies and secrets are excluded; admin-only `GET /api/auth/audit` | Local SQLite table, fail-open and admin mutations only (`GET`, public login and failed viewer attempts not recorded); no external tamper-evident sink |
| Client → HTTP API | S, D | Password guessing | `auth.Throttle`: 5 failures per user, 20 per IP, 5 → 30 min lockout, `429` + `Retry-After`; 750 ms failure floor; an invalid/replayed/consumed MFA code (`mfa_invalid`) counts as a failure on both keys | The throttle is an in-memory map (`auth.Throttle`), so lockout is per process and not shared across nodes; `mfa_required` answers do not increment counters |
| Client → HTTP API | E | Viewer performs an admin action | Per-route `access` policy, viewer `403 forbidden`; unknown patterns are admin-only | No per-instance authorization |
| Client → HTTP API | T | Malformed or cross-site request body | Strict JSON decode with unknown-field rejection; 64 KiB body cap; `application/json` required so a cross-site form cannot post | None observed |
| Client → HTTP API | I | API reached from another host | Loopback default; non-loopback requires TLS 1.2+ (`LoadHTTPTLSConfig`); Host allowlist (`requireAllowedHosts`) against DNS rebinding; HSTS over TLS (`withHSTS`) | No `Content-Security-Policy`, `X-Frame-Options` or `X-Content-Type-Options` header is set |
| Client → HTTP API | D | Slowloris | HTTP timeouts (read header 10 s, read 60 s, idle 120 s), 64 KiB header cap (`newHTTPServer`) | No API rate limiting |
| Browser UI | S, I | Token read by injected script | Token in `sessionStorage` (`web/src/lib/auth.svelte.js`) | XSS exposure is TBD without a CSP; token is readable by any script on the page |
| HTTP API → LDAP | I | Credentials in clear on the wire | Only `ldaps://` or `ldap://` + StartTLS (`auth.ValidateURL`); TLS 1.2 minimum | `insecure_skip_verify` disables certificate checks when an operator enables it |
| HTTP API → LDAP | I | Bind password exposed | Sealed with the master key, never returned (`bind_password_set` only) | Master key compromise exposes it |
| Control plane → SMTP | I | Alarm mail in clear | TLS 1.2 minimum in `notify.go` | `smtp tls mode` may be `none` (`config.load` accepts it) |
| Agent → SQL Server | S | Rogue SQL Server certificate | Server certificate validation by default | `SQL_TRUST_CERT` / `trust_cert` disables it (`sqlserver.rs`) |
| Agent → SQL Server | I | SQL credentials on the agent host | `agent.conf` `0600` on Linux, `icacls` to SYSTEM/Administrators on Windows; redacted in logs | Plaintext in `agent.conf`; no encryption at rest |
| Local data directory / CA | E | CA key read and used to mint agents | `ca.key.enc` sealed AES-256-GCM under the master key; master key from env or DPAPI/`0600` file; wrong key refuses to start | No HSM; CA key valid 10 years with no rotation procedure |
| Local data directory / CA | T | Partial or forged CA files | Incomplete CA state is an error; key must match the certificate (`ca.load`) | File-system integrity is the host's responsibility |
| Local data directory / CA | R | Unknown certificate issued | Every issuance is recorded in `issued_certificates`; issuance fails when recording fails | No external audit sink |
| Backup / restore | I | Backup archive stolen | AES-256-GCM with an argon2id key (t=3, m=64 MiB, p=4); header authenticated; `Cache-Control: no-store` | Archive holds `ca.key.enc` and `master.key`; passphrase strength beyond 12 characters is not enforced |
| Backup / restore | T | Modified archive | GCM authentication fails with `wrong passphrase or corrupted backup` | None observed |
| Backup / restore | D | Hostile KDF parameters | Decrypt only accepts the written parameters or bounded ranges (t ≤ 4, m ≤ 256 MiB, p ≤ 8) | None observed |
| Agent certificate delivery | I | Bundle carries key and SQL password | Admin-only endpoints; archive entries `0600`; installers restrict permissions | A downloaded ZIP is protected by the operator |

> Inferred: cross-site request forgery does not apply to the API as built, because it accepts no cookies and reads the credential only from the explicit `Authorization` header (`bearerToken`); a cross-site page cannot set that header without CORS, and the API sends no CORS headers.

## Controls actually present

- **Mutual TLS on ingest.** Agents authenticate with an internal-CA client certificate; the server requires TLS 1.3 and verifies the chain (`control-plane/internal/ingest/tls.go`).
- **Internal CA.** P-256 CA, 10-year root, encrypted key at rest, all issuance recorded, server certificate auto-renewed within 30 days, agent certificates 90 days and renewed from the agent's locally generated key (see [authentication](auth.md)).
- **Revocation.** The certificate registry is checked per RPC and per batch, with no cache (`store.CertificateStatus`).
- **Login throttling and timing equalization** (`control-plane/internal/auth/throttle.go`, `api.handleLogin`).
- **TLS configuration.** gRPC ingest TLS 1.3; HTTP API TLS 1.2+; LDAP TLS 1.2+; SMTP TLS 1.2+.
- **Loopback-first deployment.** The HTTP API binds to loopback unless an operator configures otherwise, and a non-loopback bind without TLS is refused.
- **Encrypted backup and sealed secrets.** Backup archives are passphrase-encrypted; CA key, SQL, LDAP and SMTP passwords and TOTP MFA secrets are sealed with the master key; recovery codes are stored only as SHA-256 hashes.
- **TOTP MFA for directory sessions.** Optional enrollment (`GET/POST /api/auth/mfa*`) with a sealed 20-byte TOTP secret, a one-time `otpauth://` URI and 10 single-use recovery codes, step replay rejection (`last_step`), strict directory-session guard (403 `mfa requires a directory session` for admin/API tokens), login answers `mfa_required`/`mfa_invalid`, and local `controld mfa-reset -username` recovery.
- **Scoped API tokens and session management.** API token secrets (`sqlaudit_pat_…`) are stored only as SHA-256 (`api_tokens.token_hash`), returned only on create/rotate, have a `read` or `admin` scope, optional expiry, rotation and idempotent revocation; admins can list active directory sessions (derived 16-hex public id) and revoke them. The admin token and API tokens are not sessions and cannot be listed or revoked through `/api/auth/sessions`.
- **Admin action audit trail.** Every admin-role `POST`/`PUT`/`PATCH`/`DELETE` under `/api/` inserts `at`, actor, method, URL path and status into `admin_audit` (fail-open, no query/body/secrets), readable by admins only, pruned to 90 days and the newest 10,000 entries.

## Unproven mitigations and gaps

These are marked TBD rather than assumed:

- XSS impact on the browser token: no CSP or other header mitigations are set. `TBD (owner: security maintainer)`.
- API rate limiting and per-agent quotas: only login is throttled. `TBD (owner: security maintainer)`.
- SMTP with `tls mode none`: allowed by configuration. `TBD (owner: operator)`.
- LDAP with `insecure_skip_verify`: allowed by configuration. `TBD (owner: operator)`.
- SQL Server certificate trust: `SQL_TRUST_CERT` disables validation. `TBD (owner: operator)`.
- Windows ACL of the data directory under the service account: not expressed in code. `TBD (owner: deployment)`.
- Log retention and off-host log integrity: not enforced in code. `TBD (owner: operator)`.
- Admin audit trail tamper resistance: local SQLite table, fail-open, admin mutations only; no off-host sink or export. `TBD (owner: security maintainer)`.
- API token lifecycle policy: expiry is optional and scopes are only `read`/`admin`; operators must issue short expiries and rotate/revoke manually. `TBD (owner: operator)`.
- Key/CA rotation and HSM-backed CA key: no procedure in code. `TBD (owner: security maintainer)`.
- MFA coverage: optional and only for directory logins; the admin token and scoped API tokens never require MFA, and local data-directory access allows `controld mfa-reset` to clear an enrollment. `TBD (owner: security maintainer)`.

## Open questions

- Who owns this document and accepts the residual risk? `TBD (owner: security maintainer)`.
- Is the HTTP API ever meant to be exposed on a LAN, and with which TLS certificate? The code permits it with TLS; the deployment policy is `TBD (owner: operator)`.
- Should the control plane set security headers (CSP, frame and content-type options)? `TBD (owner: security maintainer)`.
- What is the acceptable lifetime of an unrevoked stolen agent certificate (90-day leaf, no OCSP/CRL)? `TBD (owner: security maintainer)`.
