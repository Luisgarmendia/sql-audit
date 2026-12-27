---
title: Remote deployment
owner: TBD
sources:
  - desktop/src/bin/platform_setup/**
  - desktop/src/api.rs
  - desktop/src/main.rs
  - desktop/src/app/server_settings.rs
  - desktop/src/bin/tui/profile.rs
  - control-plane/internal/config/config.go
  - control-plane/internal/svc/plan.go
  - control-plane/internal/factory/prepare.go
  - control-plane/cmd/controld/main.go
verified: f37c951
status: current
---

# Remote deployment

End-to-end runbook for running the Windows control plane on a server and using the
desktop console and TUI from a workstation, plus installing agents on database servers.
It uses the modular Windows installer roles (`full`, `server`, `client`) and the saved
desktop server configuration (`server.conf`). The local single-machine setup is covered in
[Local setup](local-setup.md); the command-line flags and defaults are in
[Configuration](config.md).

```mermaid
flowchart LR
    subgraph server["Windows control-plane server"]
        setup["sqlaudit-platform-setup /role=server<br/>or /role=full"]
        svc["SqlAuditPlatformControl<br/>HTTPS :443 · gRPC mTLS :9443"]
        data[("DATA_DIR<br/>controld.db, CA, admin.token, portal-tls.*")]
        setup --> svc
        svc --> data
    end
    subgraph dbs["Database servers"]
        agent["sqlaudit-agent"]
    end
    subgraph ws["Operator workstation"]
        client["sqlaudit-platform-setup /role=client<br/>desktop + TUI"]
        conf["server.conf + server-ca.pem"]
        client --> conf
    end
    agent -->|"gRPC mTLS :9443"| svc
    conf -->|"HTTPS /api"| svc
```

## Roles

One installer package serves all three roles, chosen in the wizard or with `/role=`, and
recorded in `install-role.txt` under the install directory.

| Role | Installs | Does not install |
|---|---|---|
| `full` (default) | `controld` service, agent factory, desktop console, TUI, Start Menu shortcuts, TUI command on `PATH`, user `admin.token`, `api-base.txt` and `server.conf` | — |
| `server` | `controld` service and agent factory in the data directory; admin token stays in `<DATA_DIR>\admin.token` | desktop/TUI binaries, shortcuts, `PATH` entry, `%APPDATA%` token, `api-base.txt` and `server.conf` |
| `client` | desktop console, TUI, Start Menu shortcuts, TUI command on `PATH`, `server.conf` and `api-base.txt` from `SERVER_URL` | service, data directory, agent factory, local `admin.token` requirement |

Existing installations record `full` when no role file exists. An upgrade without an
explicit role keeps the recorded role; changing the role of an existing installation is
rejected and requires uninstalling first.

## Before you start

On the control-plane server:

- Pick the public DNS name for the portal, for example `audit.example.com`. HTTPS uses port
  443 by default, implicit in `https://audit.example.com`; custom ports remain supported when
  entered explicitly. Remote clients require `https://`; plain `http://` is accepted only
  for loopback.
- Obtain the portal TLS certificate chain (PEM with the leaf first and intermediates, or a
  single DER certificate, `.cer`/`.crt`) and the private key in PEM. PKCS#12/PFX bundles are
  rejected; export the certificate and key as PEM first.
- If the portal certificate is issued by a private CA, keep the CA certificate bundle to
  install on client workstations.
- Choose the HTTP listen address. Use `0.0.0.0:443` to accept connections on all interfaces;
  a non-loopback address requires `HTTP_TLS_CERT` and `HTTP_TLS_KEY` plus an `https://`
  `PUBLIC_URL`. In the wizard, entering an `https://` `PUBLIC_URL` or a TLS certificate/key
  switches an untouched default `127.0.0.1:8080` bind to `0.0.0.0:443`; a custom address you
  entered is never overwritten. The `/quiet` defaults are unchanged.
- Keep TCP 9443 reachable from database servers for agent mTLS; the default `GRPC_ADDR` is
  `0.0.0.0:9443`. Set `ADVERTISE_ADDR=https://<host>:9443` to the hostname agents dial
  (default derived from the machine hostname). The control-plane gRPC certificate is
  renewed internally and its SANs are `localhost`, `127.0.0.1`, `::1`, the machine
  hostname and the non-wildcard host of `GRPC_ADDR`; use a name covered by those SANs
  (normally the machine hostname), because agents verify `TLS_DOMAIN` against it.
- Plan the optional allowed host list (`HTTP_HOSTS`) if clients reach the portal through
  names other than `PUBLIC_URL`; the non-loopback `PUBLIC_URL` host is added automatically.
- The installer opens Windows Firewall ports only when elevated and only for a
  non-loopback HTTP bind (portal rule, on the port of `HTTP_ADDR`, 443 with the default HTTPS
  bind) and through `controld install-service` (gRPC rule). Review the log if the rule cannot
  be created.

## Install the server (`server` or `full`)

For a headless server choose `server`. Choose `full` when the same machine also runs the
desktop console and TUI and should get a ready local client configuration. Both roles take
the same portal fields.

Wizard: run `sqlaudit-platform-setup-<version>.exe`, select **Servidor** or **Completo**,
fill the portal fields and continue. In these roles the platform time zone is chosen from a
dropdown (419 IANA zones plus **Mantener la actual** / **Keep current**), the TLS and CA
fields have **Examinar…** / **Browse…** file-picker buttons (typed or pasted paths still
work), and every editable text/file field and the time zone have an **i** info tooltip
describing it.

Unattended example for a server:

```powershell
.\sqlaudit-platform-setup-<version>.exe /quiet /role=server `
  PUBLIC_URL=https://audit.example.com `
  HTTP_ADDR=0.0.0.0:443 `
  HTTP_TLS_CERT=C:\certs\portal-chain.pem `
  HTTP_TLS_KEY=C:\certs\portal.key `
  HTTP_HOSTS=audit.example.com `
  CLIENT_CA_CERT=C:\certs\corp-ca.pem `
  PLATFORM_TIMEZONE=America/Tegucigalpa `
  ADVERTISE_ADDR=https://sql-audit-01.corp.local:9443
```

Unattended example for a full install on the server host:

```powershell
.\sqlaudit-platform-setup-<version>.exe /quiet /role=full `
  PUBLIC_URL=https://audit.example.com `
  HTTP_ADDR=0.0.0.0:443 `
  HTTP_TLS_CERT=C:\certs\portal-chain.pem `
  HTTP_TLS_KEY=C:\certs\portal.key `
  CLIENT_CA_CERT=C:\certs\corp-ca.pem
```

HTTPS on port 443 is the default and the examples omit the port because it is implicit in
`https://`. Custom ports remain supported: enter the port explicitly in both `PUBLIC_URL`
and `HTTP_ADDR` (for example `PUBLIC_URL=https://audit.example.com:<port>` and
`HTTP_ADDR=0.0.0.0:<port>`); the installer never overwrites a custom bind. In `/quiet` mode
the `InstallConfig` defaults and explicit `KEY=VALUE` overrides are unchanged.

`/server`, `/client` and `ROLE=full|server|client` are equivalent role spellings. Quiet
keys are parsed from `KEY=VALUE` arguments.

### Portal fields (Full and Server)

| Key | Default | Meaning |
|---|---|---|
| `PUBLIC_URL` | derived from `HTTP_ADDR` | Public console URL, for example `https://audit.example.com` (port 443 implicit; custom ports are written explicitly). In `full` it is written to the local client configuration (`server.conf`, `api-base.txt`); in both roles it is printed as the console URL. Required and `https://` when `HTTP_ADDR` is non-loopback. It is not passed to `controld`; incident notification links use `controld`'s own `--public-url`/`CONTROLD_PUBLIC_URL` separately. |
| `HTTP_ADDR` | `127.0.0.1:8080` | HTTP portal bind address, passed to `controld install-service --http-addr`. A non-loopback bind requires TLS and an `https://` `PUBLIC_URL`. In the wizard, an `https://` `PUBLIC_URL` or a TLS certificate/key switches an untouched default `127.0.0.1:8080` to `0.0.0.0:443` (the auto-switch is one-way and never overwrites a custom bind); `/quiet` keeps the `127.0.0.1:8080` default. |
| `HTTP_HOSTS` (`HTTP_TLS_HOSTS`) | unset | Comma-separated additional `Host` header names or IPs allowed by controld, passed as `--http-hosts`; the non-loopback `PUBLIC_URL` host is appended automatically. |
| `HTTP_TLS_CERT` | unset | Portal certificate chain (PEM, or a single DER certificate converted to PEM), staged at the managed path `<DATA_DIR>\portal-tls.crt` and passed to `controld install-service --http-tls-cert`. Must be given together with `HTTP_TLS_KEY`. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `HTTP_TLS_KEY` | unset | Portal private key in PEM, staged at the managed path `<DATA_DIR>\portal-tls.key` with a restricted ACL (current user, Administrators, SYSTEM) and passed to `--http-tls-key`. PKCS#12/PFX is rejected with guidance to export PEM. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `CLIENT_CA_CERT` | unset | Optional CA bundle path for the local client. In `full` it is copied to `%APPDATA%\SQL Audit Platform\server-ca.pem` and written as `ca_cert=server-ca.pem` in `server.conf`. In `server` it is only validated as readable; it is not copied and does not configure `controld` trust. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `PLATFORM_TIMEZONE` | unset | Optional IANA time zone applied best-effort after the service starts through `PUT /api/settings/timezone` using `<DATA_DIR>\admin.token` (skipped with a warning if the token is missing or the update fails); blank leaves the stored default. In the wizard it is picked from a dropdown of 419 IANA zones plus **Mantener la actual** / **Keep current** (no free-text editing); in `/quiet` `PLATFORM_TIMEZONE` is unchanged and validated by the same IANA name check. |
| `GRPC_ADDR` / `ADVERTISE_ADDR` | `0.0.0.0:9443` / hostname | Agent gRPC listener and advertised `https://host:port` endpoint baked into generated agent installers. |
| `INSTALL_DIR` / `DATA_DIR` | `C:\Program Files\SQL Audit Platform\platform` / `C:\ProgramData\SQL Audit Platform\platform` | Installation and data directories; `/installdir=` and `/datadir=` win over the keys. |

Validation rejects before anything is installed: `PUBLIC_URL` https without a TLS pair, a
TLS pair with only one of certificate or key, a non-loopback `HTTP_ADDR` without
TLS/`https://` `PUBLIC_URL`, an unreadable certificate/CA, a non-PEM key, an invalid host
entry or an invalid time zone name. `.p12`/`.pfx` files are rejected with the message
`PKCS#12 bundles are not supported; export the certificate and key as PEM`.

What the `server` role does:

1. Extracts the payload and copies `controld.exe` plus the agent factory binaries into
   `<DATA_DIR>\agent-bin`.
2. For direct HTTPS (`HTTP_TLS_CERT`/`HTTP_TLS_KEY`), validates the pair, converts a DER
   certificate to PEM, and stages the files at `<DATA_DIR>\portal-tls.crt` and
   `<DATA_DIR>\portal-tls.key`. The key file gets the restricted ACL (current user,
   Administrators and SYSTEM); a write or ACL failure rolls back the staged files and
   fails the install. Repeated installs and upgrades are safe. It then runs
   `controld.exe install-service` with the resolved paths, the managed
   `--http-tls-cert`/`--http-tls-key` paths, `--http-hosts` and, when set,
   `--advertise-addr`.
3. Adds the Windows Firewall portal rule for the port of a non-loopback `HTTP_ADDR` (best
   effort, logged as a warning on failure; 443 with the default HTTPS bind) and tries to
   apply `PLATFORM_TIMEZONE`.
4. Copies the setup executable for uninstall, registers the Add/Remove Programs entry and
   records the role. The admin token remains `<DATA_DIR>\admin.token`; `%APPDATA%` is not
   modified and no desktop/TUI files, shortcuts or `PATH` entry are created.

The `full` role also copies `controld.exe`, the desktop console and TUI, installs the
service, copies `admin.token` to `%APPDATA%\SQL Audit Platform\admin.token`, writes
`server.conf` and `api-base.txt` with the effective portal URL (and `ca_cert=server-ca.pem`
when `CLIENT_CA_CERT` is present), and creates the Start Menu shortcuts and TUI command.

Logs: `%TEMP%\sqlaudit-platform-setup.log`; for `server` and `full` the log is also copied
to `<DATA_DIR>\logs\platform-setup.log`.

## Renew the portal TLS certificate (direct mode)

In direct mode `controld` terminates HTTPS itself and can renew the portal certificate
without reinstalling or restarting the service. If TLS is terminated by IIS or another
reverse proxy, `GET /api/settings/tls` reports `managed: false` and the certificate is
renewed there instead; IIS support is not included in this release.

- **Managed files.** New or upgraded direct HTTPS installs use
  `<DATA_DIR>\portal-tls.crt` (public chain, PEM) and `<DATA_DIR>\portal-tls.key` (private
  key, restricted to the current user, Administrators and SYSTEM), passed to
  `controld install-service` as `--http-tls-cert`/`--http-tls-key`. Existing direct installs
  that pass other `--http-tls-cert`/`--http-tls-key` paths keep using those paths; renewal
  and hot reload work there too.
- **Hot reload.** `controld` watches the configured certificate and key files with a
  15-second background poll and a throttled file check during TLS handshakes (at most once
  per second), comparing modification time and size. A valid matching pair replaces the
  served certificate live through `tls.Config.GetCertificate`. A partial, invalid or
  mismatched replacement is ignored: the previous working certificate stays served and the
  service logs an error with the file paths and no key material. Startup still fails if the
  initially configured pair is invalid.
- **API or console update.** Sign in as an administrator and use the web console
  **Ajustes › General › Certificado TLS** (Settings › General › Portal TLS certificate) or
  the desktop console **Ajustes › Servidor › Certificado del portal** (Settings › Servidor ›
  Portal TLS certificate). The panel shows subject, issuer, SANs, validity, days remaining
  with an expiry warning, a host-mismatch warning when applicable, and the SHA-256
  fingerprint, and lets you paste/load (web) or point to local PEM files (desktop) and
  submit **Actualizar certificado** / **Update certificate**. The same operation is
  `PUT /api/settings/tls` (`{"cert_pem":"...","key_pem":"..."}`; admin only, JSON
  body at most 256 KiB). It validates the pair and host, atomically replaces the configured
  files with rollback, and updates the served certificate immediately. The key travels once
  over the current HTTPS connection, is never logged or returned, and is cleared from the
  console after a successful update. See [HTTP API](../api/http.md) for the full contract
  and [Error surfaces](errors.md) for exact error messages.
- **External ACME renewal.** Point win-acme, Let's Encrypt/certbot or your ACME automation
  at the configured paths (`<DATA_DIR>\portal-tls.crt` and `<DATA_DIR>\portal-tls.key` for
  managed installs, or the custom paths given to `controld install-service`) so it writes
  the renewed full chain and matching private key. The service picks up the new pair
  without a restart, within the 15-second poll or on the next TLS handshake. If the tool
  writes a partial or invalid pair, the previous certificate keeps serving while the error
  is logged; the next valid write is picked up.
- **Fallback if the certificate is already expired.** If clients reject the expired
  certificate, the API and consoles may be unreachable. On the server, replace the managed
  files (or the configured custom paths) with a valid matching pair; keep the key ACL on
  Windows (`portal-tls.key`/the custom key file) and let hot reload pick it up, then verify
  with `GET /api/settings/tls`. No service restart is needed for a valid pair. If you do
  restart the service, place valid files first: startup fails on an invalid pair.

## Agents on database servers

Agents are installed per SQL Server instance from the running control plane:

1. Sign in to the web console at `PUBLIC_URL` (or the desktop console) as an administrator.
2. Register the instance under Instances and download the generated Windows or Linux agent
   installer (or the manual bundle).
3. Run the agent installer on the database server. Its generated `agent.conf` carries
   `CONTROLD_ADDR` from the control plane's advertised address (`ADVERTISE_ADDR`), the
   host-derived `TLS_DOMAIN`, the client certificate/key and the internal CA.

Requirements on the path between agent and server: DNS resolves the advertised hostname to
the server, TCP 9443 is open (the installer adds the gRPC firewall rule), and the hostname
matches the control-plane gRPC certificate SANs. If you change `ADVERTISE_ADDR`, update the
service/install and generate fresh agent installers so existing agents do not point at the
old endpoint.

## Install client workstations (`client`)

Run the same installer on each operator workstation with the `client` role. It installs the
desktop console, TUI and shortcuts, does not create a service or data directory, and does
not need or copy an admin token.

```powershell
.\sqlaudit-platform-setup-<version>.exe /quiet /role=client `
  SERVER_URL=https://audit.example.com `
  CA_CERT=C:\certs\corp-ca.pem
```

- `SERVER_URL` is required. It must be `https://` for remote hosts; `http://` is accepted
  only for loopback (`127.0.0.1`, `::1`, `localhost`).
- `CA_CERT` is optional. Any readable CA bundle is copied to
  `%APPDATA%\SQL Audit Platform\server-ca.pem` (PEM kept, DER converted to PEM) and written
  as `ca_cert=server-ca.pem`; reinstalling without `CA_CERT` removes the stale copy.
- The installer writes `%APPDATA%\SQL Audit Platform\server.conf` (`url=` plus optional
  `ca_cert=`) and keeps `api-base.txt` for compatibility. The desktop and TUI read both.

The installer log stays in `%TEMP%\sqlaudit-platform-setup.log` because a client install has
no data directory.

## Desktop console and TUI on the workstation

The desktop console resolves its connection in this order:

- URL: `--api` > `SQLAUDIT_API` > `server.conf` (validated; invalid values ignored) >
  installer `api-base.txt` > built-in `https://127.0.0.1:8080`.
- CA: `--ca-cert` > `SQLAUDIT_CA_CERT` > `server.conf` `ca_cert` (relative paths resolve
  from the directory holding `server.conf`) > none.

`server.conf` lives in `%APPDATA%\SQL Audit Platform\server.conf` on Windows and
`$XDG_CONFIG_HOME/sql-audit/server.conf` (fallback `~/.config/sql-audit/server.conf`) on
Unix. It is `key=value` text with `url=` and optional `ca_cert=`; comments and blank lines
are ignored, unknown keys ignored and the last value wins.

Local admin token safety: the default `admin.token` search paths (the same config directory,
`ProgramData`, `/var/lib/sql-audit-platform`, `controld-data`) are read only when the
resolved API base is loopback. For a remote host the desktop uses `--token`,
`SQLAUDIT_TOKEN`, `--token-file`, `SQLAUDIT_TOKEN_FILE`, a directory (LDAP/AD) login with
optional MFA, or a scoped API token—never a copied local admin token. Sending a bearer token
over plaintext `http://` to a non-loopback host is refused; loopback plaintext is accepted
with one warning per run.

From the desktop console use **Ajustes › Servidor** (Settings › Server):

- The section shows the effective API URL, its source (`--api`, `SQLAUDIT_API`,
  `server.conf`, installer `api-base.txt` or default) and the effective CA.
- Edit the server URL and optional CA PEM path, then **Probar conexión** to probe
  `GET /api/overview` with the candidate URL/CA (2xx, 401 and 403 prove reachability and
  TLS; the success line shows status and server version when available). Validation, TLS
  and connection failures are shown in the section.
- **Guardar** validates both values before writing; on validation failure nothing is
  written. On success it copies the CA to `server-ca.pem`, writes `server.conf` and shows a
  notice with **Reiniciar consola**, which relaunches the desktop without `--api`/`--ca-cert`
  overrides so the saved configuration applies.
- Clearing the CA removes the imported `server-ca.pem`.

For remote authentication configure LDAP/AD on the server and sign in with a directory
account (and TOTP MFA if enrolled), or create a scoped API token on the server and pass it
with `--token-file`/`SQLAUDIT_TOKEN_FILE` (or the explicit `--token`/`SQLAUDIT_TOKEN`
override). The server's break-glass `admin.token` stays on the server; override the remote
token explicitly only when that is intended.

The TUI (`sqlaudit-tui`) uses:

- URL: `--url` > `SQLAUDIT_URL` > `tui.conf` `url` > installer `api-base.txt` >
  `server.conf` `url` > blank.
- CA: `--ca-cert` > `SQLAUDIT_CA_CERT` > `tui.conf` `ca=` > `server.conf` `ca_cert`.
- Token: `--token` (legacy) > `--token-file` > `SQLAUDIT_TOKEN_FILE` > `tui.conf` `token=`.
  It does not read the local `admin.token` search paths.

See [TUI panel](tui-panel.md) for its profile and automation commands.

## Reverse proxy

The installer does not configure or terminate a reverse proxy. A proxy in front of
`controld` can be used for TLS termination: bind `HTTP_ADDR=127.0.0.1:<port>`, list the
external hostname in `HTTP_HOSTS`, and have the proxy preserve the `Host` header and forward
to loopback. Do not set an `https://` `PUBLIC_URL` without `HTTP_TLS_CERT`/`HTTP_TLS_KEY`,
because the installer requires the TLS pair whenever `PUBLIC_URL` is `https://`; in that
setup omit `PUBLIC_URL` or point clients at the proxy URL from the desktop Settings screen.
The proxy must not buffer the SSE stream (`GET /api/stream` sends `X-Accel-Buffering: no`)
and must allow idle connections longer than the 20-second heartbeat.

## Upgrade and uninstall by role

Upgrades (`/quiet` or wizard over an existing installation) use the recorded role when no
role is given. Passing a different explicit role fails with `Cannot change this installation
from <current> to <requested>; uninstall first or keep the same role` (Spanish UI by
default). Legacy installations without a role record count as `full`. Binary replacement,
service ownership checks and schema migrations are unchanged
([Deploy and rollback](deploy-and-rollback.md)).

Uninstall reads the recorded role and removes only its artifacts:

| Role | Removed | Left untouched |
|---|---|---|
| `full` | service, Start Menu shortcuts, TUI `PATH` entry, `%APPDATA%` `admin.token`, `api-base.txt`, `server.conf`, `server-ca.pem`, add/remove entry, install directory; data directory unless `/keepdata` | data directory with `/keepdata` |
| `server` | service, data directory unless `/keepdata`, add/remove entry, install directory | `%APPDATA%` (desktop/TUI/client files are not created or touched) |
| `client` | Start Menu shortcuts, TUI `PATH` entry, `server.conf`, `server-ca.pem`, `api-base.txt`, add/remove entry, install directory | data directory and any local `admin.token` |

The portal firewall rule added by the installer is not deleted on uninstall; remove it with
`netsh advfirewall firewall delete rule name="SQL Audit Platform portal (HTTPS <port>)"` (or
the `HTTP` variant) if the port is no longer used. `controld uninstall-service` removes the
gRPC firewall rule.

## Limits

- Single-node control plane on embedded SQLite; no multi-node or shared-database clustering.
- The Windows installer does not offer a generated self-signed portal certificate. Supply a
  certificate trusted by the clients (public CA or private CA installed with `CA_CERT`) or
  use `controld install-service --http-tls-self-signed` on Linux.
- PKCS#12/PFX bundles are not accepted; export certificate chain and key as PEM.
- `PUBLIC_URL` is used for outputs and client configuration only, not passed to `controld`
  as `--public-url`; notification links need that daemon setting separately.
- `CLIENT_CA_CERT` only feeds the local client on a `full` install; on `server` it is
  validated but not used by `controld` or agents.
- `PLATFORM_TIMEZONE` is applied best-effort after start and failures are warnings in the
  setup log. The wizard offers only the listed IANA zones plus keep-current; `/quiet`
  validates the name shape, and the server API remains the final authority.
- Firewall automation is Windows-only, requires elevation and is best-effort; the portal
  rule is not removed on uninstall. Time zone and firewall steps are not transactional with
  the service installation.
- Linux has the `controld` service path (`controld-on-linux.md`) and agent binaries, but no
  packaged Linux desktop client or platform installer; the modular installer is a Windows
  artifact.
