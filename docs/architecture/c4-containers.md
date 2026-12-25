---
title: Containers (C4 level 2)
owner: TBD
sources:
  - README.md
  - Makefile
  - proto/audit/v1/audit.proto
  - control-plane/go.mod
  - control-plane/cmd/**/*.go
  - control-plane/internal/**/*.go
  - agent/Cargo.toml
  - agent/crates/**/*.rs
  - desktop/Cargo.toml
  - desktop/src/**/*.rs
  - web/package.json
  - web/src/**
  - docs/images/c4-containers.svg
verified: db5df24
status: current
---

# Containers

The platform is one Go daemon (`controld`) with SQLite embedded in-process and the built
single-page app embedded in the binary, one Rust agent per database server, and two operator
front ends. The proto contract is the only shared code boundary between Rust and Go
(`docs/engineering-standards.md` §1 rule 6).

![Containers (C4 level 2)](../images/c4-containers.svg)

Figure — Containers (C4 level 2).

```mermaid
flowchart LR
    subgraph dbserver["Database server"]
        sql[["SQL Server audit files<br/>and sys catalogs"]]
        agent["agent-bin over agent-core<br/><i>Rust</i><br/>source -> buffer -> reporter"]
        buffer[("Disk buffer<br/>audit-buffer.dat")]
        sql -->|"read-only"| agent
        agent --> buffer
    end
    subgraph cphost["Control-plane host"]
        controld["controld<br/><i>Go daemon</i><br/>gRPC ingest, HTTP API, web UI,<br/>rules, factory, CA"]
        sqlite[("SQLite<br/>controld.db")]
        controld --> sqlite
    end
    subgraph ops["Operator clients"]
        spa["Web SPA<br/><i>Svelte 5 + Vite</i>"]
        console["Desktop console<br/><i>GPUI</i>"]
    end
    proto["Proto contract<br/>audit/v1"]
    installer["Host installer<br/>packhost + setup stubs"]
    agent -->|"gRPC + mTLS"| controld
    proto -.-> agent
    proto -.-> controld
    spa -->|"HTTP(S) /api"| controld
    console -->|"HTTP(S) /api"| controld
    installer -->|"installs and registers"| controld
```

| Container | Path | Technology | Responsibility | Talks to |
|---|---|---|---|---|
| `controld` daemon | `control-plane/` | Go 1.26 module `github.com/sqlaudit/control-plane` (`control-plane/go.mod`) | Long-running control plane: mTLS gRPC ingest, HTTP JSON API with the embedded SPA, alarm engine, retention, agent factory and internal CA | Agents (gRPC), browsers and desktop console (HTTP), SQLite (in-process), SMTP server, LDAP directory |
| Agent (`agent-bin` runtime over `agent-core`) | `agent/` | Rust 2021 Cargo workspace (`agent/Cargo.toml`) | Collects SQL Server audit events, buffers them on disk, reports them over gRPC, renews its certificate and reports inventory | SQL Server, local disk buffer, `controld` |
| Web SPA | `web/` | Svelte 5 + Vite (`web/package.json`) | Operator UI: audit log, overview, dashboard, alarms, instances, inventory and settings | `controld` `/api` |
| Desktop console | `desktop/` | Rust + GPUI, binary `sql-audit-desktop` (`desktop/Cargo.toml`) | Native operator console over the same API | `controld` `/api` |
| Proto contract | `proto/audit/v1/audit.proto` | Protocol Buffers proto3, buf | Canonical `AuditEvent`, config, inventory and the five `AuditService` RPCs shared by agent and control plane | Agent and `controld` |
| Host installer | `control-plane/cmd/packhost`, `control-plane/internal/packhost` | Go | Assembles the platform installer: `<setup stub><deterministic ZIP><u64 LE payload length><"SQLAUPT1">`, plus checksum and manifest | Filesystem |
| Setup stubs | `desktop/src/bin/platform_setup`, `desktop/src/bin/setup` | Rust + GPUI | Interactive or `/quiet` install, uninstall and extract for the platform and for an agent | Service manager, filesystem, `controld` CLI |
| Embedded SQLite database | `control-plane/internal/store` | SQLite via `modernc.org/sqlite` (`control-plane/go.mod`) | Durable events, instances, agents, alarm rules and incidents, exclusions, settings, sessions, issued certificates, inventory and followed tables (13 migrations) | `controld` only |

Notes:

- `controld` is the only process that opens the database: `store.Open(cfg.DBPath)` is called
  in `control-plane/cmd/controld/main.go` `run`.
- The SPA is not a separate service in production: `//go:embed static`
  (`control-plane/internal/api/handler.go:23`) serves the Vite output from
  `control-plane/internal/api/static`.
- The agent is the only component that talks to SQL Server; the control plane never connects
  to a database instance (`docs/engineering-standards.md` §1 rule 1, `agent-core` owns the
  `Source` trait in `agent/crates/agent-core/src/source.rs`).
- The setup stubs are built from the `desktop` crate (`desktop/Cargo.toml` declares the
  `sqlaudit-agent-setup` and `sqlaudit-platform-setup` binaries).

## Open questions

- `docs/engineering-standards.md` §6 describes an optional external PostgreSQL, but
  `control-plane/go.mod` has no PostgreSQL driver and `control-plane/internal/store/store.go`
  opens SQLite only. Whether PostgreSQL is still planned is TBD (owner: platform team).
- The web SPA build output is committed under `control-plane/internal/api/static` (per
  `README.md`); whether generated assets should stay in the repository is TBD.
- The desktop console and the SPA duplicate views (`desktop/src/app/`, `web/src/lib/`); their
  intended feature parity is not recorded anywhere in the repository.
