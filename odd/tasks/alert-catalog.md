# Recommended alert catalog
Ship a catalog of common alerts the user can preview and activate. Today `alarm_rules` starts empty and there are no templates.
Starts after `odd/tasks/reports-hardening.md` server tasks: both edit `control-plane/internal/{store,api}`.

## Specs
- **S1 Catalog**: templates live in code, versioned with the release, and are served by the API with a stable key, ES/EN name and explanation, severity, filter, group, threshold, window, and the audit categories they need. Nothing is activated automatically and an upgrade never changes, re-creates or deletes a user's rules.
- **S2 Activation**: activating creates a normal rule (editable, deletable) that remembers its template key, after the user adjusts threshold, exclusions and channels. Admin only. The catalog shows which templates are already active.
- **S3 Preview**: before activating, show how many times it would have fired on recent stored events, using the existing rule preview.
- **S4 Coverage**: warn when an instance does not audit a category the template needs, because the alert would never fire there.
- **S5 Ready templates (14)**:
  - brute: 5 failed logins / 10 min per principal
  - spray: 10 failed logins / 10 min per client host (counts failures, not distinct users; the text must say so)
  - sa: any successful login as `sa`
  - xp: any xp_cmdshell execution
  - sysadmin: member added to sysadmin, securityadmin or db_owner
  - login: CREATE LOGIN or ALTER LOGIN
  - audit: an audit is altered or dropped
  - drop: DROP TABLE or DROP DATABASE
  - ddl: 20 DDL / 10 min per principal
  - config: sp_configure or RECONFIGURE
  - restore: backup or restore by an account outside the user's authorized list (list required)
  - linked: linked server created
  - denied: 20 failed operations / 10 min per principal
  - ssms: an application account from the user's list connects with SSMS (list required)
- **S6 Engine extensions (4)**:
  - bfok: success after 5 failures within 5 min, same principal and client host
  - offhours: permission change outside Mon-Fri 08:00-18:00 in a configurable zone
  - newhost: first access of a principal from a client host, with a learning period so activation does not flood
  - massread: more than N rows in one statement; row counts are only in `raw` and may be absent on old SQL Server versions, which the UI must state
- **S7 Evidence**: action and statement conditions are checked against the event shapes the agent really emits, not assumed names. Alternatives such as `DROP TABLE` or `DROP DATABASE` need OR, which the engine only has through `in` on whole values.
- **S8 Consoles**: "Recomendadas" section in Alarmas on web and desktop.

## Tasks
- [x] T1 S1-S5, S7 catalog, activation and coverage API - worker + verifier if it needs a migration - commit:
- [ ] T2 S8 web - worker - commit:
- [ ] T3 S8 desktop - worker - commit:
- [x] T4 S6 bfok and offhours - worker + verifier - commit:
- [x] T5 S6 newhost and massread - worker + verifier - commit:

## Log
- L1 User request: "como podemos hacer para tener alertas predeterminadas y mas comunes que no tengo contempladas"
- L2 Agent proposed 18 alerts in two stages (14 with the current engine, then 4 needing extensions) and asked whether to start after the reports fixes. The user selected all 18 rows in the table.
- L3 Finding (live, SQL Server 2022): the audit the product generates reports 0 rows for every statement. Row counts only arrive with `BATCH_COMPLETED_GROUP`, which records every batch of every session. `massread` is therefore listed only once an instance has sent row counts; enabling that group is the administrator's choice.
