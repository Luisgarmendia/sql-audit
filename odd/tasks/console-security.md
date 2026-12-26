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
- T2 v0.1.63 Go backend — done (4878778; migration 0047 api_tokens/admin_audit; tokens, sessions, audit; go test ./... + vet). (S2, S3)
- T3 v0.1.63 web + desktop UI — done (a4701fc web, 2d22652 desktop, 527a043 bundle). (S2, S3)
- T4 v0.1.63 docs + release notes + closure + publish — done (7deb4b4 notes, 12b091d bump, 9064857 docs, 4a1d7a4 token order rowid tie-break fix; ci 51962222045 green; Release 51962517067 success; gh release v0.1.63 9 assets). (S3, S4)
- T5 v0.1.64 TOTP MFA (LDAP sessions): migration 0048 mfa_enrollments (sealed secret, pending, SHA-256 recovery code hashes, last_step); auth/totp.go (base32, HMAC-SHA1 6 digits 30s ±1, otpauth URI); endpoints GET/POST /api/auth/mfa, /enroll, /confirm, /disable; login optional code (401 mfa_required/mfa_invalid; recovery code consumed; replay step rejected); CLI controld mfa-reset -username; web Login MFA step + SecuritySettings MFA subsection; desktop auth login MFA step + security section; docs + publish v0.1.64. (S2, S3)

## Log
- L1 User: "Dale sigue dejemls esto 100 de 10"
- L2 Backlog table `backlog-2026-12` listed 10 items; recommendation: 1+2 (MFA/TOTP + sessions/tokens/audit trail) as next large block, 4 and 10 as quick wins.
- L3 v0.1.63 published and verified (9 assets). v0.1.64 scope fixed: TOTP applies to LDAP (directory) login sessions; admin token remains break-glass without TOTP (cannot enroll); secrets sealed with store.SealSecret; recovery codes hashed; reset via local CLI. Migration 0048. Residual docs: docs/features/access-control/* stale (v0.1.63 fields missing); fix in docs pass later.

- L-v0.1.64-publish: v0.1.64 TOTP MFA published: commits 62de0e1 (Go), bddb2ea (web), ac379c6 (desktop), c748dff (bundle), 371e9ca (notes), 6471c83 (bump), 2aa55ed (docs); ci-linux 51967469648 green; tag v0.1.64 on 2aa55ed; Release 51968362283 success; gh release v0.1.64 has 9 assets (latest.json, latest.json.sig, agent/controld linux tarballs + sha256, platform-setup exe + sha256 + manifest).
