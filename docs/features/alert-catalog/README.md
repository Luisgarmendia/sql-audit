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
| `after_failures`, `outside_schedule` | the template's [rule condition](#rule-conditions); absent on the other templates |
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
| `after_failures` | only `bfok`: replaces the whole object `{"count": 5, "window_seconds": 300}` |
| `outside_schedule` | only `offhours`: replaces the whole object `{"days": [...], "from": "08:00", "to": "18:00"}` |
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

All windows are 600 s, except `bfok` and `offhours`: 3600 s (see
[late events](#late-events)).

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
| `bfok` | successful `LOGIN_SUCCEEDED` with `after_failures` 5 in 300 s | principal, client host | 1 | login |
| `offhours` | successful events of category `permission` with `outside_schedule` Monday to Friday 08:00-18:00 | principal, instance | 1 | permission |

## Rule conditions

Two optional fields of any alarm rule, on top of its filter. Consoles get them
from the template, send them on activation, create, update and
`POST /api/alarm-rules/preview` (omitted there means no condition), and get
them back on the rule and on the incident detail `rule`. They are absent when
unset. `PUT` without the field keeps it (older clients cannot erase it),
`null` removes it, an object replaces it whole. Unknown keys are rejected.
The saved-rule preview, incidents, their events and breakdown apply them.

### `after_failures`: `{"count": 5, "window_seconds": 300}`

An event counts only when it is a successful login that follows at least
`count` failed ones of the same principal and client host in the
`window_seconds` before (inclusive), with no successful login in between.
Logouts are neither. A rule whose filter does not select successful logins never matches. It is the definition of the `brute_force_success` report
(which therefore ignores logouts too). The rule's `threshold` counts such
successes, so two successes in a row count once. Failures are read from the
rule's `instance` filter, or from every instance without one. Incident events
list the successes, not the failures.

Errors (400): `after_failures count must be positive`, `after_failures
window_seconds must be 1 to 86400`, each after `invalid alarm rule: `.

### `outside_schedule`: `{"days": ["mon", "tue"], "from": "08:00", "to": "18:00"}`

An event counts only outside the weekly schedule, read as wall-clock time in
the platform time zone (the current setting, DST included). `days`: `mon` to
`sun`, the days a period starts on. `from` (inclusive) is `00:00` to `23:59`,
`to` (exclusive) `00:00` to `24:00`; they must differ. A `to` before `from`
ends the next day: `["fri"]`, `22:00`, `06:00` allows Friday 22:00 to Saturday
06:00. Errors name `outside_schedule days`, `from`, `to`, or `from and to must
differ`.

The `off_hours_permission_change` report uses the same default schedule, but
also counts category `admin` and failed changes; the template counts
successful `permission` events only.

### Late events

Agents deliver in batches and after outages. Every evaluation recomputes over
the events stored by then, so the order of arrival does not matter, failures
stored after their success included. An event (for `bfok`, the success and
its failures) is alerted if it is stored before the event's own time plus the
rule's `window_seconds`, less one evaluation interval (30 s by default): with
the default 3600 s, up to about one hour late. **Later than that there is no
alert**; the reports still show it. A control plane that is stopped longer
misses them the same way. A longer window allows more delay and also keeps
incidents active longer.

What was alerted is kept in the incidents, so restarts and later ticks do not
repeat it. Resolving an incident of a rule with a condition does not reopen it
for the same events (other rules keep their behaviour). As for every rule,
further matches of the same group, until it is quiet for a whole window, are
recorded on the resolved incident without a new notification (one "sigue
ocurriendo" after 24 h).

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
- A control plane older than this release ignores `after_failures` and
  `outside_schedule`: `bfok` would fire on every successful login and
  `offhours` on every permission change. Disable them before a downgrade.
