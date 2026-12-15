---
name: sql-audit-rust-agent
description: "Trigger: writing or reviewing Rust code in agent/, agent-core, agent-bin, Source trait, disk buffer, SqlServerSource. Rust conventions for the SQL Audit agent."
license: Apache-2.0
metadata:
  author: sql-audit
  version: "1.0"
---

## Activation Contract

Load when creating, editing, or reviewing Rust code under `agent/`. Also load `sql-audit-conventions`.
Authoritative source: `docs/engineering-standards.md` §1, §3, §8, §9. It wins for anything not covered here.

## Hard Rules

Role
- The agent only collects, buffers, and reports. NO business logic: no correlation, rules, alarms, or severity decisions (those live in `control-plane/`).
- Stay minimal in footprint; ship as a static binary per OS. Add a dependency only with a stated reason.

Structure
- Cargo workspace at `agent/Cargo.toml`, edition 2021.
- `agent-core` (lib): `Source` trait, canonical event type, bounded on-disk buffer.
- `agent-bin` (bin): service entrypoint only (wiring, config, lifecycle).
- Engine sources (e.g. `SqlServerSource`) implement `Source` in their own module. Nothing downstream knows the engine; normalize into the canonical event.
- One concept per module; `pub` only what other crates need.
- `occurred_at` is source time; never set `received_at` (the control plane does). Do not modify `raw`.
- Agent traffic uses mTLS; the bounded on-disk buffer covers disconnection, resend with `sequence_no` on reconnect.

Async & errors
- `tokio` async. Never block the runtime; use `spawn_blocking` for blocking work.
- `thiserror` typed errors in libraries; `anyhow` with `.context(...)` in binaries.
- Libraries MUST NOT `unwrap`/`expect`/`panic` on recoverable conditions. `unwrap` only in tests.

Logging
- `tracing` structured fields; levels debug|info|warn|error, info default. Include `instance_id` and `agent_id`.
- Never log secrets or raw payloads at info+.

Style
- `cargo fmt` clean; `cargo clippy --all-targets -- -D warnings` clean.
- `snake_case` fns/modules/files, `CamelCase` types/traits, `SCREAMING_SNAKE_CASE` consts, `kebab-case` crates.

Testing
- `#[test]` sync, `#[tokio::test]` async; `cargo test` in `agent/`. Temp dirs for buffer tests; inject clocks.

## Execution Steps

1. Write the failing test first.
2. Implement behind the `Source` trait; keep logic out of the agent.
3. Run `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `agent/`.

## References

- `docs/engineering-standards.md` — authoritative normativa.
