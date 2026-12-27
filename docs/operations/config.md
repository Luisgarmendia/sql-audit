---
title: Configuration
owner: TBD
sources:
  - control-plane/internal/config/config.go
  - control-plane/internal/config/admintoken.go
  - control-plane/internal/config/masterkey.go
  - control-plane/internal/svc/plan.go
  - control-plane/internal/api/backup_schedule.go
  - control-plane/internal/store/backup_schedule.go
  - control-plane/cmd/controld/backup_scheduler.go
  - control-plane/cmd/controld/mfa_reset.go
  - agent/crates/agent-bin/src/config.rs
  - desktop/src/api.rs
  - desktop/src/app/server_settings.rs
  - desktop/src/bin/tui/profile.rs
  - web/vite.config.js
verified: f37c951
status: current
---

# Configuration

Every configuration input of the platform, grouped by the program that reads it. Each row
names the code that reads the setting (`path:symbol`) and the default that code applies.
Names are reproduced exactly as the code declares them.

Precedence differs per program:

- `controld`: command-line flags win over the environment
  (`control-plane/internal/config/config.go:Load`, which parses "args ... over the
  environment (flags win)").
- `agent-bin`: flags > `SQLAUDIT_*` environment > `agent.conf` > defaults
  (`agent/crates/agent-bin/src/config.rs`, module documentation).
- desktop console: `--api` flag > `SQLAUDIT_API` environment > saved
  `server.conf` > installer config file (`api-base.txt`) > built-in default
  `https://127.0.0.1:8080` (`desktop/src/api.rs:resolve_api_base`); CA bundle
  `--ca-cert` > `SQLAUDIT_CA_CERT` > `server.conf:ca_cert`.
- terminal console (`sqlaudit-tui`): `--url` > `SQLAUDIT_URL` > profile
  `url` > installer `api-base.txt` > desktop `server.conf` `url`; CA
  `--ca-cert` > `SQLAUDIT_CA_CERT` > profile `ca` > `server.conf:ca_cert`.

## controld

The daemon flags are defined in `control-plane/internal/config/config.go:load`. Every flag
except `--insecure` has an environment counterpart `CONTROLD_<NAME>`; a non-empty environment
value becomes the flag's default, so an explicit flag always wins.

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `--grpc-addr` / `CONTROLD_GRPC_ADDR` | `127.0.0.1:9443` | gRPC listen address for agent traffic | `control-plane/internal/config/config.go:load` |
| `--http-addr` / `CONTROLD_HTTP_ADDR` | `127.0.0.1:8080` | read API and web UI listen address; a non-loopback address requires `--http-tls-cert`/`--http-tls-key` | `control-plane/internal/config/config.go:load` |
| `--http-tls-cert` / `CONTROLD_HTTP_TLS_CERT` | unset | PEM certificate chain for HTTPS on the HTTP API; requires `--http-tls-key`, loaded at startup (invalid fails startup) and reloaded live when the file changes | `control-plane/internal/config/config.go:load`; `control-plane/internal/api/portal_tls.go:NewPortalTLS` |
| `--http-tls-key` / `CONTROLD_HTTP_TLS_KEY` | unset | PEM private key for HTTPS on the HTTP API; requires `--http-tls-cert`, reloaded together with the certificate without a restart | `control-plane/internal/config/config.go:load`; `control-plane/internal/api/portal_tls.go:NewPortalTLS` |
| `--http-hosts` / `CONTROLD_HTTP_HOSTS` | unset | comma-separated additional `Host` header names/IPs allowed for the HTTP API; loopback hosts are always allowed | `control-plane/internal/config/config.go:load` |
| `--db-path` / `CONTROLD_DB_PATH` | `controld.db`; for `controld service`: `<data-dir>/controld.db` when unset | embedded database file | `control-plane/internal/config/config.go:load` |
| `--data-dir` / `CONTROLD_DATA_DIR` | `controld-data`; for `controld service`: the platform service data directory | directory for the CA, certificates and key file | `control-plane/internal/config/config.go:load` |
| `--tls-cert` / `CONTROLD_TLS_CERT` | `<data-dir>/server.crt` | server certificate for agent-facing mTLS | `control-plane/internal/config/config.go:load` |
| `--tls-key` / `CONTROLD_TLS_KEY` | `<data-dir>/server.key` | server private key | `control-plane/internal/config/config.go:load` |
| `--tls-ca` / `CONTROLD_TLS_CA` | `<data-dir>/ca.crt` | CA bundle agent certificates must chain to | `control-plane/internal/config/config.go:load` |
| `--agent-binary-dir` / `CONTROLD_AGENT_BINARY_DIR` | `<data-dir>/agent-bin` | prebuilt agent binaries (`agent-bin.exe`, `agent-bin`) and the Windows setup stub `sqlaudit-agent-setup.exe` | `control-plane/internal/config/config.go:load` |
| `--advertise-addr` / `CONTROLD_ADVERTISE_ADDR` | derived from `--grpc-addr` | `https://host:port` endpoint agents dial; the host part becomes the machine hostname when the listener binds all interfaces | `control-plane/internal/config/config.go:load`, `control-plane/internal/config/config.go:DeriveAdvertiseAddr` |
| `--admin-token-file` / `CONTROLD_ADMIN_TOKEN_FILE` | `<data-dir>/admin.token` | file holding the HTTP API admin bearer token | `control-plane/internal/config/config.go:load` |
| `--rules-interval` / `CONTROLD_RULES_INTERVAL` | `30s` | how often the alarm engine evaluates rules | `control-plane/internal/config/config.go:load` |
| `--retention-days` / `CONTROLD_RETENTION_DAYS` | `90` | delete audit events older than this many days; `0` keeps them forever | `control-plane/internal/config/config.go:load` |
| `--retention-interval` / `CONTROLD_RETENTION_INTERVAL` | `1h` | how often retention deletes old events | `control-plane/internal/config/config.go:load` |
| `--smtp-host` / `CONTROLD_SMTP_HOST` | unset | SMTP host used to seed the stored SMTP settings on first run; afterwards they are edited in the UI | `control-plane/internal/config/config.go:load` |
| `--smtp-port` / `CONTROLD_SMTP_PORT` | `0`, becomes `587` when any SMTP setting is provided | SMTP server port | `control-plane/internal/config/config.go:load` |
| `--smtp-user` / `CONTROLD_SMTP_USER` | unset | SMTP username | `control-plane/internal/config/config.go:load` |
| `--smtp-password` / `CONTROLD_SMTP_PASSWORD` | unset | SMTP password; never logged | `control-plane/internal/config/config.go:load` |
| `--smtp-from` / `CONTROLD_SMTP_FROM` | `--smtp-user` when SMTP is configured | SMTP from address | `control-plane/internal/config/config.go:load` |
| `--smtp-tls` / `CONTROLD_SMTP_TLS` | `starttls` when SMTP is configured | SMTP TLS mode: `starttls`, `tls` or `none` | `control-plane/internal/config/config.go:load` |
| `--public-url` / `CONTROLD_PUBLIC_URL` | unset | public base URL of the web console (`http` or `https`, trailing `/` removed); when set, new-incident notifications include a link `<url>/?view=alarms&incident=<id>`; when unset no link is emitted | `control-plane/internal/config/config.go:load`, `control-plane/internal/config/config.go:NormalizePublicURL`, `control-plane/internal/rules/engine.go:incidentURL` |
| `--insecure` | `false` | DEVELOPMENT ONLY: plaintext gRPC without mTLS or agent authentication; there is no environment counterpart | `control-plane/internal/config/config.go:load` |

The HTTP TLS pair is served through a live holder (`api.PortalTLS`). It polls the configured
files every 15 seconds in the background and checks them from TLS handshakes at most once
per second (modification time and size), swapping only a complete matching pair that parses;
a partial or invalid replacement keeps the previous certificate and logs an error without
key material. The same holder is updated immediately when an administrator replaces the
pair with `PUT /api/settings/tls` or the web/desktop certificate panels. The Windows
installer stages direct HTTPS installs at the managed paths `<data-dir>/portal-tls.crt` and
`<data-dir>/portal-tls.key` (key ACL restricted to the current user, Administrators and
SYSTEM) and passes those paths to `install-service`; see
[Remote deployment](remote-deployment.md#renew-the-portal-tls-certificate-direct-mode).

Settings read outside the flag set:

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `CONTROLD_MASTER_KEY` | unset; a key is generated into the data directory | base64 32-byte master key that protects the CA private key and stored secrets; on Windows the generated key is stored DPAPI-protected as `master.key.dpapi`, elsewhere as `master.key` | `control-plane/internal/config/masterkey.go:MasterKey` |
| `CONTROLD_ADMIN_TOKEN` | unset; the token file is read, or a new 32-byte token is generated and written | admin bearer token for the HTTP API, at least 32 characters; overrides `--admin-token-file` | `control-plane/internal/config/admintoken.go:AdminToken` |
| `CONTROLD_BACKUP_PASSPHRASE` | unset | passphrase (12 to 1024 characters) used to encrypt scheduled and run-now backups; read from the environment only and never stored, returned by the API or logged; a missing or blank value makes `POST /api/backups/run` answer 400 `backup passphrase is not configured` and a scheduled run record that error | `control-plane/internal/api/backup_schedule.go:backupPassphraseConfigured`, `RunBackup`; `control-plane/cmd/controld/backup_scheduler.go:backupScheduler.passphrase` |

### Scheduled backup settings

Stored in the `settings` table by `control-plane/internal/store/backup_schedule.go` (edited with
`PUT /api/backup-schedule`; defaults applied on load). The passphrase is not stored here; it
comes only from `CONTROLD_BACKUP_PASSPHRASE`.

| Key | Shape | Meaning |
|---|---|---|
| `backup.schedule` | JSON | `enabled` (bool, default `false`), `cadence` (`daily` or `weekly`, default `daily`), `weekday` (`0`=Sunday..`6`=Saturday; required for `weekly`, `null` for `daily`), `time_of_day` (`HH:MM`, default `00:00`), `destination` (absolute path of an existing writable directory; required), `retention_count` (1..50, default `7`) |
| `backup.state` | JSON | Last run outcome: `last_run_at` (UTC RFC 3339), `last_status` (`ok` or `error`), `last_error` (up to 500 characters), `last_file` (last successful file name, kept on failure). Written by scheduled and run-now backups; preflight rejections (no destination/passphrase) and an already-running backup leave it unchanged |

`time_of_day` and `weekday` use the platform time zone (`platform.timezone` setting, default
`America/Tegucigalpa`).

Data directory defaults, used by `controld service` and the service commands
(`control-plane/internal/svc/plan.go:DefaultDataDir`):

| Platform | Data directory |
|---|---|
| Windows | `C:\ProgramData\SQL Audit Platform\platform` (`control-plane/internal/svc/plan.go:WindowsDefaultDataDir`) |
| Linux | `/var/lib/sql-audit-platform/platform` (`control-plane/internal/svc/plan.go:UnixDefaultDataDir`) |

`controld install-service` has its own flag set (`--install-dir`, `--data-dir`,
`--http-addr`, `--http-tls-cert`, `--http-tls-key`, `--http-hosts`, `--grpc-addr`,
`--agent-binary-dir`, `--advertise-addr`) whose defaults are `127.0.0.1:8080` for HTTP and
`0.0.0.0:9443` for gRPC (`control-plane/internal/svc/plan.go:resolveInstallOptions`,
`control-plane/internal/svc/plan.go:DefaultHTTPAddr`,
`control-plane/internal/svc/plan.go:DefaultGRPCAddr`). The Windows setup wizard uses the
same HTTP and gRPC defaults; when an `https://` `PUBLIC_URL` or a TLS certificate/key is
entered it switches an untouched `127.0.0.1:8080` bind to `0.0.0.0:443` (custom binds are
never overwritten and `/quiet` defaults are unchanged).

### Validation

`control-plane/internal/config/config.go:load` rejects a configuration instead of starting
with it:

- empty `--grpc-addr` or `--http-addr`;
- only one of `--http-tls-cert`/`--http-tls-key`, or a plaintext HTTP API on a non-loopback
  address (`control-plane/internal/config/config.go:ValidateHTTPConfig`);
- an unparsable `--http-hosts` entry; entries are trimmed, lowercased, stripped of an
  optional port and deduplicated (`control-plane/internal/config/config.go:ParseHTTPHosts`);
- non-positive rules or retention intervals, negative retention days;
- an SMTP port outside 1-65535 or a TLS mode other than `starttls`, `tls`, `none`;
- a `--public-url` that is not an `http`/`https` URL with a host
  (`control-plane/internal/config/config.go:NormalizePublicURL`);
- an `--advertise-addr` that is not an `https://host:port` URL
  (`control-plane/internal/config/config.go:ValidateAdvertiseAddr`).

### `controld mfa-reset` flags

Local recovery subcommand (`control-plane/cmd/controld/mfa_reset.go:mfaResetCommand`) that
deletes a directory user's TOTP MFA enrollment so the account can log in with its password
again. It has its own flag set and does not load the daemon configuration; it needs no
master key and never creates a missing database.

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `--username` / `-username` | unset (required) | directory username whose enrollment is deleted; trimmed and lowercased (`auth.MFAIdentity`) | `control-plane/cmd/controld/mfa_reset.go:mfaResetCommand` |
| `--data-dir` / `CONTROLD_DATA_DIR` | `CONTROLD_DATA_DIR` or the platform service data directory (`svc.DefaultDataDir`) | data directory used to build the default database path | same |
| `--db-path` / `CONTROLD_DB_PATH` | `<data-dir>/controld.db` | daemon database file, opened with `store.OpenExisting` | same |

### Alarm notification payloads

Notifications for a newly opened incident include the incident id on every channel
(`control-plane/internal/rules/notify.go`): email subject suffix `#<id>`, email `Incident:` body
line, Slack text, and the `incident_id` log attribute. The webhook JSON body keeps `rule`,
`group_key`, `event_count`, `opened_at` and gains `incident_id` (always) and `incident_url`
(only when `--public-url` is set). With `--public-url` set, email adds a `Link:` line, Slack
appends the URL and the log gains `incident_url`.

Email notifications are `multipart/alternative`: a plain-text part (the fallback) and an HTML
part with inline styles only. The HTML card carries a severity stripe and badge (critical
`#b42318`, warning `#b54708`, recovered `#067647`, info `#175cd3`), the rule name or
`Salud de la auditoría · <instance>` as title, a facts table (instance, group/principal,
events, opened/reported, state, threshold/window), the health reasons and, when a public URL is
set, an "Abrir en la consola" button. Subjects name the severity: incidents
`[SQL Audit] CRÍTICO · <rule> · <group> #<id>`, audit health
`[SQL Audit] ADVERTENCIA · <instance>` (or `RECUPERADO`/`CRÍTICO`/`INFO`). Every interpolated
value is HTML-escaped and subjects and addresses are stripped of CR/LF.

Times in message texts (email `Opened at`, `Abierto` and `Reportado`, the Slack summary and
the Teams `Time` fact) use the platform time zone
(`GET/PUT /api/settings/timezone`, default `America/Tegucigalpa`) and name it:
`2026-03-01 06:00:00 America/Tegucigalpa (UTC-06:00)`. The webhook `opened_at` and the
`opened_at` log attribute stay UTC RFC 3339.

Audit health notifications (`GET/PUT /api/settings/health`) go through the notification channels
(`docs/features/notification-channels/README.md`) and the same SMTP settings; with `--public-url`
set their link is `<url>/?view=agents`. They add `subject` and `lines` to the webhook body (instead
of the incident fields) and send the text as the Slack message / email body.

## agent-bin

The agent reads `agent.conf`, a `KEY=VALUE` file parsed by
`agent/crates/agent-bin/src/config.rs:parse_conf` (`#` comments, blank lines ignored,
optional surrounding double quotes). Every key can be overridden by
`SQLAUDIT_<KEY>` or by its flag; the flag and key lists are
`agent/crates/agent-bin/src/config.rs:FLAGS` and
`agent/crates/agent-bin/src/config.rs:FILE_KEYS`.

Config file location (`agent/crates/agent-bin/src/config.rs:load`): `--config`, else
`SQLAUDIT_CONFIG`, else `agent.conf` next to the executable when that file exists.

| Setting (agent.conf key) | Default | Meaning | Read at |
|---|---|---|---|
| `CONTROLD_ADDR` | `https://127.0.0.1:50051` | controld gRPC address; must start with `https://` (mTLS is mandatory) | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `INSTANCE_ID` | `mock-instance` | instance identity reported to controld; must not be blank | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `TLS_CERT` | `client.crt` | client certificate issued by controld | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `TLS_KEY` | `client.key` | client private key | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `TLS_CA` | `ca.crt` | CA certificate that the server certificate chains to | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `TLS_DOMAIN` | unset | name checked against the server certificate SAN; the controld host when unset | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `BUFFER_PATH` | `audit-buffer.dat` | on-disk buffer of unreported events | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `BUFFER_MAX_MB` | `64` MiB (`BUFFER_MAX_BYTES` default `64 * 1024 * 1024`) | buffer size cap in MiB; the flag/env-only `BUFFER_MAX_BYTES` sets it in bytes and wins | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `SOURCE` | `mock` | audit source: `mock` or `sqlserver` | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `SQL_HOST` | `localhost` | SQL Server host, or `HOST\INSTANCE` for a named instance (then `SQL_PORT` is required: the SQL Browser is not used and the agent connects to `HOST:<SQL_PORT>`) | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `SQL_PORT` | `1433` | SQL Server port; must not be 0; mandatory (no default) when `SQL_HOST` is `HOST\INSTANCE` | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `SQL_AUTH` | `windows` | SQL authentication: `windows` (Windows only) or `sql` | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `SQL_USER` | unset | SQL login; required with `SQL_AUTH=sql` | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `SQL_PASSWORD_ENC` | unset | SQL password encrypted at rest: `v1:<base64 nonce\|\|ciphertext>` (AES-256-GCM, AAD = `INSTANCE_ID`), decrypted at load with the host key file `agent.key.secret` next to `agent.conf`; wins over a plain `SQL_PASSWORD` in the file | `agent/crates/agent-bin/src/config.rs:Layers::sql_password` |
| `SQL_PASSWORD` | unset | plain SQL password; required with `SQL_AUTH=sql` unless `SQL_PASSWORD_ENC` is set. Still read for compatibility, but install and the console replace it by `SQL_PASSWORD_ENC` | `agent/crates/agent-bin/src/config.rs:Layers::sql_password` |
| `SQL_TRUST_CERT` | `false` | trust the SQL Server certificate without verifying it (`true`/`false`) | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `AUDIT_PATH` | unset | `sys.fn_get_audit_file` file pattern, e.g. `C:\SQLAudit\*.sqlaudit` or, for SQL Server on Linux, `/var/opt/mssql/audit/*.sqlaudit` (see [SQL Server on Linux](sql-server-on-linux.md)); required for `SOURCE=sqlserver` | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `POLL_SECONDS` | `5` | seconds between source polls; must be greater than zero | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `START_FROM` | `now` | where to start reading: `now` or `beginning` | `agent/crates/agent-bin/src/config.rs:Config::build` |
| `CATEGORIES` | empty (all categories) | comma-separated `login`, `ddl`, `dml`, `permission`, `admin`; an explicit empty flag value clears a file value | `agent/crates/agent-bin/src/config.rs:parse_categories` |

### SQL password at rest

`SQL_PASSWORD_ENC=v1:<base64>` holds the SQL password encrypted with AES-256-GCM (`ring`) on Windows and Linux. The key is 32 random bytes in `agent.key.secret`, next to `agent.conf`; it is created once (exclusive create, never overwritten, safe under concurrent creation) the first time a plain password is converted. The `INSTANCE_ID` is the authenticated data, so a value copied to another instance's config does not decrypt. Flags and env (`SQLAUDIT_SQL_PASSWORD`) still win over the file and need no key.

- Linux: key file mode `0600`, owned by the user the service runs as. The agent refuses a key with group/other permission bits or another owner (root may read any) and says to run `chmod 600` / `chown`.
- Windows: the installer gives the key file its own ACL (SYSTEM and Administrators only, inheritance removed) via `icacls`. A hand-made config outside the install directory must be restricted the same way.
- The password and the key are never logged or printed; `Debug` output and errors redact them. A wrong key, a changed `INSTANCE_ID` or a damaged value fails the load with `cannot decrypt the value ...`.
- Rotation: delete `agent.key.secret` and the `SQL_PASSWORD_ENC` line, then put the password again as plain `SQL_PASSWORD=` (or enter it in the console); the next conversion creates a new key and writes a new `SQL_PASSWORD_ENC`. Back up the key with the config: without it the password must be re-entered.
- Conversion: `secret::rewrite_conf_file` replaces the plain line by `SQL_PASSWORD_ENC`, leaves exactly one `SQL_PASSWORD_ENC` line (older ones and duplicate plain lines are dropped) and keeps every other line. Wiring it into install and the console is tracked in `odd/tasks/linux-and-console.md` (L3b, L4); until then a plain `SQL_PASSWORD` keeps working.

Keys that exist only as flag/environment overrides, never in the file
(`agent/crates/agent-bin/src/config.rs:EXTRA_KEYS`):

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `--config` / `SQLAUDIT_CONFIG` | `agent.conf` next to the executable when present | config file path | `agent/crates/agent-bin/src/config.rs:load` |
| `--sql-conn` / `SQLAUDIT_SQL_CONN` | unset | full SQL Server connection string; wins over the `SQL_*` direct settings | `agent/crates/agent-bin/src/config.rs:build_sql` |
| `--buffer-max-bytes` / `SQLAUDIT_BUFFER_MAX_BYTES` | `67108864` | buffer size cap in bytes; wins over `BUFFER_MAX_MB` | `agent/crates/agent-bin/src/config.rs:Config::build` |

Path-valued settings (`BUFFER_PATH`, `TLS_CERT`, `TLS_KEY`, `TLS_CA`) from the config file
or from a default resolve against the config file's directory; flag and environment values
are used as given (`agent/crates/agent-bin/src/config.rs:Layers::path`). An empty
environment or file value counts as unset and falls through to the next layer
(`agent/crates/agent-bin/src/config.rs:Layers::get`).

Invocation-only flags, not configuration: `--check` (diagnose and exit), `--peek <n>`
(print the next `n` mapped events read-only), `--version`, `-h`/`--help`, and the
subcommands `service`, `install`, `uninstall`, `status`
(`agent/crates/agent-bin/src/main.rs:main`).

## Desktop console

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `--api <url>` / `--api=<url>` | `https://127.0.0.1:8080` (`desktop/src/api.rs:DEFAULT_API_BASE`) | control-plane API base URL; trailing `/` characters are trimmed; wins over `server.conf` and the installer file | `desktop/src/api.rs:resolve_api_base_with_sources` |
| `SQLAUDIT_API` | unset | same setting when no `--api` flag is given; blank values are ignored; wins over `server.conf` and the installer file | `desktop/src/api.rs:resolve_api_base_with_sources` |
| user `server.conf` | unset | saved connection (`url=` and optional `ca_cert=`), written by Settings › Servidor or the `full`/`client` installer; a URL that fails validation is ignored and falls through to the installer file | `desktop/src/api.rs:parse_server_config`, `read_server_config`, `server_config_path_for` |
| installer `api-base.txt` | unset | control-plane API base URL written by the platform installer; read only when it starts with `http://` or `https://` after trimming, otherwise ignored | `desktop/src/api.rs:read_api_base_config` |
| `--ca-cert <path>` / `SQLAUDIT_CA_CERT` | unset | extra CA bundle for an HTTPS API whose certificate is not system-trusted; wins over `server.conf:ca_cert` | `desktop/src/api.rs:resolve_ca_cert_with_config` |
| `--token`, `SQLAUDIT_TOKEN`, `--token-file`, `SQLAUDIT_TOKEN_FILE` | explicit sources only when the API base is remote; local token files only when loopback | admin bearer token; explicit sources win, then `controld-data/admin.token` and the platform install paths are searched only when the resolved API base is loopback; remote hosts require an explicit token source or LDAP/AD login | `desktop/src/api.rs:resolve_token_for_connection` |

The user connection file is `%APPDATA%\SQL Audit Platform\server.conf` on Windows and
`$XDG_CONFIG_HOME/sql-audit/server.conf` (falling back to
`$HOME/.config/sql-audit/server.conf`) on Unix (`desktop/src/api.rs:server_config_path_for`).
It is plain `key=value` text; blank lines and `#` comments are ignored, unknown keys ignored and
the last value of a key wins:

```ini
url=https://cp.example
ca_cert=server-ca.pem
```

HTTPS uses port 443 implicitly; a custom port is written explicitly in the URL.

`ca_cert` may be relative to the directory holding `server.conf` or absolute; the Settings
screen imports the chosen CA file into that directory as `server-ca.pem` and writes
`ca_cert=server-ca.pem`, removing the imported copy when the CA is cleared. URL validation
accepts only `http`/`https` and rejects plaintext `http://` for non-loopback hosts; loopback
`http://` works with the plaintext-token warning.

The installer config file is `%APPDATA%\SQL Audit Platform\api-base.txt` on Windows and
`$XDG_CONFIG_HOME/sql-audit/api-base.txt` (falling back to
`$HOME/.config/sql-audit/api-base.txt`) on Unix (`desktop/src/api.rs:api_base_config_path_for`).

Settings › Servidor shows the effective URL, its source and the effective CA, and offers
Probar conexión, Guardar and a Reiniciar consola action after saving; it also includes the
**Certificado del portal** / **Portal TLS certificate** section that shows the active portal
certificate and updates it from local PEM paths; see
[Remote deployment](remote-deployment.md).

The terminal console `sqlaudit-tui` is configured separately (`--url`,
`--token-file`, `--ca-cert`, `--insecure`, `SQLAUDIT_URL`, `SQLAUDIT_TOKEN_FILE`,
`SQLAUDIT_CA_CERT` and the `tui.conf` profile). Its URL precedence is `--url` >
`SQLAUDIT_URL` > profile `url` > installer `api-base.txt` > desktop `server.conf`, and its CA
precedence is `--ca-cert` > `SQLAUDIT_CA_CERT` > profile `ca=` > `server.conf:ca_cert`: see
[TUI panel](tui-panel.md).

## Platform setup installer

The Windows platform setup wizard reads the same portal and client fields described in
[deploy-and-rollback.md](deploy-and-rollback.md) and [remote-deployment.md](remote-deployment.md).

Full and Server roles choose a portal publication mode (`plan.rs:PortalMode`): `local`
(default; `controld` loopback HTTP), `direct` (`controld` HTTPS with the staged PEM
certificate/key) or `iis` (IIS owns HTTPS with its own certificate and reverse-proxies to
loopback `controld`). Client ignores the mode.

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `PORTAL_MODE` | `local` (or `direct` derived when `HTTP_TLS_CERT`/`HTTP_TLS_KEY` or an `https://` `PUBLIC_URL` is set without an explicit mode) | Publication mode: `local`, `direct` or `iis`; case-insensitive aliases `solo-local`, `solo local`, `solo_local`, `local-only`; `directo`, `direct-tls`, `direct_tls`; `iis-proxy`, `iis_proxy`, `iis-proxy-https`. Unknown values fail argument parsing; explicit `local` rejects TLS paths, `direct` requires the TLS pair, `iis` rejects TLS cert/key paths | `desktop/src/bin/platform_setup/plan.rs:PortalMode::parse`; `args.rs`; `quiet` KEY=VALUE overrides |
| `IIS_SITE_NAME` | `SQL Audit Platform` | IIS site created/updated in `iis` mode; app pool is `<IIS_SITE_NAME> Pool`. Must be at most 64 characters without control chars or `\ / : * ? " < > \|`; an existing site/pool not owned by the installer is refused | `desktop/src/bin/platform_setup/plan.rs`; `iis.rs` |
| `IIS_CERT_THUMBPRINT` | unset | Optional SHA-1 (40 hex) or SHA-256 (64 hex) thumbprint of a certificate in `LocalMachine\My` with private key (spaces and `:` accepted). In `iis` mode, when unset, the certificate of an existing IIS HTTPS binding for the public host/port is reused; it is validated for existence, private key, validity, `serverAuth` EKU (if present) and SAN/CN host match. The certificate is never imported or copied | `desktop/src/bin/platform_setup/plan.rs:validate_thumbprint`; `iis.rs:preflight_iis`, `validate_cert_probe` |
| `PUBLIC_URL` | empty (required with `https://` in `iis`; required for non-loopback binds in Local/Direct) | Public portal URL; in `full` written to `server.conf` and `api-base.txt`; port 443 implicit, explicit custom ports supported | `plan.rs:InstallConfig::portal_url`, `iis_public_endpoint` |
| `HTTP_ADDR` | `127.0.0.1:8080` | Portal bind address passed to `install-service --http-addr`; in `iis` mode must be loopback with an explicit port (`127.0.0.1:<port>`) and is the backend target of the IIS rewrite rule; in Direct a non-loopback bind requires TLS and `https://` `PUBLIC_URL` | `plan.rs:validate`, `install_service_args` |
| `HTTP_HOSTS` (`HTTP_TLS_HOSTS`) | unset | Additional allowed `Host` names passed as `--http-hosts`; the non-loopback `PUBLIC_URL` host (including the IIS public host) is appended automatically | `plan.rs:effective_http_hosts` |
| `HTTP_TLS_CERT` / `HTTP_TLS_KEY` | unset | Direct mode only: PEM certificate chain (or DER converted to PEM) and PEM key staged at `<DATA_DIR>\portal-tls.crt`/`.key` (key ACL restricted) and passed to `install-service`; rejected in `iis` mode | `plan.rs`; `core.rs:prepare_http_tls_config` |
| `CLIENT_CA_CERT` | unset | Readable CA bundle for the local `full` client (`server-ca.pem`/`server.conf`); still accepted in `iis` mode with `/quiet`; `server` validates only | `plan.rs`; `core.rs` |
| `PLATFORM_TIMEZONE` | unset | Optional IANA time zone applied best-effort after service start | `plan.rs:validate_iana_timezone` |

In the wizard:

- Full and Server show the **Modo de publicación** / **Publication mode** selector with
  **Solo local**, **Directo (controld HTTPS)** and **IIS (proxy inverso HTTPS)**. Selecting
  IIS clears and hides the Direct TLS certificate/key block, restores the loopback default
  bind when it was still a default, and shows `IIS_SITE_NAME` and `IIS_CERT_THUMBPRINT` with
  info tooltips. In IIS mode the wizard does not show `CLIENT_CA_CERT`; use `/quiet` for that
  local-desktop trust option.
- The platform time zone (Full and Server roles) is selected from a dropdown of 419 IANA
  zones plus **Mantener la actual** / **Keep current**; it cannot be typed. Unattended
  `/quiet` mode is unchanged: `PLATFORM_TIMEZONE=...` is still accepted and validated with
  `validate_iana_timezone` (`desktop/src/bin/platform_setup/plan.rs`), with blank leaving the
  stored default.
- The file fields (`CA_CERT`, `HTTP_TLS_CERT`, `HTTP_TLS_KEY`, `CLIENT_CA_CERT`) offer an
  **Examinar…** / **Browse…** button that opens the native Windows file picker filtered to
  PEM/CRT/CER/KEY; outside Windows it reports that the picker is only available on Windows.
  Cancelling leaves the current value, and typed or pasted paths remain accepted.
- Every editable text/file field label and the time zone label show an **i** icon whose
  tooltip explains the expected value, in Spanish and English.
- Entering an `https://` `PUBLIC_URL` or a TLS certificate/key switches an untouched default
  `HTTP_ADDR` from `127.0.0.1:8080` to `0.0.0.0:443` (except in IIS mode); a custom bind is
  never overwritten and the portal firewall rule uses the resulting port. `/quiet` defaults
  stay unchanged.
- Direct HTTPS installs stage the certificate chain (DER converted to PEM) and private key at
  `<DATA_DIR>\portal-tls.crt` and `<DATA_DIR>\portal-tls.key`; the key gets a restricted ACL
  (current user, Administrators, SYSTEM) and a copy/ACL failure rolls the staged files back
  and fails the install. `install-service` receives those managed paths. Replacing the files
  or updating through the consoles/API renews the served certificate without reinstalling.
- IIS mode runs its preflight at install start (before stopping services, copying files or
  changing configuration) and fails with no changes if `appcmd.exe`, W3SVC, URL Rewrite, ARR
  or the certificate checks fail. Provisioning creates the owned app pool/site (`*:443:<host>`
  HTTPS binding with SNI and certificate in `LocalMachine\My`), rewrites all paths to the
  loopback `HTTP_ADDR`, sets ARR `preserveHostHeader=true`/`responseBufferLimit=0`, opens the
  public HTTPS firewall port, creates `<DATA_DIR>\iis-site`, and records ownership/prior ARR
  state in `<INSTALL_DIR>\install-state.txt`. The installer does not install IIS/URL Rewrite/
  ARR or import certificates or private keys; see
  [Remote deployment](remote-deployment.md#publish-the-portal-through-iis-proxy-mode).

## Web UI

The Svelte SPA in `web/` is served as static files by controld; during development the Vite
dev server proxies its `/api` requests to controld. Only the Vite configuration has
settings:

| Setting | Default | Meaning | Read at |
|---|---|---|---|
| `server.proxy["/api"]` | `target: http://127.0.0.1:8080`, `changeOrigin: true` | forwards `/api` requests from the dev server to controld | `web/vite.config.js` |
| `build.outDir` | `../control-plane/internal/api/static` | where the production bundle is written, so `go:embed` picks it up | `web/vite.config.js` |

The web sources read no build-time environment variables (`VITE_*` or
`import.meta.env` do not appear under `web/src/`).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Whether the web UI is ever served in production through the Vite dev server, and
  therefore through its `/api` proxy, instead of the embedded static bundle:
  TBD (owner: web UI maintainers).
- The `controld` gRPC default differs by entrypoint: `127.0.0.1:9443` for the daemon
  (`control-plane/internal/config/config.go:load`) and `0.0.0.0:9443` for
  `install-service` (`control-plane/internal/svc/plan.go:DefaultGRPCAddr`). Which one is
  the supported deployment default: TBD (owner: platform maintainers).
