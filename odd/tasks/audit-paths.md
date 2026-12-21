# Audit path discovery and multi-path reading
Read every relevant SQL Server audit file path, discovered from the server, with new paths picked up automatically.

## Specs
- S1 User request (verbatim): "si lo que puedes poner es mira, en el proceso de instalacion del agente poner una opcion de descubrir rutas y seleccionar las que crea que son relevantes para este sistema, tambien las nuevas automaticamente las detecte"
- S2 Decision (user, 2026-12-17): discover the audit paths from SQL Server during agent installation, let the operator select the relevant ones, and detect new ones automatically. Application/security log audits (Windows event log) are out of scope: `sys.fn_get_audit_file` reads only file audits.
- S3 Agent contract (T1):
  - `AUDIT_PATH` in `agent.conf` accepts one pattern or several separated by `;` (for example `F:\SQLAudit\*.sqlaudit;G:\Audit\*.sqlaudit`), or the token `AUTO`.
  - `AUDIT_PATH=AUTO` means: read every enabled file audit reported by SQL Server. Discovery queries `sys.server_audits` (name, is_state_enabled) joined with `sys.server_file_audits` (log_file_path) on `audit_id`; file audits get the pattern `<log_file_path>\*.sqlaudit`. Audits that are not file audits are listed as unsupported and never read.
  - Optional `AUDIT_EXCLUDE`: `;`-separated audit names to skip, applied only in AUTO mode.
  - Re-discovery runs at startup and every 6 hours: new enabled file audits are added automatically in AUTO mode, removed ones stop being read, and the cursor for a removed path is kept so a reappearing path resumes.
  - The persisted cursor is keyed by the full audit path plus file name, so two directories with equal file names never collide. Events are never read twice from a path.
  - `agent-bin --discover-audits --config <file>` prints JSON `[{"audit_name","path","enabled","file_audit"}]` for the configured SQL connection and exits 0, or exits non-zero with a clear error. This is what the installer calls.
  - Explicit `AUDIT_PATH` keeps working exactly as today (one pattern), and an empty value is a configuration error.
- S4 Installer contract (T2): the agent setup offers "Descubrir rutas de auditoría" after the SQL connection is known. It runs the discovery command, lists each audit (name, path, enabled, supported) with checkboxes (enabled file audits preselected), and writes `AUDIT_PATH=AUTO` plus `AUDIT_EXCLUDE` for the unselected names when "detectar nuevas automáticamente" is checked (default), or the explicit `;` list when it is not. The step is skippable (keeps the manual field), reports discovery errors without blocking the install, and never writes SQL Server.

## Tasks
- T1 S3 Rust agent: discovery, multi-path reading, per-path cursor, AUTO/list/exclude config, `--discover-audits`, tests - route: Rust writer - pending
- T2 S4 installer: discovery and selection step in the agent setup - route: desktop installer writer - pending
- T3 S3/S4 independent verification - route: verifier - verified with one corrected blocker (B1 stdout purity, 724bcf9); independent recheck was inconclusive, covered by parent evidence and source inspection

## Log
- L1 S1 request received.
- L2 S2 decision: install-time discovery with selection plus automatic re-discovery; event-log audits out of scope.
- L3 S3/S4 contracts written by the parent from the existing agent source design (`AUDIT_PATH` single pattern, file/offset cursor) and SQL Server catalog views.
- L4 Independent verification of ffd740e: S3 mostly met, S4 met except the JSON parse. Blocker B1: `--discover-audits` mixed tracing lines into stdout, so the installer could not parse it on a real server (reproduced with a fake TDS responder). Corrected in 724bcf9 (discovery logs to stderr, stdout is the JSON document plus newline) with unit tests. Parent recheck at 724bcf9: agent workspace and sqlaudit-agent-setup suites pass (58), stdout-purity test passes, source inspection confirms the routing. The independent recheck session ended without a verdict (inconclusive, not a pass).
- L5 Non-blocking advisories from verification: deleting or corrupting `<buffer>.cursor.paths` can reassign path namespaces so the control plane dedup may drop old events; a stale `AUDIT_EXCLUDE` stays in explicit mode (ignored by the agent); disabled file audits can be selected in the installer but are never read; one unreachable `needs SQL connection settings` branch. Unix-only 0600/fsync and the live UI remain untested on this Windows host.
