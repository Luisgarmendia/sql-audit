# Recommended alarm catalog

Ready-made alarm templates an administrator can preview and activate. Nothing
is activated by itself, and an upgrade never changes, re-creates or deletes a
user's rules. The catalog is code (`control-plane/internal/rules/catalog.go`);
the handlers are in `control-plane/internal/api/alarm_templates.go`.

## API

### `GET /api/alarm-templates` (read-only)

An array, in catalog order:

| Field | Content |
|---|---|
| `key` | stable template key |
| `name`, `explanation` | `{"es": "...", "en": "..."}` |
| `severity` | `medium`, `high` or `critical`; catalog information only, alarm rules have no severity |
| `filter`, `group_by`, `threshold`, `window_seconds` | the rule the template makes, without the values from `inputs` |
| `categories` | audit categories an instance must collect (may be `[]`) |
| `inputs` | `[{"name": "...", "required": false}]`; names are body fields below |
| `active` | a rule made from this template exists, enabled or not |
| `rule_id`, `rule_enabled` | that rule, or `null` |
| `coverage_gaps` | `[{"instance_id": "...", "missing_categories": ["ddl"]}]`, `[]` when covered |

Coverage compares the categories configured for each instance with the ones the
template needs. It does not inspect the audit specifications SQL Server really
has (see agent health for drift).

### `POST /api/alarm-templates/{key}/preview` and `/activate` (admin only)

Body (`application/json`, every field optional unless the template requires it,
unknown fields rejected):

| Field | Meaning |
|---|---|
| `name` | rule name; default is the Spanish template name |
| `threshold`, `window_seconds` | override the template values |
| `silence_minutes` | default 0 |
| `channel_ids` | notification channels; none means the rule only logs |
| `accounts` | required for `restore` (authorized accounts) and `ssms` (application accounts), 1 to 20; rejected elsewhere |
| `exclude_principals` | up to 20 principals to leave out; only where `inputs` lists it |
| `range` | preview only: `1h`, `24h` (default), `7d`, `30d`, `all` |

`preview` stores nothing and answers the same shape as
`POST /api/alarm-rules/preview`; `name` and `channel_ids` have no effect on it.

`activate` answers 201 with a normal alarm rule carrying `template_key`. It can
be edited, disabled and deleted like any other rule.

| Status | `error` |
|---|---|
| 400 | `invalid alarm rule: accounts is required for template <key>` and the other validation messages |
| 404 | `alarm template not found` |
| 409 | `alarm template already active` |

A template is active in at most one rule: a second copy would open a second
incident and notification for the same events. To vary it, edit the rule, delete
it and activate again, or create a custom rule.

## Templates

All windows are 600 s.

| Key | Condition | Group by | Threshold | Categories |
|---|---|---|---|---|
| `brute` | action `LOGIN_FAILED` | principal | 5 | login |
| `spray` | action `LOGIN_FAILED` (counts failures, not distinct users) | client host | 10 | login |
| `sa` | `LOGIN_SUCCEEDED`, principal `sa` (any case) | instance, client host | 1 | login |
| `xp` | action `EXECUTE`, object ending in `xp_cmdshell` | principal, instance | 1 | dml |
| `sysadmin` | successful `ADD_MEMBER`, object `sysadmin`, `securityadmin` or `db_owner` | principal, instance | 1 | permission |
| `login` | successful login create/alter actions; statement contains `login` and `create` or `alter`, not ` user `, and does not start with `create server` | principal, instance | 1 | permission, ddl |
| `audit` | successful `ALTER_OBJECT`/`DROP_OBJECT`; statement contains `audit` and `server` or `database`, not `server role` | principal, instance | 1 | admin, ddl |
| `drop` | successful `DROP_TABLE` or `DROP_DATABASE` | principal, instance | 1 | ddl |
| `ddl` | category `ddl`, action not `ALTER_SCHEMA` | principal | 20 | ddl |
| `config` | successful, category `admin`, statement contains `sp_configure` or `reconfigure` | principal, instance | 1 | admin |
| `restore` | `BACKUP`, `BACKUP_LOG` or `RESTORE`, principal not in `accounts` | principal, instance | 1 | admin |
| `linked` | successful, category `ddl`/`admin`, statement contains `sp_addlinkedserver` | principal, instance | 1 | admin, ddl |
| `denied` | failed operations, logins included | principal | 20 | none |
| `ssms` | `LOGIN_SUCCEEDED`, principal in `accounts`, application contains `Management Studio` | principal, client host | 1 | login |

## Evidence

Captured from Microsoft SQL Server 2022 (RTM-CU28) 16.0.4325.4,
Developer Edition on Linux (the `2022-latest` image). The audit was created
with the generated `server-audit` and `server-spec` scripts, all categories
and a Linux `audit_path`; the only extra step was creating the audit folder.
Rows were read with the agent's `SqlServerSource`, so they went through
`sqlserver_map.rs`. The events are in
`control-plane/internal/rules/testdata/sqlserver2022_observed.json` and
`catalog_test.go` runs them through the engine.

| Action | Arrives as (`action_id`/`class_type`) | Audit group (category) |
|---|---|---|
| `ALTER SERVER ROLE ... ADD MEMBER`, `sp_addsrvrolemember` | permission `ADD_MEMBER` `APRL/SG`, object = role | `SERVER_ROLE_MEMBER_CHANGE_GROUP` (permission) |
| `ALTER ROLE ... ADD MEMBER`, `sp_addrolemember` | permission `ADD_MEMBER` `APRL/RL`, object = role | `DATABASE_ROLE_MEMBER_CHANGE_GROUP` (permission) |
| `CREATE LOGIN`, `sp_addlogin` | ddl `CREATE_OBJECT` `CR/SL` | `SERVER_PRINCIPAL_CHANGE_GROUP` (permission) |
| `ALTER LOGIN` disable, enable, policy, defaults, rename | permission, one action per kind (`LGDA`, `LGEA`, `PWPL`, `LGDB`, `LGLG`, `LGNM`) | `SERVER_PRINCIPAL_CHANGE_GROUP` (permission) |
| password reset, own change, unlock, `sp_password` | permission `PWR`, `PWCS`, `PWU` | `LOGIN_CHANGE_PASSWORD_GROUP` (**not generated**) |
| `ALTER`/`DROP` audit and audit specifications | ddl `ALTER_OBJECT`/`DROP_OBJECT` `AL`,`DR` / `A`,`SA`,`DA` | `AUDIT_CHANGE_GROUP` (admin) |
| `RECONFIGURE` | admin `ALTER_SETTINGS` `ALST/SR` | `SERVER_OPERATION_GROUP` (admin) |
| `sp_configure` | dml `EXECUTE` on `sys.sp_configure`, also when it only reads | `SCHEMA_OBJECT_ACCESS_GROUP` (dml) |
| `sp_addlinkedserver` | ddl `CREATE_OBJECT` `CR/SR`, plus dml `EXECUTE` rows | `SERVER_OBJECT_CHANGE_GROUP` (admin) |
| SSMS connection | login `LOGIN_SUCCEEDED`, application name as sent | `SUCCESSFUL_LOGIN_GROUP` (login) |

What the capture showed beyond the names:

- SQL Server masks passwords in `CREATE`/`ALTER LOGIN` as `'******'` and
  records only the procedure name for `sp_addlogin`, `sp_password` and
  `sp_addlinkedsrvlogin`.
- `CREATE USER` and `CREATE SERVER ROLE` also arrive as `CREATE_OBJECT`.
- A denied statement usually arrives with `success = false`; a denied
  `sp_configure` still shows a successful `EXECUTE`, and a duplicate
  `sp_addlinkedserver` a successful `CREATE_OBJECT`.
- `RESTORE VERIFYONLY` and `HEADERONLY` arrive as `RESTORE`, so `restore`
  counts them.
- Temporary tables and table variables produce no event.

## Limits

- **Password changes are not audited by the generated scripts**: they need
  `LOGIN_CHANGE_PASSWORD_GROUP`, which `server-spec` does not add. `login`
  matches them only when the audit has that group, and the coverage warning
  cannot tell.
- Not confirmed: other SQL Server versions and SQL Server on Windows, Windows
  logins, a real SSMS client (the application names were set by a test client),
  and `xp` on Windows. On Linux `xp_cmdshell` cannot be enabled; a blocked
  call was still recorded as `EXECUTE` with `success = true`, so `xp` is
  unchanged.
- `login` and `audit` match words in the statement. `login` misses a login
  whose name or statement contains ` user `; an object whose name contains
  these words (for example a linked server dropped with `sp_dropserver` and
  named `audit`) can match by mistake.
- `sp_configure` without `RECONFIGURE` changes nothing and is not matched.
- `ddl` does not count `ALTER SCHEMA ... TRANSFER` (its transfer is a
  permission event).
- A linked server created with `CREATE SERVER` or from another tool that does
  not call `sp_addlinkedserver` is not matched.
- `xp` needs the `dml` category because SQL Server Audit reports the execution
  as `EXECUTE`. That category also adds `SCHEMA_OBJECT_ACCESS_GROUP` to the
  generated server specification, which is noisy.
- `denied` only sees failures of the categories the instance collects.
- A control plane older than this release cannot evaluate a rule that uses
  `contains_any`.
