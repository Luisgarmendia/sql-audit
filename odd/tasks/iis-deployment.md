# IIS deployment option for the portal (v0.1.76)

## Specs
- S1 User request (verbatim): "ok y podemos hacer que no gestione el el panel web sino que si quiero desplegar en iis me de la opcion y lo depliegue?"
- S2 Installer (`platform_setup`, Full/Server roles) gains a **Portal publication mode** selector:
  - **Solo local** (default): controld binds loopback HTTP (127.0.0.1:8080); no public portal/TLS.
  - **Directo (controld HTTPS)**: current v0.1.75 mode (bind 0.0.0.0:443/custom, server cert+key PEM/DER, client CA trust, PUBLIC_URL, firewall).
  - **IIS (proxy inverso HTTPS)**: IIS owns the public HTTPS site/certificate; controld binds loopback HTTP (`127.0.0.1:8080`, or custom loopback) and is installed with `--http-hosts <PUBLIC_URL host>` so the public Host header is allowed; installer does NOT pass TLS cert/key to controld. PUBLIC_URL = https://host (port 443 implicit) required, hostname validation; firewall opens 443. Windows only (non-Windows shows clear unsupported message).
- S3 IIS configuration when II S mode selected:
  - Preflight: detect IIS (`W3SVC`/appcmd), URL Rewrite and ARR (`system.webServer/proxy`); if missing, fail with clear localized guidance/checklist (enable IIS Windows features; install URL Rewrite + ARR) without partially changing IIS. Do not silently install IIS/ARR (admin can enable features separately if we offer a documented command); report capability.
  - Certificate: choose an existing certificate from the local machine store (`LocalMachine\My`) by thumbprint (text field + optional list/probe of certificates with subject/expiry/thumbprint; validate usable for server auth and unexpired); optionally allow importing a PKCS#12/PFX + password into LocalMachine\My via certutil/PowerShell (decide/implement if practical; never log password) or document pre-import; PEM/DER cert/key fields for direct mode remain separate.
  - Site/app pool: create/reuse dedicated app pool and site (e.g. `SQL Audit Platform`) with HTTPS binding `*:443:<host>` and the chosen certificate (SNI where supported); configure `preserveHostHeader=true` (or verify Host allowlist loopback/public) and `responseBufferLimit=0` so SSE streams are not buffered; ensure anonymous auth (API does auth) / no Windows auth; rewrite all paths to `http://127.0.0.1:<port>/{R:1}` (URL Rewrite rule in site web.config or appcmd; path/static UI served by controld through proxy); enable WebSocket if needed; do not modify unrelated IIS sites; idempotent update on reinstall; failure rolls back created sites/bindings/bindings on best-effort or reports precisely.
  - Installer outputs/persists: server.conf/api-base.txt = PUBLIC_URL (https://host), optional client CA trust file for local desktop if corporate CA not in OS trust? (IIS cert trust: desktop/browser use Windows trust store; allow optional CA trust bundle copied as before), firewall 443; portal URL reported.
  - Uninstall: remove only the IIS site/binding/app pool this installer created (record ownership/marker; never remove pre-existing user sites), close firewall port if created, leave shared ARR/URL Rewrite untouched; role-aware.
- S4 Tests/validation: pure model/validation/script generation tests for publication mode, certificate thumbprint/PFX rules, site/binding/rewrite/ARR config, PUBLIC_URL/host validation, role interactions (Client role ignores IIS mode; Server/Full only), idempotency/uninstall ownership; no privileged IIS execution in unit tests (model + helper tests); docs/runbook update with IIS prerequisites and manual verification commands; real IIS validation by user/admin in test VM where available. Windows only; no new runtime dependencies besides existing Windows APIs; avoid secrets in logs.

## Tasks
- T1 (S2-S4) Implement IIS publication mode in platform_setup UI/quiet args/plan/core/sys + tests, docs + release notes v0.1.76. After v0.1.75 timezone/file-picker/443 release closes.

## Log
- L1 User request S1; design S2-S4; planned after v0.1.75 hotfix currently in progress.
