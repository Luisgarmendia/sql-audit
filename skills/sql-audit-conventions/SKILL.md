---
name: sql-audit-conventions
description: "Trigger: any writer working anywhere in the SQL Audit platform, commits, repo layout, naming, security, testing, new files. Cross-cutting SQL Audit engineering standards."
license: Apache-2.0
metadata:
  author: sql-audit
  version: "1.0"
---

## Activation Contract

Load for any change in this repo. Also load the area skill: `sql-audit-go`, `sql-audit-rust-agent`, `sql-audit-proto`.
Authoritative source: `docs/engineering-standards.md` (§ numbers below). It wins for anything not covered here.

## Hard Rules

Layout & boundaries (§1)
- Agent (`agent/`, Rust) only collects, buffers, reports. NO business logic (correlation, rules, alarms, severity) — that lives in `control-plane/`.
- Control-plane core is GUI-independent: it MUST NOT import any GUI package. Front-ends sit on `api`.
- `proto/` is the only contract shared by Rust and Go. Share no code any other way.
- `docs/` human docs, `odd/` feature/task docs, `skills/` agent skills.

Naming (§2, §3, §5)
- `snake_case` for proto, SQL, JSON fields. Timestamps UTC, RFC 3339 at the edges.
- Go and Rust follow their standard styles (see area skills). Rust crates are `kebab-case`.

Security (§7)
- Agent traffic is gRPC over mTLS always; no plaintext or server-only-TLS mode. No UDP/DTLS.
- Agent identity = its certificate; reject identity/claim mismatches.
- SQL credentials and CA keys are encrypted at rest. Never plaintext on disk, in DB, config, or git.
- NEVER log secrets (credentials, keys, tokens, bundle contents). Redact.
- Validate all input at trust boundaries (ingest, API, config).

Testing (§8)
- Test-first: RED → GREEN → PRESERVE → REFACTOR.
- Behavior-first: test via public interfaces; assert every observable effect, incl. rejected input leaves data unchanged.
- Isolated state: temp dir / in-memory SQLite / throwaway DB; clean up in teardown.
- Deterministic: no wall-clock, network, or ordering reliance; inject clocks.
- Behavior changes ship with tests and docs in the same unit.

Delivery (§10)
- Conventional Commits (`feat:`, `fix:`, `chore:`, `docs:`, `test:`, `refactor:`).
- Feature branches; no direct commits to main.
- A version bump adds its section to `CHANGELOG.md` in the same change (Spanish, written for administrators, not commit messages) and copies the file to `control-plane/internal/update/CHANGELOG.md` (`docs/operations/release.md`).
- Work-unit commits: one cohesive unit, ~400 changed lines, with its tests and docs.
- English only: code, identifiers, comments, commits, repo docs.
- CI gates must pass: gofmt, golangci-lint, rustfmt, clippy -D warnings, buf lint, buf breaking, tests.

## Execution Steps

1. Identify the area touched and load its skill.
2. Check the change does not cross a boundary rule above.
3. Write the failing test first, then the minimal code.
4. Confirm no secret reaches logs, config, DB, or git.

## References

- `docs/engineering-standards.md` — authoritative normativa.
