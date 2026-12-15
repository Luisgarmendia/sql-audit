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
web/              Svelte 5 + Vite web UI source
  src/            views, components and shared constants
desktop/          native GPUI desktop console (Rust crate sql-audit-desktop)
docs/             architecture and engineering standards
odd/              task and specification documents
Makefile
```

## Build

| Target             | Action                                                       |
|--------------------|--------------------------------------------------------------|
| `make web-install` | install web UI dependencies (`cd web && npm install`)        |
| `make web-build`   | build the web UI into `control-plane/internal/api/static`    |
| `make build`       | `web-build` + `go build` + `cargo build`                     |
| `make lint`        | `buf lint`, `go vet`, `cargo clippy`                         |
| `make fmt`         | `gofmt`, `cargo fmt`, `buf format`                           |
| `make test`        | `go test` + `cargo test`                                     |

## Web UI

The web UI is a Svelte 5 + Vite single-page app in `web/`. Its production bundle is
generated into `control-plane/internal/api/static/` and embedded into the Go binary with
`go:embed`, so `go build ./...` works without Node or npm installed. Built assets are kept
in the repository; run the web build after changing anything under `web/`.

```sh
cd web
npm install
npm run dev    # dev server, proxies /api to http://127.0.0.1:8080
npm run build  # writes index.html + assets/ into control-plane/internal/api/static/
```

Or use `make web-install` and `make web-build`. The UI has no external CDN or font
dependencies and works offline.

## Desktop app

The native GPUI console lives in `desktop/` (binary `sql-audit-desktop`). It reads the
control-plane API over loopback (default `http://127.0.0.1:8080`; override with `--api
target` or `SQLAUDIT_API`).

```sh
cd desktop
cargo build
cargo run                              # against http://127.0.0.1:8080
cargo run -- --api http://127.0.0.1:9000
```

Or use `make desktop-build` / `make desktop-run`. Keys: `1`-`4` switch views, `j`/`k` or
arrows move the selection, `Enter` toggles event details or drills into the audit log
from Instances/Databases, `Esc` clears filters, `r` refreshes, `q` quits.

See [docs/engineering-standards.md](docs/engineering-standards.md) and
[docs/architecture.md](docs/architecture.md).
