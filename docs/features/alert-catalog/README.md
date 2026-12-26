---
title: Recommended alarm catalog
owner: TBD
sources:
  - control-plane/internal/rules/catalog.go
  - control-plane/internal/api/alarm_templates.go
  - control-plane/internal/rules/engine.go
  - control-plane/internal/store/alarms.go
verified: db5df24
status: current
---

# Recommended alarm catalog

Ready-made alarm templates an administrator can preview and activate. Nothing
is activated by itself, and an upgrade never changes, re-creates or deletes a
user's rules. The catalog is code (`control-plane/internal/rules/catalog.go`);
the handlers are in `control-plane/internal/api/alarm_templates.go`.
`GET /api/alarm-templates` normally lists 23 templates (`classified` last);
`massread` is included only when [offered](#row-counts).

## API

### `GET /api/alarm-templates` (read-only)

An array, in catalog order: (`massread` only when [offered](#row-counts)):

| Field | Content |
|---|---|
| `key` | stable template key |
| `name`, `explanation` | `{"es": "...", "en": "..."}` |
| `severity` | `medium`, `high` or `critical`; catalog information only, alarm rules have no severity |
| `filter`, `group_by`, `threshold`, `window_seconds` | the rule the template makes, without the values from `inputs` |
| `after_failures`, `outside_schedule`, `first_seen`, `rows_over`, `classified` | the template's [rule condition](#rule-conditions); absent on the other templates |
| `categories` | audit categories an instance must collect (may be `[]`) |
| `inputs` | `[{"name": "...", "required": false}]`; names are body fields below |
| `active` | a rule made from this template exists, enabled or not |
| `rule_id`, `rule_enabled` | that rule, or `null` |
| `coverage_gaps` | `[{"instance_id": "...", "missing_categories": ["ddl"], "missing_data": ["row_counts"], "message": "..."}]`, `[]` when covered. `missing_categories` may be `[]`; `missing_data` is present for [`massread`](#row-counts) (`row_counts`) and [`baseline`](#baseline-changes) (`baseline`, with `message: "sin línea base"`) |

Coverage compares the categories configured for each instance with the ones the
template needs. It does not inspect the audit specifications SQL Server really
has (see agent health for drift).

### `POST /api/alarm-templates/{key}/preview` and `/activate` (admin only)

Body (`application/json`, every field optional unless the template requires it,
unknown fields rejected):

| Field | Meaning |
|---|---|
| `name` | rule name; default is the template name in the request language (`Accept-Language`, then `SQLAUDIT_LANG`, default Spanish) |
| `threshold`, `window_seconds` | override the template values |
| `silence_minutes` | default 0 |
| `channel_ids` | notification channels; none means the rule only logs |
| `accounts` | required for `restore` (authorized accounts) and `ssms` (application accounts), 1 to 20; rejected elsewhere |
| `exclude_principals` | up to 20 principals to leave out; only where `inputs` lists it |
| `after_failures` | only `bfok`: replaces the whole object `{"count": 5, "window_seconds": 300}` |
| `outside_schedule` | only `offhours`: replaces the whole object `{"days": [...], "from": "08:00", "to": "18:00"}` |
| `first_seen` | only `newhost`: `{"learning_days": 7}` |
| `rows_over` | only `massread`: a number, default 10000 |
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

All windows are 600 s, except `bfok`, `offhours`, `newhost`, `massread`, `classified` and `baseline`: 3600 s (see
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
| `newhost` | successful `LOGIN_SUCCEEDED` with `first_seen` 7 days | principal, client host | 1 | login |
| `massread` (offered only with [row counts](#row-counts)) | successful events with `rows_over` 10000 | principal, instance | 1 | admin, dml |
| `trustworthy` | category `ddl`, action `ALTER_DATABASE`, statement contains `trustworthy` | principal, instance | 1 | ddl |
| `clr` | category `admin`, action `EXTERNAL_ACCESS_ASSEMBLY` or `UNSAFE_ASSEMBLY` (intento: may have failed; SAFE assemblies excluded) | principal, instance | 1 | admin |
| `ownership` | category `permission`, action `TAKE_OWNERSHIP` | principal, instance | 1 | permission |
| `serverrole` | category `permission`, action `ADD_MEMBER` or `DROP_MEMBER`, statement contains `server role` (database roles excluded) | principal, instance | 1 | permission |
| `baseline` | changes between baseline snapshots of the instance (no audit filter, no inputs), see [Baseline changes](#baseline-changes) | instance | 1 | none |
| `classified` | successful category `dml` events on classified tables with `classified: true` (no inputs) | principal, object, instance | 1 | dml |

The `config` and `linked` templates also exclude the actions
`BATCH_COMPLETED`, `SENSITIVE_BATCH_COMPLETED` and `RPC_COMPLETED` from their
filter, so a batch statement that only mentions `sp_configure` or
`sp_addlinkedserver` cannot fire them. The statement-matching templates
(`trustworthy`, `serverrole`) never fire on batch rows either: batch/RPC rows are
hidden from ordinary rule evaluation and the filters select their exact actions.

### Baseline changes

The `baseline` template evaluates `baseline_changes` instead of audit events.
Agents send a baseline snapshot at startup and every 6 hours
(`ReportBaseline`; sections and encodings in the gRPC and audit ingestion docs).
The first complete snapshot of an instance only seeds the baseline: no changes
and no alert. Every later complete snapshot replaces the stored items and
records changes (`before` null = added, `after` null = removed; retention: latest
5,000 changes per instance and at most 90 days).

### Server configuration alerts (`config`)

The `config` template derives what changed from its matching events. It parses
`sp_configure 'option', value` in the event statement (with or without `EXEC`,
`N'…'`, quoted literals with commas/escaped quotes, numeric values; `@variable`
forms are ignored). Real SQL Server stores `sp_configure` as a dml `EXECUTE` on
`sys.sp_configure` and `RECONFIGURE` as an admin event, so when the matched
statement has no option it looks for a companion dml `EXECUTE` on
`sys.sp_configure` (or a dml statement naming `sp_configure`) in the same
instance, session (`raw.session_id`), principal when present and within 2
minutes. The previous value comes from the latest `baseline_changes` row for
that option with `detected_at` up to 15 minutes after the event whose `after`
matches the new value (using its `before`), otherwise from the current
`baseline_items` value only when parseable and different from the new value,
otherwise null (never a guessed default). When the previous value is known the
rollback is `EXEC sp_configure N'<option>', <before>; RECONFIGURE;` (prefixed
with show advanced options when `is_advanced` is true in the baseline or the
statement mentions advanced; null when the baseline lacks `is_advanced`).
Notification lines show the option, before → after (or "antes desconocido")
and the rollback when present; with no parseable option they say
`configuración del servidor cambiada (RECONFIGURE)` without fake values. The
incident detail `changes` array exposes the same synthesized entries and merges
any stored baseline changes. Other templates are unchanged.

The rule groups by instance. Uncovered changes in its window open an incident
whose `event_count` is the number of changes it covers (table
`alarm_incident_changes`). Covered changes never count again after the incident
is resolved, like every other rule. An active incident is updated as new changes
arrive and resolves after a full window (`window_seconds`) without a covering
change. The notification lists one line per change
`sección · base · clave: antes → después (rollback)`; the incident detail API
carries `changes` (`[]` on normal incidents) with the structured fields and the
same `rollback` hint (null when it cannot be derived safely: "sin rollback
automático"). The template has no inputs, and `POST
/api/alarm-templates/baseline/preview` counts baseline changes in the selected
range instead of events. `GET /api/alarm-templates` reports a coverage gap
`sin línea base` (`missing_data: ["baseline"]`, `message: "sin línea base"`) for
instances that have never sent a snapshot.

Rollback hints are T-SQL derived from the `before` value: `server_config` →
`EXEC sp_configure N'<name>', <before>; RECONFIGURE;` (prefixed with show
advanced options when advanced); `databases` → `ALTER DATABASE [db] SET
TRUSTWORTHY|DB_CHAINING|AUTO_CLOSE|READ_ONLY ON|OFF;` for the changed flags;
role memberships → `ALTER SERVER ROLE [role] ADD|DROP MEMBER [member];` or
`USE [db]; ALTER ROLE [role] ADD|DROP MEMBER [member];`; permissions →
`GRANT`/`REVOKE`/`DENY` when class (`SERVER`/`DATABASE`), permission and grantee
are complete, or for `OBJECT_OR_COLUMN` when the value also carries `schema`,
`object` and optional `column` (`ON OBJECT::[schema].[object] ([column])`). For
every permission class an added grant yields `REVOKE`, a removed one restores
the before `GRANT`/`DENY`, and a state change (`GRANT`↔`DENY` or `WITH GRANT`)
emits `REVOKE` then the before state; for `OBJECT_OR_COLUMN` missing
schema/object/column fields or invalid identifiers yield null (never guessed).
`server_config` rollback requires `is_advanced` in the before value JSON and
returns null when it is absent; config-alert rollbacks also show the advanced
options prefix when the statement mentions advanced. Unknown or malformed value
encodings are skipped or yield null, never guessed.

## Rule conditions

Optional fields of any alarm rule, on top of its filter. Consoles get them
from the template, send them on activation, create, update and
`POST /api/alarm-rules/preview` (omitted there means no condition), and get
them back on the rule and on the incident detail `rule`. They are absent when
unset. `PUT` without the field keeps it (older clients cannot erase it),
`null` removes it, an object replaces it whole. Unknown keys are rejected.
The saved-rule preview, incidents, their events and breakdown apply them.

Every rule takes a `window_seconds` of at most 604800 (7 days):
`window_seconds must be at most 604800, got <n>`.

### `after_failures`: `{"count": 5, "window_seconds": 300}`

An event counts only when it is a successful login that follows at least
`count` failed ones of the same principal and client host in the
`window_seconds` before (inclusive), with no successful login in between.
Logouts are neither. Principal and client host are matched ignoring ASCII
case. Rules with `after_failures`, and rules made from the `brute` or `denied`
template, also group `principal` and `client_host` that way; the incident shows
one recorded spelling and keeps it. Every other rule groups them as recorded.
A preview of unsaved rule fields (`POST /api/alarm-rules/preview`) has no
template, so it groups `brute` and `denied` as recorded. A rule whose filter
does not select successful logins never matches. It is the definition of the `brute_force_success` report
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

### `first_seen`: `{"learning_days": 7}`

An event counts only when it is the first successful login of its principal
from its client host that the rule knows of, after the learning period. Logins
without a client host are ignored. `learning_days` is 1 to 365; errors say
`first_seen learning_days must be 1 to 365`.

- **Pairs are global, not per instance:** (principal, client host), so adding
  an instance does not raise one alert per account already using those hosts.
  The rule's filter limits which events teach and alert, so a rule filtered to
  one instance keeps its own pairs. Names are compared ignoring ASCII case.
- **Activation:** the learning period starts at the first evaluation. The
  stored logins are then learnt in steps of 5,000 events, each its own short
  write, so ingest keeps running; an evaluation spends at most 2 s on it and
  continues at the next one, also after a restart. **Nothing alerts until all
  are learnt.** Measured on 1,000,000 events: longest step 240 ms, about 13 s
  of work (a few minutes at the default 30 s interval). During the learning
  period pairs are recorded without alerting. Disabled rules do not learn.
- **Late events:** before alerting, the stored events of that principal are
  checked for an earlier login of the pair, so a login delivered too late to be
  evaluated still counts as seen. A pair alerts at most once.
- **Memory:** table `alarm_first_seen`, one row per pair, in the database, so
  retention, restarts and backup/restore keep it. At most 100,000 pairs per
  rule (about 33 MB); past that the ones not used for longest are dropped, and
  alert again only if no stored event shows them. Deleting the rule deletes it.
  Editing the rule keeps it.
- **Preview:** reads the stored events and writes nothing: the first login of
  each pair that falls in the range and is at least `learning_days` after the
  first stored login. With less history than that it shows 0.
- **Not covered:** a pair whose only earlier login arrived too late to be
  evaluated and was removed by retention before the next one looks new. A
  client host is the address SQL Server reports, so a DHCP change is a new host.
- **Client host values:** observed on 2022 for Linux, TCP logins (SQL and `sa`)
  carry an IP address, `127.0.0.1` for loopback. Shared memory and named pipes
  do not exist there; on Windows SQL Server reports a marker such as `local
  machine` instead of an address (**not confirmed**). A marker is just one
  host: it can alert once per account, never on every local login. An empty
  value is ignored.

### `classified`: `true` or `false` (boolean)

`classified: true` counts only events whose object is a table known in the
inventory of the same instance and database (`schema.table` matched against
the event `object_name`, Unicode case-insensitive) that has at least one
column with a non-empty native `sensitivity_label`, or a non-empty platform
label on its `followed_tables` row. `false` or absent applies no restriction.
When the inventory has no row for the table the condition never matches (it
never guesses). `PUT` accepts `true`, `false`, `null` (removes) or an omitted
field (keeps the stored value). The `classified` template uses
`classified: true` and takes no inputs.

### `rows_over`: `10000`

An event counts only when its statement, batch or call affected or returned
**more** than `rows_over` rows: the larger of `affected_rows` and `response_rows` in `raw`.
Range 1 to 1000000000; errors say `rows_over must be 1 to 1000000000`. The
default 10000 is far above what a transactional statement touches, and catches
bulk reads and changes; lower it for small sensitive tables. An event without
counts never matches.

#### Row counts

Observed on SQL Server 2022 (RTM-CU28) 16.0.4325.4 on Linux, with the
generated `server-audit`, `server-spec` (all categories), `database-spec` and
followed-tables scripts, reading both `sys.fn_get_audit_file` and the agent's
`raw`. SELECT, INSERT, UPDATE, DELETE, MERGE, EXECUTE and a 20,000-row bulk
load:

| Arrives as | Group | `affected_rows` | `response_rows` |
|---|---|---|---|
| `SELECT`, `INSERT`, `UPDATE`, `DELETE`, `EXECUTE` (object access; MERGE and bulk load arrive as these) | generated scripts | always 0 | always 0 |
| `BATCH_COMPLETED` | `BATCH_COMPLETED_GROUP`, **not generated** | rows of the batch: SELECT, INSERT, UPDATE, DELETE, `BULK INSERT`, procedure | rows returned: SELECT, procedure; 0 for changes |
| `RPC_COMPLETED` | same group | rows of the call (measured with a parameterised SELECT) | rows returned |

So on SQL Server the counts exist only with that group, and belong to a whole
batch or RPC call, not to one statement or table. Counts are enabled per
database through the console toggle (`GET/PUT /api/row-counts`, admin for PUT,
viewer for GET); enabling requires the instance to collect `dml` (else 409/400
naming dml) and adds `admin` to its categories. `GET /api/row-counts/script`
returns the idempotent T-SQL the DBA runs in the target database: `USE [db]`,
verify server audit `SqlAuditPlatform` (THROW 50001/50004 when missing/not
visible); if `SqlAuditPlatform_DB` exists bound to a NULL or previous audit,
switch it `WITH (STATE = OFF)` when enabled and drop it; reuse the database
audit specification bound to `SqlAuditPlatform` or create `SqlAuditPlatform_DB`,
switch it `WITH (STATE = OFF)`, add `BATCH_COMPLETED_GROUP` only when missing
and switch it `WITH (STATE = ON)`.
The product agent login lacks `ALTER ANY DATABASE AUDIT` so a DBA must run it;
disabling the toggle removes only the platform row and the SQL group stays until
the DBA removes it.

**Cost:** it records one event per batch and one per RPC call of every session
whose current database is the toggled one, including connect-time `SET`/`USE`
batches and other applications; the statement keeps the full text with literal
values. `BATCH_COMPLETED` is category `admin` and `RPC_COMPLETED` category `dml`.
A long batch split into rows sharing `sequence_group_id` repeats the counts in
every row: they are taken once per group, never summed. The action exclusion
`not_in: [BATCH_COMPLETED, SENSITIVE_BATCH_COMPLETED, RPC_COMPLETED]` in the
`config` and `linked` templates keeps batch text that only mentions
`sp_configure` or `sp_addlinkedserver` from firing them. Batch rows stay stored
but are hidden from event and incident lists by default (`include_batches=1`
shows them for troubleshooting); `raw` counts feed `rows_over`.

**`massread` is offered only when it can work:** it is absent from
`GET /api/alarm-templates`, and preview and activate answer 404 `alarm template
not found`, until some instance has sent a count above zero. An active rule
stays listed. Where it is listed, `coverage_gaps` carries
`missing_data: ["row_counts"]` for each instance that has sent none, and
`missing_categories` for one not collecting `admin` (`BATCH_COMPLETED`) or `dml`
(`RPC_COMPLETED`). It counts each batch once per `sequence_group_id` and
`rows_over` compares the real `affected_rows`/`response_rows`; a massread
incident stores the batch events but its related events list (and breakdown)
show the access events linked to those batches, never batch rows, and its
`event_count` follows that view. The link rule and ambiguity are documented in
[audit ingestion](../audit-ingestion/README.md#row-counts).

Not confirmed: SQL Server 2019 and Windows. Microsoft's column documentation
lists `connection_id` for Azure only, which the observation above contradicts
for SQL Server 2022 (present and non-null, stored in `raw`).

Storage: two partial indexes holding only events with a count above zero, so
they stay empty on a server that sends none; `raw` is parsed only when it names
a `_rows` key. The per-database toggle is `row_counts_databases`
(`instance_id`, `database_name`, `enabled_at`, `enabled_by`, migration 0038).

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

### After an incident is resolved

Every incident of every rule records the events it was evaluated over (table
`alarm_incident_events`). Once it is resolved those events never count again,
after a restart or a wider window either: not toward `threshold`, not in
`event_count`, the notification, breakdown or the related events of a later
incident. A new incident opens at the next evaluation when the events no
resolved incident covers reach `threshold` on their own, including ones that
happened earlier than the covered ones (late delivery). With `threshold` 3, two
new events after a resolve do not fire; the third does. `silence_minutes` then
only holds back the notification of the new incident, as configured. Resolved
incidents are never continued or refreshed and there is no "still happening"
reminder or 24 h escalation: nothing is added to a resolved incident and no
notification is sent for it. Acknowledged incidents stay active as before. The
preview ignores incidents.

Upgrade note: resolved incidents created before this change have no covered
rows. Their events that are still inside a window can count once and open one
more incident, which then covers them; there is no backfill because the events
an old incident was actually evaluated over cannot be reconstructed safely from
the current rule (rules can be edited and conditions depend on history).

Storage: one row (two ids) per event an incident of the rule covers, deleted
with the rule, and cleaned a step of 100 rows per evaluation once it can no
longer matter: the event was removed by retention, or is older than 7 days (the
widest window any rule may have; a legacy stored rule with a wider window keeps
its own cutoff) and no other incident of the group spans it, which is kept so
that incident does not list it again.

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
| password reset, own change, unlock, `sp_password` | permission `PWR`, `PWCS`, `PWU` | `LOGIN_CHANGE_PASSWORD_GROUP` (permission; generated since `server-spec` added it) |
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

- **Password changes and table permissions need a current script.**
  `server-spec` adds `LOGIN_CHANGE_PASSWORD_GROUP` and
  `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP`. Instances set up with an older script
  must re-apply `server-spec` to see password changes/unlocks and table
  `GRANT`/`REVOKE`/`DENY`; agent health reports them as `audit_script_outdated`
  until seen and critical drift if the group was seen and later removed. The
  coverage warning cannot tell.
- **Audit caveat for the new templates.** Failed statements often audit with
  `succeeded=1` (permission-check semantics), so `trustworthy`, `clr`,
  `ownership` and `serverrole` events do not prove the change was applied. The
  `clr` template catches *attempts* with `EXTERNAL_ACCESS`/`UNSAFE`, including
  ones blocked by `clr strict security` (default 1) or missing permission;
  SAFE assemblies (`CREATE_OBJECT`/`DROP_OBJECT` in `ddl`) are not included.
  `serverrole` matches only `ALTER SERVER ROLE` (`ADD_MEMBER`/`DROP_MEMBER` with
  statement `server role`), never database roles (`ALTER ROLE`), and uses
  `DROP MEMBER` (REMOVE MEMBER is invalid T-SQL). `sp_configure` is dml `EXECUTE`
  and `RECONFIGURE` is admin `ALTER_SETTINGS`; `sp_OACreate` has no dedicated
  group.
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
- A control plane older than this release ignores `after_failures`,
  `outside_schedule`, `first_seen` and `rows_over`: those templates would fire
  on every event of their filter. Disable them before a downgrade.
