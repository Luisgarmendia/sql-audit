---
title: 0007 — Self-contained control plane with a GUI-independent core
owner: TBD
sources:
  - control-plane/cmd/controld/**
  - control-plane/internal/api/handler.go
  - control-plane/internal/factory/**
  - control-plane/internal/ca/**
  - desktop/src/main.rs
verified: da83a80
status: current
---

# 0007. Self-contained control plane with a GUI-independent core

- **Status:** accepted
- **Date:** TBD (not recorded in the source decision)
- **Deciders:** TBD
- **Affects:** access-control, instances-and-certificates, deployment

## Context

Operators install the platform like a normal application, sometimes on a Linux server with no GUI. Nothing external may be required to run it, and the core must not depend on the front end, or the headless mode would be a second implementation.

## Decision

From `odd/tasks/sql-audit-platform.md` (A7), verbatim:

> **A7.** The desktop app is the self-contained control plane: it embeds storage, ingest,
> rules engine, UI, the **agent factory**, and an **internal certificate authority (CA)**.
> No external service is required to run it. The control plane must run in **two modes**: as a
> desktop app, and as a **headless server daemon** installed from the terminal on a Linux
> server with no GUI (see S14 and Open decisions D1/D2). This requires the core logic to be
> GUI-independent; Wails is a front-end, not the core.

## Alternatives considered

None recorded in the source decision.

## Consequences

- **Good:** the core is GUI-independent. `controld` is documented as the "headless control-plane daemon (no GUI, ADR A7)" (`control-plane/cmd/controld/main.go:1`) and its `run` function composes storage, ingest, the HTTP API, the rules engine, the agent factory and the CA in one process.
- **Good:** the UI is embedded in the same binary: `//go:embed static` (`control-plane/internal/api/handler.go:23`) serves the Svelte build, and every route is declared with its access policy in `(*server).routes`.
- **Good:** it installs as a service, which covers the headless Linux mode: `controld install-service`, `uninstall-service`, `status` and `service` (`control-plane/cmd/controld/main.go`).
- **Observed:** the native console (`desktop/src/main.rs`) is an HTTP client of `controld` (`desktop/src/api.rs`, default `http://127.0.0.1:8080`), not an embedding shell. The installed product ships both (`control-plane/cmd/packhost`; `Makefile` target `host-installer`), so the "desktop app" is the service plus its front ends rather than one process.
- **Bad:** operators run two processes (service and console) instead of one embedding app; the web UI served by the daemon is the single front-end (D1 Option A, `odd/tasks/sql-audit-platform.md`, Open decisions D1; L12).
- **Follow-ups:** none recorded.
