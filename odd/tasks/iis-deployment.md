# IIS deployment option for the portal (v0.1.76)

## Specs
- S1 User request (verbatim): "ok y podemos hacer que no gestione el el panel web sino que si quiero desplegar en iis me de la opcion y lo depliegue?"
- S2 User refinement (verbatim): "mira tu valida que todo este dispoble en el server para que se pueda gestionar, ek certificado seria gestionado por el IIS, revisa bien ese flujo/"
- S3 Portal publication mode in installer (`platform_setup`, Full/Server roles):
  - `Solo local` (default): controld loopback HTTP.
  - `Directo (controld HTTPS)`: current direct TLS cert/key mode.
  - `IIS (proxy inverso HTTPS)`: IIS owns public HTTPS site; **certificate stays managed by IIS/Windows certificate store** (no PEM/key/CA upload into controld, no PFX import in IIS mode). controld binds loopback HTTP (`127.0.0.1:8080` default/custom loopback) and install-service gets `--http-hosts <public host>` (plus existing gRPC args); no TLS flags passed to controld. `PUBLIC_URL=https://<host>` required (443 implicit; reject http/non-443? custom port allowed if explicitly in URL and binding matches), host validated. Firewall opens 443. TLS cert/key/client-CA fields in wizard are for Direct mode only; IIS mode shows IIS/certificate section with info tooltip.
  - Quiet key `PORTAL_MODE=local|direct|iis` (and aliases if sensible); Client role ignores portal mode.
- S4 Preflight on the server before any change (elevated installer), with clear localized results/errors and no partial installation:
  - IIS present: W3SVC service exists (start if stopped? preflight reports/requires running; can start after validation), `appcmd.exe` exists/works, IIS configuration readable.
  - URL Rewrite module installed (global module `RewriteModule`/section `system.webServer/rewrite` available).
  - ARR installed (module `ApplicationRequestRouting`/proxy section `system.webServer/proxy` exists/enableable).
  - PowerShell/appcmd available; no IISAdministration module requirement (prefer appcmd + PowerShell fixed helpers).
  - Certificate/IIS binding check: if an existing IIS HTTPS binding for `*:443:<host>` already has a certificate, allow reusing it (`IIS_CERT_THUMBPRINT` optional); otherwise require a certificate thumbprint (or choose from list of usable LocalMachine\My certs) that exists in `LocalMachine\My`, has a private key, is not expired/not-yet-valid, and matches the PUBLIC_URL hostname (SAN/CN check via PowerShell/X509; clear error if mismatch). Never export/read private key; certificate remains managed in IIS/Windows store. Clear guidance when missing: enable IIS Windows features, install URL Rewrite and ARR, install/choose certificate in IIS.
  - In this agent environment W3SVC is Running and appcmd exists; ARR/Rewrite/cert checks require elevation and are delegated to the installer preflight + user verification.
- S5 IIS provisioning (idempotent, ownership-safe; only after preflight passes):
  - App pool (No Managed Code, Integrated) and site (default name `SQL Audit Platform`, configurable `IIS_SITE_NAME`) at a dedicated physical folder (e.g. `%ProgramData%\SQL Audit Platform\iis-site` with web.config and minimal dir; grant IIS_IUSRS read), HTTPS binding `*:443:<host>` with SNI and chosen/reused certificate (netsh http add sslcert hostnameport=host:443 certhash=... certstorename=MY appid=... or equivalent PowerShell/appcmd); if site/pool already exists and is owned by this installer, update idempotently; never modify unrelated IIS sites/pools.
  - ARR global proxy: enable only if disabled (record prior state for uninstall restore), `preserveHostHeader=true` (so backend receives public Host allowed by --http-hosts), `responseBufferLimit=0` (SSE not buffered), `reverseRewriteHostInResponseHeaders=false`; WebSocket enabled if simple; record changes made.
  - Site rewrite rule: all paths `(.*)` -> `http://127.0.0.1:<port>/{R:1}` appendQueryString true (SSE/API/web all proxied; UI served by controld through IIS same-origin); web.config written safely; avoid touching other sites.
  - Outputs: PUBLIC_URL https://host (no port for 443) used for console/portal URL, `server.conf`/api-base for local Full desktop, optional CA trust copy only if CLIENT_CA_CERT provided and not already trusted (corporate CA); firewall 443 open; report created/reused IIS site, pool, binding/cert subject+thumbprint (no secrets), rewrite/proxy state.
  - Failure handling: preflight errors before changes; runtime failures report exact step and roll back best-effort site/pool/binding created in this attempt; never delete pre-existing objects not owned.
- S6 Uninstall/upgrade:
  - Upgrade with IIS mode preserves mode/site/cert binding, rewrites config idempotently; role/mode in `install-role.txt` or installer state file.
  - Uninstall removes only installer-owned IIS site/binding/app pool and SSL cert binding it added; restores ARR proxy prior state if changed; leaves certificate in store (IIS-managed), leaves unrelated sites; deletes physical site dir if installer-owned; role-aware.
- S7 Tests (model/helper/script generation; no privileged IIS in unit tests): publication mode parse/validation/aliases; IIS mode validation (PUBLIC_URL http rejection, host, cert thumbprint format/exists/reuse-existing-binding model, cert mismatch/expired/no-private-key errors via injected probe); backend install-service args (loopback bind + http-hosts + no TLS); firewall 443; web.config/rewrite/ARR command generation, appcmd/netsh/PowerShell scripts with safe quoting/no secrets; rollback model; uninstall ownership/restore; quiet keys; wizard visibility/info; i18n ES/EN parity; existing 126 platform_setup tests green. `cargo test --bin sqlaudit-platform-setup`, lib, checks.
- S8 Release v0.1.76: docs remote-deployment IIS prereqs/flow/manual verification & troubleshooting, deploy/errors/config docs, CHANGELOG notes/bump, closure suites, CI, tag, Release 9 assets.

## Tasks
- T1 (S3-S7) Implement IIS publication mode + preflight/cert validation + provisioning/rollback/uninstall model + wizard/quiet + tests. Writer; platform_setup/** + i18n platform_setup table (+ Cargo.toml/sys only if needed).
- T2 (S8) Docs/notes/bump v0.1.76, suites, publish. Parent.

## Log
- L1 User request S1; refinement S2 (validate server availability/preflight; certificate managed by IIS); flow S3-S8.

- L2 v0.1.77 published: commit cf30c99 (IIS reverse-proxy portal mode in platform_setup), notes/bump/docs 8b59848/b1fa3f4/6fd5d45; CI green on 6fd5d45; tag v0.1.77; Release success 10m19s; gh release v0.1.77 9 assets verified. Real IIS privileged execution not tested in CI; manual validation recommended (appcmd sslFlags, ARR state restore, cert probe).
