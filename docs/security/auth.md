---
title: Authentication and authorization
owner: TBD
sources:
  - control-plane/internal/auth/**
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/login.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/api/ldap_settings.go
  - control-plane/internal/config/admintoken.go
  - control-plane/internal/config/config.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/ldap.go
  - control-plane/internal/ingest/**
  - control-plane/internal/ca/**
  - agent/crates/agent-core/src/client.rs
  - agent/crates/agent-core/src/renewal.rs
  - web/src/lib/auth.svelte.js
  - web/src/lib/api.js
  - desktop/src/auth.rs
  - desktop/src/api.rs
  - proto/audit/v1/audit.proto
verified: 1769dc3
status: current
---

# Authentication and authorization

Two separate trust domains meet in `controld`:

- **Operators** authenticate to the HTTP API (`/api/*`) either with a break-glass admin token or with a session created by directory (AD/LDAP) login. Authorization is a role (`admin` or `viewer`) plus a per-route policy.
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
    H -- no --> J{"Session by SHA-256 of token?"}
    J -- no --> G
    J -- yes --> K{"Expired or unknown role?"}
    K -- yes --> G
    K -- no --> L["Principal from session, method ldap"]
    I --> M{"Role admin or route policy allows?"}
    L --> M
    M -- no --> N["403 forbidden"]
    M -- yes --> E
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

The presented token is compared as SHA-256 with `subtle.ConstantTimeCompare` (`resolvePrincipal`), so the comparison is constant-time. The resulting principal is `admin` / `Administrator` / role `admin`, method `admin_token`, with no expiry: it keeps working when the directory is down or unconfigured (break-glass). An empty admin token disables this path entirely (`adminConfigured` is false) and only sessions can authenticate.

### Session token

- `auth.NewToken` returns 32 random bytes, base64url-encoded. Only the hex SHA-256 is persisted (`auth.HashToken`, column `auth_sessions.token_hash`), so the database never holds a usable token.
- `resolvePrincipal` loads the session by hash, rejects it when `!now.Before(expires_at)` (and deletes it), rejects any role other than `admin`/`viewer`, and updates `last_seen_at` at most once per minute (`sessionTouchEvery`).
- Expiry is `session_hours` after login: `1`–`720` when set through the API (`validateLDAP`, `maxSessionHours = 24 * 30`), `8` hours (`defaultSessionHours`) when the stored value is unset or non-positive.
- `controld` deletes expired sessions every 10 minutes (`sessionPurgeInterval`, `control-plane/cmd/controld/sessions.go`).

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
| Directory unreachable or other infrastructure error | `502` `directory unavailable` |
| Throttled | `429` `too many failed login attempts; try again later` |

Management endpoints are admin-only: `GET/PUT /api/settings/ldap`, `POST /api/settings/ldap/test` (the test works even while login is disabled) and `GET /api/settings/ldap/groups?q=` (group search for the admin/viewer group pickers). The group search needs at least 2 characters after trimming, binds with the saved service account over the same TLS configuration and timeout as login, searches `(&(objectClass=group)(cn=*<query>*))` under `base_dn` and returns at most 25 `{name, dn}` entries; the query goes through `ldap.EscapeFilter` (RFC 4515), so `*`, `(`, `)`, `\` and NUL cannot alter the filter (`auth.BuildGroupFilter`). Test and search errors include a machine `code` (`not_configured`, `unreachable`, `tls`, `bind_failed`, `invalid_credentials`, `not_in_group`, `ambiguous_user`, `query_too_short`, `credentials_required`, `directory_error`); public login responses are unchanged. When a bind password is already stored, changing `url` or `bind_dn` without supplying it again is rejected with `bind_password required when url or bind_dn changes`.

## Login throttling and timing

`auth.Throttle` (`control-plane/internal/auth/throttle.go`) counts failures per key:

- Per username (`user:<lowercased name>`): lock after 5 failures (`ThrottleUserMaxFailures`).
- Per client IP (`ip:<addr>`): lock after 20 failures (`ThrottleIPMaxFailures`), so one NAT or proxy address is not locked by a few typos. The IP is the TCP peer address (`clientIP`); `X-Forwarded-For` is not trusted.
- Lockouts start at 5 minutes and double per further lockout up to 30 minutes (`throttleBaseLock`, `throttleMaxLock`, `throttleMaxLevel = 8`), forget history after 30 quiet minutes, and track at most 50,000 keys (`throttleMaxEntries`).
- A locked key never reaches the directory and gets `429` with `Retry-After`. A successful login resets the username key only (`handleLogin` calls `s.throttle.Reset(userKey)`).
- Every failed login is padded to a 750 ms floor by default (`defaultLoginFailureDelay`, `failDelay`), so unknown users, wrong passwords and lockouts take about the same time.
- Login success, failure, lockout and logout are logged with username, client IP and reason, never the password.

## Authorization: roles and route policy

Every route declares an `access` policy in `(*server).routes` (`control-plane/internal/api/handler.go`). `admin` always passes; `viewer` passes only when the policy's `viewer` predicate returns true for the request.

| Route pattern | Method | Policy | admin | viewer |
|---|---|---|---|---|
| `/api/auth/login` | POST | `accessPublic` | yes | yes (anonymous) |
| `/api/auth/me`, `/api/auth/logout` | GET, POST | `accessAnyRole` | yes | yes |
| `/api/session`, `/api/events`, `/api/events/`, `/api/instances`, `/api/databases`, `/api/inventories/databases`, `/api/inventories/tables`, `/api/followed-tables`, `/api/followed-tables/summary`, `/api/agents`, `/api/overview`, `/api/dashboard`, `/api/alarm-rules`, `/api/alarm-rules/`, `/api/incidents`, `/api/incidents/`, `/api/exclusions`, `/api/exclusions/`, `/api/storage` | GET | `accessReadOnly` | yes | yes |
| the same patterns | non-GET | `accessReadOnly` | yes | no |
| `/api/instances/` | GET without sub-path, or `.../scripts` | `accessInstances` | yes | yes |
| `/api/instances/` | GET other sub-paths (agent bundle, installer), any non-GET | `accessInstances` | yes | no |
| `/api/followed-tables/script`, `/api/backup`, `/api/settings/smtp`, `/api/settings/smtp/test`, `/api/settings/ldap`, `/api/settings/ldap/test` | any registered method | `accessAdmin` | yes | no |
| `/api`, `/api/` | any | `accessAnyRole` | 404 | 404 |

`accessReadOnly` lets a viewer make only `GET` requests; a viewer's `POST`, `PUT`, `PATCH` or `DELETE` is answered `403`. `accessInstances` additionally hides agent bundles and installers from viewers. There is no per-instance or per-database authorization: a viewer can read every instance and every stored event.

## Agent-side identity (gRPC mutual TLS)

The gRPC ingest service (`control-plane/internal/ingest`) authenticates agents by certificate, not by a shared secret:

- The TLS listener requires and verifies a client certificate against the CA in `--tls-ca` (default `<data-dir>/ca.crt`) and requires TLS 1.3 (`ingest.ServerTLS`; `reloadingServerTLS` in `control-plane/cmd/controld/servertls.go` serves the auto-renewed server certificate).
- `identifyCert` takes the verified leaf certificate from the connection, reads its identity with `ca.ClientIdentity` (the subject CN must equal the URI SAN `sqlaudit://agent/<identity>`), and calls `checkCert`.
- `checkCert` looks up the serial in the certificate registry (`store.CertificateStatus`). A revoked serial, or an unknown serial of a legacy-revoked instance, is rejected with `PermissionDenied` `client certificate revoked`; an unknown but never-revoked serial is accepted and logged once as `unregistered certificate`. The check runs before every RPC and again before every `ReportEvents` batch, so a revocation also stops an open stream.
- Every RPC that names an instance requires the claimed `instance_id` to equal the certificate identity (`checkClaim`), otherwise `PermissionDenied` `instance id does not match client certificate identity`. `ReportEvents` rejects such events individually, counts them in `ReportSummary.rejected` and continues the stream.
- `--insecure` (development only) serves plaintext gRPC with no agent authentication (`ingest.AllowInsecure`); identity is then the claimed instance id. The agent never has a plaintext mode: its endpoint must be `https://` (`ClientError::InsecureEndpoint`, `open_channel` in `agent/crates/agent-core/src/client.rs`).

Certificate material is issued by the internal CA (`control-plane/internal/ca`): client certificates are ECDSA P-256, valid 90 days (`clientLeafLifetime`), with `clientAuth` EKU and `digitalSignature` key usage; the server certificate is valid one year (`serverLeafLifetime`) and the CA ten years. Agent renewal keeps the private key local: the agent generates a new key and CSR (`agent/crates/agent-core/src/renewal.rs:generate_csr`) and calls `RenewCertificate`; the server requires the CSR CN to equal the authenticated identity, an ECDSA P-256 key, `clientAuth` only, and records at most one renewal per identity per 24 hours (`store.RecordRenewedClientCert`). Revoked instances are refused and renewal never clears a revocation.

## Web and desktop login flows

- **Web UI** (`web/src/lib`): `POST /api/auth/login` returns the token, which is stored in `sessionStorage` under `sqlaudit.token` (`auth.svelte.js:setToken`) and sent as `Authorization: Bearer` by `api.js`. A `401` to a normal request clears it; the token form is validated with `GET /api/session` before it is stored. `GET /api/auth/me` fills the role and method shown in the UI.
- **Desktop console** (`desktop/src`): the directory session token lives in memory only; `desktop/src/auth.rs` explicitly writes nothing to disk. The admin token is resolved from `--token` > `SQLAUDIT_TOKEN` > `--token-file` > `SQLAUDIT_TOKEN_FILE` > `controld-data/admin.token` > platform install paths (`desktop/src/api.rs:resolve_token`, `token_search_paths`). The default API base is `http://127.0.0.1:8080` (`DEFAULT_API_BASE`).

## Secrets

The admin token is an environment value or a `0600` file; session tokens exist in clear only on the client (sessionStorage or memory) and as SHA-256 at rest; the LDAP bind password is sealed with the master key. The complete inventory of secrets and their storage is in [data classification](data-classification.md); transport and exposure risks are in the [threat model](threat-model.md).

## Not implemented

- No MFA, SSO/OIDC, or password policy: the directory owns the password.
- No per-instance or per-database authorization; both roles see all data.
- No expiry or rotation for the admin token, and no throttle on API requests other than login.
- No session rotation or idle timeout: a session is valid until `expires_at`.
- No RBAC beyond the two fixed roles; groups map to exactly `admin`/`viewer`.

## Open questions

- Who owns this document? `TBD (owner: project maintainer)`.
- Should the admin token have an expiry or rotation procedure? No code enforces one; `TBD (owner: security maintainer)`.
- Is the current session default (8 hours) and maximum (720 hours) the intended policy? The code enforces the range; `TBD (owner: security maintainer)`.
- Is exposing every instance to every viewer acceptable, or is a per-instance authorization model planned? `TBD (owner: product owner)`.
