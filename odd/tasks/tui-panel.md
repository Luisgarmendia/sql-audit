# TUI triage panel (sqlaudit-tui)
A keyboard-only, full-screen terminal client for the console API, for servers over SSH or Windows Server Core: read the main views quickly and act on alarms. Mockup approved by the user as a gentle_ui html page (navable: 1 Panel, 2 Audit log, 3 Alarmas, 4 Agentes, with detail panes and a status bar).

## Specs
- S1 User request (verbatim): "Una pregunta, crees que pueda hacer la app bueno el panel en modo consola para queben linux me funcione? O como ll vez muy descabellado ?" then "Ok dale". Proposal accepted: ratatui + crossterm (same base as the agent console), shared API client with the desktop app, new binary `sqlaudit-tui`, stage 1 read-only (Panel, Audit log, Alarmas, Agentes), stage 2 actions.
- S2 Foundation: new binary `sqlaudit-tui` in the desktop package (so it reuses `desktop/src/api.rs` and models: add a library target for the shared modules rather than duplicating code). Connection settings from flags `--url`, `--token-file`, `--insecure` (bad cert), env `SQLAUDIT_URL` / `SQLAUDIT_TOKEN_FILE`, and a saved profile `~/.config/sql-audit/tui.conf` (Windows `%APPDATA%\SQL Audit Platform\tui.conf`), file mode 0600, token never shown or logged. A connection screen when there is no saved profile or the profile fails: URL, token (hidden input), save option, "Probar" showing the control plane version and the login result, plain-language errors. Footer: `? ayuda · r actualizar · q salir`.
- S3 Layout: left nav (1 Panel, 2 Audit log, 3 Alarmas with open count, 4 Agentes with warn/critical count), main content, bottom status bar with connection state, freshness and key hints (truncating first). Keys: 1-4 switch, Tab/Shift+Tab focus, j/k and arrows move, Enter opens/closes detail, / filters, Esc closes, r refreshes (respect the auto-refresh interval), ? help overlay, q quit (confirm only when unsaved text exists). Resizes cleanly (80x24 minimum, wide screens use the extra width). NO_COLOR respected.
- S4 Panel: totals for the range, per-database, top objects, top applications, audit health card per instance (status chip, main reason, last report; Enter opens Agentes filtered by that instance).
- S5 Audit log: filters (search text, range, instance, database, category, outcome, statement search), paginated table (time, category, action, principal, object, database, result), detail pane (principal, host, database user, session as, object, rows affected, duration, transaction, statement), `e` expands related events when opened from an incident, `c` copies the JSON event, `o` opens the same filtered view in the browser when a console URL is known.
- S6 Alarmas: incidents/rules tabs, filters (rule, status), incident table, detail pane (severity, window, threshold, peak, notified, notes count), related events paginated, top actions, activity and notes, and stage 2 actions visible but disabled with a hint until implemented: `a` acknowledge, `x` resolve, `s` silence, `n` note, `e` exclusion.
- S7 Agentes: table (instance, state, health, version, last report), detail (reasons, per-path audit status, lag, disk, last error, drift findings, followed coverage), `l` opens the agent logs view filtered by that instance.
- S8 Automation and docs: `sqlaudit-tui --help`, `--version`, `--print-config` (masked), `--check-config` (connects and prints ok/error, exit 0/1) for scripts; README/docs/operations/tui-panel.md with usage and keys.

## Tasks
- T1 S2 foundation: library target, binary skeleton, profile and login, layout, keys, status bar, help overlay (+tests) — pending
- T2 S4 Panel screen — pending (after T1)
- T3 S5 Audit log screen with detail — pending (after T1)
- T4 S6 Alarmas screen with detail (read-only) — pending (after T1)
- T5 S7 Agentes screen with detail and agent logs link — pending (after T1)
- T6 S8 automation flags and docs, then visual check and release with stage 2 actions as a follow-up — pending

## Log
- L1 "Ok dale" after the approved mockup (gentle_ui html "Panel TUI: boceto navegable", id tui-panel-mock).
- L2 Decisions: ratatui + crossterm, share the desktop API client through a library target, stage 1 read-only on all four screens, stage 2 actions later with confirmation.
