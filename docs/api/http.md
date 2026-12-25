| GET, PUT | `/api/settings/health` | admin | `handler.go` → `health_settings.go` `handleHealthSettings` |
---
title: Control-plane HTTP API
owner: TBD
sources:
  - control-plane/internal/api/**
verified: 1769dc3
status: current
---

# Control-plane HTTP API

The control plane (`controld`) exposes a JSON API under `/api/` and serves the
embedded web UI at `/`. The HTTP listener is loopback-only by construction:
the configuration rejects non-loopback listen addresses, and every request is
Host-checked to defend against DNS rebinding (`control-plane/internal/api/doc.go:1`).

All routes are registered in one place, `(*server).routes`
(`control-plane/internal/api/handler.go:187`), and the mux and the policy table
are both built from that list, so no route exists without an access policy
(`handler.go:223` `newMux`). This document is generated from that registration
and the handlers behind it; nothing here is a promise the code does not make.

## Access model

### Credentials

Every `/api` request except `/api/auth/login` must carry
`Authorization: Bearer <token>` (`auth.go:79` `isAPIPath`, `auth.go:162`
`bearerToken`). The token is one of two kinds:

| Credential | How it is checked | Principal | Expiry |
|---|---|---|---|
| Admin token | SHA-256 compared in constant time with the configured token (`auth.go:126`) | username `admin`, display name `Administrator`, role `admin`, method `admin_token` | none |
| Directory session | SHA-256 hash looked up in the session store (`auth.go:resolvePrincipal` `SessionByHash`) | the session's username, display name and role (`ldap` method) | the session's `expires_at` |

The admin token is break-glass: it is not a session, so it cannot be logged out
or listed. When no admin token is configured, only sessions can authenticate
(`auth.go:83-84` comment). Expired sessions are deleted on access and rejected with
401; a session whose role is neither `admin` nor `viewer` is rejected with 401
(`auth.go:142-151`). `last_seen_at` is touched at most once per minute
(`auth.go:152`, `sessionTouchEvery` in `auth.go:23`).

### Route policies

Each route declares one policy (`auth.go:47-61`):

| Policy | Value | Who may call |
|---|---|---|
| `accessPublic` | `access{public: true}` (`auth.go:47`) | anyone, no token |
| `accessAdmin` | `access{}` (`auth.go:48`) | admin only (zero value; viewer predicate nil) |
| `accessReadOnly` | viewer only when `r.Method == GET` (`auth.go:49`) | viewer for GET, admin always |
| `accessAnyRole` | viewer always (`auth.go:52`) | any authenticated role |
| `accessInstances` | viewer only for GET on `/api/instances/{id}` or `/api/instances/{id}/scripts` (`auth.go:55-61`) | viewer for those two reads, admin always |

An `admin` principal is always allowed; a `viewer` is allowed only when the
policy's viewer predicate accepts the request (`auth.go:110`). Because
`accessReadOnly` keys on the HTTP method, every POST, PUT, PATCH and DELETE
under a `read-only` pattern is admin-only even when the handler itself would
accept the method for any role.

### Middleware and errors

The chain is `withHSTS(requireAllowedHosts(authenticate(...)))` (`handler.go:175`).

| Condition | Response |
|---|---|
| Host header is neither loopback nor in the configured allowlist | 403 `{"error":"host not allowed"}` (`handler.go:256`) |
| Missing, malformed, unknown or expired credential | 401, `WWW-Authenticate: Bearer`, `{"error":"unauthorized"}` (`auth.go:106-107`) |
| Authenticated but the role/policy denies the request | 403 `{"error":"forbidden"}` (`auth.go:111`) |
| Session store failure while resolving a token | 500 `{"error":"internal server error"}` (`auth.go:103`) |
| Request over TLS | adds `Strict-Transport-Security: max-age=31536000` (`handler.go:235` `withHSTS`) |

If `mux.Handler` resolves a request to a pattern with no policy entry, the zero
`access` value applies, which is admin-only; the code comments name mux
redirects as such a case (`auth.go:92-94`). The static UI is not under `/api/`
and therefore skips authentication entirely (`auth.go:88`).

### Login throttling

`POST /api/auth/login` is throttled per normalized username and per client IP
(`login.go:98` `handleLogin`). A locked key gets 429 with a `Retry-After` header
and `{"error":"too many failed login attempts; try again later"}`
(`login.go:123-124`). Failed logins are padded to a timing floor
(`defaultLoginFailureDelay`, 750 ms in `handler.go:89`). The throttle limits
and windows live in the `control-plane/internal/auth` package
(`auth.NewThrottle`, `auth.ThrottleIPMaxFailures`) and are not restated here.

## Routes by area

The **Handler** column gives the registration line in `handler.go` followed by
the function that serves it. Sub-routes are dispatched inside the handler named
in the row.

### Auth and session

| Method | Path | Access | Handler |
|---|---|---|---|
| POST | `/api/auth/login` | public | `handler.go:189` → `login.go:98` `handleLogin` |
| GET | `/api/auth/me` | any role | `handler.go:190` → `login.go:195` `handleMe` |
| POST | `/api/auth/logout` | any role | `handler.go:191` → `login.go:207` `handleLogout` |
| GET | `/api/session` | read-only | `handler.go:192` → `auth.go:169` `handleSession` |

- **Login.** The directory must be enabled, otherwise 503
  `{"error":"directory login is not configured"}` (`login.go:105`). The body is
  `{"username": "...", "password": "..."}` (`loginRequest`, decoded by
  `decodeStrict`). Other outcomes: 401
  `{"error":"invalid username or password"}` for bad credentials, 403
  `{"error":"user is not in an allowed group"}`, 502
  `{"error":"directory unavailable"}` for directory failures, and 200 with
  `{"token", "expires_at", "user"}` (`loginResponse`). The session lifetime is
  the stored directory `session_hours`, defaulting to 8
  (`defaultSessionHours`, `login.go:17`).
- **Me.** Returns `{"user", "expires_at", "method"}` (`meResponse`);
  `expires_at` is `null` for the admin token and `method` is `ldap` or
  `admin_token`.
- **Logout.** Deletes the caller's session when the caller is a session and
  returns `{"ok": true}`; for the admin token it only returns `{"ok": true}`
  (`login.go:207-225`).
- **Session probe.** `GET /api/session` returns `{"ok": true}`; it exists so the
  UI can validate a candidate token (`auth.go:169`).

All four handlers enforce their own method and answer 405 with an `Allow`
header when it is wrong (`requireGET`, `handler.go:294`; `methodNotAllowed`,
`alarms.go:184`).

### Events

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/events` | read-only | `handler.go:193` → `handler.go:363` `handleEvents` |
| GET | `/api/events/{id}` | read-only | `handler.go:194` → `handler.go:447` `handleEventByID` |

`GET /api/events` query parameters (`handleEvents`):

| Parameter | Meaning |
|---|---|
| `instance` | instance ID |
| `database` | database name |
| `category` | one of `login`, `ddl`, `dml`, `permission`, `admin` (`validCategories`, `handler.go:62`) |
| `action` | action name |
| `object` | exact, case-insensitive `object_name` match |
| `statement` | exact, case-insensitive match on the truncated statement text |
| `label` | trimmed exact, case-insensitive match on a followed-table label or inventory column sensitivity label |
| `principal` | exact, case-sensitive `principal` match |
| `client_host` | exact, case-sensitive `client_host` match |
| `q` | case-insensitive search over principal, action, client host, object, database and application. Word-prefix match (words ANDed) via the FTS5 index when `search_index_state` is `ready` and `q` has only letters, digits and spaces; otherwise substring match |
| `statement_q` | words of the statement text: word-prefix match (words ANDed) via the FTS5 index when `search_index_state` is `ready` and the text has only letters, digits and spaces; otherwise case-insensitive substring. Unlike `statement`, which is an exact match |
| `success` | `true` or `false` |
| `from`, `to` | RFC3339 timestamps |
| `include_batches` | `1` shows `BATCH_COMPLETED`/`RPC_COMPLETED` (and sensitive variants) rows for troubleshooting; `0` or absent hides them (default). A value other than `0` or `1` is 400 `include_batches must be 0 or 1` |
| `limit` | positive integer, clamped to `store.MaxEventLimit` |
| `offset` | non-negative integer |

Validation errors are 400 with these exact messages: `unknown category`,
`success must be true or false`, `from must be RFC3339`, `to must be RFC3339`,
`include_batches must be 0 or 1`, `limit must be a positive integer`, `offset must be a non-negative integer`
(`handler.go:handleEvents`).

The response is `{"items": [...], "total": n, "limit": n, "offset": n}`
(`eventsResponse`). Each item is an `eventResponse` with `id`, `occurred_at`,
`received_at`, `instance_id`, `database_name`, `engine`, `category`, `action`,
`principal`, `client_host`, `object_name`, `success`, `severity`, `session_id`,
`sequence_no`, `raw`, `application_name`, `statement` and the additive
`split_part` (`handler.go:303`). `split_part` is true when the event is one
part of a statement written as several audit events (see [split
statements](#split-statements)). It is computed at read time with one query per page and
is only populated on the event list endpoints (`GET /api/events` and
`GET /api/incidents/{id}/events`); other `eventResponse` payloads carry
`false`. Timestamps are UTC RFC3339Nano (`handler.go:469`).

`BATCH_COMPLETED`, `SENSITIVE_BATCH_COMPLETED`, `RPC_COMPLETED` and
`SENSITIVE_RPC_COMPLETED` rows are hidden from `/api/events`, overview,
database and instance counts, dashboard counts, reports, followed-table and
incident event/breakdown lists by default; totals always match the visible
rows. `/api/events?include_batches=1` (and the archive consult events endpoint,
which shares the parser) shows them for troubleshooting. Hidden batches never
reduce the totals of other filters.

Access events of a database with row counts enabled also carry the derived
link once per query: `query_rows` (the larger of rows returned and rows
affected) and `query_ms` when linked to a unique batch, or `query_unlinked:
true` when no batch matches or the link is ambiguous. A database without row
counts enabled carries neither field. The link rule: same `connection_id` and
`database_name`; candidate batches exclude session-control-only batches (only
when the first keyword is `SET`, `USE` or `WAITFOR` and no other statement/command
keyword appears anywhere outside strings/comments; newline-separated batches
with `SELECT`/`EXEC`/etc. are real candidates) and must have window `[batch_end
- duration_ms - 10 ms, batch_end]` containing the access `occurred_at`; the
candidate with the smallest `batch_end` wins. A tie among distinct batches at
that smallest end is broken only by a unique batch whose statement contains the
normalized access statement (trimmed, case-insensitive, whitespace collapsed);
otherwise it is `ambiguous`. Stored/audit order never decides. Split parts
share `sequence_group_id` and count once. See
[Row counts](#row-counts).

`GET /api/events/{id}` returns one `eventDetailResponse`: the `eventResponse`
fields plus the additive `parts` and `joined_statement`, reconstructed at read
time from the stored events (`EventParts`, `control-plane/internal/store/event_parts.go`).
`parts` is `[{id, sequence_no, statement, is_this}]` in order: the events of
the requested event's statement, with `is_this` true for the requested one.
`joined_statement` is their statements concatenated with nothing between them, as SQL
Server split them (a character cut in two between parts is put back together),
bounded to 64 parts and 256 KiB; a single-part statement returns one element and
`joined_statement` equal to its `statement`. Each part's `statement` and the joined
text come from `raw.statement` when present, so events whose column an older agent
cut show the whole text. It is 404
`{"error":"event not found"}` when the ID is unknown (`handler.go:458`), and 404
`{"error":"not found"}` for an empty or nested ID (`handler.go:451-455`).

For an access event of a database with row counts enabled the detail also
carries `query_result`: `{rows_returned, rows_affected, duration_ms, tables,
batch_id, batch_occurred_at}`. `tables` are the `schema.name` values of the
linked access events in order of access (never repeated per table), and the
counts belong once to the whole batch/RPC call. The link uses the same
`connection_id` and `database_name`, excludes session-control-only batches
(only first keyword `SET`/`USE`/`WAITFOR` with no other command keyword outside
strings/comments; newline-separated batches containing other statements are
real candidates), requires the batch window `[batch_end - duration_ms - 10 ms,
batch_end]` to contain the access time, and picks the smallest
`batch_end`. On a tie at that end, a unique batch whose statement contains the
normalized access statement wins; otherwise the tie is `ambiguous`. When no
batch matches or the link is ambiguous, it is `{"unlinked":
"missing"|"ambiguous"}` and no number is shown. A database without row counts
enabled has no `query_result`. A batch event requested directly (or via
`include_batches=1`) also returns its `query_result` with the counts and linked
tables.

#### Row counts

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/row-counts` | read-only (viewer) | `row_counts.go` `handleRowCounts` |
| PUT | `/api/row-counts` | admin only | `row_counts.go` `handleRowCounts` |
| GET | `/api/row-counts/script` | admin only | `row_counts.go` `handleRowCountsScript` |

`GET /api/row-counts` returns `{"items":[{instance_id, database_name,
  enabled, enabled_at, script_applied, last_batch_at}]}` ordered by instance
  and database. Only enabled rows exist (disabling removes the row).
  `script_applied` is true when at least one batch/RPC_COMPLETED event of that
  database was received (`received_at`) at or after `enabled_at` (receipt time
  only, so a pre-existing batch with a skewed server clock does not mark it
  applied); `last_batch_at` is the newest `occurred_at` among those received
  events, or `null`.

`PUT /api/row-counts` takes `{"instance_id": "...", "database_name": "...",
"enabled": true|false}` (`application/json`, unknown fields rejected). Enabling
requires `dml` in the instance categories (else 409 `dml category is required
before enabling row counts: enable dml first`) and adds `admin` to the stored
categories (kept in the response as `categories`). Disabling removes only the
`row_counts_databases` row; the instance categories stay, and the SQL group stays
until the DBA removes it. Response: the item fields plus `categories`; unknown
instance is 404 `instance not found`.

`GET /api/row-counts/script?instance_id=&database_name=` (admin only) returns
`text/plain; charset=utf-8` idempotent T-SQL to run in the target database:
`USE [db]`, verify server audit `SqlAuditPlatform` (THROW 50001/50004 on
missing/not visible), reuse the database audit specification bound to it or
create `SqlAuditPlatform_DB`, switch it `WITH (STATE = OFF)`, add
`BATCH_COMPLETED_GROUP` only when missing, and switch it `WITH (STATE = ON)`.
`download=1` adds `Content-Disposition`. Missing parameters are 400, an unknown
instance 404, and an invalid database identifier 400.

The detail also carries `statement_incomplete`, `missing_parts` and `missing_end`.
Clients (the desktop included) read `statement_incomplete`: when `true`, neither
`statement` nor `joined_statement` may be shown as the whole statement.
`missing_parts` is `[{from, to}]`, the `sequence_number` ranges absent before or
between the parts (a part whose statement the agent could not read, or one cut off
by the 64-part or 256 KiB bound, counts as absent); `[]` when none. `missing_end`
is `true` when the last part filled its record: SQL Server reports no total, so a
statement ending exactly on that boundary is also marked. No text is inserted into
`joined_statement`.

#### Split statements

SQL Server writes a record that does not fit (a statement over 4000
characters) as several audit events. Sharing a time and a session is **not**
enough: one batch reading three tables records separate events with the same
time. One rule decides joining, `split_part` and `distinct_statements`; events
always share instance, `occurred_at` and `session_id`, and:

- when `raw` has `sequence_group_id`: the same id, ordered by
  `sequence_number` (the detail view uses one record per number; for
  `split_part` and `distinct_statements` a repeated number joins nothing);
- otherwise (stored events, older agents), only what looks like a split:
  consecutive `sequence_no`, the same action, object, principal and database,
  and every part but the last holding at least 4000 characters of statement
  (read from `raw`, which keeps what the agent cuts at 4096 bytes).

When in doubt, events are not joined.

#### Unreadable audit records in alarms

A record whose action or result the agent could not read has action
`UNREADABLE_RECORD` and `success: true` (see `raw.unreadable`). Alarm evaluation
never counts it as a failure. Rules that select a sensitive action by name also
match it, keeping their other filters and conditions: the templates `sa`,
`sysadmin`, `login`, `audit`, `bfok` and `ssms`, and custom rules whose plain
`action` is `LOGIN_SUCCEEDED`, `GRANT`, `REVOKE`, `DENY`, `ADD_MEMBER` or
`DROP_MEMBER`. So such an alarm may be raised by a record whose real action was a
different one of the same category. Rule preview and the incident's event list do
not include these matches: search the events by action `UNREADABLE_RECORD`.

### Agent logs

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/logs` | read-only | `handler.go` → `logs.go` `handleLogs` |

The agents' own log lines, newest first. Query parameters:

| Parameter | Meaning |
|---|---|
| `instance_id` | exact instance |
| `level` | `trace`, `debug`, `info`, `warn` or `error`, ignoring case; anything else is 400 `unknown level` |
| `q` | search text, see below |
| `limit` | positive integer, default 100, clamped to 500 |
| `before` | `id` of the last item of the previous page (exclusive); malformed is 400 `invalid before cursor` |

`q` keeps the lines whose `message` or `target` contains it. It is trimmed
(blank means no search) and literal: `%`, `_` and `\` are ordinary characters.
Case is ignored. For non-ASCII letters (`Á`/`á`) that holds when `q` itself has
a non-ASCII character; accents still count (`a` does not match `á`). More than
200 characters is 400 `q must be at most 200 characters`. It combines with the
other parameters and covers every stored line, not only the returned page.

The response is `{"items": [...], "total": n}`; each item has `id`,
`instance_id`, `timestamp`, `timestamp_unix_ms`, `level`, `target` and
`message`. `total` counts every match, ignoring `before` and `limit`. When a
search was applied the response also echoes it as `q`; servers without search
ignore the parameter and omit the echo.

A search reads every line in scope (no text index): the agent's lines when
`instance_id` is given, otherwise the whole table, bounded by the retention of
30 days and 200,000 lines per instance.

### Overview and dashboard

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/overview` | read-only | `handler.go:204` → `handler.go:623` `handleOverview` |
| GET | `/api/dashboard` | read-only | `handler.go:205` → `dashboard.go:143` `handleDashboard` |

Dashboard buckets of a day or longer start at local midnight in the platform
time zone, and 6-hour buckets at 00:00, 06:00, 12:00 and 18:00 local. Each
`series` item has `t` and `end` (UTC, end exclusive). Use `end`:
`bucket_seconds` is nominal, and buckets are shorter or longer across DST
changes.

- **Overview.** Query: `instance`, `database`, `from`, `to` (RFC3339; invalid
  values are 400 `from must be RFC3339` / `to must be RFC3339`). Response:
  `event_count`, `events_by_category`, `agents_online`, `last_event_at`,
  `version` (`overviewResponse`). `agents_online` is scoped by `instance`, or
  by every instance that has the requested `database` (`handler.go:handleOverview`).
  `agents_health` (additive) is `{"warn": n, "critical": n}`: the agents in scope
  whose audit health status is `warn` / `critical` (see `GET /api/agents`).
- **Dashboard.** Query: `range` (`1h`, `24h`, `7d`, `30d`, `all`; default
  `24h`), `instance`, `database`. An invalid range is 400
  `{"error":"range must be 1h, 24h, 7d, 30d or all"}` (`dashboard.go:153`).
  The response (`dashboardResponse`) has top-level keys `range`
  (`from`, `to`, `bucket_seconds`), `totals` (`events`, `failed`,
  `failed_logins`, `ddl`, `permission`), `previous` (nullable; `events`,
  `failed`, `failed_logins`, `ddl`, `permission_changes`), `by_category`
  (`login`, `ddl`, `dml`, `permission`, `admin`), `series` (`t`, `login`,
  `ddl`, `dml`, `permission`, `admin`, `failed`), `top_failed_principals`,
  `top_failed_hosts`, `recent_changes`, `fleet`, `incidents`, `by_database`,
  `top_objects`, `top_applications`, `recent_incidents`, `agents_by_version`,
  `certs_expiring_30d` and `instances_without_inventory`.

### Alarms and incidents

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, POST | `/api/alarm-rules` | read-only | `handler.go:206` → `alarms.go:189` `handleAlarmRules` |
| GET, POST, PUT, PATCH, DELETE | `/api/alarm-rules/preview`, `/api/alarm-rules/{id}`, `/api/alarm-rules/{id}/preview` | read-only | `handler.go:207` → `alarms.go:360` `handleAlarmRuleByID` |
| GET | `/api/alarm-templates` | read-only | `handler.go` → `alarm_templates.go` `handleAlarmTemplates` |
| POST | `/api/alarm-templates/{key}/preview`, `/api/alarm-templates/{key}/activate` | admin only (viewers get 403) | `handler.go` → `alarm_templates.go` `handleAlarmTemplateAction` |
| GET | `/api/incidents` | read-only | `handler.go:208` → `alarms.go:484` `handleIncidents` |
| GET | `/api/incidents/{id}`, `/api/incidents/{id}/events`, `/api/incidents/{id}/breakdown` | read-only | `handler.go:209` → `incident_detail.go` `handleIncidentDetail`, `handleIncidentEvents`, `handleIncidentBreakdown` (dispatched from `handleIncidentSub`) |
| POST | `/api/incidents/{id}/ack`, `/api/incidents/{id}/resolve` | read-only | `handler.go:209` → `alarms.go:526` `handleIncidentSub` |
| POST | `/api/incidents/{id}/notes` | admin only (viewers get 403 from the route policy) | `handler.go:209` → `incident_detail.go` `handleAddIncidentNote` (dispatched from `handleIncidentSub`) |

Sub-route dispatch for `/api/alarm-rules/` (`handleAlarmRuleByID`):

| Method | Path | Dispatch |
|---|---|---|
| POST | `/api/alarm-rules/preview` | `alarms.go:375` → `alarms.go:313` `handleAlarmPreview` |
| PUT | `/api/alarm-rules/{id}` | `alarms.go:380` → `alarms.go:424` `handleUpdateAlarmRule` |
| PATCH, DELETE | `/api/alarm-rules/{id}` | `alarms.go:handleAlarmRuleByID` (PATCH at `alarms.go:382`, DELETE at `alarms.go:413`); patches `enabled` / `silence_minutes`, or deletes |
| GET | `/api/alarm-rules/{id}/preview` | `alarms.go:371` → `alarms.go:334` `handleSavedAlarmPreview` |

- **Filter operators.** A text filter key takes a string (case-insensitive
  equality), one operator object, or an array of 1 to 8 operator objects
  combined with AND: `eq`, `contains`, `prefix`, `suffix`, `ne`, `in`,
  `not_contains`, `not_prefix`, `not_suffix`, `not_in` and `contains_any`
  (the text contains at least one of 1 to 20 non-empty values, matched
  case-insensitively).
- **Recommended alarms** (alert-catalog S1-S5). `GET /api/alarm-templates`
  lists the templates and their activation and coverage state; preview and
  activate build a rule from a template and the adjustments in the body. Full

[1050 more lines in file. Use offset=401 to continue.]