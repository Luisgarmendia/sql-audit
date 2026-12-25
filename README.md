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

## Brand

Application logo sources and generated icons (SVG, PNGs, ICO) live in `brand/`; regenerate them with `node brand/build-assets.mjs`.

## Build

| Target             | Action                                                       |
|--------------------|--------------------------------------------------------------|
| `make web-install` | install web UI dependencies (`cd web && npm install`)        |
| `make web-build`   | build the web UI into `control-plane/internal/api/static`    |
| `make build`       | `web-build` + `go build` + `cargo build`                     |
| `make lint`        | `buf lint`, `go vet`, `cargo clippy`                         |
| `make fmt`         | `gofmt`, `cargo fmt`, `buf format`                           |
| `make test`        | `go test` + `cargo test`                                     |
| `make host-installer` | build the Windows host installer into `dist/`              |
| `make release`     | host installer + `latest.json` (requires `VERSION=X.Y.Z`)    |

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

Or use `make desktop-build` / `make desktop-run`. Keys: `1`-`9` switch to the first nine
views in sidebar order (Panel, Audit log, Instances, Databases, Agents, Agent logs,
Alarms, Noise / Exclusions and Settings); Reports, Timeline and Integrity have no number
key and open from the sidebar. `j`/`k` or arrows move the selection, `Enter` toggles event
details or drills into the audit log from Instances/Databases, `Esc` clears filters, `r`
refreshes, `q` quits.

## Build the host installer

The host installer is a single `sqlaudit-platform-setup-<version>.exe`: the platform setup
stub with a deterministic ZIP payload appended, followed by a 16-byte trailer (payload
length as u64 little-endian + `SQLAUPT1`). The version comes from `VERSION` in the
`Makefile` (`VERSION ?= 0.1.54`).

```sh
make host-installer
```

This builds `controld.exe`, the desktop console, the TUI panel, the platform setup stub,
the agent setup stub and the agent release binary, then runs `packhost` to write:

- `dist/sqlaudit-platform-setup-<version>.exe` — the installer
- `dist/sqlaudit-platform-setup-<version>.exe.sha256` — `sha256sum`-compatible checksum
- `dist/sqlaudit-platform-setup-<version>.manifest.json` — name, version, payload entry
  hashes and installer SHA-256

The payload ZIP contains `controld.exe`, `sql-audit-desktop.exe`, `sqlaudit-tui.exe`,
`agent-bin/agent-bin.exe` and `agent-bin/sqlaudit-agent-setup.exe`. `sqlaudit-tui.exe` is
the keyboard-only terminal triage panel for the console API
([docs/operations/tui-panel.md](docs/operations/tui-panel.md)). It is installed in the install
directory next to `sql-audit-desktop.exe`, so a running `sqlaudit-tui.exe` can block uninstall
of that directory: close it first. `packhost` can also be run directly from
`control-plane/`:

```sh
cd control-plane
go run ./cmd/packhost -setup <stub.exe> -out <out.exe> [-version <v>] \
  [-controld <exe>] [-desktop <exe>] [-tui <exe>] [-agent <exe>] [-agent-setup <exe>] \
  [-manifest <file>]
```

To verify a built installer without installing anything, extract its payload (the
`SQLAUDIT_SETUP_NO_ELEVATE` variable also skips the elevation relaunch):

```sh
SQLAUDIT_SETUP_NO_ELEVATE=1 ./dist/sqlaudit-platform-setup-0.1.54.exe /extract=<dir>
```

See [docs/engineering-standards.md](docs/engineering-standards.md) and
[docs/architecture.md](docs/architecture.md).

## Checks

Three GitHub Actions workflows cover the repository; the details are in
[docs/operations/release.md](docs/operations/release.md#continuous-integration).

- `ci-linux` runs on every push to `main` and every pull request, and cancels the run it
  supersedes on the same workflow and branch.
- `agent-service` and the release dry run (`Release`) are opt-in on pull requests: a pull
  request push runs only `ci-linux`; to run the other two, add the label `ci-completo` to the
  pull request (any label other than it is ignored) or run them by hand on the branch
  (`gh workflow run agent-service.yml --ref <branch>`,
  `gh workflow run release.yml --ref <branch> -f dry_run=true`). Label runs are for the
  commit the label was added on: after a new push, remove and add the label again or run by
  hand.

Do not push a `v*` tag until the checks are green on the commit being released.

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for build,
test, lint and commit conventions, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

Report security issues privately rather than in public issues; see
[SECURITY.md](SECURITY.md) for supported versions and how to report a
vulnerability.

## License

SQL Audit Platform is licensed under the [MIT License](LICENSE).
