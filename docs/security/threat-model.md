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
  - control-plane/internal/netguard/**
  - control-plane/internal/api/evidence.go
  - control-plane/internal/api/mfa.go
  - control-plane/cmd/controld/**
  - control-plane/cmd/releasesign/**
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
  - agent/crates/agent-core/src/safefs.rs
  - agent/crates/agent-core/src/sqlserver.rs
  - agent/crates/agent-core/src/update.rs
  - agent/crates/agent-bin/src/config.rs
  - agent/crates/agent-bin/src/install.rs
  - desktop/src/api.rs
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
- The release update signing key: the private key exists only in the release environment secret; the public key is embedded in the Go, agent and desktop builds.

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
| Desktop console | HTTPS client to the API, default `https://127.0.0.1:8080`; sending a token over plaintext `http://` to a non-loopback host is refused | `desktop/src/api.rs:DEFAULT_API_BASE` |
| Signed update descriptor | HTTPS fetch of `latest.json` and `latest.json.sig` from GitHub Releases, verified against the pinned release key before parsing | `control-plane/internal/update/check.go` |
| Agent self-update | Signed descriptor served over mTLS gRPC; binary staged under the agent data directory | `control-plane/internal/ingest/update.go`, `agent/crates/agent-core/src/update.rs` |
| AD/LDAP | outbound from `controld`, resolved and checked by the `netguard` service policy (loopback and private RFC1918/ULA allowed; link-local, multicast and unspecified refused) | `control-plane/internal/auth/ldap.go` |
| SMTP | outbound from `controld`, resolved and checked by the `netguard` service policy (loopback and private RFC1918/ULA allowed; link-local, multicast and unspecified refused) | `control-plane/internal/rules/notify.go` |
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
| Client → HTTP API | S | Stolen or guessed bearer token | Admin token compared in constant time; API tokens and sessions stored as SHA-256 hashes; revoked/expired API tokens and expired sessions rejected; sessions have a hard 168 h maximum from creation and are invalidated on any MFA enrollment change or admin revocation; admin can list and revoke sessions; directory sessions can require a TOTP second factor (secret sealed with the master key, replay step rejected, 80-bit recovery codes stored as keyed HMAC-SHA256 hashes and single-use) | MFA is optional and directory-only: the admin token (break-glass) and API tokens bypass it; no token binding or idle timeout; a stolen token works until expiry, revocation or the 168 h bound; API token expiry is optional; account revocation invalidation is manual |
| Client → HTTP API | S | MFA bypass, replay or recovery-code reuse | TOTP codes are 6-digit HMAC-SHA1 over 30 s with ±1 step constant-time verification and a matched step must be greater than `last_step`; recovery codes are 10 single-use 80-bit codes stored as keyed HMAC-SHA256 hashes with the master key (legacy 40-bit SHA-256 hashes still verify once and are upgraded on use); enrollment/confirm/disable require an LDAP session and confirm/disable re-verify the account password through the directory under the shared user/IP throttle (`429` + `Retry-After`); every MFA enrollment change deletes the user's sessions; secrets are sealed with master key AAD `sqlaudit-mfa-secret-v1:<username>` | No policy forces enrollment; admin token and API tokens cannot enroll and skip MFA; `controld mfa-reset` clears an enrollment with local data-directory access; legacy unkeyed recovery-code hashes stay acceptable until consumed; no per-user alerting on MFA changes |
| Client → HTTP API | R | Admin mutation disputed or repudiated | `admin_audit` records `at`, `actor`, `method`, URL `path` and final `status` for admin-role mutations; query strings, bodies and secrets are excluded; admin-only `GET /api/auth/audit` | Local SQLite table, fail-open and admin mutations only (`GET`, public login and failed viewer attempts not recorded); no external tamper-evident sink |
| Client → HTTP API | S, D | Password guessing | `auth.Throttle`: 5 failures per user, 20 per IP, 5 → 30 min lockout, `429` + `Retry-After`; 750 ms failure floor; an invalid/replayed/consumed MFA code (`mfa_invalid`) counts as a failure on both keys; a directory error at login charges the IP key and applies the failure delay; MFA confirm/disable share the same throttle | The throttle is an in-memory map (`auth.Throttle`), so lockout is per process and not shared across nodes; `mfa_required` answers do not increment counters |
| Client → HTTP API | E | Viewer performs an admin action | Per-route `access` policy, viewer `403 forbidden`; unknown patterns are admin-only | No per-instance authorization |
| Client → HTTP API | T | Malformed or cross-site request body | Strict JSON decode with unknown-field rejection; 64 KiB body cap; `application/json` required so a cross-site form cannot post | None observed |
| Client → HTTP API | I | API reached from another host | Loopback default; non-loopback requires TLS 1.2+ (`LoadHTTPTLSConfig`); Host allowlist (`requireAllowedHosts`) against DNS rebinding; HSTS over TLS (`withHSTS`); every response carries `Content-Security-Policy` (`default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'`), `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer` (`withSecurityHeaders`), and `web/index.html` repeats the CSP as a meta tag | No `X-Frame-Options` (clickjacking is covered by `frame-ancestors 'none'`); headers do not replace input validation |
| Client → HTTP API | D | Oversized evidence export | `GET /api/evidence` caps a request at 366 days (`422`) and 10,000 rows (`413`) with bounded count-before-load queries in both range and incident mode | Report CSV endpoints keep their own limits |
| Client → HTTP API | D | Slowloris | HTTP timeouts (read header 10 s, read 60 s, idle 120 s), 64 KiB header cap (`newHTTPServer`) | No API rate limiting |
| Browser UI | S, I | Token read by injected script | Token in `sessionStorage` (`web/src/lib/auth.svelte.js`); CSP restricts script sources to `'self'` | Token is still readable by any same-origin script; there is no `HttpOnly` session cookie |
| HTTP API → admin targets | I, E | Server-side request forgery through admin-configured webhooks, Slack/Teams, SMTP or LDAP | The `netguard` strict guard refuses loopback, private (RFC1918/ULA), link-local, multicast and unspecified addresses for webhooks, Slack/Teams and notification channels at save, at DNS dial (`Control`) and on every redirect. Admin-configured LDAP/AD and SMTP targets use the service policy: loopback and private (RFC1918/ULA) are allowed, while link-local, multicast and unspecified are refused at save, DNS dial and delivery; LDAP and SMTP tests reuse it | Admin-configured public hosts stay reachable by design; LDAP/AD and SMTP targets on loopback or private networks are allowed by design; `insecure_skip_verify` and SMTP TLS `none` remain operator opt-ins |
| Release descriptor → agent/desktop | T | Tampered, unsigned or expired agent binary or installer | Release-time Ed25519 signature over `version\nsize\nsha256`; `latest.json.sig` verified against the pinned release key and `key_id` before parsing; signed `expires` (default 30 days) and optional signed `next_key` live inside `latest.json`; every verifier refuses an expired descriptor; `controld` never loads the private key and only serves signatures it re-verifies against the signed descriptor; the agent re-verifies staged bytes before `--version`; the desktop verifies the installer signature and SHA-256 | The pinned key remains until a rotation release's `next_key` is persisted by the agent (`next-key.json` 0600 under its data directory) and desktop (config directory), after which either key with matching `key_id` is accepted; a `next_key` on an invalid or expired manifest is ignored; a `latest.json` without a signed entry leaves updates unavailable (`fail-closed`); no rollback protection beyond the staged-version reject list |
| Agent host → local state / install config | T, E | Tampered state file or config folder writable by a non-admin | State/temp writes use `create_new` random-suffix temp files, `O_NOFOLLOW`/reparse-point checks, fsync and atomic rename; the data directory is validated before the instance lock; Windows install requires an admin-only config folder and file ACL (SYSTEM, Administrators, TrustedInstaller) and copies TLS files from one verified snapshot whose paths must stay inside the config folder | Windows data-directory validation allows SYSTEM, Administrators, TrustedInstaller and the agent account; the control-plane data-directory Windows ACL is still `TBD (owner: deployment)` |
| HTTP API → LDAP | I | Credentials in clear on the wire | Only `ldaps://` or `ldap://` + StartTLS (`auth.ValidateURL`); TLS 1.2 minimum | `insecure_skip_verify` disables certificate checks when an operator enables it |
| HTTP API → LDAP | I | Bind password exposed | Sealed with the master key, never returned (`bind_password_set` only) | Master key compromise exposes it |
| Control plane → SMTP | I | Alarm mail in clear | TLS 1.2 minimum in `notify.go` | `smtp tls mode` may be `none` (`config.load` accepts it) |
| Agent → SQL Server | S | Rogue SQL Server certificate | Server certificate validation by default (`tiberius` 0.13 over `rustls` 0.23 with the `aws-lc-rs` provider; only the configured CA is trusted) | `SQL_TRUST_CERT` / `trust_cert` disables it (`sqlserver.rs`) |
| Agent → SQL Server | I | SQL credentials on the agent host | `agent.conf` `0600` on Linux, `icacls` to SYSTEM/Administrators on Windows; redacted in logs | Plaintext in `agent.conf`; no encryption at rest |
| Local data directory / CA | E | CA key read and used to mint agents | `ca.key.enc` sealed AES-256-GCM under the master key; master key from env or DPAPI/`0600` file; wrong key refuses to start; cold-archive directories are `0700` and archive files `0600`; SQLite DB, WAL and SHM are `0600` on Unix after open | No HSM; CA key valid 10 years with no rotation procedure |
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
- **Encrypted backup and sealed secrets.** Backup archives are passphrase-encrypted; CA key, SQL, LDAP and SMTP passwords and TOTP MFA secrets are sealed with the master key; recovery codes are stored only as keyed HMAC-SHA256 hashes (legacy unkeyed hashes verify once and are upgraded).
- **TOTP MFA for directory sessions.** Optional enrollment (`GET/POST /api/auth/mfa*`) with a sealed 20-byte TOTP secret, a one-time `otpauth://` URI and 10 single-use 80-bit recovery codes, step replay rejection (`last_step`), strict directory-session guard (403 `mfa requires a directory session` for admin/API tokens), password re-verification with the shared user/IP throttle on confirm/disable, session invalidation on every MFA change, login answers `mfa_required`/`mfa_invalid`, localized re-login notices in both consoles, and local `controld mfa-reset -username` recovery.
- **Scoped API tokens and session management.** API token secrets (`sqlaudit_pat_…`) are stored only as SHA-256 (`api_tokens.token_hash`), returned only on create/rotate, have a `read` or `admin` scope, optional expiry, rotation and idempotent revocation; directory sessions expire after `session_hours` (default 8, at most 168) and a hard 168 h bound from creation, are invalidated on MFA changes and admin revocation, and admins can list and revoke sessions (the derived 16-hex public id identifies the user; revoking deletes every session of that user). The admin token and API tokens are not sessions and cannot be listed or revoked through `/api/auth/sessions`.
- **Signed updates and installers.** `releasesign -update-signatures` signs the installer and each agent binary (canonical `version\nsize\nsha256` payload) into `latest.json` at release time, and `latest.json.sig` signs the whole descriptor; Go, agent and desktop pin the same release public key and `key_id` (`sqlaudit-update-23ef580e`). `controld` never holds the private key and only serves descriptors whose signature verifies; the agent and desktop refuse unsigned, wrong-key or tampered descriptors, and the agent re-verifies staged bytes before `--version`.
- **Console security headers.** Every `controld` response, including API errors and static files, carries CSP, `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer` (`withSecurityHeaders`); `web/index.html` repeats the CSP as a meta tag.
- **Outbound target guard.** Admin-configured webhooks, Slack/Teams and notification channels are checked by the `internal/netguard` strict policy: loopback, private (RFC1918/ULA), link-local, multicast and unspecified addresses are refused at save, the HTTP transport fails closed at DNS dial, and every redirect is re-validated. LDAP/AD and SMTP use the service policy: loopback and private (RFC1918/ULA) targets are allowed while link-local, multicast and unspecified addresses are refused at save, DNS dial and delivery.
- **Local file modes and agent trusts.** Cold-archive directories are `0700` and archive files `0600`; SQLite DB/WAL/SHM are `0600` after open; the agent validates its data directory owner/ACL at startup, writes state through exclusive random-suffix temp files that never follow links, and on Windows install requires an admin-only config folder/file ACL with TLS paths contained in one verified snapshot.
- **Agent log redaction and insecure-mode guard.** The agent redacts secrets (PEM blocks, bearer tokens, `key=value`/`key: value`) in its in-memory ring, `agent.log` and both tracing sinks; `controld --insecure` fails startup when any listen address is not loopback.
- **Admin action audit trail.** Every admin-role `POST`/`PUT`/`PATCH`/`DELETE` under `/api/` inserts `at`, actor, method, URL path and status into `admin_audit` (fail-open, no query/body/secrets), readable by admins only, pruned to 90 days and the newest 10,000 entries.

## Unproven mitigations and gaps

These are marked TBD rather than assumed:

- XSS impact on the browser token: CSP restricts scripts to the same origin, but any successful same-origin script injection still reads the token from `sessionStorage`. `TBD (owner: security maintainer)`.
- API rate limiting and per-agent quotas: only login is throttled. `TBD (owner: security maintainer)`.
- SMTP with `tls mode none`: allowed by configuration. `TBD (owner: operator)`.
- LDAP with `insecure_skip_verify`: allowed by configuration. `TBD (owner: operator)`.
- SQL Server certificate trust: `SQL_TRUST_CERT` disables validation. `TBD (owner: operator)`.
- Windows ACL of the control-plane data directory under the service account: the agent validates its own data and install directories, but `controld` relies on the deployment ACL. `TBD (owner: deployment)`.
- Log retention and off-host log integrity: not enforced in code. `TBD (owner: operator)`.
- Admin audit trail tamper resistance: local SQLite table, fail-open, admin mutations only; no off-host sink or export. `TBD (owner: security maintainer)`.
- API token lifecycle policy: expiry is optional and scopes are only `read`/`admin`; operators must issue short expiries and rotate/revoke manually. `TBD (owner: operator)`.
- Release signing key rotation and HSM-backed CA key: `releasesign` embeds signed expiry and optional `next_key` in `latest.json`, agents and desktops persist an accepted next key and accept either key with matching `key_id`, and the [release procedure](../operations/release.md#key-rotation) documents the two-phase rotation; CA key rotation and HSM backing have no procedure in code. `TBD (owner: security maintainer)`.
- MFA coverage: optional and only for directory logins; the admin token and scoped API tokens never require MFA, and local data-directory access allows `controld mfa-reset` to clear an enrollment. `TBD (owner: security maintainer)`.

## Open questions

- Who owns this document and accepts the residual risk? `TBD (owner: security maintainer)`.
- Is the HTTP API ever meant to be exposed on a LAN, and with which TLS certificate? The code permits it with TLS; the deployment policy is `TBD (owner: operator)`.
- What is the acceptable lifetime of an unrevoked stolen agent certificate (90-day leaf, no OCSP/CRL)? `TBD (owner: security maintainer)`.
