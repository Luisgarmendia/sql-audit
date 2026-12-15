---
name: sql-audit-proto
description: "Trigger: changing the gRPC/proto contract, proto/audit/v1, buf, tonic-build, audit_event schema, enums, field numbers. Contract rules for SQL Audit."
license: Apache-2.0
metadata:
  author: sql-audit
  version: "1.0"
---

## Activation Contract

Load when editing anything under `proto/`, generated gRPC code, or the canonical `audit_event`. Also load `sql-audit-conventions`.
Authoritative source: `docs/engineering-standards.md` §4, §5. It wins for anything not covered here.

## Hard Rules

- Single source of truth: `proto/audit/v1/`. Events and config push are defined only there.
- `buf lint` and `buf breaking` MUST pass before merge.
- Go: generate with `buf` (`buf.gen.yaml`) into `control-plane`. Never hand-edit generated files.
- Rust: generate with `tonic-build` in `build.rs`, reading from `proto/`. No checked-in schema copy inside `agent/`.
- Enums (e.g. `category`, `engine`) are serialized as strings in API/JSON/storage, not numbers.
- Evolution is additive and backward-compatible only: add fields/messages/values. Never remove, renumber, retype, or reuse field numbers; mark retired ones `reserved`.
- A breaking change needs a new package version (`audit/v2`), never an edit to `v1`.
- A new engine MUST NOT need a contract change beyond additive enum/value support.
- Canonical `audit_event` fields use `snake_case`; `category` is `login|ddl|dml|permission|admin`; timestamps UTC. `database_name` null = server level. `received_at` is set by the control plane. Keep proto and SQL schema aligned.

## Execution Steps

1. Confirm the change is additive; otherwise stop and propose `audit/v2`.
2. Edit only `proto/audit/v1/`.
3. Run `buf lint` and `buf breaking`.
4. Regenerate Go via `buf`; confirm the Rust build regenerates via `build.rs`.
5. Update store schema/docs and tests in the same unit.

## References

- `docs/engineering-standards.md` — authoritative normativa.
