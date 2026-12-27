---
title: Local setup
owner: TBD
sources:
  - Makefile
  - README.md
  - CONTRIBUTING.md
  - control-plane/go.mod
  - control-plane/cmd/controld/main.go
  - control-plane/internal/config/config.go
  - control-plane/internal/svc/plan.go
  - web/package.json
  - web/vite.config.js
  - desktop/Cargo.toml
  - desktop/src/api.rs
  - desktop/src/app/server_settings.rs
  - desktop/src/bin/tui/profile.rs
  - agent/Cargo.toml
  - agent/crates/agent-bin/src/config.rs
  - control-plane/internal/api/backup_schedule.go
  - control-plane/cmd/controld/mfa_reset.go
verified: f37c951
status: current
---

# Local setup

From a fresh clone to a running control plane, web UI, desktop console and agent on one
machine. Every command below is a Makefile target, a README instruction or a command of a
package that ships in this repository. The configuration each program reads is documented
in [config.md](config.md); deployment on a real host is in
[deploy-and-rollback.md](deploy-and-rollback.md).

```mermaid
flowchart LR
    subgraph machine["Developer machine"]
        vite["Vite dev server<br/>web (npm run dev)"]
        desktop["sql-audit-desktop"]
        agent["agent-bin<br/>agent.conf"]
        controld["controld<br/>HTTP :8080 · gRPC :9443"]
        db[("controld.db<br/>SQLite")]
    end
    vite -->|"/api proxy"| controld
    desktop -->|"HTTP /api<br/>bearer token"| controld
    agent -->|"gRPC + mTLS"| controld
    controld --> db
```

## Prerequisites

The Makefile calls these tools directly (`CONTRIBUTING.md`, "Prerequisites"):

| Tool | Version in the repository | Used for |
|---|---|---|
| Go | `go 1.26.0` (`control-plane/go.mod`) | `controld`, `packhost` |
| Rust + Cargo | no toolchain file; edition 2021 (`agent/Cargo.toml` `[workspace.package]`, `desktop/Cargo.toml`) | agent and desktop console |
| Node.js + npm | no version pinned: `web/package.json` declares no `engines` | web UI |
| buf | no version pinned (`CONTRIBUTING.md`) | `make lint`, `make fmt` |

The repository has no `rust-toolchain.toml` or `.nvmrc`, so the Rust and Node versions are
whatever the developer installed; only the Go version is pinned, by `go.mod`.

## Make targets

Run them from the repository root (`Makefile`):

| Target | What it runs |
|---|---|
| `make web-install` | `cd web && npm install` |
| `make web-build` | `cd web && npm run build` |
| `make build` | `web-build`, then `go build` in `control-plane/` with the version ldflags, then `cargo build` in `agent/` with `SQLAUDIT_VERSION=$(VERSION)` |
| `make lint` | `buf lint` in `proto/`, `go vet ./...` in `control-plane/`, `cargo clippy --workspace -- -D warnings` in `agent/` |
| `make fmt` | `gofmt -w .` in `control-plane/`, `cargo fmt` in `agent/`, `buf format -w` in `proto/` |
| `make test` | `go test ./...` in `control-plane/`, `cargo test --workspace` in `agent/` |
| `make desktop-build` | `cd desktop && cargo build` |
| `make desktop-run` | `cd desktop && cargo run` |
| `make host-installer` | builds the Windows host installer into `dist/` (see [deploy-and-rollback.md](deploy-and-rollback.md)) |

`make build` depends on `web-build` (`Makefile` `build: web-build`), so the embedded web
bundle is regenerated first. It does not build the desktop crate; that is
`make desktop-build`.

## First build

```sh
make web-install
make build
make test
```

`make build` builds the Go module (`control-plane/`) and the agent workspace (`agent/`);
`make test` runs the Go tests and the agent workspace tests. `make lint` and `make fmt`
additionally need `buf`.

## Web UI

The Svelte 5 + Vite SPA lives in `web/` (`web/package.json`: `dev` is `vite`, `build` is
`vite build`).

```sh
cd web
npm run dev
```

The dev server proxies `/api` to `http://127.0.0.1:8080`
(`web/vite.config.js` `server.proxy["/api"]`, `changeOrigin: true`), so `controld` must be
listening on its default HTTP address while you use it.

The production bundle is written to `control-plane/internal/api/static`
(`web/vite.config.js` `build.outDir`) and embedded into the Go binary with `go:embed`
(`README.md`, "Web UI"). Rebuild it after any change under `web/`:

```sh
make web-build
```

## Running controld in the foreground

The daemon is the `main` package at `control-plane/cmd/controld/main.go`. Run it from the
Go module:

```sh
cd control-plane
go run ./cmd/controld \
  --data-dir ../controld-data \
  --db-path ../controld-data/controld.db \
  --http-addr 127.0.0.1:8080 \
  --grpc-addr 127.0.0.1:9443
```

Flags and defaults come from `control-plane/internal/config/config.go:Load` (flags win
over `CONTROLD_*` environment variables). The ones that matter locally:

| Flag | Default in a foreground run | Notes |
|---|---|---|
| `--data-dir` | `controld-data` | CA, server certificate/key, master key and `admin.token`; env `CONTROLD_DATA_DIR` |
| `--db-path` | `controld.db` (relative to the working directory) | env `CONTROLD_DB_PATH`; `controld service` instead defaults it to `<data-dir>/controld.db` |
| `--http-addr` | `127.0.0.1:8080` | web UI and JSON API; env `CONTROLD_HTTP_ADDR` |
| `--grpc-addr` | `127.0.0.1:9443` | agent-facing gRPC; env `CONTROLD_GRPC_ADDR` |
| `--admin-token-file` | `<data-dir>/admin.token` | env `CONTROLD_ADMIN_TOKEN_FILE`; `CONTROLD_ADMIN_TOKEN` overrides it |
| `--insecure` | off | development only: plaintext gRPC without mTLS or agent authentication |

Every other flag (`--http-tls-cert`, `--http-tls-key`, `--http-hosts`, `--tls-cert`,
`--tls-key`, `--tls-ca`, `--agent-binary-dir`, `--advertise-addr`, `--rules-interval`,
`--retention-days`, `--retention-interval`, the `--smtp-*` family) is listed with its
environment variable in [config.md](config.md).

For local HTTPS pass `--http-tls-cert` and `--http-tls-key` (PEM chain and key). `controld`
reloads the pair when the files change, without a restart, and keeps the previous working
certificate if a replacement is invalid or incomplete; startup still fails if the initial
pair is invalid. The same certificate can be inspected or replaced from Settings › General ›
**Certificado TLS** (web) or Settings › Servidor › **Certificado del portal** (desktop).

On first start the daemon creates the CA and the gRPC server certificate in the data
directory (`control-plane/cmd/controld/main.go:run`, `openCA`) and generates or loads the
admin bearer token (`config.AdminToken`). The web UI is served on `--http-addr`; the token
file is what the desktop console and API clients authenticate with.

`--insecure` only relaxes the server: the agent always requires an `https://` control-plane
address and never speaks plaintext
(`agent/crates/agent-bin/src/config.rs:Config::build`,
`agent/crates/agent-core/src/client.rs`), so an agent still needs mTLS.

The data directory holds the database, CA private key, master key and admin token. For
installer-managed direct HTTPS it also holds `portal-tls.crt` (public chain in PEM) and
`portal-tls.key` (private key restricted to the current user, Administrators and SYSTEM on
Windows); replacing those files renews the served certificate through hot reload without
reinstalling. The data directory is not in `.gitignore`; keep it out of commits or point
`--data-dir` outside the repository.

Scheduled backups read `CONTROLD_BACKUP_PASSPHRASE` from the environment and write to the
destination configured in the console (web Settings → Backups / desktop Ajustes → Copia de
seguridad); see [back up and restore](runbooks/backup-and-restore.md).

Directory users can enroll TOTP MFA from Ajustes › Seguridad › MFA (the login then asks for a
6-digit code or a recovery code, else the API answers `401 mfa_required` / `mfa_invalid`).
If a local user loses the authenticator device and has no recovery code left, reset the
enrollment locally against the daemon database (no master key needed):

```sh
cd control-plane
go run ./cmd/controld mfa-reset --username <user> --data-dir ../controld-data
```

The command prints `MFA reset for <user>` (or `(no enrollment found)`) and the next login is
password-only again; see [Error surfaces](errors.md).

## Desktop console

```sh
make desktop-build
make desktop-run
```

or directly (`README.md`, "Desktop app"):

```sh
cd desktop
cargo build
cargo run
cargo run -- --api http://127.0.0.1:9000
```

The crate declares three binaries (`desktop/Cargo.toml`): `sql-audit-desktop`,
`sqlaudit-agent-setup` and `sqlaudit-platform-setup`; `sql-audit-desktop` is the console.

The Windows platform installer defaults to the `full` role, registering a plain-HTTP service
on `127.0.0.1:8080` (`HTTP_ADDR`, see [deploy-and-rollback.md](deploy-and-rollback.md)) and
writing the effective URL to `%APPDATA%\SQL Audit Platform\api-base.txt` and
`server.conf`. The desktop console reads those files when no `--api` flag or `SQLAUDIT_API`
environment value is given, so an installed console reaches the installed service without
extra flags. For direct HTTPS the installer stages the certificate and key at
`<data-dir>\portal-tls.crt` and `<data-dir>\portal-tls.key` (restricted key ACL) and passes
those paths to `controld install-service`; renewal is done by replacing those files or from
the certificate panels/API without reinstalling, and existing external `--http-tls-cert`/
`--http-tls-key` paths keep hot reloading. The `server` and `client` roles serve remote
deployments; see [Remote deployment](remote-deployment.md).

In the wizard, the platform time zone is chosen from a dropdown of 419 IANA zones plus
**Mantener la actual** / **Keep current** (no free-text editing; `/quiet`
`PLATFORM_TIMEZONE` is unchanged), the certificate/key/CA fields offer an **Examinar…** /
**Browse…** file-picker button while still accepting a typed or pasted path, and every
editable text/file field label and the time zone have an **i** info tooltip. Entering an
`https://` `PUBLIC_URL` or a TLS pair switches an untouched default bind to `0.0.0.0:443`
(port 443 implicit in `https://`; custom ports remain allowed and are never overwritten).
Full and Server roles also choose a portal publication mode: **Solo local** (loopback HTTP,
default), **Directo** (`controld` HTTPS with a PEM certificate/key) or **IIS** (HTTPS reverse
proxy with the certificate managed by IIS/the Windows certificate store and `controld` on
loopback HTTP); IIS requires IIS, URL Rewrite, ARR and a certificate in `LocalMachine\My`
already installed on the server. See
[Publish the portal through IIS](remote-deployment.md#publish-the-portal-through-iis-proxy-mode).

Settings (`desktop/src/api.rs`):

| Setting | Default | Meaning |
|---|---|---|
| `--api <url>` / `--api=<url>` | `https://127.0.0.1:8080` (`DEFAULT_API_BASE`) | API base URL, trailing `/` trimmed; precedence `--api` > `SQLAUDIT_API` > `server.conf` > installer `api-base.txt` > default (`resolve_api_base_with_sources`) |
| `SQLAUDIT_API` | unset | same setting when no `--api` is given; wins over `server.conf` and the installer file |
| `server.conf` | `%APPDATA%\SQL Audit Platform\server.conf` on Windows; `$XDG_CONFIG_HOME/sql-audit/server.conf` (fallback `$HOME/.config/sql-audit/server.conf`) on Unix | saved connection with `url=` and optional `ca_cert=`; written by Settings › Servidor or the `full`/`client` installer; a missing or invalid URL falls through |
| installer `api-base.txt` | `%APPDATA%\SQL Audit Platform\api-base.txt` on Windows; `$XDG_CONFIG_HOME/sql-audit/api-base.txt` (fallback `$HOME/.config/sql-audit/api-base.txt`) on Unix | API base URL written by the platform installer; missing, empty, unreadable or non-`http(s)://` values are ignored |
| `--token`, `SQLAUDIT_TOKEN`, `--token-file`, `SQLAUDIT_TOKEN_FILE` | explicit sources first; local token files (`controld-data/admin.token` and platform paths) only when the resolved API base is loopback | admin bearer token (`resolve_token_for_connection`); remote hosts require an explicit token source or LDAP/AD login |
| `--ca-cert`, `SQLAUDIT_CA_CERT` | unset | extra CA bundle for an HTTPS API whose certificate is not system-trusted; falls back to `server.conf:ca_cert` (`resolve_ca_cert_with_config`) |

Settings › Servidor shows the effective URL/source and CA, edits the URL and CA path, probes
the connection, validates before saving `server.conf` (copying the CA to `server-ca.pem`) and
offers to restart the console to apply the saved configuration. It also includes the
**Certificado del portal** section for inspecting and updating the portal TLS certificate.

Feature parity between the web and desktop consoles covers, among others,
maintenance windows in Alarms, scheduled reports in Reports, scheduled backups in
Settings → Backups (`Ajustes → Copia de seguridad`), signed evidence
download from the audit log and incident detail, and Integrity as a dedicated
view. The desktop console also has the Ctrl/Cmd+K command palette, downloads the
manual agent bundle beside the installer, and opens the local log folder or file
from Ajustes (**Abrir carpeta de logs** / **Abrir el log**), a local-only
capability with no browser equivalent.

## Agent configuration for local use

The agent reads `agent.conf`, a `KEY=VALUE` file
(`agent/crates/agent-bin/src/config.rs:parse_conf`). Precedence is flags >
`SQLAUDIT_<KEY>` environment > `agent.conf` > defaults (`config.rs`, module documentation).

A minimal local file:

```ini
# Local control plane (gRPC listener of a foreground controld).
CONTROLD_ADDR=https://127.0.0.1:9443
INSTANCE_ID=mock-instance

TLS_CERT=client.crt
TLS_KEY=client.key
TLS_CA=ca.crt

BUFFER_PATH=audit-buffer.dat
BUFFER_MAX_MB=64
SOURCE=mock
POLL_SECONDS=5
START_FROM=now
```

- `CONTROLD_ADDR` must start with `https://` (`Config::build`); the agent's own default is
  `https://127.0.0.1:50051` (`DEFAULT_CONTROLD_ADDR`), which does not match the daemon's
  default gRPC port `9443`, so set it explicitly.
- Relative paths from the config file resolve against the file's directory
  (`Layers::path`); flag and environment paths are used as given.
- `client.crt`, `client.key` and `ca.crt` are issued by the control plane: the agent bundle
  or installer embeds them, or `controld issue-agent --instance-id <id> --out <dir>` writes
  them for an instance that already exists in the daemon database
  (`control-plane/cmd/controld/main.go:issueAgent`; see
  [deployment.md](../architecture/deployment.md), "Agent deployment").

For a SQL Server source add `SOURCE=sqlserver`, `AUDIT_PATH`, and the `SQL_*` settings
(`SQL_HOST`, `SQL_PORT`, `SQL_AUTH`, `SQL_USER`, `SQL_PASSWORD`, `SQL_TRUST_CERT`);
`SQL_AUTH=windows` works only on Windows. The full key list is in
[config.md](config.md).

Check and run the agent in the foreground (`agent/crates/agent-bin/src/main.rs`, `HELP`):

```sh
agent-bin --config agent.conf --check
agent-bin --config agent.conf
```

`--check` diagnoses SQL Server, the audit path and the control-plane endpoint and exits;
`--peek <n>` prints the next `n` mapped events read-only.

## Common problems

| Symptom | Cause and fix |
|---|---|
| `/api` requests from `npm run dev` fail to connect | `controld` is not listening on `127.0.0.1:8080`; the Vite proxy target is fixed in `web/vite.config.js` |
| Web changes do not appear in the served UI | the Go binary embeds the last built bundle; run `make web-build` |
| `refusing to serve the admin API in plaintext on a non-loopback address; configure --http-tls-cert/--http-tls-key or bind to loopback` | `config.ValidateHTTPConfig` rejects a non-loopback `--http-addr` without TLS; bind to loopback or pass both TLS files |
| `controld address must start with https:// (mTLS is mandatory)` | `CONTROLD_ADDR` is not an `https://` URL (`agent/crates/agent-bin/src/config.rs:Config::build`) |
| `SQL_AUTH=windows is only supported on Windows; use SQL_AUTH=sql with SQL_USER and SQL_PASSWORD` | Windows authentication was selected on a non-Windows host (`config.rs:build_sql`) |
| Desktop shows `No autorizado — define SQLAUDIT_TOKEN o apunta --token-file a controld-data/admin.token` | no token was found (`desktop/src/api.rs:UNAUTHORIZED_MESSAGE`); pass `--token`/`--token-file`, or for a remote server sign in with LDAP/AD or use a scoped API token (local `admin.token` paths are only read for a loopback API base) |
| `Plaintext http:// is not allowed for remote host <host>` or `refusing to send the bearer token over plaintext http:// to non-loopback host <host>` | the desktop, TUI or installer rejected an `http://` URL for a non-loopback host; use `https://` or a loopback address (`validate_api_base`, `validate_server_url`, `token_transport_check`) |

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- No Rust or Node.js version is pinned in the repository; the supported versions are
  TBD (owner: SQL Audit Platform maintainers).
- The local agent bootstrap (which instance record and certificate a developer should use
  on a single machine) is not documented; TBD (owner: agent maintainers).
