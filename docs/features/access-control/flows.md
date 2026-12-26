---
title: Access control - flows
owner: TBD
sources:
  - control-plane/internal/api/login.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/mfa.go
  - control-plane/internal/api/admin_security.go
  - control-plane/internal/auth/ldap.go
  - control-plane/internal/auth/totp.go
  - control-plane/internal/auth/throttle.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/api_tokens.go
  - control-plane/internal/store/admin_audit.go
  - control-plane/internal/store/mfa.go
  - control-plane/cmd/controld/mfa_reset.go
verified: c748dff
status: current
---

# Flows

These flows cover the capability: directory login (including the optional TOTP
second factor), credential resolution (admin token, scoped API token and
session), session validation on a route, logout, MFA enrollment and recovery,
admin token/session management with the admin audit trail, and throttling.
Error strings are quoted exactly as the code writes them. The route table and
the full HTTP contract are in [HTTP API](../../api/http.md); the security rules
in [Authentication and authorization](../../security/auth.md).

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
                    alt confirmed MFA enrollment
                        alt missing or empty code
                            API-->>UI: 401 "mfa_required" (no session)
                            UI->>API: POST /api/auth/login with code (TOTP or recovery)
                            API-->>UI: 401 "mfa_invalid" or continues
                        else valid code
                            API->>API: update last_step (TOTP) or consume recovery hash
                        end
                    end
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
  only 401 outcomes call `Throttle.Fail`. The MFA answers are 401: a missing
  code (`mfa_required`) is logged and padded but does **not** call `Throttle.Fail`,
  while an invalid, expired, replayed or consumed code (`mfa_invalid`) does and
  counts toward both the user and IP keys.
- The login response is `{token, expires_at, user}` (`loginResponse`); the token
  is returned once and only its hash is stored.
- The MFA lookup uses the directory account name normalized by
  `auth.MFAIdentity` (trimmed, lowercased), not the login form value. A pending
  or absent enrollment ignores the optional `code` field entirely, so
  password-only logins of unenrolled accounts are unchanged. A valid TOTP code
  updates `last_step`; a valid recovery code is removed from the stored hashes;
  the status update must succeed before the session is created. A replayed TOTP
  step (at or before `last_step`) or an already consumed recovery code is
  rejected with `mfa_invalid`.

## Credential resolution: admin token, API token and session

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
    participant T as api_tokens
    participant S as auth_sessions

    O->>UI: bearer token
    UI->>API: any /api request with Authorization: Bearer <token>
    alt header missing or not "Bearer ..."
        API-->>UI: 401 "unauthorized" + WWW-Authenticate: Bearer
    else token presented
        API->>C: SHA-256(token) vs configured admin token hash
        alt admin token configured and equal
            C-->>API: match
            API-->>UI: principal admin / Administrator, role admin, method admin_token
        else no admin token match
            API->>T: APITokenByHash(SHA-256(token))
            alt API token found, active, known scope
                T-->>API: token row
                API->>T: TouchAPIToken (at most once per minute)
                API-->>UI: principal name/name, role from scope, method api_token
            else API token revoked, expired or unknown scope
                API-->>UI: 401 "unauthorized"
            else no API token
                API->>S: SessionByHash(SHA-256(token))
                alt no such session or expired or unknown role
                    S-->>API: not found / expired / bad role
                    API-->>UI: 401 "unauthorized"
                else session found
                    S-->>API: session row
                    API-->>UI: principal from the session (method ldap)
                end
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
  entirely (`adminConfigured` is false) and only API tokens and sessions
  authenticate.
- Scoped API token lookup runs before the session lookup: revoked or expired
  tokens and tokens with an unknown scope answer 401, store failures answer
  500, and `last_used_at` is touched at most once per minute
  (`TouchAPIToken`). The principal's username and display name are the token
  `name` and its role comes from `scope` (`read`→`viewer`, `admin`→`admin`).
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
  A login that answers `mfa_invalid` calls the same `Fail` path on both keys; a
  login that answers `mfa_required` does not increment either counter.

## MFA enrollment, confirm, disable and reset

`handleMFAEnroll`, `handleMFAConfirm`, `handleMFADisable`
(`control-plane/internal/api/mfa.go`) with `auth/totp.go`, `store/mfa.go` and
`mfaResetCommand` (`control-plane/cmd/controld/mfa_reset.go`). All three HTTP
handlers first call `requireMFADirectorySession`: an anonymous caller gets 401
`unauthorized`, and any non-`ldap` principal (admin token or API token, any
role) gets 403 `mfa requires a directory session`.

```mermaid
sequenceDiagram
    autonumber
    actor U as Directory user
    participant UI as Web / desktop Settings
    participant API as controld API
    participant S as mfa_enrollments
    U->>UI: Ajustes › Seguridad › MFA › Activar
    UI->>API: POST /api/auth/mfa/enroll (directory session)
    API->>API: GenerateTOTPSecret + GenerateRecoveryCodes
    API->>S: CreateMFAEnrollment (pending=1, secret sealed, recovery hashes)
    API-->>UI: 200 {secret, otpauth_uri, recovery_codes[10]} (shown once)
    U->>UI: scan secret / URI, enter 6-digit code
    UI->>API: POST /api/auth/mfa/confirm {"code"}
    API->>API: VerifyTOTP(secret, code, now, last_step=0)
    API->>S: ConfirmMFAEnrollment (pending=0, confirmed_at, last_step=step)
    API-->>UI: 200 {"enrolled":true}
    U->>UI: later, Desactivar with a code
    UI->>API: POST /api/auth/mfa/disable {"code"}
    API->>API: VerifyTOTP or MatchRecoveryHash
    API->>S: DeleteMFAEnrollment
    API-->>UI: 200 {"enrolled":false}
```

- `GET /api/auth/mfa` returns `{"enrolled","pending"}` from the row for the
  caller's normalized directory username; `enrolled` is true only when the row
  exists and `pending` is false.
- `POST /api/auth/mfa/enroll` generates a 20-byte base32 secret and 10 unique
  5-byte hex recovery codes, stores the sealed secret and SHA-256 hashes, and
  returns the plaintext secret, `otpauth_uri` and codes only in that response.
  A pending row is replaced; a confirmed row answers 409
  `mfa is already enrolled` and stays unchanged. The response is 200, not 201.
- `POST /api/auth/mfa/confirm` requires a pending row (`400 no pending
  enrollment`) and a valid TOTP code (`400 invalid code`); the store sets
  `pending = 0`, stores `confirmed_at` and the accepted step, and the response
  is `{"enrolled":true}`. Because the confirm step becomes `last_step`, that
  same code cannot be reused at login.
- `POST /api/auth/mfa/disable` requires a confirmed row (`400 mfa is not
  enrolled`) and either a current TOTP code or an unused recovery code (`400
  invalid code`); invalid input leaves the row untouched. On success it deletes
  the row and returns `{"enrolled":false}`.
- `controld mfa-reset -username <name>` (also `--username`; `--data-dir` and
  `--db-path` default as other local commands) deletes the row for the trimmed,
  lowercased username idempotently without needing the master key. It prints
  `MFA reset for <normalized>` or `MFA reset for <normalized> (no enrollment
  found)`. It is a local CLI operation and has no HTTP route.

## Scoped API token management

Admin-only handlers in `control-plane/internal/api/admin_security.go`
(`handleAPITokens`, `handleAPITokenSub`), backed by
`control-plane/internal/store/api_tokens.go`.

- `GET /api/auth/tokens` lists metadata (`id`, `name`, `scope`, `created_at`,
  `expires_at`, `revoked_at`, `last_used_at`) newest first; no secret, hash or
  `created_by` is returned.
- `POST /api/auth/tokens` decodes strict JSON (`decodeJSONBody`), validates
  `name` (trimmed, 1–100 runes), `scope` (`read`/`admin`) and optional future
  RFC3339 `expires_at`, stores only `SHA-256(secret)`, and returns 201 with the
  metadata plus the one-time `sqlaudit_pat_...` secret.
- `POST /api/auth/tokens/{id}/rotate` replaces the hash (old secret stops
  working immediately) and clears `last_used_at`, returning 200 with the new
  secret and preserved metadata; unknown id is 404 `token not found`, revoked
  token is 409 `token is revoked`.
- `DELETE /api/auth/tokens/{id}` sets `revoked_at` idempotently and returns the
  metadata; unknown id is 404 `token not found`. There is no delete endpoint.
- All mutating requests through an admin principal are wrapped by the admin
  audit recorder (so a failed viewer call is not audited, but a 400/404/409
  returned to an admin is).

## Admin session management and admin audit trail

- `GET /api/auth/sessions` lists every `auth_sessions` row with the public
  `id` (first 16 hex characters of `SHA-256(token_hash)`), `username`,
  `display_name`, `role`, timestamps and `current` (true only for the calling
  LDAP session). `DELETE /api/auth/sessions/{id}` validates the 16-hex id,
  deletes the matching row and returns `{"revoked":true}`; unknown or
  malformed ids are 404 `session not found`. Admin tokens and API tokens are not
  listed or revocable here.
- The middleware around `authenticate` records one `admin_audit` row after any
  request whose principal has role `admin` and whose method is `POST`, `PUT`,
  `PATCH` or `DELETE` under `/api/` (final status only; path without query
  string; actor from `actorName`). Insert failures are logged (`record admin
  audit failed`) and never change the response. `GET` requests, public login and
  requests rejected before the admin principal is accepted are not recorded.
- `GET /api/auth/audit?limit=&before_id=` lists entries newest first (`id` desc)
  with `has_more`; `limit` defaults to 100 (1–500) and `before_id` must be a
  positive integer, otherwise the handler answers 400. Pruning runs in
  `runSessionPurgeLoop` (90 days, newest 10,000 kept).
