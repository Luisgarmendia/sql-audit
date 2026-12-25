---
title: Engineering standards
owner: TBD
sources:
  - odd/tasks/sql-audit-platform.md
  - agent/Cargo.toml
  - control-plane/go.mod
  - proto/audit/v1/audit.proto
verified: db5df24
status: current
---

# Engineering Standards (Normativa)

Single human-readable source of truth for how SQL Audit is built. Decisions referenced as
**A#** (ADRs) and **S#** (specs) are locked in `odd/tasks/sql-audit-platform.md`. If this
document and the feature doc disagree, the feature doc wins; fix this file.

Keywords: **MUST** / **MUST NOT** are mandatory; **SHOULD** is the default unless justified in review.

---

## 1. Repo layout & module boundaries

```
agent/                 # Rust (Cargo workspace) — per-server agent
  Cargo.toml           # [workspace]
  crates/agent-core/   # lib: Source trait, canonical event, disk buffer
  crates/agent-bin/    # bin: service entrypoint
control-plane/         # Go — GUI-independent headless core + front-ends
  go.mod               # module github.com/sqlaudit/control-plane
  cmd/controld/        # headless daemon entrypoint
  internal/{ingest,store,rules,factory,api}/
proto/                 # shared gRPC contract (buf)
  buf.yaml  buf.gen.yaml  audit/v1/
docs/   odd/   skills/
```

Rules:

1. **The agent only collects, buffers and reports (A1).** It MUST NOT hold business logic:
   no correlation, rules, alarms or severity decisions. Those live in `control-plane/`
   so rules change without redeploying agents.
2. `agent-core` is a library: `Source` trait, canonical event type, bounded on-disk buffer.
   `agent-bin` is only the service entrypoint (wiring, config, service lifecycle).
   Engine-specific sources (e.g. `SqlServerSource`) implement `Source` (A5); nothing
   downstream knows the source engine.
3. The control-plane core is **GUI-independent (A7, S14)**. Front-ends (web UI, optional
   Wails shell) sit on top of `api`; the core MUST NOT import any GUI package.
4. `internal/` package responsibilities:
   - `ingest` — gRPC + mTLS endpoint, agent identity validation, event intake.
   - `store` — persistence (SQLite default / PostgreSQL), migrations.
   - `rules` — alarm rule evaluation (filter + group_by + threshold + window + notify) and incidents.
   - `factory` — agent factory and internal CA: cert minting, config generation, bundle packaging.
   - `api` — read/management API consumed by front-ends and the CLI.
5. Dependencies point inward: `api`/`ingest` may use `store`, `rules`, `factory`; `store` MUST NOT
   import `ingest`, `api`, or `rules`. No import cycles; no cross-reaching into another
   package's internals.
6. `proto/` is the only contract shared between Rust and Go. The two sides MUST NOT share code
   any other way.
7. `docs/` holds human docs, `odd/` the feature/task documents, `skills/` agent skills.

## 2. Go conventions (control-plane)

- **Layout:** `cmd/` for entrypoints (thin `main`, wiring only), `internal/` for all private
  code. Introduce `pkg/` only for code deliberately exported to outside consumers; default is `internal/`.
- **Errors:** return errors, wrap with context: `fmt.Errorf("load agent %s: %w", id, err)`.
  Use `errors.Is/As` for checks; define sentinel/typed errors for conditions callers branch on.
  Messages are lowercase, no trailing punctuation. Libraries MUST NOT `panic`; only `main`
  may exit on unrecoverable startup failure.
- **Context:** every function that does I/O or may block takes `ctx context.Context` as its first
  parameter and propagates it. Do not store contexts in structs. Honor cancellation.
- **Logging:** `log/slog` only, structured key/value attributes. Never log secrets (see §7, §9).
- **Config:** environment variables and flags; no hidden config files for secrets. Validate
  config at startup and fail fast with a clear error.
- **Formatting/lint:** `gofmt` (code MUST be formatted) and `golangci-lint` clean in CI.
- **Naming:** standard Go style — short lowercase package names without underscores, `MixedCaps`
  exported names, no stutter (`store.Store`→ prefer `store.DB`), interfaces named by behavior and
  defined at the consumer; acronyms capitalized (`ID`, `URL`, `CA`).
- Module path is `github.com/sqlaudit/control-plane`.

## 3. Rust conventions (agent)

- **Edition 2021**, Cargo workspace rooted at `agent/Cargo.toml`.
- **Async:** `tokio`. Never block the runtime; use `spawn_blocking` for blocking work.
- **Errors:** `thiserror` for typed errors in libraries (`agent-core`); `anyhow` with `.context(...)`
  in binaries (`agent-bin`). Libraries MUST NOT `unwrap`/`expect`/`panic` on recoverable
  conditions; `unwrap` is acceptable in tests only.
- **Formatting/lint:** `cargo fmt` (`rustfmt`) clean; `cargo clippy --all-targets` with
  **warnings denied** (`-D warnings`) in CI.
- **Module layout:** one concept per module; small public surface (`pub` only what other crates
  need); engine sources live in their own modules behind the `Source` trait.
- **Naming:** standard Rust — `snake_case` functions/modules/files, `CamelCase` types/traits,
  `SCREAMING_SNAKE_CASE` constants. Crates use `kebab-case` (`agent-core`).
- The agent MUST stay minimal in footprint and ship as a static binary per OS (A2). Add
  dependencies only with a stated reason.

## 4. Proto / contract rules

- **One source of truth:** `proto/audit/v1/`. Events and config push are defined only there.
- `buf lint` and `buf breaking` MUST pass in CI before merge.
- **Go:** code generated by `buf` (`buf.gen.yaml`) into `control-plane`. Generated files are
  never edited by hand.
- **Rust:** the agent generates via `tonic-build` in `build.rs`, reading from `proto/`. No
  checked-in copy of the schema inside `agent/`.
- **Enums at the edges:** enums (e.g. `category`, `engine`) are serialized as **strings** in
  API/JSON/storage representations, not numeric values.
- **Evolution is additive and backward-compatible only (A5, A6):** add fields/messages/values;
  never remove, renumber, retype or reuse field numbers; use `reserved` for retired ones.
  A breaking change requires a new package version (`audit/v2`), not an edit to `v1`.
- Adding a new engine MUST NOT require a contract change beyond additive enum/value support.

## 5. Canonical event model rules

The canonical `audit_event` is the central contract (A6), defined once in proto + SQL schema.

- **Fields:** `id`, `occurred_at`, `received_at`, `instance_id`, `database_name`, `engine`,
  `category` (`login|ddl|dml|permission|admin`), `action`, `principal`, `client_host`,
  `object_name`, `success`, `severity`, `session_id`, `sequence_no`, `raw`.
- **Naming:** `snake_case` everywhere (proto, SQL, JSON). Timestamps are UTC, RFC 3339 at the edges.
- **`occurred_at`** is source time; **`received_at`** is set by the control plane at ingest, never by the agent.
- **Nullable semantics:** `database_name` null means **server level** (not empty string, not
  a placeholder). Other optional fields use null/absent, never sentinel strings.
- **`raw`** holds the original engine payload as JSON, unmodified. Nothing downstream may
  depend on `raw` content for logic; anything needed is promoted to a typed field.
- **`sequence_no`** provides per-source ordering and deduplication: ingest MUST be idempotent
  on re-delivery (agent resends after reconnect, S8).
- Every source engine normalizes into this model; no engine-specific fields leak into store,
  rules or UI (A5).
- Per-instance view = `instance_id`; per-database view = `instance_id + database_name` (S4).

## 6. Storage rules

- **Default build:** embedded **`modernc.org/sqlite`** (pure Go, **cgo-free**) so the app needs
  no external DB and no C compiler (A4). The default build MUST NOT require cgo; do not add
  cgo dependencies to it (DuckDB is a deferred optional add-on, outside the default build).
- **Optional external PostgreSQL** for larger deployments, selected in settings; **same
  schema** and behavior either way. Schema changes MUST work on both.
- `audit_events` is time-ordered, indexed by `instance_id` and `(category, action)`.
- Supporting tables: `instances`, `agents`, `alarm_rules`, `alarm_incidents`.
- **Migrations:** versioned, ordered, **forward-only** (no down migrations). Applied
  automatically at startup; never edit a released migration, add a new one.
- Access goes through `store`; other packages do not issue SQL directly.
- Credentials/keys persisted in storage follow §7 (encrypted at rest).

## 7. Security rules

- **mTLS always (A3, A8).** Default transport is **gRPC over mTLS on TCP** (HTTP/2, single
  port) — the v1 channel. No plaintext or server-only-TLS mode for agent traffic. QUIC is a
  deferred optional alternative; not in v1.
- **UDP/DTLS is rejected** for audit data: it cannot guarantee delivery. Disconnection is
  covered by the agent's bounded on-disk buffer (S8).
- **Agent identity = its certificate (A9).** The platform authenticates every agent by
  certificate identity; requests whose identity does not match the claimed agent/instance are rejected.
- **Internal CA (A7, A9):** mints **one client certificate per agent** and holds the root; operators
  never handle certificates manually.
- **Secrets at rest (S13):** SQL credentials and CA keys are encrypted at rest (OS keychain or
  encrypted local vault). Never plaintext on disk, in the DB, in config files, or in git.
  They reach an agent only inside its protected config bundle.
- **Never log secrets** (credentials, private keys, tokens, bundle contents). Redact on output.
- **Least privilege:** the agent's SQL account has only the permissions needed to read audit
  data (e.g. SQL Server Audit files), no write or admin rights.
- Validate all input at trust boundaries (ingest, API, config).

## 8. Testing norms

- **Test-first:** RED (a behavior test fails for the intended reason) → GREEN (minimal code) →
  PRESERVE (existing behavior stays covered and passing) → REFACTOR with tests green.
- **Behavior-first:** test through public interfaces (API, gRPC, public functions), not internal
  storage or private state. Assert every observable effect, including that rejected input leaves
  stored data unchanged.
- **Go:** table-driven tests (`t.Run` subtests); `go test ./...` in `control-plane/`.
- **Rust:** `#[test]` for sync code, `#[tokio::test]` for async; `cargo test` in `agent/`.
- **Isolation:** tests that mutate data use fresh state (temp dir / in-memory SQLite / throwaway
  DB), never shared or developer data; clean up in teardown.
- **Golden files** where output is large or structured (event normalization, generated configs);
  update deliberately and review the diff.
- Tests are deterministic: no reliance on wall-clock, network, or ordering; inject clocks.
- Behavior changes ship with their tests and docs in the same unit of work.

## 9. Observability

- Structured logs only (Go: `slog`; Rust: `tracing`-style structured fields), with levels
  `debug|info|warn|error`; `info` by default.
- Every log line about agent traffic carries correlation keys: `instance_id` and `agent_id`.
- **No secrets in logs** (§7). Do not log raw event payloads at `info` or above.
- Errors are logged once, at the boundary that handles them, with the wrapped cause.
- Agent status (online/offline, version) is reported to the control plane (S6) rather than
  inferred from logs.

## 10. Delivery conventions

- **Conventional Commits:** `feat:`, `fix:`, `chore:`, `docs:`, `test:`, `refactor:`, etc.
- **Feature branches**; no direct commits to the main branch.
- **Work-unit commits:** one cohesive unit per commit, around **400 changed lines**, with its
  tests and docs included alongside the behavior.
- **English** for all code, identifiers, comments, commit messages and repo docs.
- Generated code and CI checks (`gofmt`, `golangci-lint`, `rustfmt`, `clippy -D warnings`,
  `buf lint`, `buf breaking`, tests) MUST pass before merge.
