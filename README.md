# SQL Audit Platform

Centralized SQL auditing: a lightweight Rust agent on each database server ships audit
events over gRPC + mTLS to a Go control plane that stores them, exposes global /
per-instance / per-database views and raises alarms on incident recurrence. v1 targets SQL Server.

## Layout

```
agent/            Rust Cargo workspace (agent-core lib, agent-bin binary)
control-plane/    Go module github.com/sqlaudit/control-plane
  cmd/controld/   daemon entrypoint
  internal/       ingest, store, rules, factory, api
proto/            buf module; gRPC/event contract (audit/v1)
docs/             architecture and engineering standards
odd/              task and specification documents
Makefile
```

## Build

| Target      | Action                                   |
|-------------|------------------------------------------|
| `make build`| `go build` + `cargo build`               |
| `make lint` | `buf lint`, `go vet`, `cargo clippy`     |
| `make fmt`  | `gofmt`, `cargo fmt`, `buf format`       |
| `make test` | `go test` + `cargo test`                 |

See [docs/engineering-standards.md](docs/engineering-standards.md) and
[docs/architecture.md](docs/architecture.md).
