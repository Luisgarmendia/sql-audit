---
title: Authentication and authorization
owner: TBD
sources:
  - control-plane/internal/auth/**
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/login.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/api/stream.go
  - control-plane/internal/stream/**
  - control-plane/internal/api/admin_security.go
  - control-plane/internal/api/mfa.go
  - control-plane/internal/api/evidence.go
  - control-plane/internal/api/ldap_settings.go
  - control-plane/internal/netguard/**
  - control-plane/internal/update/update.go
  - control-plane/internal/config/admintoken.go
  - control-plane/internal/config/config.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/api_tokens.go
  - control-plane/internal/store/admin_audit.go
  - control-plane/internal/store/mfa.go
  - control-plane/internal/store/migrations/0047_console_security.sql
  - control-plane/internal/store/migrations/0048_mfa.sql
  - control-plane/cmd/controld/mfa_reset.go
  - control-plane/internal/store/ldap.go
  - control-plane/internal/ingest/**
  - control-plane/internal/ca/**
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
  - agent/crates/agent-core/src/safefs.rs
  - agent/crates/agent-core/src/update.rs
  - agent/crates/agent-bin/src/install.rs
  - web/src/lib/auth.svelte.js
  - web/src/lib/api.js
  - web/src/lib/Login.svelte
  - web/src/lib/MfaSettings.svelte
  - desktop/src/auth.rs
  - desktop/src/api.rs
  - desktop/src/app/auth_view.rs
  - desktop/src/app/security_view.rs
  - desktop/src/app/server_settings.rs
  - proto/audit/v1/audit.proto
verified: f37c951
status: current
---

# Authentication and authorization

Two separate trust domains meet in `controld`:

- **Operators** authenticate to the HTTP API (`/api/*`) with a break-glass admin token, a scoped API token, or a session created by directory (AD/LDAP) login. Authorization is a role (`admin` or `viewer`) plus a per-route policy.
- **Agents** authenticate to the gRPC ingest service with a mutual-TLS client certificate issued by the control plane's internal CA. The certificate identity is the agent's authorization.

`admin` and `viewer` are the only roles (`control-plane/internal/auth/auth.go:RoleAdmin`, `RoleViewer`).

## HTTP request authentication

Every request passes through `(*server).authenticate` (`control-plane/internal/api/auth.go`):

```mermaid
flowchart TD
    A["HTTP request"] --> B{"Path /api or /api/...?"}
    B -- no --> C["Static UI handler (public)"]
    B -- yes --> D{"Route policy public?"}
    D -- yes --> E["Route handler"]
    D -- no --> F{"Authorization: Bearer token?"}
    F -- no --> G["401 unauthorized"]
    F -- yes --> H{"Matches admin token?"}
    H -- yes --> I["Principal admin, method admin_token"]
    H -- no --> J{"API token by SHA-256 hash?"}
    J -- yes --> K{"Revoked, expired or unknown scope?"}
    K -- yes --> G
    K -- no --> L["Principal from token, method api_token"]
    J -- no --> M{"Session by SHA-256 of token?"}
    M -- no --> G
    M -- yes --> N{"Expired or unknown role?"}
    N -- yes --> G
    N -- no --> O["Principal from session, method ldap"]
    I --> P{"Role admin or route policy allows?"}
    L --> P
    O --> P
    P -- no --> Q["403 forbidden"]
    P -- yes --> E
```

- Non-API paths bypass authentication entirely: the embedded web UI under `/` is served without a token so it can render its login screen (`isAPIPath`).
- The route policy comes from the same `routes` table that registers the mux (`(*server).newMux`), so a route cannot exist without a policy. Unknown patterns, including mux redirects, get the zero policy, which is admin-only (fail closed).
- A missing or invalid credential answers `401` `{"error":"unauthorized"}` with `WWW-Authenticate: Bearer`; an authenticated caller without the required role answers `403` `{"error":"forbidden"}`.
- The bearer prefix is matched case-insensitively (`bearerToken`); the credential is read only from the `Authorization` header, never from a cookie.

## Token types

### Admin token

`config.AdminToken` (`control-plane/internal/config/admintoken.go`) resolves it in this order:

1. `CONTROLD_ADMIN_TOKEN` (at least 32 characters, `AdminTokenMinLen`).
2. The token file at `--admin-token-file` / `CONTROLD_ADMIN_TOKEN_FILE`, default `<data-dir>/admin.token`.
3. Otherwise a new 32-byte random token (base64url) is written to that path with mode `0600` and create-exclusive semantics, and the path is logged. The token value itself is never logged.

The presented token is compared as SHA-256 with `subtle.ConstantTimeCompare` (`resolvePrincipal`), so the comparison is constant-time. The resulting principal is `admin` / `Administrator` / role `admin`, method `admin_token`, with no expiry: it keeps working when the directory is down or unconfigured (break-glass). An empty admin token disables this path entirely (`adminConfigured` is false) and only API tokens and sessions can authenticate. The admin token never requires or manages MFA: `GET/POST /api/auth/mfa*` answer it `403` `{"error":"mfa requires a directory session"}`. This bypass is a deliberate recovery decision (when the directory or the enrolled device is unavailable the admin token must still work) and remains a residual risk recorded in the [threat model](threat-model.md).

### Scoped API token

- Format: `sqlaudit_pat_` followed by 32 random bytes base64url-encoded without padding (`auth.NewAPIToken`), with a random 16 lowercase hex id (`auth.NewTokenID`). Only the hex SHA-256 of the secret is stored (`auth.HashToken`, `api_tokens.token_hash`, migration `0047_console_security.sql`); the secret is returned only by create (`201`) and rotate (`200`) and is never listed or logged.
- The `api_tokens` row holds `id`, `name`, `scope`, `token_hash`, `created_by`, `created_at`, optional `expires_at`, optional `revoked_at` and optional `last_used_at`. `scope` is `read` (principal role `viewer`) or `admin` (role `admin`). `expires_at` is optional; when set it must be a future RFC3339 time, and once reached the token is rejected with `401`. `last_used_at` is written at most once per minute (`sessionTouchEvery`).
- Management endpoints are admin-only (viewer gets `403 forbidden`):
  - `GET /api/auth/tokens` lists metadata only, newest `created_at` first (`id` desc as tie breaker); no secret or hash is returned.
  - `POST /api/auth/tokens` creates a token from `{name, scope, expires_at?}`; `name` is trimmed and must be 1–100 characters, `scope` must be `read` or `admin`, and `expires_at` must be a future RFC3339 timestamp (omitted means no expiry). The response is `201` with the token metadata and the one-time `secret`; wrong `Content-Type` is `415`, invalid/malformed JSON is `400`.
  - `POST /api/auth/tokens/{id}/rotate` replaces the stored hash and clears `last_used_at` while preserving name, scope, timestamps and expiry; the old secret stops working immediately. Unknown id is `404 token not found`; rotating a revoked token is `409 token is revoked`.
  - `DELETE /api/auth/tokens/{id}` revokes the token (`revoked_at`, idempotent and keeping the first timestamp) and returns the metadata. Unknown id is `404 token not found`.
- An API token principal has username and display name equal to the token `name`, role from its scope, method `api_token`, and `expires_at` equal to the token expiry (`null` in `/api/auth/me` when none). Revoked, expired, unknown or invalid-scope tokens answer `401 unauthorized`. Authentication order is admin token, then API token, then directory session. API tokens bypass MFA and cannot call the MFA endpoints (`403` `mfa requires a directory session`), because MFA is bound to a directory identity.

### Session token

- `auth.NewToken` returns 32 random bytes, base64url-encoded. Only the hex SHA-256 is persisted (`auth.HashToken`, column `auth_sessions.token_hash`), so the database never holds a usable token.
- `resolvePrincipal` loads the session by hash, computes the effective expiry as `min(expires_at, created_at + 168 h)` (`maxSessionLifetime`, `store.MaxSessionLifetime`), rejects it when `!now.Before(effectiveExpiry)` (and deletes it), rejects any role other than `admin`/`viewer`, and updates `last_seen_at` at most once per minute (`sessionTouchEvery`).
- Expiry is `session_hours` after login: `1`–`168` when set through the API (`validateLDAP`, `maxSessionHours = 168`), clamped to 168 at login and `8` hours (`defaultSessionHours`) when the stored value is unset or non-positive. Independently of `session_hours`, no session outlives `store.MaxSessionLifetime` (168 h) from `created_at`.
- Sessions are invalidated when the user's MFA enrollment changes (`CreateMFAEnrollment`, `ConfirmMFAEnrollment` and `DeleteMFAEnrollment` delete every session of that user in the same transaction) and when an admin revokes sessions.
- `controld` deletes expired or over-168-h sessions every 10 minutes (`sessionPurgeInterval`, `control-plane/cmd/controld/sessions.go`).
- Admin session management: `GET /api/auth/sessions` (admin-only) lists `{id, username, display_name, role, created_at, expires_at, last_seen_at, current}` ordered by `created_at` desc then `token_hash` asc. `id` is the first 16 lowercase hex characters of SHA-256(token_hash) (`store.SessionID`); the full hash and token are never exposed. `current` is true only for the requesting LDAP session, never for an admin or API token. `DELETE /api/auth/sessions/{id}` (admin-only) finds the session matching that derived id (exact match), deletes every session of that user, answers `200 {"revoked":true}` and makes the next request `401`; unknown or malformed id is `404 session not found`. The admin token and API tokens are not sessions and are not listed or revocable here (revoke API tokens through `/api/auth/tokens/{id}`).

## Directory login (AD/LDAP)

```mermaid
sequenceDiagram
    actor U as User
    participant UI as Web UI or desktop console
    participant API as controld HTTP API
    participant T as Throttle per user and per IP
    participant D as AD/LDAP directory
    participant S as auth_sessions
    U->>UI: username and password
    UI->>API: POST /api/auth/login
    API->>T: check user and IP lockout
    alt locked
        T-->>API: locked
        API-->>UI: 429 too many failed login attempts, Retry-After
    else not locked
        API->>D: service bind, user search, user bind, group membership
        D-->>API: user with role admin or viewer
        alt confirmed MFA enrollment
            API-->>UI: 401 mfa_required when code is missing/empty
            UI->>API: POST /api/auth/login with code (TOTP or recovery)
            API-->>UI: 401 mfa_invalid, or continues when the code is accepted
        end
        API->>S: INSERT token_hash, role, expires_at
        API-->>UI: 200 token, expires_at, user
    end
    UI->>API: later requests with Authorization Bearer token
    API->>S: SELECT by SHA-256 of token
    API-->>UI: 200, or 401, or 403
```

`(*server).handleLogin` (`control-plane/internal/api/login.go`) implements it:

- Settings come from the `settings` table under `ldap.*` (`store.LoadLDAP`); the bind password is sealed with the master key (AES-256-GCM, AAD `sqlaudit-ldap-bind-password-v1`) and is never returned to a client, only `bind_password_set`.
- Login is disabled when the settings are not enabled or cannot be read: `503` `{"error":"directory login is not configured"}`.
- The key used for throttling and logging is the username normalized by stripping `DOMAIN\` and `@realm` (`auth.NormalizeUsername`) and truncated to 256 characters (`maxLoginNameLen`); the directory client normalizes the submitted name again, and the password is never trimmed.
- An empty username or password is rejected before any directory call, because an empty password would become an anonymous bind (`control-plane/internal/auth/ldap.go:authenticate`).
- Only `ldaps://` URLs, or `ldap://` together with StartTLS, are accepted (`auth.ValidateURL`; error text `plain ldap:// requires start_tls; credentials would travel in clear`). The directory TLS client requires TLS 1.2 (`tlsConfig`); `insecure_skip_verify` is an explicit operator opt-in and `ca_pem` adds a trusted CA.
- The flow is: optional service bind, user search with the filter escaped by `ldap.EscapeFilter` (size limit 2), user bind with the user DN, service re-bind, then transitive group membership with `1.2.840.113556.1.4.1941` (`inGroup`). The admin group is tested first, then the viewer group. Dial, bind and search time out after 10 seconds (`ldapTimeout`).

Outcomes:

| Condition | Answer |
|---|---|
| Directory not enabled/readable | `503` `directory login is not configured` |
| Unknown user, wrong password, ambiguous filter match | `401` `invalid username or password` |
| Valid credentials, no allowed group | `403` `user is not in an allowed group` |
| Directory unreachable or other infrastructure error | `502` `directory unavailable` (counts toward the per-IP throttle and applies `failDelay`) |
| Confirmed MFA enrollment and missing/empty `code` | `401` `mfa_required` (no session) |
| Confirmed MFA enrollment and invalid, expired, replayed or consumed `code` | `401` `mfa_invalid` (no session; counts as a failed login) |
| Throttled | `429` `too many failed login attempts; try again later` |

Management endpoints are admin-only: `GET/PUT /api/settings/ldap`, `POST /api/settings/ldap/test` (the test works even while login is disabled) and `GET /api/settings/ldap/groups?q=` (group search for the admin/viewer group pickers). The group search needs at least 2 characters after trimming, binds with the saved service account over the same TLS configuration and timeout as login, searches `(&(objectClass=group)(cn=*<query>*))` under `base_dn` and returns at most 25 `{name, dn}` entries; the query goes through `ldap.EscapeFilter` (RFC 4515), so `*`, `(`, `)`, `\` and NUL cannot alter the filter (`auth.BuildGroupFilter`). Test and search errors include a machine `code` (`not_configured`, `unreachable`, `tls`, `bind_failed`, `invalid_credentials`, `not_in_group`, `ambiguous_user`, `query_too_short`, `credentials_required`, `directory_error`); public login responses are unchanged. When a bind password is already stored, changing `url` or `bind_dn` without supplying it again is rejected with `bind_password required when url or bind_dn changes`.

## TOTP MFA (directory sessions)

Optional TOTP second factor for directory (LDAP) logins. It is scoped to directory sessions only: all four routes are registered under `accessAnyRole`, so any directory role (admin or viewer) can manage its own enrollment, but the handler requires a principal created by directory login (`method == "ldap"`). The admin token and scoped API tokens are answered `403` `{"error":"mfa requires a directory session"}`; those credentials stay single-factor and skip the second step at login.

- **Storage (migration `0048_mfa.sql`).** The `mfa_enrollments` table holds one row per directory identity, keyed by the normalized username (trimmed and lowercased, `auth.MFAIdentity`) as primary key. Columns: `username`, `secret` (TOTP secret sealed with the master key, AES-256-GCM, AAD `sqlaudit-mfa-secret-v1:<username>`, `store.SealSecret`), `pending` flag, `recovery_hashes` (JSON array of stored hashes: keyed `hmac-sha256:<hex>` HMAC-SHA256 hashes and, for enrollments created before 0.1.70, legacy unkeyed lowercase hex SHA-256 hashes), `last_step`, `created_at`, optional `confirmed_at`. The plaintext secret exists only in memory while handling a request; no plaintext secret or recovery code is stored.
- **TOTP parameters.** The secret is 20 random bytes rendered as uppercase RFC 4648 base32 without padding (`auth.GenerateTOTPSecret`). Codes are 6 digits (HMAC-SHA1, 30 s period) verified over a window of `now-1`, `now`, `now+1` steps with constant-time comparison (`auth.VerifyTOTP`, `TOTPDigits`, `TOTPPeriod`). A matched step is rejected unless it is strictly greater than the stored `last_step`, so a code cannot be replayed (`AcceptMFAStep` updates `last_step` only when `last_step < step`). Confirming an enrollment stores the accepted step as `last_step`, so the confirmation code cannot be reused at login. The enrollment response includes an authenticator URI of the form `otpauth://totp/SQL%20Audit:<user>?secret=<secret>&issuer=SQL%20Audit&algorithm=SHA1&digits=6&period=30` (`auth.OTPAuthURI`, issuer `SQL Audit`).
- **Recovery codes.** Ten unique single-use codes, each 10 random bytes (80 bits) rendered as 20 uppercase hex characters (`auth.GenerateRecoveryCodes`). Stored as `hmac-sha256:<hex>`: HMAC-SHA256 of the normalized (trimmed, uppercased) code with the master key and context `sqlaudit-mfa-recovery-code-v1\0` (`auth.HashRecoveryCode`); matching is constant-time (`auth.MatchRecoveryHash`). Codes stored by earlier versions in the old 40-bit, unkeyed SHA-256 format still verify once and are then replaced: consuming a legacy code removes it and rewrites the remaining legacy hashes as `hmac-sha256-legacy:<hex>` (HMAC with the master key over the old hash), so they keep working while stored in the keyed format. A recovery code is consumed on its first successful login (`ConsumeMFARecoveryHash` removes it from the array); a consumed code is rejected like any invalid code.
- **Endpoints (any LDAP session; JSON `Content-Type: application/json`, unknown fields rejected):**

| Request | Success | Errors |
|---|---|---|
| `GET /api/auth/mfa` | `200` `{"enrolled":bool,"pending":bool}` | `403 mfa requires a directory session` |
| `POST /api/auth/mfa/enroll` (no body) | `200` `{"secret","otpauth_uri","recovery_codes":[10]}` — shown only here | `409 mfa is already enrolled` for a confirmed enrollment; an existing pending enrollment is replaced |
| `POST /api/auth/mfa/confirm` `{"password","code"}` | `200` `{"enrolled":true}` | `400 no pending enrollment`, `400 invalid code`, `401 invalid username or password`, `429 too many failed attempts; try again later` (+`Retry-After`), `502 directory unavailable`, `503 directory login is not configured` |
| `POST /api/auth/mfa/disable` `{"password","code"}` | `200` `{"enrolled":false}` | `400 mfa is not enrolled`, `400 invalid code`, `401 invalid username or password`, `429 too many failed attempts; try again later` (+`Retry-After`), `502 directory unavailable`, `503 directory login is not configured`; accepts a current TOTP code or an unused recovery code |

  Wrong methods answer `405` with `Allow`; non-directory sessions `403` `mfa requires a directory session`; malformed JSON or wrong `Content-Type` answers the standard `400`/`415` messages; store failures answer `500 internal server error`. Confirm and disable re-verify the account password through the directory (`requireMFAPassword`); wrong credentials, a wrong group or an invalid code count toward the user and IP login throttles (`mfaFail`), and a locked key answers `429` with `Retry-After` before the directory is called. Every successful enrollment change (enroll, confirm, disable) deletes all sessions of the user in the store transaction; clients must sign in again.
- **Login.** `POST /api/auth/login` accepts an optional `code` (`loginRequest`). After the directory password check succeeds, `handleLogin` loads the MFA enrollment for `auth.MFAIdentity(user.Username)`. A pending or absent enrollment ignores `code`, so password-only logins of unenrolled accounts behave unchanged. For a confirmed enrollment, a missing or empty `code` answers `401` `{"error":"mfa_required"}` without creating a session, is logged as `login failed` with `reason=mfa_required` and padded by `failDelay`, but does not increment the throttle counters. An invalid, expired, replayed or consumed code answers `401` `{"error":"mfa_invalid"}`, is logged with `reason=mfa_invalid`, padded by `failDelay` and counts toward the existing per-user and per-IP login throttle (`Throttle.Fail`). A valid TOTP code updates `last_step`; a valid recovery code is removed from the stored hashes; only then is the session token minted. A store error answering `500 internal server error` aborts the login.
- **Recovery / reset.** If a user loses the authenticator device and has no recovery code left, an operator with local access to the database runs `controld mfa-reset -username <name>` (also `--username`; `--data-dir`/`--db-path` and `CONTROLD_DATA_DIR`/`CONTROLD_DB_PATH` default as other local commands). It deletes the `mfa_enrollments` row idempotently without the master key and prints `MFA reset for <normalized>` or `MFA reset for <normalized> (no enrollment found)`; the account's next login is password-only again. This is a local CLI command, not an HTTP endpoint.
- **Consoles.** The web UI and desktop console show a second "Código de verificación" login step when the API answers `mfa_required` (accepts a 6-digit TOTP code or a recovery code, resubmits `username`, `password` and `code`, shows the `mfa_invalid` error, and allows going back/cancelling). Settings → Security (Ajustes › Seguridad) has an MFA subsection available to LDAP sessions only (token sessions see a hidden/unavailable note): status, Activar (shows the secret, `otpauth_uri` and the 10 recovery codes once with copy action and warning), Confirmar with the account password and a code, and Desactivar with the account password and a code. A wrong password (`401`) leaves the session intact and shows the error; a successful confirm or disable clears the client session and shows a localized re-login notice on the sign-in screen.

## Login throttling and timing

`auth.Throttle` (`control-plane/internal/auth/throttle.go`) counts failures per key:

- Per username (`user:<lowercased name>`): lock after 5 failures (`ThrottleUserMaxFailures`).
- Per client IP (`ip:<addr>`): lock after 20 failures (`ThrottleIPMaxFailures`), so one NAT or proxy address is not locked by a few typos. The IP is the TCP peer address (`clientIP`); `X-Forwarded-For` is not trusted.
- Lockouts start at 5 minutes and double per further lockout up to 30 minutes (`throttleBaseLock`, `throttleMaxLock`, `throttleMaxLevel = 8`), forget history after 30 quiet minutes, and track at most 50,000 keys (`throttleMaxEntries`).
- A locked key never reaches the directory and gets `429` with `Retry-After`. A successful login resets the username key only (`handleLogin` calls `s.throttle.Reset(userKey)`).
- Every failed login is padded to a 750 ms floor by default (`defaultLoginFailureDelay`, `failDelay`), so unknown users, wrong passwords and lockouts take about the same time. A login waiting for `mfa_required` is padded too; a failed MFA code (`mfa_invalid`) also counts as a throttle failure and a successful second factor resets the username key like any successful login. A directory error at login charges the per-IP key (`Throttle.Fail(ipKey)`) and applies `failDelay`; an ambiguous user-filter match is charged like a failed login. MFA confirm/disable use the same user and IP keys, and `429` answers carry `Retry-After`.
- Login success, failure, lockout and logout are logged with username, client IP and reason, never the password or the TOTP/recovery code.

## Authorization: roles and route policy

Every route declares an `access` policy in `(*server).routes` (`control-plane/internal/api/handler.go`). `admin` always passes; `viewer` passes only when the policy's `viewer` predicate returns true for the request.

| Route pattern | Method | Policy | admin | viewer |
|---|---|---|---|---|
| `/api/auth/login` | POST | `accessPublic` | yes | yes (anonymous) |
| `/api/auth/me`, `/api/auth/logout`, `/api/auth/mfa`, `/api/auth/mfa/enroll`, `/api/auth/mfa/confirm`, `/api/auth/mfa/disable` | GET, POST | `accessAnyRole` | yes | yes (MFA routes additionally need a directory session) |
| `/api/session`, `/api/stream`, `/api/events`, `/api/events/`, `/api/instances`, `/api/databases`, `/api/inventories/databases`, `/api/inventories/tables`, `/api/followed-tables`, `/api/followed-tables/summary`, `/api/agents`, `/api/overview`, `/api/dashboard`, `/api/alarm-rules`, `/api/alarm-rules/`, `/api/incidents`, `/api/incidents/`, `/api/exclusions`, `/api/exclusions/`, `/api/storage` | GET | `accessReadOnly` | yes | yes |
| the same patterns | non-GET | `accessReadOnly` | yes | no |
| `/api/instances/` | GET without sub-path, or `.../scripts` | `accessInstances` | yes | yes |
| `/api/instances/` | GET other sub-paths (agent bundle, installer), any non-GET | `accessInstances` | yes | no |
| `/api/backup`, `/api/settings/smtp`, `/api/settings/smtp/test`, `/api/settings/ldap`, `/api/settings/ldap/test`, `/api/settings/tls`, `/api/auth/tokens`, `/api/auth/tokens/`, `/api/auth/sessions`, `/api/auth/sessions/`, `/api/auth/audit` | any registered method | `accessAdmin` | yes | no |
| `/api`, `/api/` | any | `accessAnyRole` | 404 | 404 |

`accessReadOnly` lets a viewer make only `GET` requests; a viewer's `POST`, `PUT`, `PATCH` or `DELETE` is answered `403`. `accessInstances` additionally hides agent bundles and installers from viewers. `GET` and `PUT /api/settings/tls` are admin-only (`accessAdmin`): viewers get `403` for both, including the certificate metadata read. There is no per-instance or per-database authorization: a viewer can read every instance and every stored event.

**Real-time stream.** `GET /api/stream` (SSE) uses the same bearer authentication and `accessReadOnly` policy: any authenticated `admin` or `viewer` may subscribe, unauthenticated callers get `401 unauthorized`, and no separate token, cookie or port is introduced. Authentication happens when the connection opens; a token or session revoked or expired afterwards is refused on the next reconnect, but an already-open stream is not closed proactively by session revocation. Event payloads contain only identifiers, names, statuses, counts, timestamps and short error strings; they never include passwords, bearer or session tokens, token hashes, statement text or raw SQL.

## Admin action audit trail

The `admin_audit` table (migration `0047_console_security.sql`, read/written by `control-plane/internal/store/admin_audit.go`) records admin-privileged mutations. The middleware in `(*server).authenticate` wraps every request whose principal has role `admin` and whose method is `POST`, `PUT`, `PATCH` or `DELETE` under `/api/`, then inserts one row with the final response status:

- `at` (UTC RFC3339), `actor`, `method`, `path` and `status`. `actor` is `token de administrador` for the admin token, the session display name (username when empty) for a directory session, and the token `name` for an admin-scoped API token (`actorName`).
- `path` is the URL path only: query strings, headers, request bodies and secrets are never recorded. In particular, `PUT /api/settings/tls` records method, path and final status only; the `cert_pem`/`key_pem` body and the private key never reach the audit row. `GET` requests, public login (`POST /api/auth/login` is public and skips authentication) and requests rejected before the admin principal is accepted (for example a viewer's `403` or a `401`) are not recorded. Handler failures after authentication (for example `404` or `400`) are recorded with that status.
- Recording is fail-open: an insert error is logged as a warning (`record admin audit failed`) and does not change the response.
- Retention runs in the same 10-minute purge loop as expired sessions (`runSessionPurgeLoop`): entries older than 90 days (`AdminAuditRetention`) are deleted and only the newest 10,000 (`AdminAuditKeep`) are kept.
- `GET /api/auth/audit?limit=&before_id=` (admin-only) returns `{"entries":[{id,at,actor,method,path,status}],"has_more":bool}` newest first (`id` desc). `limit` defaults to 100 and must be an integer 1–500; `before_id` must be a positive integer and returns only entries with a smaller id.

## Agent-side identity (gRPC mutual TLS)

The gRPC ingest service (`control-plane/internal/ingest`) authenticates agents by certificate, not by a shared secret:

- The TLS listener requires and verifies a client certificate against the CA in `--tls-ca` (default `<data-dir>/ca.crt`) and requires TLS 1.3 (`ingest.ServerTLS`; `reloadingServerTLS` in `control-plane/cmd/controld/servertls.go` serves the auto-renewed server certificate).
- `identifyCert` takes the verified leaf certificate from the connection, reads its identity with `ca.ClientIdentity` (the subject CN must equal the URI SAN `sqlaudit://agent/<identity>`), and calls `checkCert`.
- `checkCert` looks up the serial in the certificate registry (`store.CertificateStatus`). A revoked serial, or an unknown serial of a legacy-revoked instance, is rejected with `PermissionDenied` `client certificate revoked`; an unknown but never-revoked serial is accepted and logged once as `unregistered certificate`. The check runs before every RPC and again before every `ReportEvents` batch, so a revocation also stops an open stream.
- Every RPC that names an instance requires the claimed `instance_id` to equal the certificate identity (`checkClaim`), otherwise `PermissionDenied` `instance id does not match client certificate identity`. `ReportEvents` rejects such events individually, counts them in `ReportSummary.rejected` and continues the stream.
- `--insecure` (development only) serves plaintext gRPC with no agent authentication (`ingest.AllowInsecure`); identity is then the claimed instance id. Startup refuses `--insecure` when either listen address (`--grpc-addr`, `--http-addr`) is not loopback, before any side effect, and logs a warning when it starts on loopback. The agent never has a plaintext mode: its endpoint must be `https://` (`ClientError::InsecureEndpoint`, `open_channel` in `agent/crates/agent-core/src/client.rs`).

Certificate material is issued by the internal CA (`control-plane/internal/ca`): client certificates are ECDSA P-256, valid 90 days (`clientLeafLifetime`), with `clientAuth` EKU and `digitalSignature` key usage; the server certificate is valid one year (`serverLeafLifetime`) and the CA ten years. Agent renewal keeps the private key local: the agent generates a new key and CSR (`agent/crates/agent-core/src/renewal.rs:generate_csr`) and calls `RenewCertificate`; the server requires the CSR CN to equal the authenticated identity, an ECDSA P-256 key, `clientAuth` only, and records at most one renewal per identity per 24 hours (`store.RecordRenewedClientCert`). Revoked instances are refused and renewal never clears a revocation. The agent verifies the returned leaf chains to the current trusted CA and every certificate in `chain_pem` verifies against it (`verify_renewal_chain`) before staging; a foreign self-signed CA is rejected and `ca.crt` is left untouched.

Agent self-update descriptors and installers are signed at release time with the release Ed25519 key. The agent pins the release public key and `key_id` (`sqlaudit-update-23ef580e`) in `agent/crates/agent-core/src/update.rs` (same key as `control-plane/internal/update/update.go` and `desktop/src/api.rs`) and verifies `version + "\n" + size + "\n" + sha256` before downloading; staged bytes are re-verified before `--version`, advertised sizes above 256 MiB are refused, and `controld` serves only descriptors whose signature it can verify against the signed `latest.json` (never loading the private key).

## Web and desktop login flows

- **Web UI** (`web/src/lib`): `POST /api/auth/login` returns the token, which is stored in `sessionStorage` under `sqlaudit.token` (`auth.svelte.js:setToken`) and sent as `Authorization: Bearer` by `api.js`. A `401` to a normal request clears it; the token form is validated with `GET /api/session` before it is stored. `GET /api/auth/me` fills the role and method shown in the UI. When login answers `401 mfa_required`, `Login.svelte` shows the "Código de verificación" step and resubmits the credentials with `code`; `mfa_invalid` is shown as an error and the user can go back. `SecuritySettings.svelte`/`MfaSettings.svelte` render the MFA subsection for directory sessions; confirm/disable send the account password with the code and, on success, clear the stored token and show the re-login notice.
- **Desktop console** (`desktop/src`): the directory session token lives in memory only; `desktop/src/auth.rs` explicitly writes nothing to disk. The admin token is resolved from `--token` > `SQLAUDIT_TOKEN` > `--token-file` > `SQLAUDIT_TOKEN_FILE` > local token files (`controld-data/admin.token` and the platform install paths) (`desktop/src/api.rs:resolve_token_for_connection`). The local token files are read and sent only when the resolved API base is loopback (`127.0.0.1`, `::1`, `localhost`); a remote host requires an explicit token source or LDAP/AD login, so a server's local `admin.token` is never sent to a remote control plane by default. `--token` stays accepted but prints a deprecation notice pointing to `--token-file`. The default API base is `https://127.0.0.1:8080` (`DEFAULT_API_BASE`); URL precedence is `--api` > `SQLAUDIT_API` > `server.conf` > installer `api-base.txt` > default and CA precedence is `--ca-cert` > `SQLAUDIT_CA_CERT` > `server.conf:ca_cert` (`desktop/src/api.rs:resolve_api_base_with_sources`, `resolve_ca_cert_with_config`). `server.conf` stores only the URL and optional CA path, never a credential. Validation refuses plaintext `http://` for a non-loopback host (and the token transport check refuses to send any bearer token there); plaintext loopback logs one warning. Settings › Servidor edits the URL/CA, probes reachability, saves and offers to restart the console. `desktop/src/app/auth_view.rs` implements the same MFA login step (código de verificación, back/cancel) and `security_view.rs` the Security settings MFA subsection with the same password re-authentication and post-change re-login notice.

## Secrets

The admin token is an environment value or a `0600` file; session tokens and scoped API token secrets exist in clear only on the client (sessionStorage or memory, and only at creation/rotation for API tokens) and as SHA-256 at rest; the LDAP bind password is sealed with the master key. Session management exposes only a 16-hex digest-derived id, and `admin_audit` stores no query string, body or secret. The TOTP secret is sealed with the master key (AAD `sqlaudit-mfa-secret-v1:<username>`) and is returned in clear only once by `POST /api/auth/mfa/enroll`; the 10 recovery codes are returned only by that same response and stored only as keyed HMAC-SHA256 hashes (legacy unkeyed hashes verify once and are upgraded); `mfa_enrollments` and every other row are included in `.sqlbackup` archives. The real-time SSE stream (`GET /api/stream`) reuses the same bearer credential and exposes only non-secret event metadata (ids, statuses, counts and short errors), never credentials or statement text. The complete inventory of secrets and their storage is in [data classification](data-classification.md); transport and exposure risks are in the [threat model](threat-model.md).

## Not implemented

- MFA (TOTP) covers only directory (LDAP) login sessions. The admin token and scoped API tokens cannot enroll in MFA and skip the second factor, so a stolen admin or API token still grants access without MFA; the admin token remains the break-glass bypass. There is no policy to force enrollment for every directory user.
- No SSO/OIDC and no password policy: the directory owns the password.
- No per-instance or per-database authorization; both roles see all data.
- No expiry or rotation for the admin token, and no throttle on API requests other than login.
- Scoped API tokens have optional expiry, rotation and revocation but only the two scopes (`read` maps to `viewer`, `admin` maps to `admin`); there is no finer permission model.
- No session rotation or idle timeout: a session is valid until `min(expires_at, created_at + 168 h)` unless logged out, invalidated by an MFA change or revoked by an admin; session listing/revocation exists, but sessions cannot be rotated.
- No RBAC beyond the two fixed roles; groups map to exactly `admin`/`viewer`.
- The admin audit trail is a local SQLite table, fail-open and only for admin mutations (no `GET`, failed viewer attempts or public login); no external tamper-evident audit sink or export exists.

## Open questions

- Who owns this document? `TBD (owner: project maintainer)`.
- Should the admin token have an expiry or rotation procedure? No code enforces one; `TBD (owner: security maintainer)`.
- Should MFA be mandatory for every directory user, or extended to admin-token/API-token credentials? Today it is optional and only for directory logins; `TBD (owner: security maintainer)`.
- Is the current session default (8 hours) and maximum (168 hours, also a hard bound from creation) the intended policy? The code enforces the range; `TBD (owner: security maintainer)`.
- Is exposing every instance to every viewer acceptable, or is a per-instance authorization model planned? `TBD (owner: product owner)`.
