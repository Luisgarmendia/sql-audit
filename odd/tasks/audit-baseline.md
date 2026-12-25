# Audit baseline, before/after changes and high-risk events (v0.1.49)

Changes to configuration, ownership, roles and permissions must tell what changed and what the value was before so the administrator can roll back, and the general audit must record permission changes on tables plus new high-risk templates.

## Specs

- S1 User request (verbatim): "Mira las alertas de cambios en el servidor debe de decirme que cambio y y que habia para poder hacer rolback"
- S2 User (verbatim): "Todas me parecen importante y necesarias dame el flujo de trabajo para poder implementarlas y no dejar que sea mas de la 1.47 para que salga" — roadmap approved in order, including: config/permissions baseline with before/after and rollback, object-level GRANT/REVOKE/DENY on tables, and new high-risk templates (TRUSTWORTHY, CLR, ownership, roles...).
- S3 Baseline snapshot: the agent reads, read-only and with the documented permissions, a baseline of server configuration (`sys.configurations`), server permissions and role members, logins summary, database options (TRUSTWORTHY, chaining, state, owner) and database permissions/role members, and reports it periodically and on demand. Control plane keeps the latest snapshot and a history of changes (before → after, when detected; who/statement when an audit event matches).
- S4 Before/after on change alerts: the server-configuration alert (and the baseline-change alert) says what changed, the value before and after, and the suggested T-SQL to roll back where it can be derived safely (e.g. `EXEC sp_configure 'xp_cmdshell', 0; RECONFIGURE`); when the previous value is unknown it says so, never invents it. Same before/after block in incident detail web and desktop.
- S5 Baseline-change alert: a new recommended template notifies when the baseline differs from the previous one (things done outside the audit groups or while audit was off), with the list of changes (before → after) and the same rollback help; first snapshot of an instance is a baseline, not an alert.
- S6 `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` in `server-spec` so `GRANT/REVOKE/DENY` on tables are audited; existing instances report it as informative (outdated script) until `server-spec` is re-run, like `LOGIN_CHANGE_PASSWORD_GROUP`, not as critical drift.
- S7 New recommended alert templates: TRUSTWORTHY ON, CLR assembly created/altered (dangerous permission level), ownership changes, privileged server roles — each with preview, coverage gaps and activation like the others.
- S8 Limits and permissions measured on SQL Server 2022: document what the agent login can read with the permissions script and which audit groups/actions each template needs.

## Tasks

- T1 Live probe on SQL Server 2022: catalogs readable with the agent login and permissions script; audit events/actions/categories for TRUSTWORTHY, assemblies, ALTER AUTHORIZATION/ownership, server role changes, OLE automation; volumes and caps.
- T2 proto + agent snapshot RPC/sender + permissions required; control plane ingest/store, history, diff.
- T3 Config alert enrichment (parse sp_configure/RECONFIGURE + previous value from baseline) and baseline template + engine/incident support.
- T4 server-spec group + drift expectation; new templates; docs; tests.
- T5 web + desktop baseline/incident before-after block and change view.
- T6 Independent verifier, notes, CI, publish v0.1.49.

## Log

- L1 "Mira las alertas de cambios en el servidor debe de decirme que cambio y y que habia para poder hacer rolback"
- L2 "Todas me parecen importante y necesarias dame el flujo de trabajo para poder implementarlas y no dejar que sea mas de la 1.47 para que salga"
- L3 "A bueno sigue ese flujo hasta que tengas implementado toda la lista en el orden cronologico definido en el plan de mejoras. No pares hasta terminar todas solo dejemos lo del SIEM por si acaso."
- L4 Official docs consulted: SQL Server Audit action groups (SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP covers GRANT/REVOKE/DENY on schema-scoped objects such as tables; SCHEMA_OBJECT_CHANGE_GROUP DDL; DATABASE_OWNERSHIP_CHANGE_GROUP / SERVER_OBJECT_OWNERSHIP_CHANGE_GROUP for owner changes); sys.configurations; sys.server_permissions; sys.server_role_members; sys.databases.
