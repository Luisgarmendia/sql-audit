---
name: sql-audit-go
description: "Trigger: writing or reviewing Go code in control-plane/, controld, ingest, store, rules, factory, api packages. Go conventions for the SQL Audit control plane."
license: Apache-2.0
metadata:
  author: sql-audit
  version: "1.0"
---

## Activation Contract

Load when creating, editing, or reviewing Go code under `control-plane/`. Also load `sql-audit-conventions`.
Authoritative source: `docs/engineering-standards.md` §1, §2, §6, §8, §9. It wins for anything not covered here.

## Hard Rules

Layout
- Module path `github.com/sqlaudit/control-plane`.
- `cmd/` = thin `main`, wiring only. All private code in `internal/`. Use `pkg/` only for deliberately exported code.
- Packages: `ingest`, `store`, `rules`, `factory`, `api`. Keep each to its responsibility.
- Dependencies point inward: `api`/`ingest` may use `store`, `rules`, `factory`. `store` MUST NOT import `ingest`, `api`, or `rules`. No cycles, no reaching into another package's internals.
- Only `store` issues SQL. Default build is cgo-free (`modernc.org/sqlite`); add no cgo deps. Schema must work on SQLite and PostgreSQL; migrations forward-only.

Errors
- Return errors, wrap with context: `fmt.Errorf("load agent %s: %w", id, err)`.
- Use `errors.Is/As`. Define sentinel/typed errors callers branch on.
- Messages lowercase, no trailing punctuation.
- Libraries MUST NOT `panic`. Only `main` may exit on unrecoverable startup failure.

Context
- Any function doing I/O or that may block takes `ctx context.Context` first and propagates it. Honor cancellation. Never store a context in a struct.

Logging
- `log/slog` only, structured key/value attrs. Agent-traffic lines carry `instance_id` and `agent_id`.
- Never log secrets or raw event payloads at info+. Log an error once, at the handling boundary, with the wrapped cause.

Config
- Env vars and flags; no hidden config files for secrets. Validate at startup, fail fast.

Style
- `gofmt` formatted and `golangci-lint` clean.
- Short lowercase package names, no underscores; `MixedCaps` exports; no stutter (prefer `store.DB` over `store.Store`); acronyms capitalized (`ID`, `URL`, `CA`).
- Interfaces named by behavior, defined at the consumer.

Testing
- Table-driven tests with `t.Run` subtests; run `go test ./...` in `control-plane/`.
- Use temp dir / in-memory SQLite for mutating tests. Golden files for large structured output.

## Execution Steps

1. Write the failing table-driven test through the public API.
2. Implement minimally, respecting package dependency direction.
3. Run `gofmt`, `golangci-lint`, `go test ./...` in `control-plane/`.

## References

- `docs/engineering-standards.md` — authoritative normativa.
