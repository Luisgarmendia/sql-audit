---
title: Access control
owner: TBD
sources:
  - control-plane/internal/auth/**
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/login.go
  - control-plane/internal/api/ldap_settings.go
  - control-plane/internal/api/handler.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/ldap.go
  - control-plane/internal/config/admintoken.go
  - web/src/lib/Login.svelte
  - web/src/lib/auth.svelte.js
  - web/src/lib/api.js
  - web/src/lib/LdapSettings.svelte
  - desktop/src/app/auth_view.rs
  - desktop/src/auth.rs
  - desktop/src/api.rs
  - desktop/src/ldap.rs
verified: 60577a0
status: current
---

# Access control

Access control is how an operator is let into the control plane: a directory
(AD/LDAP) login that becomes a session, a permanent admin token for
break-glass, and a role (`admin` or `viewer`) checked by a per-route policy.
It guards the HTTP API (`/api/*`) only; agents are authenticated separately by
mutual TLS. The rules themselves are documented in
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
  `Authorization: Bearer <token>`.
- **Admin token.** A long-lived bearer token (`config.AdminToken`) is compared
  in constant time and yields an `admin` principal with no expiry
  (`control-plane/internal/api/auth.go:resolvePrincipal`,
  `control-plane/internal/config/admintoken.go`).
- **Role policy.** Every route is registered together with an `access` policy,
  so a route cannot exist without one
  (`control-plane/internal/api/handler.go:routes`,
  `control-plane/internal/api/auth.go:access`).
- **Throttling.** Failed logins are counted per username and per client IP and
  lock the key with an escalating delay
  (`control-plane/internal/auth/throttle.go:Throttle`).
- **Directory settings.** An admin configures the directory at
  `GET/PUT /api/settings/ldap` and can test an account at
  `POST /api/settings/ldap/test`
  (`control-plane/internal/api/ldap_settings.go:handleLDAPSettings`,
  `handleLDAPTest`).

Use cases:

- An operator signs in with their Windows account and gets the role of the
  group they belong to.
- An admin opens the console with the admin token when the directory is down
  or not configured yet.
- An admin stores the directory URL, service bind and group DNs, tests them,
  then enables login.
- A viewer reads dashboards and events; writes are refused by the policy.

## Who uses it

| Person | What they can do | Access |
|---|---|---|
| Admin operator | everything, including directory settings, SMTP settings and backup | role `admin` (`auth.RoleAdmin`) |
| Viewer | read-only `GET` routes; no writes, no settings | role `viewer` (`auth.RoleViewer`) |
| Break-glass operator | everything while holding the admin token, directory or not | method `admin_token` |

The two clients are the web SPA (`web/src/lib/Login.svelte`,
`web/src/lib/auth.svelte.js`, `web/src/lib/api.js`,
`web/src/lib/LdapSettings.svelte`) and the desktop console
(`desktop/src/app/auth_view.rs`, `desktop/src/auth.rs`, `desktop/src/api.rs`,
`desktop/src/ldap.rs`). No agent uses this feature: agents present a
client certificate to gRPC instead.

## Components (C4 level 3)

```mermaid
flowchart TB
    subgraph clients["Operator clients"]
        web["Web SPA<br/>web/src/lib"]
        desk["Desktop console<br/>desktop/src"]
    end
    subgraph apilayer["controld HTTP API (internal/api)"]
        mw["authenticate, resolvePrincipal<br/>auth.go"]
        lh["handleLogin, handleMe, handleLogout<br/>login.go"]
        pol["routes + access policies<br/>handler.go, auth.go"]
        sh["handleLDAPSettings, handleLDAPTest<br/>ldap_settings.go"]
    end
    subgraph core["Auth core (internal/auth)"]
        directory["LDAP.Authenticate<br/>ldap.go"]
        throttle["Throttle<br/>throttle.go"]
        tokens["NewToken, HashToken, roles<br/>auth.go"]
    end
    subgraph persistence["Store (internal/store, SQLite)"]
        sessions["sessions.go"]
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
    mw --> pol
    mw --> sessions
    mw --> token
    lh --> throttle
    lh --> directory
    lh --> tokens
    lh --> sessions
    sh --> settings
    sh --> directory
    sessions --> db
    settings --> db
    directory --> ldapdir
    token --> tokenfile
```

| Component | Responsibility | Code |
|---|---|---|
| Request authentication | read the bearer token, resolve it to a principal, enforce the route policy | `control-plane/internal/api/auth.go:authenticate`, `resolvePrincipal`, `bearerToken` |
| Login, me, logout handlers | directory login, session creation, identity echo, session revocation | `control-plane/internal/api/login.go:handleLogin`, `handleMe`, `handleLogout` |
| Route registry | one list that builds both the mux and the policy table | `control-plane/internal/api/handler.go:routes`, `newMux` |
| Directory client | LDAP dial/bind/search, group membership, TLS and URL validation | `control-plane/internal/auth/ldap.go:LDAP.Authenticate`, `ValidateURL`, `inGroup` |
| Token and role model | opaque token generation and hashing, the two role constants, user filter default | `control-plane/internal/auth/auth.go:NewToken`, `HashToken`, `RoleAdmin`, `RoleViewer`, `DefaultUserFilter` |
| Login throttle | failure counters and escalating per-key lockout | `control-plane/internal/auth/throttle.go:Throttle` |
| Session store | `auth_sessions` insert, lookup, touch, delete, purge | `control-plane/internal/store/sessions.go` |
| Directory settings store | read and write the `ldap.*` rows, seal the bind password | `control-plane/internal/store/ldap.go:LoadLDAP`, `SaveLDAP` |
| Directory settings API | admin-only view, update and test endpoints | `control-plane/internal/api/ldap_settings.go` |
| Admin token config | resolve the token from env, file or a generated one | `control-plane/internal/config/admintoken.go:AdminToken` |

## Depends on / used by

- Uses: the AD/LDAP directory (external system, listed in
  [C4 context](../../architecture/c4-context.md)); the SQLite database for
  `auth_sessions` and the `settings` rows; the master key to seal the bind
  password (`control-plane/internal/store/ldap.go:LoadLDAP`,
  `SaveLDAP`).
- Uses: the admin token from `CONTROLD_ADMIN_TOKEN`, the token file or a
  generated `<data-dir>/admin.token`
  (`control-plane/internal/config/admintoken.go:AdminToken`).
- Used by: every `/api` request through the `authenticate` middleware
  (`control-plane/internal/api/auth.go:authenticate`); the web UI and the
  desktop console; the directory purge loop in `controld`
  (`control-plane/cmd/controld/sessions.go:runSessionPurgeLoop`).
- Configuration of the flags and environment variables is documented in
  [Configuration](../../operations/config.md); the HTTP surface in
  [HTTP API](../../api/http.md).

## See also

[Data](data.md) · [States](states.md) · [Flows](flows.md) ·
[Authentication and authorization](../../security/auth.md) ·
[HTTP API](../../api/http.md) · [Configuration](../../operations/config.md) ·
[Data classification](../../security/data-classification.md) ·
[C4 context](../../architecture/c4-context.md)
