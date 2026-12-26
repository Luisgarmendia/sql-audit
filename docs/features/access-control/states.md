---
title: Access control - states
owner: TBD
sources:
  - control-plane/internal/api/login.go
  - control-plane/internal/api/auth.go
  - control-plane/internal/api/mfa.go
  - control-plane/internal/api/admin_security.go
  - control-plane/internal/auth/totp.go
  - control-plane/internal/store/sessions.go
  - control-plane/internal/store/api_tokens.go
  - control-plane/internal/store/admin_audit.go
  - control-plane/internal/store/mfa.go
  - control-plane/cmd/controld/sessions.go
  - control-plane/cmd/controld/mfa_reset.go
verified: c748dff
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
    valid --> revoked: DELETE /api/auth/sessions/{id}
    expired --> [*]: row deleted
    revoked --> [*]: row deleted
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | valid | `POST /api/auth/login` succeeds | directory enabled and readable; neither throttle key locked; non-empty username and password; directory role is `admin` or `viewer`; a confirmed MFA enrollment accepts the TOTP or unused recovery code (a missing code answers 401 `mfa_required`, an invalid/replayed/consumed code 401 `mfa_invalid`); token generated; insert succeeds | `handleLogin` (`control-plane/internal/api/login.go`), `LDAP.Authenticate` (`control-plane/internal/auth/ldap.go`), `matchMFACode` (`control-plane/internal/api/mfa.go`), `store.CreateSession` (`control-plane/internal/store/sessions.go`) |
| valid | valid | any authenticated `/api` request with the session | `now.Sub(last_seen_at) >= sessionTouchEvery` (1 minute) | `resolvePrincipal` (`control-plane/internal/api/auth.go`), `store.TouchSession` |
| valid | expired | a request carrying the token arrives | `!now.Before(expires_at)` | `resolvePrincipal`: `store.DeleteSession` then `401 unauthorized` |
| valid | expired | background purge | `expires_at <= now` | `runSessionPurgeLoop` (`control-plane/cmd/controld/sessions.go`), `store.PurgeExpiredSessions` |
| valid | revoked | `POST /api/auth/logout` | principal is a session (`tokenHash != ""`) | `handleLogout` (`control-plane/internal/api/login.go`), `store.DeleteSession` |
| valid | revoked | admin calls `DELETE /api/auth/sessions/{id}` | the derived 16-hex id matches a session exactly; answers `{"revoked":true}` or 404 | `handleSessionSub` (`control-plane/internal/api/admin_security.go`), `store.DeleteSessionByID` |
| expired | `[*]` | the row is deleted | — | `resolvePrincipal` or `PurgeExpiredSessions` |
| revoked | `[*]` | the row is deleted | — | `handleLogout` or `store.DeleteSessionByID` |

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

## MFA enrollment (`mfa_enrollments` row)

```mermaid
stateDiagram-v2
    [*] --> pending: POST /api/auth/mfa/enroll
    pending --> pending: POST /api/auth/mfa/enroll [replaces secret and codes]
    pending --> confirmed: POST /api/auth/mfa/confirm [valid TOTP code]
    confirmed --> [*]: POST /api/auth/mfa/disable [valid TOTP or recovery code]
    pending --> [*]: controld mfa-reset
    confirmed --> [*]: controld mfa-reset
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | pending | `POST /api/auth/mfa/enroll` | caller is a directory session; no confirmed enrollment exists; new secret and 10 recovery codes generated | `handleMFAEnroll` (`control-plane/internal/api/mfa.go`), `store.CreateMFAEnrollment` |
| pending | pending | `POST /api/auth/mfa/enroll` | caller is a directory session; an existing row is still pending; it is replaced with a new secret, 10 new codes, `last_step = 0`, `confirmed_at = NULL` | `store.CreateMFAEnrollment` (`ON CONFLICT DO UPDATE`) |
| pending | confirmed | `POST /api/auth/mfa/confirm` with `{"code"}` | pending row exists and the code is a valid TOTP for a step greater than `last_step` (constant-time, ±1 step window); stores `confirmed_at` and that step | `handleMFAConfirm`, `auth.VerifyTOTP`, `store.ConfirmMFAEnrollment` |
| confirmed | `[*]` | `POST /api/auth/mfa/disable` with `{"code"}` | confirmed row exists and the code is a current TOTP (> `last_step`) or an unused recovery code; the row is deleted | `handleMFADisable`, `store.DeleteMFAEnrollment` |
| pending / confirmed | `[*]` | `controld mfa-reset -username <name>` | local CLI deletes by normalized username; idempotent; needs no master key | `mfaResetCommand` (`control-plane/cmd/controld/mfa_reset.go`), `store.DeleteMFAEnrollment` |

- A rejected confirm or disable (`invalid code`, `no pending enrollment`,
  `mfa is not enrolled`, `mfa already enrolled` on enroll) leaves the stored row
  unchanged.
- A pending enrollment does **not** affect login: `handleLogin` only requires a
  code when a row exists and `pending` is false.
- Confirmed enrollments have no disabled/locked intermediate state; a failed
  login code counts toward the login throttle (`mfa_invalid`), while the
  `mfa_required` answer does not. Disabling or resetting returns the account to
  the unenrolled state (password-only login).
- There is no recovery-code regeneration endpoint: a user who wants new codes
  disables MFA with a current code and enrolls again (or is reset by CLI).

## Scoped API token (`api_tokens` row)

```mermaid
stateDiagram-v2
    [*] --> active: POST /api/auth/tokens
    active --> active: POST /api/auth/tokens/{id}/rotate [new hash, last_used_at cleared]
    active --> revoked: DELETE /api/auth/tokens/{id}
    active --> expired: expires_at <= now
    revoked --> revoked: DELETE /api/auth/tokens/{id} [keeps first revoked_at]
```

| From | To | Trigger | Guard | Code |
|---|---|---|---|---|
| `[*]` | active | `POST /api/auth/tokens` | admin role; name and scope valid; optional `expires_at` in the future; token id and secret generated; only SHA-256 stored | `createAPIToken` (`control-plane/internal/api/admin_security.go`), `store.CreateAPIToken` |
| active | active | `POST /api/auth/tokens/{id}/rotate` | admin role; token exists and is not revoked; stored hash replaced, `last_used_at` cleared, other metadata preserved | `rotateAPIToken`, `store.RotateAPIToken` |
| active | revoked | `DELETE /api/auth/tokens/{id}` | admin role; token exists; `revoked_at` set (first timestamp kept on repeat); answers 200 with metadata | `revokeAPIToken`, `store.RevokeAPIToken` |
| active | expired | time passes | `expires_at <= now`; token rejected with 401 on the next request | `resolvePrincipal` (`control-plane/internal/api/auth.go`) |

- Revoked and expired rows are never deleted: the table has no delete or purge
  path, and both states stay listed by `GET /api/auth/tokens`. Rotating a
  revoked token answers 409 `token is revoked`; an expired token is rejected
  on use even though `revoked_at` remains `NULL`.
- The admin token is not stored here and has no row or expiry; API tokens and
  the admin token cannot be listed or revoked through `/api/auth/sessions`.

## Admin audit entry (`admin_audit` row)

```mermaid
stateDiagram-v2
    [*] --> stored: admin-role POST/PUT/PATCH/DELETE under /api/
    stored --> [*]: older than 90 days or beyond the newest 10,000
```

An entry is inserted after the handler finishes (fail-open) with the final
status; `store.PruneAdminAudit` deletes entries older than 90 days and keeps the
newest 10,000 in the startup and 10-minute purge loop. There is no update or
delete-by-API state; `GET /api/auth/audit` only reads.
