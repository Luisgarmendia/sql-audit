# Installer-defined API base for desktop (v0.1.71 hotfix)

## Specs
- S1 User report: desktop log after v0.1.70: every request fails with `https://127.0.0.1:8080/... Connection Failed: tls connection init failed: received corrupt message of type InvalidContentType`. Service `SqlAuditPlatformControl` is Running and configured with `--http-addr 127.0.0.1:8080` (plain HTTP, no TLS); `http://127.0.0.1:8080/api/version` answers 401. v0.1.70 changed desktop `DEFAULT_API_BASE` to `https://127.0.0.1:8080` while the installed local service still serves HTTP on loopback.
- S2 User correction (verbatim): "ok pero debe de ser desde el proceso de instalacion usar la que se define ahi," — the desktop must use the API address defined by the installation process, not a hardcoded default that disagrees with the installed service.
- S3 Installer contract (platform_setup): during host install/upgrade, write the effective console/API base URL defined in `InstallConfig.http_addr` (`plan::console_url`) to a user-readable config file `%APPDATA%\SQL Audit Platform\api-base.txt` (plain text, trimmed URL, newline, UTF-8), next to the copied `admin.token`; remove it on uninstall. Use a plan helper `user_api_base_path_in(appdata)`/constant; tests for path + content (loopback/default, custom port, 0.0.0.0 -> 127.0.0.1). Keep existing token/ACL/shortcut behavior unchanged.
- S4 Desktop resolution: `desktop/src/api.rs` `resolve_api_base` precedence: explicit `--api` arg > `SQLAUDIT_API` env > installer config file (`%APPDATA%\SQL Audit Platform\api-base.txt`; Unix analog XDG config path `~/.config/sql-audit/api-base.txt`) > `DEFAULT_API_BASE`. Config file is read via a pure/testable path (env injection) and validates http:// or https:// URL; empty/invalid/whitespace ignored with fallback to DEFAULT_API_BASE. Explicit `--api`/env never fall back. All unit tests must be deterministic regardless of whether the developer machine has an installer config file (inject/read via pure function; existing tests calling `resolve_api_base` must use None/injected config). Log the resolved base as before (no secrets). Keep `DEFAULT_API_BASE = https://127.0.0.1:8080` for no-installer cases (e.g., remote/dev); installer-written local default is `http://127.0.0.1:8080` matching the installed service.
- S5 Optional: TUI default URL also prefill from installer config when no `--url`/env/profile URL (if simple and tested); otherwise report as out of scope.
- S6 Release: docs update (`api-base.txt`, desktop resolution precedence, installer), CHANGELOG 0.1.71 notes + embedded copy, Makefile VERSION 0.1.71, rebuild web bundle if needed (no web changes), closure suites and publish hotfix.

## Tasks
- T1 (S3) platform_setup writes/removes `api-base.txt` + tests. Writer A.
- T2 (S4) desktop `resolve_api_base` reads installer config + tests; deterministic existing tests; optional TUI. Writer B.
- T3 (S6) Docs, CHANGELOG/bump 0.1.71, closure suites, publish. Parent.

## Log
- L1 Symptom S1 and user correction S2; contract S3-S6; WIP patch for an earlier scheme-fallback experiment preserved outside the repo at `/tmp/api_scheme_fallback_wip.patch` and reverted before this work.

- L2 v0.1.71 published: commits 7b6649b (installer api-base.txt), ec51cc4 (desktop/TUI resolver), da14189/dc9bd1a/1eb4b65 (notes/bump/docs), ed94d5a (ES i18n + test locale); CI green on ed94d5a; tag v0.1.71; Release success 16m09s; gh release v0.1.71 9 assets verified.
