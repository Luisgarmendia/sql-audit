---
title: Access control - flows
owner: TBD
sources:
  - control-plane/internal/api/login.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/auth/ldap.go
  - control-plane/internal/auth/throttle.go
  - control-plane/internal/store/sessions.go
verified: 60577a0
status: current
---

# Flows

Five flows cover the capability: directory login, an admin-token request,
session validation on a route, logout, and throttling. Error strings are
quoted exactly as the code writes them. The route table and the full HTTP
contract are in [HTTP API](../../api/http.md); the security rules in
[Authentication and authorization](../../security/auth.md).

## LDAP login

`(*server).handleLogin` (`control-plane/internal/api/login.go`) with
`LDAP.Authenticate` (`control-plane/internal/auth/ldap.go`) and
`store.CreateSession` (`control-plane/internal/store/sessions.go`).

```mermaid
sequenceDiagram
    autonumber
    actor U as Operator
    participant UI as Web SPA / desktop console
    participant API as controld API
    participant T as Throttle
    participant D as AD/LDAP directory
    participant S as auth_sessions

    U->>UI: username and password
    UI->>API: POST /api/auth/login
    API->>API: directoryConfig (store.LoadLDAP)
    alt directory disabled, never saved or unreadable
        API-->>UI: 503 "directory login is not configured"
    else enabled
        API->>T: Locked("user:<name>") and Locked("ip:<addr>")
        alt either key locked
            T-->>API: remaining lock time
            API-->>UI: 429 "too many failed login attempts; try again later" + Retry-After
        else not locked
            alt empty username or password
                API->>T: Fail on both keys
                API-->>UI: 401 "invalid username or password"
            else non-empty credentials
                API->>D: Authenticate (service bind, user search, user bind, group check)
                alt invalid credentials or ambiguous filter match
                    D-->>API: ErrInvalidCredentials / ErrAmbiguousUser
                    API->>T: Fail on both keys
                    API-->>UI: 401 "invalid username or password"
                else valid but not in an allowed group
                    D-->>API: ErrNotInGroup
                    API-->>UI: 403 "user is not in an allowed group"
                else directory unreachable or other error
                    D-->>API: infrastructure error
                    API-->>UI: 502 "directory unavailable"
                else role admin or viewer
                    D-->>API: User{username, display_name, role}
                    API->>S: INSERT token_hash, role, created_at, expires_at, last_seen_at
                    API->>T: Reset("user:<name>")
                    API-->>UI: 200 {token, expires_at, user}
                end
            end
        end
    end
```

- The password is never trimmed; the username is normalized by stripping
  `DOMAIN\` and `@realm` (`auth.NormalizeUsername`). The throttle key uses the
  normalized, lowercased name truncated to 256 characters (`maxLoginNameLen`).
- An empty password is rejected before any network call because it would make
  the LDAP user bind anonymous (`LDAP.authenticate`).
- `expires_at` is `now + session_hours` hours, with 8 hours when the stored value
  is unset or non-positive (`defaultSessionHours`).
- The 401 and 403 answers are padded to a 750 ms floor by `failDelay`
  (`defaultLoginFailureDelay` in `control-plane/internal/api/handler.go`), and a
  locked login is padded too. The 502 and 503 answers are not delayed.
- A 403 `not in group`, a 502 and a 503 do **not** count as throttle failures;
  only 401 outcomes call `Throttle.Fail`.
- The login response is `{token, expires_at, user}` (`loginResponse`); the token
  is returned once and only its hash is stored.

## Admin-token request

`(*server).authenticate` and `resolvePrincipal`
(`control-plane/internal/api/auth.go`) with `config.AdminToken`
(`control-plane/internal/config/admintoken.go`).

```mermaid
sequenceDiagram
    autonumber
    actor O as Operator
    participant UI as Web SPA / desktop console
    participant API as controld API
    participant C as constant-time compare
    participant S as auth_sessions

    O->>UI: admin token
    UI->>API: any /api request with Authorization: Bearer <token>
    alt header missing or not "Bearer ..."
        API-->>UI: 401 "unauthorized" + WWW-Authenticate: Bearer
    else token presented
        API->>C: SHA-256(token) vs configured token hash
        alt admin token configured and equal
            C-->>API: match
            API-->>UI: principal admin / Administrator, role admin, method admin_token
        else no match, or no admin token configured
            API->>S: SessionByHash(SHA-256(token))
            alt no such session
                S-->>API: ErrSessionNotFound
                API-->>UI: 401 "unauthorized"
            else session found
                S-->>API: session row
                API-->>UI: principal from the session (method ldap)
            end
        end
    end
```

- The admin token comes from `CONTROLD_ADMIN_TOKEN` (at least 32 characters),
  else the token file (default `<data-dir>/admin.token`), else a generated
  32-byte base64url token written there with mode `0600`
  (`config.AdminToken`).
- Comparison is `subtle.ConstantTimeCompare` over SHA-256 digests, so the token
  value is never compared byte by byte.
- The admin principal has no `expiresAt` and no `tokenHash`; it cannot be
  logged out and does not expire. An empty configured token disables this path
  entirely (`adminConfigured` is false) and only sessions authenticate.
- The web UI validates a candidate admin token with `GET /api/session` before
  storing it (`web/src/lib/Login.svelte`, `web/src/lib/auth.svelte.js`).

## Session validation on a route

`(*server).authenticate` -> `resolvePrincipal` -> the route policy
(`control-plane/internal/api/auth.go`, `control-plane/internal/api/handler.go`).

```mermaid
sequenceDiagram
    autonumber
    participant UI as Client
    participant API as controld API
    participant S as auth_sessions
    participant P as Route policy

    UI->>API: GET /api/events with Bearer <session token>
    API->>S: SessionByHash(SHA-256(token))
    alt store error
        S-->>API: error
        API-->>UI: 500 "internal server error"
    else not found
        S-->>API: ErrSessionNotFound
        API-->>UI: 401 "unauthorized"
    else row found
        S-->>API: session
        alt expires_at <= now
            API->>S: DELETE row
            API-->>UI: 401 "unauthorized"
        else role is not admin or viewer
            API-->>UI: 401 "unauthorized" (row kept)
        else valid session
            opt last_seen_at older than one minute
                API->>S: UPDATE last_seen_at
            end
            API->>P: policy registered for the pattern (accessReadOnly)
            alt admin, or viewer allowed by the policy
                P-->>API: allowed
                API-->>UI: 200 from the route handler
            else viewer not allowed
                P-->>API: denied
                API-->>UI: 403 "forbidden"
            end
        end
    end
```

The first request to `/api/session` or `/api/events` behaves like this; the
policy table per route is in [HTTP API](../../api/http.md).

## Logout

`(*server).handleLogout` (`control-plane/internal/api/login.go`).

```mermaid
sequenceDiagram
    autonumber
    participant UI as Client
    participant API as controld API
    participant S as auth_sessions

    UI->>API: POST /api/auth/logout with Bearer token
    API->>API: resolvePrincipal
    alt no valid credential
        API-->>UI: 401 "unauthorized"
    else session principal
        API->>S: DELETE FROM auth_sessions WHERE token_hash = ?
        alt delete fails
            S-->>API: error
            API-->>UI: 500 "internal server error"
        else deleted or already absent
            S-->>API: ok
            API-->>UI: 200 {"ok": true}
        end
    else admin-token principal
        Note over API: tokenHash is empty, nothing is deleted
        API-->>UI: 200 {"ok": true}
    end
```

- An unknown hash is not an error (`store.DeleteSession`).
- The web UI calls logout only when the method is `ldap`, then drops the token
  locally either way (`web/src/lib/api.js:signOut`).
- The desktop console uses the same route (`desktop/src/auth.rs:LOGOUT_PATH`).

## Throttling and lockout

`auth.Throttle` (`control-plane/internal/auth/throttle.go`) as used by
`handleLogin`.

```mermaid
sequenceDiagram
    autonumber
    participant API as handleLogin
    participant T as Throttle

    API->>T: Locked(key, now) for "user:<name>" and "ip:<addr>"
    alt locked
        T-->>API: remaining duration
        API-->>API: 429, Retry-After = seconds + 1, padded by failDelay
    else not locked
        API->>T: Fail(key, now) for each failed login
        alt failures below the limit
            T-->>API: not locked
        else limit reached (5 per user, 20 per IP)
            T-->>API: locked for 5 min doubled per lockout, capped at 30 min
            Note over API: log "login_lockout"
        end
        Note over T: a quiet, unlocked key forgets its history after 30 min
        API->>T: Reset("user:<name>") after a successful login
        Note over T: the IP key is not reset
    end
```

- Two throttles exist: per username with 5 failures (`ThrottleUserMaxFailures`)
  and per client IP with 20 (`ThrottleIPMaxFailures`), so one NAT address is not
  locked by a few mistyped passwords. The IP is the TCP peer (`clientIP`);
  `X-Forwarded-For` is ignored.
- Lockout starts at 5 minutes and doubles per further lockout up to 30 minutes
  (`throttleBaseLock`, `throttleMaxLock`, at most 8 levels). A key that has been
  quiet for 30 minutes and is not locked is reset on its next failure
  (`throttleForget`).
- At most 50,000 keys are tracked (`throttleMaxEntries`); at the cap the oldest
  unlocked keys are evicted, and when every key is locked new keys are not
  tracked - the login still fails, so nothing is let in.
- The state is in memory in the `controld` process (`newHandler` creates the
  throttles); a restart clears every lockout and no other process shares it.
- A successful login resets only the username key (`s.throttle.Reset(userKey)`).
