# Contributing

Thanks for your interest in SQL Audit Platform. This guide describes the
project's prerequisites, build and test commands, and contribution flow.

## Reporting issues

Use the GitHub issue tracker at
<https://github.com/Luisgarmendia/sql-audit/issues>. Before opening a new
issue, search existing issues to avoid duplicates. Include:

- What you expected to happen and what actually happened.
- Steps to reproduce the problem, with the exact commands or UI actions.
- The affected component (`agent`, `control-plane`, `web`, `desktop`, or
  `proto`), the version or commit, and your operating system.

Do not report security vulnerabilities in public issues; follow
[SECURITY.md](SECURITY.md) instead.

## Prerequisites

The Makefile uses the following tools directly:

- **Go** toolchain for `control-plane/`.
- **Rust** toolchain with Cargo for `agent/` and `desktop/`.
- **Node.js** and **npm** for `web/`.
- **buf** CLI for `make lint` and `make fmt`, which invoke `buf lint` and
  `buf format -w` in `proto/`.

No other tooling is required by the Makefile.

## Build, test, lint and format

Run the targets from the repository root. The Makefile is the source of truth
for these commands; the exact actions are:

| Target | Action |
|--------|--------|
| `make web-install` | `npm install` in `web/` |
| `make web-build` | `npm run build` in `web/` |
| `make build` | `make web-build`, then `go build ./...` in `control-plane/` with version ldflags, then `cargo build` in `agent/` (with `SQLAUDIT_VERSION`) |
| `make test` | `go test ./...` in `control-plane/`, then `cargo test --workspace` in `agent/` |
| `make lint` | `buf lint` in `proto/`, then `go vet ./...` in `control-plane/`, then `cargo clippy --workspace -- -D warnings` in `agent/` |
| `make fmt` | `gofmt -w .` in `control-plane/`, then `cargo fmt` in `agent/`, then `buf format -w` in `proto/` |
| `make desktop-build` | `cargo build` in `desktop/` |
| `make desktop-run` | `cargo run` in `desktop/` |
| `make host-installer` | build the Windows host installer into `dist/` |

`make lint` and `make fmt` require `buf`. The desktop crate in `desktop/` is
separate from the `agent/` Cargo workspace; it is built with
`make desktop-build`.

## Web UI

The web UI is a Svelte 5 + Vite single-page app in `web/`. Its production
bundle is generated into `control-plane/internal/api/static/` and embedded
into the Go binary with `go:embed`, so built assets are committed to the
repository. After changing anything under `web/`, run `make web-build` and
include the regenerated files in your change.

## Project layout and docs

Refer to the **Layout** section of [README.md](README.md) for the directory
overview. Design and conventions live in:

- [docs/architecture.md](docs/architecture.md) — system architecture and
  behavior of the control plane, authentication, backup, and certificates.
- [docs/engineering-standards.md](docs/engineering-standards.md) — coding,
  contract, storage, security, testing, and delivery standards.

New behavior should follow the existing conventions and include tests and
documentation updates in the same change.

## Commit messages

Use [Conventional Commits](https://www.conventionalcommits.org/) in English,
with an optional scope naming the affected area. Examples consistent with the
repository history:

```text
feat(desktop): revoke agent action, revoked badge and certificate panel in Instances and Agents
fix(ca): all-or-nothing agent file install, record certificate last with rollback
docs: record Svelte UI migration evidence
test(ingest): cover idempotent event redelivery
chore: bump host installer version to 0.1.13
```

## Pull requests

1. Create a feature branch from `main`; do not commit directly to `main`.
2. Keep changes focused and cohesive, around one work unit per pull request.
3. Include tests for behavior changes and update the relevant docs (including
   the web build output if you changed `web/`).
4. Make sure `make test`, `make lint`, `make fmt`, and `make build` pass as
   applicable to your change.
5. Open a pull request describing the problem, the change, and how you
   verified it.

By participating, you agree to follow the
[Code of Conduct](CODE_OF_CONDUCT.md). Do not include secrets or credentials
in commits, issues, or pull requests; report vulnerabilities privately as
described in [SECURITY.md](SECURITY.md).
