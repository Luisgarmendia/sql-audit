---
title: Access control - states
owner: TBD
sources:
  - control-plane/internal/api/login.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/store/sessions.go
  - control-plane/cmd/controld/sessions.go
verified: 60577a0
status: current
---

# States

## Session (`auth_sessions` row)

```mermaid
stateDiagram-v2
    [*] --> valid: token minted and row inserted
    valid --> valid: authenticated request [now - last_seen_at >= 1 min]
    valid --> expired: request at or after expires_at
    valid --> expired: purge loop [expires_at <= now]
    valid --> revoked: POST /api/auth/logout
    expired --> [*]: row deleted
    revoked --> [*]: row deleted
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | valid | `POST /api/auth/login` succeeds | directory enabled and readable; neither throttle key locked; non-empty username and password; directory role is `admin` or `viewer`; token generated; insert succeeds | `handleLogin` (`control-plane/internal/api/login.go`), `LDAP.Authenticate` (`control-plane/internal/auth/ldap.go`), `store.CreateSession` (`control-plane/internal/store/sessions.go`) |
| valid | valid | any authenticated `/api` request with the session | `now.Sub(last_seen_at) >= sessionTouchEvery` (1 minute) | `resolvePrincipal` (`control-plane/internal/api/auth.go`), `store.TouchSession` |
| valid | expired | a request carrying the token arrives | `!now.Before(expires_at)` | `resolvePrincipal`: `store.DeleteSession` then `401 unauthorized` |
| valid | expired | background purge | `expires_at <= now` | `runSessionPurgeLoop` (`control-plane/cmd/controld/sessions.go`), `store.PurgeExpiredSessions` |
| valid | revoked | `POST /api/auth/logout` | principal is a session (`tokenHash != ""`) | `handleLogout` (`control-plane/internal/api/login.go`), `store.DeleteSession` |
| expired | `[*]` | the row is deleted | — | `resolvePrincipal` or `PurgeExpiredSessions` |
| revoked | `[*]` | the row is deleted | — | `handleLogout` |

### States the code does not have

- **No distinct `created` state.** The token is minted and the row inserted in
  one step (`handleLogin`: `auth.NewToken` then `store.CreateSession`), and the
  row is usable immediately; there is no pending or unverified state.
- **No idle or sliding state.** `last_seen_at` is written but never read for
  expiry: `expires_at` is fixed at login and never extended
  (`resolvePrincipal` compares only `expires_at`).
- **No renewal or rotation.** A session has exactly one token for its life.
- **No admin-token state.** The admin token is not stored and has no row, no
  expiry and no revocation path (`resolvePrincipal`,
  `control-plane/internal/config/admintoken.go`); it is valid until the
  configured value changes.

### Findings

- A session whose stored `role` is neither `admin` nor `viewer` is rejected
  with 401 but **not** deleted (`resolvePrincipal` returns before
  `DeleteSession`), so the row stays until it expires or the purge loop
  removes it.
- Logout while authenticated with the admin token returns `{"ok": true}` and
  deletes nothing, because the principal has no `tokenHash` (`handleLogout`).
- A failed `TouchSession` or a failed delete of an expired session only logs a
  warning; the request outcome does not change (`resolvePrincipal`).
- The purge loop runs once at startup before its 10-minute ticker
  (`runSessionPurgeLoop`), so expired rows are removed promptly after a
  restart.
- The login throttle is separate in-memory state, not part of this table; it
  is shown in [Flows](flows.md) and is lost on restart.
