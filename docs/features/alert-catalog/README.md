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
| `sysadmin` | `ADD_MEMBER`, object `sysadmin`, `securityadmin` or `db_owner` | principal, instance | 1 | permission |
| `login` | login create/alter actions, statement contains `create login` or `alter login` | principal, instance | 1 | permission, ddl |
| `audit` | `ALTER_OBJECT`/`DROP_OBJECT`, statement contains `server audit` or `database audit specification` | principal, instance | 1 | admin, ddl |
| `drop` | `DROP_TABLE` or `DROP_DATABASE` | principal, instance | 1 | ddl |
| `ddl` | category `ddl` | principal | 20 | ddl |
| `config` | category `admin`, statement contains `sp_configure` or `reconfigure` | principal, instance | 1 | admin |
| `restore` | `BACKUP`, `BACKUP_LOG` or `RESTORE`, principal not in `accounts` | principal, instance | 1 | admin |
| `linked` | category `ddl`/`admin`, statement contains `sp_addlinkedserver` | principal, instance | 1 | admin, ddl |
| `denied` | failed operations, logins included | principal | 20 | none |
| `ssms` | `LOGIN_SUCCEEDED`, principal in `accounts`, application contains `Management Studio` | principal, client host | 1 | login |

## Limits

- The event shapes of `sysadmin` (role in the object name), `login`, `audit`,
  `config`, `linked` (statement text) and `ssms` (application name) follow the
  agent's mapping and SQL Server's documented behaviour, but have not been
  confirmed against events captured from a real server.
- Statement conditions match the text as written: extra spaces or comments
  between words (`CREATE  LOGIN`) are not matched, and `sp_addlogin` is not
  matched unless SQL Server records it as `CREATE LOGIN`.
- A linked server created with `CREATE SERVER` or from another tool that does
  not call `sp_addlinkedserver` is not matched.
- `xp` needs the `dml` category because SQL Server Audit reports the execution
  as `EXECUTE`. That category also adds `SCHEMA_OBJECT_ACCESS_GROUP` to the
  generated server specification, which is noisy.
- `denied` only sees failures of the categories the instance collects.
- A control plane older than this release cannot evaluate a rule that uses
  `contains_any`.
