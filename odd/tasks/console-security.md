# Console security: tokens, sessions, audit trail, MFA

Harden console authentication and accountability: scoped API tokens with expiry/rotation/revocation, active-session management, an admin action audit trail, and optional TOTP MFA — starting from the documented gaps in `docs/security/auth.md` ("Not implemented: No MFA, SSO/OIDC, or password policy").

## Specs
- S1 User direction: continue autonomously from the backlog recommendation "MFA/TOTP + sesiones/tokens/audit trail admin" and leave the product at 10/10 ("Dale sigue dejemles esto 100 de 10").
- S2 Planned releases (incremental, each published and verified like 0.1.57–0.1.62):
  - **v0.1.63**: Scoped API tokens (create/list/revoke/rotate, hashed at rest, optional expiry, roles/scope read vs admin; admin.token emergency token stays working) + active session management (list/revoke LDAP sessions; admin) + admin action audit trail (who/when/what for admin mutations, queryable in API and web/desktop).
  - **v0.1.64**: TOTP MFA (optional enrollment for admin access with secret shown once + otpauth URI, verify on login, recovery codes, reset via local CLI), docs/security/auth.md updated.
  - Later/backlog: OIDC/SSO, password policy (directory owns password), backlog quick wins (docs residual, backup retention by days).
- S3 Quality: backward compatible (existing admin token + LDAP login work unchanged); secrets never logged/stored plaintext; tests (Go/web/desktop); bilingual ES/EN UI copy; API docs; release notes; closure suites + CI + tag + Release.
- S4 Constraints: no new dependencies unless justified (TOTP via stdlib crypto/hmac+base32); no private material in repo; only main branch; release flow: notes (ES strict) + embedded copy, Makefile bump, ci-linux green, annotated tag, Release workflow success, 9 assets.

## Tasks
- T1 Exploration map of auth/sessions/tokens/audit/UI/tests (explorer running). (S2)
- T2 v0.1.63 Go backend: scoped tokens store/migration 0047, auth middleware, session listing/revocation, admin action audit trail store + middleware/helpers + API endpoints + tests. (S2, S3)
- T3 v0.1.63 web + desktop UI: tokens management, sessions view, audit trail view (Ajustes/account, ES/EN). (S2, S3)
- T4 v0.1.63 docs + release notes + closure + publish. (S3, S4)
- T5 v0.1.64 TOTP MFA enrollment/login/recovery/reset + UI + docs + publish. (S2, S3)

## Log
- L1 User: "Dale sigue dejemls esto 100 de 10"
- L2 Backlog table `backlog-2026-12` listed 10 items; recommendation: 1+2 (MFA/TOTP + sessions/tokens/audit trail) as next large block, 4 and 10 as quick wins.
