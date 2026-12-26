---
title: Access control
owner: TBD
sources:
  - control-plane/internal/auth/**
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/login.go
  - control-plane/internal/api/mfa.go
  - control-plane/internal/api/admin_security.go
  - control-plane/internal/api/ldap_settings.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/api_tokens.go
  - control-plane/internal/store/admin_audit.go
  - control-plane/internal/store/mfa.go
  - control-plane/internal/store/ldap.go
  - control-plane/internal/store/migrations/0047_console_security.sql
  - control-plane/internal/store/migrations/0048_mfa.sql
  - control-plane/cmd/controld/mfa_reset.go
  - control-plane/internal/config/admintoken.go
  - web/src/lib/Login.svelte
  - web/src/lib/MfaSettings.svelte
  - web/src/lib/SecuritySettings.svelte
  - web/src/lib/auth.svelte.js
  - web/src/lib/api.js
  - web/src/lib/LdapSettings.svelte
  - desktop/src/app/auth_view.rs
  - desktop/src/app/security_view.rs
  - desktop/src/auth.rs
  - desktop/src/api.rs
  - desktop/src/ldap.rs
verified: c748dff
status: current
---

# Access control

Access control is how an operator is let into the control plane: a directory
(AD/LDAP) login that becomes a session (optionally protected by TOTP MFA), a
permanent admin token for break-glass, scoped API tokens with optional expiry,
rotation and revocation, and a role (`admin` or `viewer`) checked by a
per-route policy. Admin-privileged mutations are recorded in an audit trail,
and admins can list or revoke active directory sessions. It guards the HTTP
API (`/api/*`) only; agents are authenticated separately by mutual TLS. The
rules themselves are documented in
[Authentication and authorization](../../security/auth.md); this feature view
documents how the capability is built.

## What it does

- **Directory login.** `POST /api/auth/login` checks the username and password
  against the configured AD/LDAP directory and maps group membership to a role
  (`control-plane/internal/api/login.go:handleLogin`,
  `control-plane/internal/auth/ldap.go:LDAP.Authenticate`).
- **Session.** A successful login mints a 32-byte random token
  (`auth.NewToken`) and stores only its hex SHA-256 (`auth.HashToken`) in the
  `auth_sessions` table (`control-plane/internal/store/sessions.go:CreateSession`).
  The client keeps the clear token and sends it as
  `Authorization: Bearer <token>`. Admins can list sessions and revoke one by
  its derived 16-hex id (`control-plane/internal/api/admin_security.go:handleSessions`,
  `handleSessionSub`, `store.SessionID`, `store.DeleteSessionByID`).
- **Admin token.** A long-lived bearer token (`config.AdminToken`) is compared
  in constant time and yields an `admin` principal with no expiry
  (`control-plane/internal/api/auth.go:resolvePrincipal`,
  `control-plane/internal/config/admintoken.go`).
- **Scoped API tokens.** `GET/POST /api/auth/tokens`,
  `POST /api/auth/tokens/{id}/rotate` and `DELETE /api/auth/tokens/{id}`
  (`control-plane/internal/api/admin_security.go:handleAPITokens`,
  `handleAPITokenSub`, `createAPIToken`, `rotateAPIToken`, `revokeAPIToken`)
  manage `api_tokens` rows (`control-plane/internal/store/api_tokens.go`). The
  secret (`sqlaudit_pat_...`) is returned only on create and rotate; only its
  SHA-256 is stored. `scope` is `read` (viewer) or `admin` (admin), expiry is
  optional, rotation replaces the hash, and revocation sets `revoked_at`
  idempotently.
- **TOTP MFA (directory sessions only).** `GET /api/auth/mfa`,
  `POST /api/auth/mfa/enroll`, `/confirm` and `/disable`
  (`control-plane/internal/api/mfa.go`) manage `mfa_enrollments` rows
  (`control-plane/internal/store/mfa.go`) keyed by normalized directory
  username. The secret is sealed with the master key, recovery codes are stored
  as SHA-256 hashes and consumed on first use, and `last_step` rejects replayed
  TOTP steps (`control-plane/internal/auth/totp.go`). Login accepts an optional
  `code` and answers 401 `mfa_required` or `mfa_invalid`. Admin tokens and API
  tokens cannot manage or use MFA (403 `mfa requires a directory session`); a
  lost device is reset locally with `controld mfa-reset -username <name>`
  (`control-plane/cmd/controld/mfa_reset.go`).
- **Admin action audit trail.** Every request whose admin principal (`admin`
  token, admin directory session or admin API token) performs a
  `POST`/`PUT`/`PATCH`/`DELETE` under `/api/` inserts one `admin_audit` row
  (`control-plane/internal/api/admin_security.go:recordAdminAudit`,
  `control-plane/internal/store/admin_audit.go`). Admins read it through
  `GET /api/auth/audit?limit=&before_id=` (`handleAdminAudit`); entries older
  than 90 days or beyond the newest 10,000 are pruned in the 10-minute purge
  loop.
- **Role policy.** Every route is registered together with an `access` policy,
  so a route cannot exist without one
  (`control-plane/internal/api/handler.go:routes`,
  `control-plane/internal/api/auth.go:access`).
- **Throttling.** Failed logins are counted per username and per client IP and
  lock the key with an escalating delay
  (`control-plane/internal/auth/throttle.go:Throttle`). An `mfa_invalid` answer
  counts as a failed login; `mfa_required` does not.
- **Directory settings.** An admin configures the directory at
  `GET/PUT /api/settings/ldap` and can test an account at
  `POST /api/settings/ldap/test`
  (`control-plane/internal/api/ldap_settings.go:handleLDAPSettings`,
  `handleLDAPTest`).

Use cases:

- An operator signs in with their Windows account and gets the role of the
  group they belong to.
- A directory user enrolls an authenticator app in Ajustes › Seguridad › MFA,
  confirms it with a 6-digit code, keeps the 10 one-time recovery codes, and
  thereafter signs in with password plus a TOTP or recovery code.
- An admin opens the console with the admin token when the directory is down
  or not configured yet; that break-glass token never asks for MFA.
- An admin creates a scoped read-only API token with an expiry for a script,
  rotates it when needed, and revokes it when the script is retired.
- An admin reviews active sessions, revokes a stale one, and reviews the admin
  action audit trail.
- A user who lost the authenticator device is reset locally with
  `controld mfa-reset -username <user>`.
- An admin stores the directory URL, service bind and group DNs, tests them,
  then enables login.
- A viewer reads dashboards and events; writes are refused by the policy.

## Who uses it

| Person | What they can do | Access |
|---|---|---|
| Admin operator | everything, including directory settings, SMTP settings, backup, API tokens, session revocation, audit trail and own MFA enrollment | role `admin` (`auth.RoleAdmin`) |
| Viewer | read-only `GET` routes; no writes, no settings; can enroll and use its own directory MFA | role `viewer` (`auth.RoleViewer`) |
| Break-glass operator | everything while holding the admin token, directory or not; no MFA and cannot manage MFA | method `admin_token` |
| API token holder | role from token scope (`read` → viewer, `admin` → admin); no MFA | method `api_token` |

The two clients are the web SPA (`web/src/lib/Login.svelte`,
`web/src/lib/MfaSettings.svelte`, `web/src/lib/SecuritySettings.svelte`,
`web/src/lib/auth.svelte.js`, `web/src/lib/api.js`,
`web/src/lib/LdapSettings.svelte`) and the desktop console
(`desktop/src/app/auth_view.rs`, `desktop/src/app/security_view.rs`,
`desktop/src/auth.rs`, `desktop/src/api.rs`, `desktop/src/ldap.rs`). Operator
identity also comes from `controld mfa-reset` used locally on the control-plane
host. No agent uses this feature: agents present a client certificate to gRPC
instead.

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph clients["Operator clients"]
        web["Web SPA<br/>web/src/lib"]
        desk["Desktop console<br/>desktop/src"]
        cli["controld mfa-reset<br/>cmd/controld"]
    end
    subgraph apilayer["controld HTTP API (internal/api)"]
        mw["authenticate, resolvePrincipal<br/>auth.go"]
        lh["handleLogin, handleMe, handleLogout<br/>login.go"]
        mh["handleMFA, enroll, confirm, disable<br/>mfa.go"]
        sec["tokens, sessions, audit handlers<br/>admin_security.go"]
        pol["routes + access policies<br/>handler.go, auth.go"]
        sh["handleLDAPSettings, handleLDAPTest<br/>ldap_settings.go"]
    end
    subgraph core["Auth core (internal/auth)"]
        directory["LDAP.Authenticate<br/>ldap.go"]
        throttle["Throttle<br/>throttle.go"]
        tokens["NewToken, HashToken, APIToken, roles<br/>auth.go"]
        totp["TOTP, recovery codes, otpauth URI<br/>totp.go"]
    end
    subgraph persistence["Store (internal/store, SQLite)"]
        sessions["sessions.go"]
        apitokens["api_tokens.go"]
        audit["admin_audit.go"]
        mfa["mfa.go"]
        settings["ldap.go"]
    end
    token["config.AdminToken<br/>admintoken.go"]
    tokenfile["admin.token file"]
    ldapdir["AD/LDAP directory (external)"]
    db[("controld.db")]

    web --> mw
    desk --> mw
    web --> lh
    desk --> lh
    web --> mh
    desk --> mh
    web --> sec
    desk --> sec
    cli --> mfa
    mw --> pol
    mw --> sessions
    mw --> apitokens
    mw --> token
    mw --> audit
    lh --> throttle
    lh --> directory
    lh --> tokens
    lh --> sessions
    lh --> mfa
    mh --> totp
    mh --> mfa
    mh --> tokens
    sec --> sessions
    sec --> apitokens
    sec --> audit
    sh --> settings
    sh --> directory
    sessions --> db
    apitokens --> db
    audit --> db
    mfa --> db
    settings --> db
    directory --> ldapdir
    token --> tokenfile
```

| Component | Responsibility | Code |
|---|---|---|
| Request authentication | read the bearer token, resolve it to a principal, enforce the route policy, record admin mutations | `control-plane/internal/api/auth.go:authenticate`, `resolvePrincipal`, `bearerToken` |
| Login, me, logout handlers | directory login with optional MFA code, session creation, identity echo, session revocation | `control-plane/internal/api/login.go:handleLogin`, `handleMe`, `handleLogout` |
| MFA handlers | enroll, confirm, disable and status for directory sessions | `control-plane/internal/api/mfa.go:handleMFA`, `handleMFAEnroll`, `handleMFAConfirm`, `handleMFADisable` |
| API token, session and audit handlers | list/create/rotate/revoke API tokens, list/revoke sessions, list admin audit entries | `control-plane/internal/api/admin_security.go:handleAPITokens`, `handleAPITokenSub`, `handleSessions`, `handleSessionSub`, `handleAdminAudit` |
| Route registry | one list that builds both the mux and the policy table | `control-plane/internal/api/handler.go:routes`, `newMux` |
| Directory client | LDAP dial/bind/search, group membership, TLS and URL validation | `control-plane/internal/auth/ldap.go:LDAP.Authenticate`, `ValidateURL`, `inGroup` |
| Token and role model | opaque token generation and hashing (`NewToken`, `HashToken`, `NewAPIToken`, `NewTokenID`), the two role constants, user filter default | `control-plane/internal/auth/auth.go` |
| TOTP core | secret generation, 6-digit HMAC-SHA1 verify with replay rejection, recovery-code generation/matching, `otpauth://` URI | `control-plane/internal/auth/totp.go` |
| Login throttle | failure counters and escalating per-key lockout | `control-plane/internal/auth/throttle.go:Throttle` |
| Session store | `auth_sessions` insert, lookup, touch, delete, derived id, purge | `control-plane/internal/store/sessions.go` |
| API token store | `api_tokens` insert, lookup by hash, list, rotate, revoke, touch | `control-plane/internal/store/api_tokens.go` |
| Admin audit store | `admin_audit` insert, list newest first with `before_id`, retention prune | `control-plane/internal/store/admin_audit.go` |
| MFA store | `mfa_enrollments` read/create/confirm/delete, step accept, recovery-code consume | `control-plane/internal/store/mfa.go` |
| Directory settings store | read and write the `ldap.*` rows, seal the bind password | `control-plane/internal/store/ldap.go:LoadLDAP`, `SaveLDAP` |
| Directory settings API | admin-only view, update and test endpoints | `control-plane/internal/api/ldap_settings.go` |
| Admin token config | resolve the token from env, file or a generated one | `control-plane/internal/config/admintoken.go:AdminToken` |
| MFA reset CLI | delete an enrollment locally, idempotently, without the master key | `control-plane/cmd/controld/mfa_reset.go:mfaResetCommand` |

## Depends on / used by

- Uses: the AD/LDAP directory (external system, listed in
  [C4 context](../../architecture/c4-context.md)); the SQLite database for
  `auth_sessions`, `api_tokens`, `admin_audit`, `mfa_enrollments` and the
  `settings` rows; the master key to seal the bind password and the TOTP
  secret (`control-plane/internal/store/ldap.go:LoadLDAP`, `SaveLDAP`,
  `control-plane/internal/store/mfa.go`).
- Uses: the admin token from `CONTROLD_ADMIN_TOKEN`, the token file or a
  generated `<data-dir>/admin.token`
  (`control-plane/internal/config/admintoken.go:AdminToken`).
- Used by: every `/api` request through the `authenticate` middleware
  (`control-plane/internal/api/auth.go:authenticate`); the web UI and the
  desktop console; the directory purge loop in `controld`
  (`control-plane/cmd/controld/sessions.go:runSessionPurgeLoop`), which also
  prunes expired sessions and `admin_audit`; the local `controld mfa-reset`
  command (`control-plane/cmd/controld/mfa_reset.go`).
- Configuration of the flags and environment variables is documented in
  [Configuration](../../operations/config.md); the HTTP surface in
  [HTTP API](../../api/http.md).

## See also

[Data](data.md) · [States](states.md) · [Flows](flows.md) ·
[Authentication and authorization](../../security/auth.md) ·
[HTTP API](../../api/http.md) · [Configuration](../../operations/config.md) ·
[Data classification](../../security/data-classification.md) ·
[C4 context](../../architecture/c4-context.md)
