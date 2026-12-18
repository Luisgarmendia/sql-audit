---
title: 0002 — Language split
owner: TBD
sources:
  - agent/Cargo.toml
  - control-plane/go.mod
  - desktop/Cargo.toml
  - web/package.json
  - Makefile
verified: da83a80
status: current
---

# 0002. Language split

- **Status:** superseded (in part) by D1 (web UI served by the headless core; no replacement ADR written)
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** every container (agent, control plane, operator front ends, installer)

## Context

The agent runs on every audited database server, where footprint, memory safety and one static binary per OS matter. The control plane needs mature SQL drivers, concurrency for ingestion and fast delivery. The original decision also fixed how both are packaged for the operator.

## Decision

From `odd/tasks/sql-audit-platform.md` (A2), verbatim:

> **A2.** Language split: agent = Rust (minimal footprint, memory safety, static binary per
> OS), central platform = Go (mature SQL drivers, concurrency for ingestion, fast delivery),
> packaged as a **cross-platform desktop app** built with **Wails** (Go backend + web UI,
> single native installer per OS). The desktop app runs on Linux/macOS/Windows.

## Alternatives considered

None recorded in the source decision. The later D1 resolution compares Option A (web UI served by the headless core) with Option B (separate Wails + web) and discards Option B (`odd/tasks/sql-audit-platform.md`, Open decisions D1; L12).

## Consequences

- **Good:** the language split holds in the tree: the agent is a Rust Cargo workspace (`agent/Cargo.toml`) and the control plane is the Go module `github.com/sqlaudit/control-plane` (`control-plane/go.mod`).
- **Contradiction:** the "cross-platform desktop app built with Wails" packaging does not hold. No Wails dependency exists in the build (`control-plane/go.mod`, `desktop/Cargo.toml`, `web/package.json`). The native console is Rust + GPUI (`desktop/Cargo.toml`, binary `sql-audit-desktop`; `desktop/src/main.rs`), the operator web UI is Svelte 5 + Vite (`web/package.json`) served by `controld` through `//go:embed static` (`control-plane/internal/api/handler.go:23`), and the installer is the Go `packhost` host installer (`Makefile` target `host-installer`). D1 resolved to Option A: web UI served by the headless core, with Wails an optional later wrapper (`odd/tasks/sql-audit-platform.md`, Open decisions D1; L12).
- **Bad:** the front-end decision lives only in the task log (D1), so this ADR cannot link to a numbered replacement.
- **Follow-ups:** write the front-end strategy as its own ADR so the superseded part points at a real NNNN.
