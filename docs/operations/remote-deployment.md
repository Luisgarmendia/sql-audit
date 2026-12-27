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
        iis["IIS :443 HTTPS reverse proxy<br/>(portal mode IIS)"]
        svc["SqlAuditPlatformControl<br/>HTTP loopback :8080 or HTTPS :443 direct<br/>gRPC mTLS :9443"]
        data[("DATA_DIR<br/>controld.db, CA, admin.token,<br/>portal-tls.* (direct), iis-site (IIS)")]
        setup --> svc
        setup -.-> iis
        iis -->|"HTTP 127.0.0.1:8080"| svc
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
    conf -->|"HTTPS /api (local/direct)"| svc
    conf -->|"HTTPS /api (IIS)"| iis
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

Full and Server installs choose one of three portal publication modes in the wizard or
with `PORTAL_MODE` (`local` default, `direct` or `iis`). The Client role ignores the
publication mode.

| Mode | Public HTTPS | Certificate and key | Portal listener |
|---|---|---|---|
| Local (`local`, default) | Not published; loopback HTTP only | None | `controld` HTTP on `127.0.0.1:8080` by default |
| Direct (`direct`) | `controld` terminates HTTPS | PEM chain/key staged at `<DATA_DIR>\portal-tls.crt` and `portal-tls.key` | `controld` HTTPS on `0.0.0.0:443` by default |
| IIS (`iis`) | IIS terminates HTTPS on 443 (or the explicit `PUBLIC_URL` port) and reverse-proxies to `controld` | Managed by IIS and the Windows certificate store (`LocalMachine\My`); no PEM key reaches `controld` | `controld` HTTP on loopback (`127.0.0.1:8080` by default) |

On the control-plane server:

- Pick the public DNS name for the portal, for example `audit.example.com`. HTTPS uses port
  443 by default, implicit in `https://audit.example.com`; custom ports remain supported when
  entered explicitly. Remote clients require `https://`; plain `http://` is accepted only
  for loopback.
- For Direct mode, obtain the portal TLS certificate chain (PEM with the leaf first and
  intermediates, or a single DER certificate, `.cer`/`.crt`) and the private key in PEM.
  PKCS#12/PFX bundles are rejected; export the certificate and key as PEM first.
- For IIS mode, install IIS, URL Rewrite and Application Request Routing (ARR) first and
  place a valid certificate with its private key in `LocalMachine\My` (or keep the
  certificate of an existing IIS HTTPS binding for the public host). The installer does not
  install IIS components or import certificates/private keys; see
  [Publish the portal through IIS](#publish-the-portal-through-iis-proxy-mode).
- If the portal certificate is issued by a private CA, keep the CA certificate bundle to
  install on client workstations (`CA_CERT`) or, for a local `full` install, pass
  `CLIENT_CA_CERT`.
- Choose the HTTP listen address. For Direct, use `0.0.0.0:443` to accept connections on all
  interfaces; a non-loopback address requires `HTTP_TLS_CERT` and `HTTP_TLS_KEY` plus an
  `https://` `PUBLIC_URL`. In the wizard, entering an `https://` `PUBLIC_URL` or a TLS
  certificate/key switches an untouched default `127.0.0.1:8080` bind to `0.0.0.0:443`; a
  custom address you entered is never overwritten. For IIS, `HTTP_ADDR` must stay loopback
  (for example `127.0.0.1:8080`) and no TLS certificate/key is accepted. The `/quiet`
  defaults are unchanged.
- Keep TCP 9443 reachable from database servers for agent mTLS; the default `GRPC_ADDR` is
  `0.0.0.0:9443`. Set `ADVERTISE_ADDR=https://<host>:9443` to the hostname agents dial
  (default derived from the machine hostname). The control-plane gRPC certificate is
  renewed internally and its SANs are `localhost`, `127.0.0.1`, `::1`, the machine
  hostname and the non-wildcard host of `GRPC_ADDR`; use a name covered by those SANs
  (normally the machine hostname), because agents verify `TLS_DOMAIN` against it.
- Plan the optional allowed host list (`HTTP_HOSTS`) if clients reach the portal through
  names other than `PUBLIC_URL`; the non-loopback `PUBLIC_URL` host and the IIS `PUBLIC_URL`
  host are added automatically to `--http-hosts`.
- The installer opens Windows Firewall ports only when elevated: for Local, only a
  non-loopback HTTP bind (normally none); for Direct, the portal bind port (443 with the
  default HTTPS bind); for IIS, the public HTTPS port (443 by default, or the explicit port
  in `PUBLIC_URL`) even though `HTTP_ADDR` is loopback. `controld install-service` opens the
  gRPC rule. Review the log if a rule cannot be created.

## Install the server (`server` or `full`)

For a headless server choose `server`. Choose `full` when the same machine also runs the
desktop console and TUI and should get a ready local client configuration. Both roles take
the same portal fields.

Wizard: run `sqlaudit-platform-setup-<version>.exe`, select **Servidor** or **Completo**,
choose the portal publication mode (**Solo local**, **Directo** or **IIS**), fill the portal
fields and continue. In these roles the platform time zone is chosen from a dropdown (419
IANA zones plus **Mantener la actual** / **Keep current**), the TLS and CA fields have
**Examinar…** / **Browse…** file-picker buttons (typed or pasted paths still work), and every
editable text/file field and the time zone have an **i** info tooltip describing it. Selecting
**IIS** clears and hides the PEM certificate/key fields and shows the IIS site and optional
certificate thumbprint fields with their own hints; the actual IIS preflight runs at install
start and any missing requirement is reported in the install log.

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

Unattended examples for a full install on the server host (Direct mode):

```powershell
.\sqlaudit-platform-setup-<version>.exe /quiet /role=full `
  PUBLIC_URL=https://audit.example.com `
  HTTP_ADDR=0.0.0.0:443 `
  HTTP_TLS_CERT=C:\certs\portal-chain.pem `
  HTTP_TLS_KEY=C:\certs\portal.key `
  CLIENT_CA_CERT=C:\certs\corp-ca.pem
```

For IIS mode see [Publish the portal through IIS](#publish-the-portal-through-iis-proxy-mode).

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
| `PORTAL_MODE` | `local` (or `direct` when `PUBLIC_URL` is `https://` or a TLS pair is set without an explicit mode) | Portal publication mode: `local`, `direct` or `iis` (case-insensitive; aliases `solo-local`, `solo local`, `solo_local`, `local-only`; `directo`, `direct-tls`, `direct_tls`; `iis-proxy`, `iis_proxy`, `iis-proxy-https`). Rejected with an error when the value is not recognized. In `local` with an explicit mode, TLS cert/key paths are rejected; in `direct` the TLS pair is required; in `iis` TLS cert/key paths are rejected. Client role ignores it. |
| `PUBLIC_URL` | derived from `HTTP_ADDR` (required in IIS mode) | Public console URL, for example `https://audit.example.com` (port 443 implicit; custom ports are written explicitly). In `full` it is written to the local client configuration (`server.conf`, `api-base.txt`); in both roles it is printed as the console URL. Required and `https://` when `HTTP_ADDR` is non-loopback (Local/Direct) and required with `https://` in IIS mode. It is not passed to `controld`; incident notification links use `controld`'s own `--public-url`/`CONTROLD_PUBLIC_URL` separately. |
| `HTTP_ADDR` | `127.0.0.1:8080` | HTTP portal bind address, passed to `controld install-service --http-addr`. A non-loopback bind requires TLS and an `https://` `PUBLIC_URL`. In IIS mode it must be a loopback address with an explicit port (default `127.0.0.1:8080`); the IIS site rewrites all paths to this backend. In the wizard, an `https://` `PUBLIC_URL` or a TLS certificate/key switches an untouched default `127.0.0.1:8080` to `0.0.0.0:443` (the auto-switch is one-way and never overwrites a custom bind; IIS mode keeps or restores loopback `127.0.0.1:8080`); `/quiet` keeps the `127.0.0.1:8080` default. |
| `IIS_SITE_NAME` | `SQL Audit Platform` | IIS site created/updated in IIS mode; the app pool is named `<IIS_SITE_NAME> Pool`. Must not contain control characters or `\ / : * ? " < > \|` and must be at most 64 characters. Existing site/pool not owned by this installer are refused; see [Publish the portal through IIS](#publish-the-portal-through-iis-proxy-mode). |
| `IIS_CERT_THUMBPRINT` | unset | Optional SHA-1 (40 hex) or SHA-256 (64 hex) thumbprint of a certificate in `LocalMachine\My` with a private key; spaces and `:` separators are accepted. In IIS mode, when omitted the certificate of an existing IIS HTTPS binding for the public host/port is reused. The installer validates it and never imports, exports or copies the certificate or private key. |
| `HTTP_HOSTS` (`HTTP_TLS_HOSTS`) | unset | Comma-separated additional `Host` header names or IPs allowed by controld, passed as `--http-hosts`; the non-loopback `PUBLIC_URL` host (including the IIS mode public host) is appended automatically. |
| `HTTP_TLS_CERT` | unset | Direct mode only. Portal certificate chain (PEM, or a single DER certificate converted to PEM), staged at the managed path `<DATA_DIR>\portal-tls.crt` and passed to `controld install-service --http-tls-cert`. Must be given together with `HTTP_TLS_KEY`; rejected in IIS mode. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `HTTP_TLS_KEY` | unset | Direct mode only. Portal private key in PEM, staged at the managed path `<DATA_DIR>\portal-tls.key` with a restricted ACL (current user, Administrators, SYSTEM) and passed to `--http-tls-key`. PKCS#12/PFX is rejected with guidance to export PEM; rejected in IIS mode. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `CLIENT_CA_CERT` | unset | Optional CA bundle path for the local client. In `full` it is copied to `%APPDATA%\SQL Audit Platform\server-ca.pem` and written as `ca_cert=server-ca.pem` in `server.conf` (also supported in IIS mode with `/quiet` to trust a corporate CA for the local desktop, although the IIS wizard hides the Direct TLS block). In `server` it is only validated as readable; it is not copied and does not configure `controld` trust. In the wizard the field has an **Examinar…** / **Browse…** button and still accepts a typed or pasted path. |
| `PLATFORM_TIMEZONE` | unset | Optional IANA time zone applied best-effort after the service starts through `PUT /api/settings/timezone` using `<DATA_DIR>\admin.token` (skipped with a warning if the token is missing or the update fails); blank leaves the stored default. In the wizard it is picked from a dropdown of 419 IANA zones plus **Mantener la actual** / **Keep current** (no free-text editing); in `/quiet` `PLATFORM_TIMEZONE` is unchanged and validated by the same IANA name check. |
| `GRPC_ADDR` / `ADVERTISE_ADDR` | `0.0.0.0:9443` / hostname | Agent gRPC listener and advertised `https://host:port` endpoint baked into generated agent installers. |
| `INSTALL_DIR` / `DATA_DIR` | `C:\Program Files\SQL Audit Platform\platform` / `C:\ProgramData\SQL Audit Platform\platform` | Installation and data directories; `/installdir=` and `/datadir=` win over the keys. |

Validation rejects before anything is installed: `PUBLIC_URL` https without a TLS pair (Local/Direct), a
TLS pair with only one of certificate or key, a non-loopback `HTTP_ADDR` without
TLS/`https://` `PUBLIC_URL`, an IIS mode without `https://` `PUBLIC_URL`, with a
non-loopback `HTTP_ADDR`, or with `HTTP_TLS_CERT`/`HTTP_TLS_KEY`, an invalid IIS site name or
certificate thumbprint, an unreadable certificate/CA, a non-PEM key, an invalid host
entry or an invalid time zone name. `.p12`/`.pfx` files are rejected with the message
`PKCS#12 bundles are not supported; export the certificate and key as PEM`.

What the `server` role does:

1. Validates the role and configuration, checks the payload and, in IIS mode, runs the full
   IIS preflight before stopping services, copying files or changing configuration; any
   preflight failure aborts the install with no changes.
2. Extracts the payload and copies `controld.exe` plus the agent factory binaries into
   `<DATA_DIR>\agent-bin`.
3. For direct HTTPS (`HTTP_TLS_CERT`/`HTTP_TLS_KEY`), validates the pair, converts a DER
   certificate to PEM, and stages the files at `<DATA_DIR>\portal-tls.crt` and
   `<DATA_DIR>\portal-tls.key`. The key file gets the restricted ACL (current user,
   Administrators and SYSTEM); a write or ACL failure rolls back the staged files and
   fails the install. Repeated installs and upgrades are safe. It then runs
   `controld.exe install-service` with the resolved paths, the managed
   `--http-tls-cert`/`--http-tls-key` paths (Direct only), `--http-hosts` and, when set,
   `--advertise-addr`. In IIS mode no TLS flags are passed: `controld` listens on loopback
   HTTP and `--http-hosts` includes the public IIS host.
4. In IIS mode provisions the IIS site, app pool, HTTPS binding/SSL certificate binding,
   rewrite `web.config`, ARR settings, anonymous authentication and directory ACL, then
   writes `<INSTALL_DIR>\install-state.txt` for upgrades and uninstall. On runtime failure
   it rolls back only objects created in that attempt and restores the prior ARR state; see
   [Publish the portal through IIS](#publish-the-portal-through-iis-proxy-mode).
5. Adds the Windows Firewall portal rule when applicable (Direct non-loopback `HTTP_ADDR`
   port, or the IIS public HTTPS port; best effort, logged as a warning on failure) and
   tries to apply `PLATFORM_TIMEZONE`.
6. Copies the setup executable for uninstall, registers the Add/Remove Programs entry and
   records the role. The admin token remains `<DATA_DIR>\admin.token`; `%APPDATA%` is not
   modified and no desktop/TUI files, shortcuts or `PATH` entry are created.

The `full` role also copies `controld.exe`, the desktop console and TUI, installs the
service, copies `admin.token` to `%APPDATA%\SQL Audit Platform\admin.token`, writes
`server.conf` and `api-base.txt` with the effective portal URL (and `ca_cert=server-ca.pem`
when `CLIENT_CA_CERT` is present), and creates the Start Menu shortcuts and TUI command. In
IIS mode it applies the same IIS provisioning as the `server` role and writes the IIS
`PUBLIC_URL` (`https://<host>`) to `server.conf` and `api-base.txt`.

Logs: `%TEMP%\sqlaudit-platform-setup.log`; for `server` and `full` the log is also copied
to `<DATA_DIR>\logs\platform-setup.log`.

## Publish the portal through IIS (proxy mode)

In IIS mode `controld` keeps listening on loopback HTTP and IIS owns the public HTTPS
endpoint on port 443 (or the explicit port in `PUBLIC_URL`). The certificate stays managed
by IIS and the Windows certificate store; the installer never receives the private key,
never copies a PEM/key and never imports a PFX.

### Prerequisites

On the server, before running the installer:

1. Install IIS (Server Manager → Add Roles and Features → Web Server (IIS), or
   `Install-WindowsFeature Web-Server -IncludeManagementTools` on Windows Server, or
   `Enable-WindowsOptionalFeature -Online -FeatureName IIS-WebServerRole -All` on Windows
   10/11). The W3SVC service and `C:\Windows\System32\inetsrv\appcmd.exe` must exist; the
   installer starts W3SVC if it is stopped.
2. Install the IIS URL Rewrite Module and Application Request Routing (ARR) from
   Microsoft's IIS downloads; they are not Windows features and the installer does not
   install them.
3. Install or select the HTTPS certificate in IIS Server Certificates / the Windows
   certificate store: it must be in `LocalMachine\My`, have an accessible private key, be
   currently valid, allow server authentication (`serverAuth` EKU when present), and its
   SAN (or CN when no SAN extension is present) must match the `PUBLIC_URL` host (a
   one-label wildcard such as `*.example.com` matches `portal.example.com`). Or keep an
   existing IIS HTTPS binding for `*:<port>:<host>` with its certificate already registered
   in HTTP.sys.

Verify prerequisites (elevated PowerShell):

```powershell
Get-Service W3SVC
& "$env:windir\System32\inetsrv\appcmd.exe" list module | Select-String "RewriteModule|ApplicationRequestRouting"
& "$env:windir\System32\inetsrv\appcmd.exe" list config -section:system.webServer/proxy
netsh http show sslcert hostnameport=audit.example.com:443
```

The installer checks `appcmd.exe`, W3SVC, URL Rewrite (`RewriteModule` or
`system.webServer/rewrite` section), ARR (`ApplicationRequestRouting` or
`system.webServer/proxy` section), site/pool ownership and the certificate (PowerShell probe
of `LocalMachine\My`; metadata only, no private key). If any check fails, the install aborts
before changes are made and logs a localized error (see [Error surfaces](errors.md)).

### Certificate selection

- `IIS_CERT_THUMBPRINT` optional: SHA-1 (40 hex) or SHA-256 (64 hex); spaces and `:` are
  ignored.
- If empty, the installer reuses the certificate of an existing HTTP.sys HTTPS binding for
  `hostnameport=<host>:<port>` (`netsh http show sslcert`).
- If both an existing binding and a thumbprint are present, they must match; otherwise the
  install fails with a conflict error.
- If neither exists, the install fails asking for `IIS_CERT_THUMBPRINT` or an IIS certificate.
- Nothing is exported or copied: the certificate remains in `LocalMachine\My` and the
  installer only reads metadata (subject, thumbprint, private-key presence, validity, EKU,
  SAN/CN).

### Wizard and quiet keys

Wizard (Full/Server): **Modo de publicación** / **Publication mode** selector with
**Solo local** / **Local only**, **Directo (controld HTTPS)** / **Direct (controld HTTPS)**
and **IIS (proxy inverso HTTPS)** / **IIS (HTTPS reverse proxy)**. Selecting IIS clears and
hides the TLS certificate/key fields (and the rest of the Direct TLS block) and shows the
IIS fields with info tooltips: `PUBLIC_URL` (required `https://`), `IIS_SITE_NAME` (default
`SQL Audit Platform`) and `IIS_CERT_THUMBPRINT` (optional). `HTTP_ADDR` stays loopback
(`127.0.0.1:8080` by default); the actual IIS preflight runs when installation starts and
its error appears in the install log, not as a separate interactive screen.

Quiet/command-line keys:

```powershell
.\sqlaudit-platform-setup-<version>.exe /quiet /role=server `
  PORTAL_MODE=iis `
  PUBLIC_URL=https://audit.example.com `
  HTTP_ADDR=127.0.0.1:8080 `
  IIS_SITE_NAME=SQLAuditPortal `
  IIS_CERT_THUMBPRINT=ABCDEF0123456789ABCDEF0123456789ABCDEF01 `
  ADVERTISE_ADDR=https://sql-audit-01.corp.local:9443
```

- `PORTAL_MODE=iis` (aliases `iis-proxy`, `iis_proxy`, `iis-proxy-https`) selects IIS mode;
  `HTTP_TLS_CERT`/`HTTP_TLS_KEY` are rejected.
- `PUBLIC_URL=https://host` is required; port 443 is implicit, an explicit port is used
  for the IIS binding and firewall rule.
- `HTTP_ADDR` must be loopback with a port (`127.0.0.1:<port>`); it becomes the backend used
  by `web.config` and is passed as `--http-addr`; `install-service` also gets
  `--http-hosts <public host>`.
- `IIS_SITE_NAME` default `SQL Audit Platform`; app pool name is `<site> Pool`.
- `IIS_CERT_THUMBPRINT` optional as described above.
- `CLIENT_CA_CERT` remains accepted in `full` `/quiet` installs to trust a corporate CA on
  the local desktop; the IIS wizard hides the Direct TLS block.

### What the installer provisions

Only after preflight passes:

- Physical directory `<DATA_DIR>\iis-site` with `web.config` rewriting all paths `(.*)` to
  `http://127.0.0.1:<port>/{R:1}` (`appendQueryString="true"`) and an ownership marker
  `.sqlaudit-iis-owner`; `IIS_IUSRS` gets read/traverse permission via `icacls`.
- Dedicated app pool `<IIS_SITE_NAME> Pool` with No Managed Code and Integrated pipeline.
- Site `<IIS_SITE_NAME>` with HTTPS binding `*:<port>:<host>` and SNI (`sslFlags=1`),
  anonymous authentication enabled and Windows authentication disabled.
- HTTP.sys SSL binding `hostnameport=<host>:<port>` with the selected certificate when not
  reusing an existing binding (`netsh http add sslcert ... certstorename=MY appid={...}`).
- ARR global proxy settings recorded for restore: `enabled=true`,
  `preserveHostHeader=true`, `reverseRewriteHostInResponseHeaders=false`,
  `responseBufferLimit=0`. `preserveHostHeader` lets `controld` receive the public `Host`
  allowed by `--http-hosts`; `responseBufferLimit=0` prevents ARR from buffering the SSE
  stream (`GET /api/stream`) while the 20-second heartbeat keeps it alive.
- Windows Firewall inbound TCP rule for the public HTTPS port (443 by default).
- Console/web URL `https://<host>` (443 implicit; explicit custom port when configured) used
  for printed output and, in `full`, `server.conf`/`api-base.txt`.
- State in `<INSTALL_DIR>\install-state.txt` with the site/pool/directory/certificate
  ownership flags and prior ARR values.

The installer never modifies unrelated IIS sites or app pools. If the site or pool already
exists it must be owned by this installer (ownership marker and matching physical path);
reinstalling or upgrading in IIS mode updates the owned objects idempotently and preserves
the certificate binding. A failure during provisioning reports the failing step and rolls
back only objects created in that attempt, restores the prior ARR settings and removes the
directory if it was created in that attempt.

### DNS, firewall and URLs

- Point the public DNS name (`PUBLIC_URL` host) at the server and allow inbound TCP 443 (or
  the explicit public port) from operator workstations; keep TCP 9443 for agents.
- Web console URL: `https://<host>`. Desktop/TUI on the server (`full`) receive it through
  `api-base.txt` and `server.conf`; remote workstations install with
  `SERVER_URL=https://<host>`.
- The desktop/web connection to IIS is HTTPS end to end for the client; IIS forwards to
  `controld` over loopback HTTP. `GET /api/settings/tls` reports `managed:false` because
  `controld` does not terminate TLS in IIS mode; renew the certificate in IIS/Windows store.

### Verify the IIS deployment

```powershell
# Site, binding and pool
& "$env:windir\System32\inetsrv\appcmd.exe" list site "SQL Audit Platform"
& "$env:windir\System32\inetsrv\appcmd.exe" list apppool "SQL Audit Platform Pool"
# HTTPS binding and SNI flag
& "$env:windir\System32\inetsrv\appcmd.exe" list config "SQL Audit Platform" -section:system.applicationHost/sites
# HTTP.sys certificate binding
netsh http show sslcert hostnameport=audit.example.com:443
# Rewrite and ARR configuration (use your DATA_DIR for web.config)
Get-Content "C:\ProgramData\SQL Audit Platform\platform\iis-site\web.config"
& "$env:windir\System32\inetsrv\appcmd.exe" list config -section:system.webServer/proxy
# Portal through the loopback backend and publicly through IIS
curl.exe -i http://127.0.0.1:8080/api/session
curl.exe -i https://audit.example.com/api/session
# Service and firewall
Get-Service SqlAuditPlatformControl, W3SVC
Get-NetFirewallRule -DisplayName "SQL Audit Platform portal (HTTPS 443)" | Select-Object DisplayName, Enabled
```

`GET /api/session` should answer `401` (or `200` with a valid session) without TLS errors,
and the browser should load the console at `https://<host>`. Check
`%TEMP%\sqlaudit-platform-setup.log` or `<DATA_DIR>\logs\platform-setup.log` for the
preflight/provisioning lines.

### Uninstall, upgrade and limitations

- Upgrades in IIS mode preserve the site, app pool, certificate/HTTPS binding and ARR
  settings, rewrite `web.config` and re-apply ownership idempotently.
- Uninstall (`full`/`server`, when the recorded state has IIS ownership) removes only the
  installer-owned site, app pool, HTTP.sys SSL binding it created and physical directory
  `<DATA_DIR>\iis-site`, restores the recorded prior ARR state and removes the IIS portal
  firewall rule. It leaves the certificate in the Windows store, unrelated IIS sites/pools
  and a reused SSL binding untouched.
- Changing from IIS mode to Local or Direct by reinstalling is not a cleanup: the old IIS
  site, app pool and binding remain. Uninstall first (or remove them manually) before
  reinstalling in another mode.
- The installer does not install IIS, URL Rewrite or ARR and does not import certificates or
  private keys; it does not select a certificate from an interactive list (provide a
  thumbprint or reuse an existing binding).
- Real IIS provisioning (`appcmd`/`netsh`/ARR/certificate probe) is covered by unit tests with
  an injected command runner; a manual validation on a real IIS server is still required for
  `sslFlags=1`, ARR prior-state restore and certificate-store probe behavior.

## Renew the portal TLS certificate (direct mode)

In direct mode `controld` terminates HTTPS itself and can renew the portal certificate
without reinstalling or restarting the service. In IIS mode IIS terminates HTTPS: `GET`
`/api/settings/tls` reports `managed: false` and the certificate is renewed in IIS and the
Windows certificate store (or its binding updated in IIS); the installer never reads or
copies its private key.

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

In IIS mode the installer configures IIS as the reverse proxy automatically (see [Publish
the portal through IIS](#publish-the-portal-through-iis-proxy-mode)). Other reverse proxies
are still supported manually: bind `HTTP_ADDR=127.0.0.1:<port>`, list the external hostname
in `HTTP_HOSTS` and have the proxy preserve the `Host` header and forward to loopback. For
Local/Direct installs, an `https://` `PUBLIC_URL` requires `HTTP_TLS_CERT`/`HTTP_TLS_KEY`
unless you use `PORTAL_MODE=iis`; for a manual proxy omit `PUBLIC_URL` or point clients at
the proxy URL from the desktop Settings screen. The proxy must not buffer the SSE stream
(`GET /api/stream` sends `X-Accel-Buffering: no`) and must allow idle connections longer
than the 20-second heartbeat; IIS mode sets ARR `responseBufferLimit=0` for this.

## Upgrade and uninstall by role

Upgrades (`/quiet` or wizard over an existing installation) use the recorded role when no
role is given. Passing a different explicit role fails with `Cannot change this installation
from <current> to <requested>; uninstall first or keep the same role` (Spanish UI by
default). Legacy installations without a role record count as `full`. Binary replacement,
service ownership checks and schema migrations are unchanged
([Deploy and rollback](deploy-and-rollback.md)). Upgrades in IIS mode read
`<INSTALL_DIR>\install-state.txt`, re-run the IIS preflight (an owned site/pool is recognized
by its ownership marker and matching path), preserve the site, app pool,
certificate/HTTPS binding and ARR settings, and rewrite `web.config` and configuration
idempotently. Reinstalling an IIS installation in Local or Direct mode does not remove the
old IIS site, app pool or binding; uninstall first or clean up manually.

Uninstall reads the recorded role and removes only its artifacts:

| Role | Removed | Left untouched |
|---|---|---|
| `full` | service, Start Menu shortcuts, TUI `PATH` entry, `%APPDATA%` `admin.token`, `api-base.txt`, `server.conf`, `server-ca.pem`, add/remove entry, install directory; data directory unless `/keepdata`; in IIS mode also installer-owned IIS site/pool/SSL binding/physical dir and ARR prior state restored | data directory with `/keepdata`; in IIS mode the certificate in the Windows store and unrelated IIS sites |
| `server` | service, data directory unless `/keepdata`, add/remove entry, install directory; in IIS mode also installer-owned IIS site/pool/SSL binding/physical dir and ARR prior state restored | `%APPDATA%` (desktop/TUI/client files are not created or touched); in IIS mode the certificate in the Windows store and unrelated IIS sites |
| `client` | Start Menu shortcuts, TUI `PATH` entry, `server.conf`, `server-ca.pem`, `api-base.txt`, add/remove entry, install directory | data directory and any local `admin.token` |

In IIS mode the setup deletes the IIS portal firewall rule during uninstall. For Local and
Direct installs the portal firewall rule added by the installer is not deleted on uninstall;
remove it with `netsh advfirewall firewall delete rule name="SQL Audit Platform portal (HTTPS
<port>)"` (or the `HTTP` variant) if the port is no longer used. `controld uninstall-service`
removes the gRPC firewall rule.

## Limits

- Single-node control plane on embedded SQLite; no multi-node or shared-database clustering.
- The Windows installer does not offer a generated self-signed portal certificate. Supply a
  certificate trusted by the clients (public CA or private CA installed with `CA_CERT`), or in
  IIS mode place a valid certificate with private key in `LocalMachine\My`; on Linux use
  `controld install-service --http-tls-self-signed`.
- IIS mode requires IIS, URL Rewrite and ARR already installed and a certificate in
  `LocalMachine\My`; the installer does not install IIS components, import private keys or
  offer an interactive certificate picker. Real IIS provisioning (`appcmd`/`netsh`, SNI
  `sslFlags`, ARR prior-state restore, certificate probe) is covered only by unit tests with
  an injected runner and still needs manual validation on a real IIS server.
- Changing an installation from IIS mode to Local or Direct by reinstalling does not remove
  the old IIS site/pool/binding; uninstall first or clean up manually. The certificate stays
  in the Windows certificate store after uninstall.
- PKCS#12/PFX bundles are not accepted; export certificate chain and key as PEM.
- `PUBLIC_URL` is used for outputs and client configuration only, not passed to `controld`
  as `--public-url`; notification links need that daemon setting separately.
- `CLIENT_CA_CERT` only feeds the local client on a `full` install; on `server` it is
  validated but not used by `controld` or agents.
- `PLATFORM_TIMEZONE` is applied best-effort after start and failures are warnings in the
  setup log. The wizard offers only the listed IANA zones plus keep-current; `/quiet`
  validates the name shape, and the server API remains the final authority.
- Firewall automation is Windows-only, requires elevation and is best-effort; in Local and
  Direct installs the portal rule is not removed on uninstall, while IIS mode removes the
  IIS portal rule it manages. Time zone and firewall steps are not transactional with the
  service installation.
- Linux has the `controld` service path (`controld-on-linux.md`) and agent binaries, but no
  packaged Linux desktop client or platform installer; the modular installer is a Windows
  artifact.
