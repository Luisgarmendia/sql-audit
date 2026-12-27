---
title: Control-plane HTTP API
owner: TBD
sources:
  - control-plane/internal/api/**
verified: 3de4b57
status: current
---

# Control-plane HTTP API

The control plane (`controld`) exposes a JSON API under `/api/` and serves the
embedded web UI at `/`. The HTTP listener is loopback-only by construction:
the configuration rejects non-loopback listen addresses, and every request is
Host-checked to defend against DNS rebinding (`control-plane/internal/api/doc.go:1`).

All routes are registered in one place, `(*server).routes`
(`control-plane/internal/api/handler.go:304`), and the mux and the policy table
are both built from that list, so no route exists without an access policy
(`handler.go:388` `newMux`). This document is generated from that registration
and the handlers behind it; nothing here is a promise the code does not make.

## Access model

### Credentials

Every `/api` request except `/api/auth/login` must carry
`Authorization: Bearer <token>` (`auth.go:86` `isAPIPath`, `auth.go:209`
`bearerToken`). The token is one of three kinds, checked in this order: admin
token, then scoped API token, then directory session.

| Credential | How it is checked | Principal | Expiry |
|---|---|---|---|
| Admin token | SHA-256 compared in constant time with the configured token (`auth.go:140`) | username `admin`, display name `Administrator`, role `admin`, method `admin_token` | none |
| Scoped API token | SHA-256 hash looked up in `api_tokens` (`auth.go:147` `APITokenByHash`) | token `name` as username and display name, role from scope (`read`→`viewer`, `admin`→`admin`), method `api_token` | token's `expires_at`, or none when unset |
| Directory session | SHA-256 hash looked up in `auth_sessions` (`auth.go:180` `SessionByHash`) | the session's username, display name and role (`ldap` method) | the session's `expires_at` |

The admin token is break-glass: it is not a session, so it cannot be logged out
or listed. When no admin token is configured, API tokens and sessions can still
authenticate (`auth.go:90-91` comment). API tokens that are revoked, expired,
unknown or carry an invalid scope are rejected with 401 (`auth.go:151-161`).
Expired sessions are deleted on access and rejected with 401; a session whose
role is neither `admin` nor `viewer` is rejected with 401
(`auth.go:189-197`). `last_seen_at` and an API token's `last_used_at` are
touched at most once per minute (`auth.go:163-167`, `auth.go:198-202`,
`sessionTouchEvery` in `auth.go:24`).

### Admin action audit trail

Requests authenticated as role `admin` with method `POST`, `PUT`, `PATCH` or
`DELETE` under `/api/` are recorded after the handler finishes
(`auth.go:122-126`, `admin_security.go:363` `recordAdminAudit`). Each row in
`admin_audit` stores `id`, `at` (UTC RFC3339), `actor` (`token de administrador`
for the admin token, session display name/username, or API token name),
`method`, URL `path` only and final HTTP `status`. Query strings, headers,
bodies and secrets are never stored; `GET`, public login and requests rejected
before an admin principal is accepted are not recorded. The insert is
fail-open (failure only logs `record admin audit failed`). Retention deletes
entries older than 90 days and keeps the newest 10,000 in the 10-minute purge
loop (`runSessionPurgeLoop`).

### Route policies

Each route declares one policy (`auth.go:49-68`):

| Policy | Value | Who may call |
|---|---|---|
| `accessPublic` | `access{public: true}` (`auth.go:50`) | anyone, no token |
| `accessAdmin` | `access{}` (`auth.go:51`) | admin only (zero value; viewer predicate nil) |
| `accessReadOnly` | viewer only when `r.Method == GET` (`auth.go:52`) | viewer for GET, admin always |
| `accessAnyRole` | viewer always (`auth.go:55`) | any authenticated role |
| `accessAgentSub` | viewer only for GET ending in `/orders` (`auth.go:57-59`) | viewer for that read, admin always |
| `accessInstances` | viewer only for GET on `/api/instances/{id}` or `/api/instances/{id}/scripts` (`auth.go:62-68`) | viewer for those two reads, admin always |

An `admin` principal is always allowed; a `viewer` is allowed only when the
policy's viewer predicate accepts the request (`auth.go:117`). Because
`accessReadOnly` keys on the HTTP method, every POST, PUT, PATCH and DELETE
under a `read-only` pattern is admin-only even when the handler itself would
accept the method for any role.

### Middleware and errors

The chain is `withHSTS(requireAllowedHosts(authenticate(...)))` (`handler.go:289`).

| Condition | Response |
|---|---|
| Host header is neither loopback nor in the configured allowlist | 403 `{"error":"host not allowed"}` (`handler.go:420-421`) |
| Missing, malformed, unknown, expired or revoked credential (admin token, API token or session) | 401, `WWW-Authenticate: Bearer`, `{"error":"unauthorized"}` (`auth.go:112-114`) |
| Authenticated but the role/policy denies the request | 403 `{"error":"forbidden"}` (`auth.go:117-119`) |
| API token or session store failure while resolving a token | 500 `{"error":"internal server error"}` (`auth.go:109-110`) |
| Request over TLS | adds `Strict-Transport-Security: max-age=31536000` (`handler.go:400` `withHSTS`) |

If `mux.Handler` resolves a request to a pattern with no policy entry, the zero
`access` value applies, which is admin-only; the code comments name mux
redirects as such a case (`auth.go:99-101`). The static UI is not under `/api/`
and therefore skips authentication entirely (`auth.go:95`).

### Login throttling

`POST /api/auth/login` is throttled per normalized username and per client IP
(`login.go:99` `handleLogin`). A locked key gets 429 with a `Retry-After` header
and `{"error":"too many failed login attempts; try again later"}`
(`login.go:121-125`). Failed logins are padded to a timing floor
(`defaultLoginFailureDelay`, 750 ms in `handler.go:143`). The throttle limits
and windows live in the `control-plane/internal/auth` package
(`auth.NewThrottle`, `auth.ThrottleIPMaxFailures`) and are not restated here.

## Routes by area

The **Handler** column gives the registration line in `handler.go` followed by
the function that serves it. Sub-routes are dispatched inside the handler named
in the row.

### Auth and session

| Method | Path | Access | Handler |
|---|---|---|---|
| POST | `/api/auth/login` | public | `handler.go:307` → `login.go:99` `handleLogin` |
| GET | `/api/auth/me` | any role | `handler.go:308` → `login.go:237` `handleMe` |
| POST | `/api/auth/logout` | any role | `handler.go:309` → `login.go:249` `handleLogout` |
| GET | `/api/auth/mfa` | any role (directory session) | `handler.go:310` → `mfa.go:96` `handleMFA` |
| POST | `/api/auth/mfa/enroll` | any role (directory session) | `handler.go:311` → `mfa.go:113` `handleMFAEnroll` |
| POST | `/api/auth/mfa/confirm` | any role (directory session) | `handler.go:312` → `mfa.go:147` `handleMFAConfirm` |
| POST | `/api/auth/mfa/disable` | any role (directory session) | `handler.go:313` → `mfa.go:187` `handleMFADisable` |
| GET | `/api/auth/tokens` | admin | `handler.go:314` → `admin_security.go:81` `handleAPITokens` |
| POST | `/api/auth/tokens` | admin | `handler.go:314` → `admin_security.go:81` `handleAPITokens` → `admin_security.go:101` `createAPIToken` |
| POST | `/api/auth/tokens/{id}/rotate` | admin | `handler.go:315` → `admin_security.go:151` `handleAPITokenSub` → `admin_security.go:176` `rotateAPIToken` |
| DELETE | `/api/auth/tokens/{id}` | admin | `handler.go:315` → `admin_security.go:151` `handleAPITokenSub` → `admin_security.go:197` `revokeAPIToken` |
| GET | `/api/auth/sessions` | admin | `handler.go:316` → `admin_security.go:225` `handleSessions` |
| DELETE | `/api/auth/sessions/{id}` | admin | `handler.go:317` → `admin_security.go:259` `handleSessionSub` |
| GET | `/api/auth/audit` | admin | `handler.go:318` → `admin_security.go:295` `handleAdminAudit` |
| GET | `/api/session` | read-only | `handler.go:319` → `auth.go:216` `handleSession` |

- **Login.** The directory must be enabled, otherwise 503
  `{"error":"directory login is not configured"}` (`login.go:105`). The body is
  `{"username": "...", "password": "...", "code": "..."}` (`loginRequest`,
  decoded by `decodeStrict`); `code` is optional and carries the TOTP or
  recovery code when the account has a confirmed MFA enrollment. Other
  outcomes: 401 `{"error":"invalid username or password"}` for bad
  credentials, 403 `{"error":"user is not in an allowed group"}`, 502
  `{"error":"directory unavailable"}` for directory failures, 401
  `{"error":"mfa_required"}` when a confirmed enrollment has no/empty `code`
  (no session created; does not count toward the login throttle), 401
  `{"error":"mfa_invalid"}` for an invalid, expired, replayed or already
  consumed code (no session created; counts as a failed login in the user and
  IP throttles), and 200 with `{"token", "expires_at", "user"}`
  (`loginResponse`). Pending or absent enrollments ignore `code`, so
  password-only logins of unenrolled accounts are unchanged. The session
  lifetime is the stored directory `session_hours`, defaulting to 8
  (`defaultSessionHours`, `login.go:17`).
- **Me.** Returns `{"user", "expires_at", "method"}` (`meResponse`);
  `expires_at` is `null` for the admin token (and for an API token without
  expiry), the token expiry for an expiring API token, or the session expiry;
  `method` is `ldap`, `admin_token` or `api_token`.
- **Logout.** Deletes the caller's session when the caller is a directory
  session and returns `{"ok": true}`; for the admin token and an API token it
  only returns `{"ok": true}` (API tokens are revoked through
  `/api/auth/tokens/{id}`, not logout) (`login.go:249-267`).
- **MFA (directory sessions only).** `GET /api/auth/mfa` (`mfa.go:96`) returns
  `{"enrolled":bool,"pending":bool}` (`enrolled` is true only for a confirmed
  enrollment). `POST /api/auth/mfa/enroll` (`mfa.go:113`, no body) returns 200
  `{"secret","otpauth_uri","recovery_codes":[10]}` — the secret, the
  `otpauth://` URI and the 10 single-use recovery codes are shown only in this
  response; a pending enrollment is replaced, while a confirmed enrollment is
  409 `{"error":"mfa is already enrolled"}`. `POST /api/auth/mfa/confirm`
  (`mfa.go:147`) takes `{"code"}` and returns 200 `{"enrolled":true}`, 400
  `{"error":"no pending enrollment"}` or 400 `{"error":"invalid code"}`.
  `POST /api/auth/mfa/disable` (`mfa.go:187`) takes `{"code"}` (a current TOTP
  code or an unused recovery code) and returns 200 `{"enrolled":false}`, 400
  `{"error":"mfa is not enrolled"}` or 400 `{"error":"invalid code"}`.
  All four routes are registered `accessAnyRole` (admin or viewer directory
  sessions can manage their own enrollment), but the handler rejects every
  non-directory principal — admin token and API token callers included — with
  403 `{"error":"mfa requires a directory session"}`. Confirm and disable use
  strict JSON (`decodeJSONBody`: 415 `content type must be application/json`,
  400 `invalid JSON body`, 413 `request body too large`); a wrong method is 405
  with `Allow` for a directory session (non-directory callers get the 403
  first); an unauthenticated caller gets 401 `unauthorized`; store failures
  answer 500 `internal server error`. The enrollment is keyed by the trimmed,
  lowercased directory username; TOTP codes are 6 digits (30 s, ±1 step,
  replays rejected) and recovery codes are 10 uppercase hex characters
  consumed on first successful login. A lost device is recovered locally with
  `controld mfa-reset -username <name>` (CLI, not an HTTP route; see
  [Error surfaces](../operations/errors.md)).
- **Session probe.** `GET /api/session` returns `{"ok": true}`; it exists so the
  UI can validate a candidate token (`auth.go:216`).
- **API tokens.** `GET /api/auth/tokens` (`admin_security.go:81`) returns
  `{"tokens":[{id, name, scope, created_at, expires_at, revoked_at, last_used_at}]}`
  newest `created_at` first (`id` desc tie-break), metadata only: no secret,
  secret hash or `created_by` is returned. `id` is 16 lowercase hex characters.
  `POST /api/auth/tokens` (`admin_security.go:101`) takes
  `{name, scope, expires_at?}` as strict `application/json`: wrong content type
  is 415 `{"error":"content type must be application/json"}`, malformed or
  unknown-field JSON is 400 `{"error":"invalid JSON body"}`, a body over the
  64 KiB cap is 413 `request body too large`. Validation errors are 400:
  `name is required` (after trimming), `name must be at most 100 characters`
  (runes), `scope must be read or admin`, and
  `expires_at must be a future RFC3339 timestamp` (when provided; absent means
  no expiry). Success is 201 `{"token":{...},"secret":"sqlaudit_pat_..."}`;
  the secret is returned only here and on rotate and only its SHA-256 is
  stored. `POST /api/auth/tokens/{id}/rotate` (`admin_security.go:176`) takes no
  body, returns 200 `{"token":{...},"secret":"..."}` (new secret, metadata
  preserved, `last_used_at` cleared, old secret immediately rejected), 404
  `{"error":"token not found"}` or 409 `{"error":"token is revoked"}`.
  `DELETE /api/auth/tokens/{id}` (`admin_security.go:197`) revokes idempotently
  and returns 200 `{"token":{...}}` with the token metadata; unknown id is 404
  `{"error":"token not found"}`.
- **Sessions.** `GET /api/auth/sessions` (`admin_security.go:225`) returns
  `{"sessions":[{id, username, display_name, role, created_at, expires_at, last_seen_at, current}]}`
  ordered `created_at` desc then `token_hash` asc. `id` is the first 16 lowercase
  hex characters of SHA-256(token_hash), never the token or full hash; `current`
  is true only for the requesting LDAP session. `DELETE /api/auth/sessions/{id}`
  (`admin_security.go:259`) deletes the exactly matching session and returns 200
  `{"revoked":true}`; unknown or malformed id is 404
  `{"error":"session not found"}`. The admin token and API tokens cannot be
  listed or revoked here.
- **Admin audit list.** `GET /api/auth/audit?limit=&before_id=`
  (`admin_security.go:295`) returns
  `{"entries":[{id, at, actor, method, path, status}], "has_more": bool}`
  newest first (`id` desc). `limit` defaults to 100 and must be an integer 1–500
  (otherwise 400 `limit must be an integer between 1 and 500`); `before_id` must
  be a positive integer (otherwise 400 `before_id must be a positive integer`)
  and returns older entries. See the admin action audit trail semantics above;
  entries contain no query string, body or secret.

All these handlers enforce their own method and answer 405 with an `Allow`
header when it is wrong (`requireGET`, `handler.go:459`; `methodNotAllowed`,
`alarms.go:299`).

### Events

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/events` | read-only | `handler.go:304` → `handler.go:577` `handleEvents` |
| GET | `/api/events/{id}` | read-only | `handler.go:305` → `handler.go:724` `handleEventByID` |
| GET | `/api/evidence` | read-only (viewer GET) | `handler.go:306` → `evidence.go` `handleEvidence` |
| GET | `/api/timeline` | read-only (viewer allowed) | `handler.go:307` → `timeline.go:20` `handleTimeline` |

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
| `grouped` | `1` returns logical query groups instead of raw rows (see [Grouped audit list](#grouped-audit-list)); `0` or absent keeps the flat per-event list (default). A value other than `0` or `1` is 400 `grouped must be 0 or 1` |
| `limit` | positive integer, clamped to `store.MaxEventLimit` |
| `offset` | non-negative integer |

Validation errors are 400 with these exact messages: `unknown category`,
`success must be true or false`, `from must be RFC3339`, `to must be RFC3339`,
`include_batches must be 0 or 1`, `grouped must be 0 or 1`, `limit must be a positive integer`, `offset must be a non-negative integer`
(`handler.go:handleEvents`).

Recovered rows (`audit_events.recovered = 1`, from the agent's safe recovery pass) are
returned like any other event; the internal `recovered` and `source_key` columns are not
exposed in `eventResponse`.

#### Grouped audit list

`GET /api/events?grouped=1` is additive: `grouped=0` or absent keeps the flat
per-event response unchanged. Grouped mode pages logical query groups, not raw
rows, so a group never splits across pages. `limit` defaults to 50 and is
clamped to 500; `offset` skips groups and an empty page is `"items":[]`.

A grouped request scans a bounded recent window of matching events sized
`scan_cap = min(max(5000, (offset+limit)*4), 20000)`, selected newest first with
`ORDER BY occurred_at DESC, sequence_no DESC, id DESC LIMIT scan_cap+1`
(`scan_cap+1` detects truncation). Only that window is collapsed into groups,
linked to batches, counted and paged. Grouped responses always include the
additive top-level boolean `scan_capped` (flat responses never include it):
`false` means the scan was not truncated and `total` is the exact count of
matching groups ignoring `limit`/`offset`; `true` means the window was
truncated, so only groups from that window are returned and `total` is
`offset + len(items)` (no false next page). Groups are ordered by their latest
matched occurrence descending (`occurred_at` descending, `sequence_no`
descending, then `id` ascending on ties).

Each item is the `eventResponse` of its base/parent event plus additive group
fields:

| Field | Meaning |
|---|---|
| `group_id` | group identity: the batch parent id for a batch group, or the event/first statement-part id for a standalone group |
| `group_role` | `parent` for a logical batch/RPC group, `standalone` otherwise (children appear only inside `children`) |
| `group_parent_id` | parent group id on child items and on a child detail `group`; absent for list parent/standalone items |
| `group_count` | number of children in the group, including `0` |
| `group_link` | `linked` for a batch parent; `missing` or `ambiguous` for an unlinked standalone event |
| `children` | up to 100 child summaries, chronological ascending; omitted when empty |
| `children_total` | real child count on a parent with children (can exceed `len(children)`); omitted when `0` |
| `children_truncated` | true when `children_total` exceeds the returned `children`; omitted when false |
| `split_part` | true when the item represents a split statement run |
| `statement` | full/joined SQL for a split run or batch parent; otherwise the stored statement |
| `statement_incomplete`, `missing_parts`, `missing_end` | present when applicable with the same meaning as in the detail |

A child summary carries `id`, `occurred_at`, `received_at`, `instance_id`,
`database_name`, `engine`, `category`, `action`, `principal`, `client_host`,
`object_name`, `success`, `severity`, `session_id`, `sequence_no`,
`application_name`, `statement`, `split_part`, `group_id`, `group_role`
(`child`), `group_parent_id`, `group_link` (`linked`) and, when applicable,
`statement_incomplete`, `missing_parts`, `missing_end`; it never includes
`raw`. When the child's database has row counts enabled, the derived
`query_rows`/`query_ms` or `query_unlinked` annotations are included too.

- **Split statements collapse to one item.** Rows joined by the
  [split statement rule](#split-statements) (`statementRuns`) become one
  standalone row, or one child of a batch group, with the representative id
  being the first part in audit/file order and `statement` the reconstructed
  joined SQL (bounded to 64 parts and 256 KiB, with `statement_incomplete`,
  `missing_parts` and `missing_end` when parts are missing or the end may be
  cut). A filter matching any part still returns that one group once.
- **Batch groups have a logical batch parent.** A logical
  `BATCH_COMPLETED`/`RPC_COMPLETED` (including the sensitive variants), with
  split batch rows sharing `sequence_group_id` collapsed to one batch, is the
  `parent`; matched access events linked to it by the existing link rule
  (same `connection_id` and `database_name`, batch duration window, smallest
  `batch_end`, statement tie-break; see [Row counts](#row-counts)) are its
  `children`. The parent shows the batch statement (joined when the batch
  itself was split), not "subqueries": children are the audited statements
  and actions of that batch. Hidden batch rows are not listed by themselves,
  but a hidden batch becomes the parent when only its linked children match
  the request filter. `include_batches=1` keeps the same group without
  duplicating the parent and adds batch-only rows when they match.
- **Ambiguous and missing links never merge.** An access event whose link is
  `ambiguous` or `missing` stays a standalone item with that `group_link`; a
  batch row that matches no confident link is never used to absorb unrelated
  rows. Rows sharing only a time and a `session_id` are never grouped:
  `session_id` is reused across connections, and only the split-statement rule
  and the batch link rule above join rows.
- **Filtered child counts.** In the list, `group_count`/`children_total` and
  `children` count and list only the linked children matching the request
  filters. The detail `group` instead lists every linked child of the batch.
- **Query-result annotation preserved.** Standalone access items and child
  summaries keep the same derived row-count annotation as the flat list; batch
  parent items carry none (they are not access events).

Grouping is derived at read time, without new tables or columns; migration
`0049_grouped_perf.sql` adds the indexes `idx_audit_events_occurred_seq_id`
`(occurred_at DESC, sequence_no DESC, id DESC)` and
`idx_audit_events_instance_occurred_session`
`(instance_id, session_id, occurred_at)` for the window order and split-part
lookups. There is no full-table scan: a grouped request analyzes only the
bounded recent window above and a batch context around it. Per
`(instance_id, database_name)`, the context loads batch/RPC rows ending in
`[oldestWindowEvent, newestWindowEvent]` newest first and batch/RPC rows ending
up to 24 hours after the newest window event nearest first; each of the two
phases loads up to `max(2000, 2 * window events)` rows, capped at 20000, so the
context for one pair can hold up to twice that limit. The catalog and parsed
raw cache built for grouping are reused for the page's query-result
annotations. This bounded context can miss older batches beyond the range,
lookahead or limit (their access events stay standalone); when `scan_capped`
is `true`, groups straddling the window boundary, their children and totals
reflect only the scanned window. Legacy split rows without `sequence_group_id`
rely on the conservative `statementRuns` fallback, and split-part lookup is
skipped when no window event carries `sequence_group_id` or a full statement
record. Detail child lookup also caps candidate access rows (at most 5000 per
instance/database window) and reloads batches with the same scaled bounds.

#### Timeline

`GET /api/timeline` returns one principal's or client host's events across
instances in chronological order (`occurred_at ASC`, `sequence_no ASC`). Query:
`principal` and/or `client_host` (at least one non-empty, else 400
`principal or client_host is required`), `instance`, `from`/`to` (RFC3339),
`range` (`1h`, `24h`, `7d`, `30d`, `all`; default `24h` when `from` and `to`
are absent; bad values are 400 `range must be 1h, 24h, 7d, 30d or all`),
`limit` (positive integer, default 200, clamped to 1000) and `offset`
(non-negative). Bad timestamps answer the same `from`/`to must be RFC3339`
messages as `/api/events`; bad limit/offset answer the same messages too.
Response: `items` (the `/api/events` list item shape, with `split_part` and the
derived `query_rows`/`query_ms`/`query_unlinked` fields), `total` (matching
events in the range, ignoring limit/offset) and `truncated` (true when more
matching events exist after the returned page). Hidden batch actions are left
out like `/api/events` by default; an empty result is `"items":[]`. Split
statement parts are resolved for the whole page in bounded query chunks, so
pages up to the 1000 limit keep the same `split_part` fields.

The timeline response is `{"items": [...], "total": n, "truncated": bool}`
(`timelineResponse`, `timeline.go:12-16`); it has no `limit`/`offset` echo.
Each item is an `eventResponse` with `id`, `occurred_at`, `received_at`,
`instance_id`, `database_name`, `engine`, `category`, `action`, `principal`,
`client_host`, `object_name`, `success`, `severity`, `session_id`,
`sequence_no`, `raw`, `application_name`, `statement`, the additive
`split_part` and, when the event's database has row counts enabled, the
derived `query_rows`/`query_ms`/`query_unlinked` fields (`timeline.go:100-112`,
`handler.go:454-482`). `total` counts every matching event in the range
ignoring `limit`/`offset`, and `truncated` is true when `offset+len(items) <
total`. `split_part` is true when the event is one part of a statement written
as several audit events (see [split statements](#split-statements)); like the
event list endpoints (`GET /api/events` and `GET /api/incidents/{id}/events`),
timeline rows compute `split_part` and the query-result fields at read time per
page. Timestamps are UTC RFC3339Nano (`handler.go:487-488`).

`BATCH_COMPLETED`, `SENSITIVE_BATCH_COMPLETED`, `RPC_COMPLETED` and
`SENSITIVE_RPC_COMPLETED` rows are hidden from `/api/events`, overview,
database and instance counts, dashboard counts, reports, followed-table and
incident event/breakdown lists by default; totals always match the visible
rows. `/api/events?include_batches=1` (and the archive consult events endpoint,
which shares the parser) shows them for troubleshooting. In grouped mode a
hidden batch row still serves as the parent of its matched children (see
[Grouped audit list](#grouped-audit-list)). Hidden batches never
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
fields plus the additive `split_part`, `parts`, `joined_statement`,
`statement_incomplete`, `missing_parts`, `missing_end`, `query_result` when
applicable, and `group`, reconstructed at read time from the stored events
(`EventParts`, `control-plane/internal/store/event_parts.go`).
`parts` is `[{id, sequence_no, statement, is_this, offset, length}]` in order:
the events of the requested event's statement, with `is_this` true for the
requested one. `offset` and `length` are UTF-8 byte positions into
`joined_statement`; `length` may be `0` for an unread part or a part whose
whole text was a surrogate half rejoined with the next part (the rejoined
character is attributed to the later part). `joined_statement` is their
statements concatenated with nothing between them, as SQL Server split them (a
character cut in two between parts is put back together), bounded to 64 parts
and 256 KiB; a single-part statement returns one element whose `offset` is `0`
and `length` its byte length, and `joined_statement` equals its statement text.
Each part's `statement` and the joined text come from `raw.statement` when
present, so events whose column an older agent cut show the whole text. The
top-level `statement` stays the stored column (which may carry the agent's
truncation marker); the complete reconstructed SQL is `joined_statement`.
It is 404 `{"error":"event not found"}` when the ID is unknown
(`handler.go:458`), and 404 `{"error":"not found"}` for an empty or nested ID
(`handler.go:451-455`).

The detail also carries the additive `group` object:
`{group_id, group_role, group_parent_id?, group_link, group_count, statement,
joined_statement, split_part, statement_incomplete, missing_parts,
missing_end, children, children_total, children_truncated}`. `group_role` is
`parent` for a batch/RPC event, `child` for a linked access event and
`standalone` otherwise; `group_id` is the batch parent id for a parent or
child and the event (or first statement-part) id for standalone;
`group_parent_id` is present for `child`. In the group object `statement`,
`joined_statement`, `split_part`, `statement_incomplete`, `missing_parts` and
`missing_end` describe the group's parent SQL (the batch statement for a
parent/child group, or the standalone statement/joined split statement), while
the top-level detail fields describe the requested event itself. `children`
lists up to 100 linked children chronologically (`[]` when none; for a parent
or child this is all linked children of the batch, not limited by the list
filter), `children_total` is the real count and `children_truncated` is true
when only the first 100 are returned.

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
If `SqlAuditPlatform_DB` exists bound to a previous audit (`audit_guid IS NULL`
or not the current `@audit_guid`), it is switched `WITH (STATE = OFF)` when
enabled, dropped and recreated for the current audit instead of failing with
THROW 50005; a missing server audit still raises THROW 50001/50004.
`download=1` adds `Content-Disposition`. Missing parameters are 400, an unknown
instance 404, and an invalid database identifier 400.

The detail also carries `statement_incomplete`, `missing_parts` and `missing_end`
(the grouped list items and detail `group` carry the same fields when
applicable). Clients (the desktop included) read `statement_incomplete`: when
`true`, neither `statement` nor `joined_statement` may be shown as the whole
statement.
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

When in doubt, events are not joined. The grouped list collapses each run into
one logical item; time and `session_id` alone never group or join events.

#### Unreadable audit records in alarms

A record whose action or result the agent could not read has action
`UNREADABLE_RECORD` and `success: true` (see `raw.unreadable`). Alarm evaluation
never counts it as a failure. Rules that select a sensitive action by name also
match it, keeping their other filters and conditions: the templates `sa`,
`sysadmin`, `login`, `audit`, `bfok` and `ssms`, and custom rules whose plain
`action` is `LOGIN_SUCCEEDED`, `GRANT`, `REVOKE`, `DENY`, `ADD_MEMBER` or
`DROP_MEMBER`. So such an alarm may be raised by a record whose real action was a
different one of the same category. The incident detail, related-events list,
breakdown and evidence export include these unreadable-record events as the
engine counted them (same filters, conditions, group and range); rule preview
still does not include these matches: search the events by action
`UNREADABLE_RECORD`.

### Evidence package (signed ZIP)

`GET /api/evidence` (viewer allowed) returns an `application/zip` attachment
`evidence-<...>.zip` with a self-verifying, signed evidence package:

| Entry | Content |
|---|---|
| `events.jsonl` | canonical JSON lines of every stored column plus `raw` parsed as a JSON value/object, ordered chronologically by `occurred_at` then `sequence_no` |
| `incident.json` | only for `incident_id=` mode: incident metadata (same fields as incident detail), rule snapshot, group, range, activity, notes, `event_ids` and `changes` (including baseline/config incident changes) |
| `manifest.json` | `format: "sqlaudit-evidence-v1"`, `kind: "incident"|"range"`, `generated_at`, `event_count`, `first_event_id`, `last_event_id`, `events_sha256` (SHA-256 hex of `events.jsonl` bytes), `incident_id` or `filters`, `key_id`, `controld_version` |
| `manifest.sig` | raw Ed25519 signature of the exact `manifest.json` bytes using the archive signing key (`<data-dir>/archive-signing.key.enc`) |

Choose one mode:

- **Incident:** `?incident_id=<id>` exports the incident's related events as the
  incident detail shows them (hidden batch rows excluded; `rows_over` incidents
  list their linked access events) plus `incident.json`; unknown incident is 404.
- **Range:** `from` and `to` (RFC3339, required, `to > from`) plus optional
  `instance_id` (alias `instance`), `principal`, `client_host`, `category`,
  `action`, `object`, `database` and `include_batches=1`. Events are the stored
  events matching like `/api/events`; hidden batch/RPC rows are excluded unless
  `include_batches=1`.

Missing both/neither mode, combining `incident_id` with range filters, invalid
RFC3339/reversed range, unknown category, invalid `include_batches` and unknown
parameters are 400. Verification rejects unexpected or duplicate ZIP entries
(including `incident.json` in a range package) with a clear error. The endpoint needs the archive signing key
(`503` when it is unavailable).

Offline verification (same published PEM as `/api/settings/archive/public-key`):

```
controld verify-evidence evidence.zip --public-key archive-public.pem
```

Exit code 0 prints `evidence ok: N events ...`; tampering of `events.jsonl`,
`manifest.json` or `manifest.sig`, a wrong key, or missing entries exits
non-zero with the failing check. See the [evidence runbook](../operations/evidence-package.md).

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
  `certs_expiring_30d`, `instances_without_inventory` and the additive
  `attention` object below. The addition is backward compatible: existing
  clients ignore the new key, and `attention` is always present with stable
  JSON types (`[]` arrays and `null`, never omitted).
  With the `instance` filter set, `incidents` (`open`, `ack`, `latest`,
  `recent`), `fleet` (counts and `items`), `instances_without_inventory` and
  `agents_by_version` include only that instance; without it they are
  unchanged. An incident belongs to an instance when its group key carries
  `instance_id`, when its rule filters that instance, or (for a global rule
  with no instance relation) it applies to every instance. All other existing
  fields keep their current scoping.
  - **`attention.items`**: array of at most 50 findings ordered by severity
    `critical` > `warn` > `info`, then `last_at` descending. Item shape:
    `{kind, code, severity, instance_id, instance_name, count, last_at}` where
    `kind` is `agent`, `integrity`, `delivery` or `baseline`, nullable fields
    are `null`, `count >= 1` and `last_at` is RFC3339 or `null`.
    - `agent` findings come from the same health evaluation as `GET /api/agents`
      (current state, never range-scoped, one item per problem): codes
      `agent_offline` (`critical`), `audit_error` (`critical`; audit read
      errors, disabled or stopped audits), `coverage_exceeded` (`critical`),
      `coverage_at_risk` (`warn`) and `exclusions_degraded` (`warn`), with the
      instance id and name; `last_at` is the report time for audit problems or
      the last heartbeat for an offline agent when known.
    - `integrity` findings are per affected instance within `from..to`:
      `integrity_invalid` (`critical`, `count` = mismatches, at least 1) and
      `integrity_missing_hours` (`warn`, `count` = closed hours missing a seal
      in `from..to`, excluding the current open UTC hour); `last_at`
      is the latest seal time when known.
    - `delivery`: one global `deliveries_failed` item (`warn`) with `count` =
      failed notification deliveries of all sources created in `from..to`,
      `last_at` = latest failed `created_at`, and null instance fields.
    - `baseline`: one `baseline_changes` item (`info`) with `count` = baseline
      changes detected in `from..to`, `last_at` = latest `detected_at`; its
      instance fields are set when the `instance` filter is set and null
      otherwise.
  - **`attention.integrity`**: `{last_seal_at, missing_hours, instances}`.
    `instances` lists every known instance (or only the filtered one) as
    `{instance_id, name, last_seal_at, missing_hours, valid}`; `missing_hours`
    counts closed hours missing a seal for each instance in `from..to`,
    excluding the current open UTC hour (it cannot be sealed yet); `valid` is
    the chain verification result over the range using the same logic as
    `GET /api/integrity/verify` (false when mismatches exist, null only when
    verification cannot be computed), top-level `last_seal_at` is the latest
    seal among in-scope instances and top-level `missing_hours` is their sum.
  - **`attention.deliveries`**: `{failed, last_failed_at}` for failed
    deliveries in `from..to` (global, as the corresponding item).
  - **`attention.baseline`**: `{changes, last_change_at}` for baseline changes
    in `from..to` within scope.
  - **`attention.maintenance_active`**: array of maintenance windows active at
    request time (`starts_at <= now < ends_at`) as
    `{id, instance_id, instance_name, starts_at, ends_at, note}`. With the
    `instance` filter set it includes that instance's windows and global
    (`instance_id: null`) windows; otherwise all active windows.
  - With `instance` set, all attention findings, counts, integrity instances
    and maintenance windows are limited to that instance (maintenance also
    includes global windows); agent health and maintenance are evaluated at
    request time, the other parts use the dashboard range `from..to`.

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
| GET, POST | `/api/maintenance-windows` | read-only (viewer GET; POST admin) | `handler.go:342` → `maintenance_window.go:71` `handleMaintenanceWindows` |
| PUT, DELETE | `/api/maintenance-windows/{id}` | admin only | `handler.go:343` → `maintenance_window.go:119` `handleMaintenanceWindowByID` |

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
  contract: [alert catalog](../features/alert-catalog/README.md).
- **Rule conditions** (alert-catalog S6). Optional `after_failures`
  `{"count": 5, "window_seconds": 300}`, `outside_schedule`
  `{"days": ["mon"], "from": "08:00", "to": "18:00"}`, `first_seen`
  `{"learning_days": 7}`, `rows_over` (a number) and `classified` (boolean on
  create, update and preview, with `PUT` null removing and omitted keeping) on
  create, `POST /api/alarm-rules/preview`, rule and template responses and the
  incident detail rule; absent when unset. On `PUT` an omitted field keeps the
  stored value, `null` removes it; `classified: true` restricts to events on
  classified inventory tables or followed tables with a platform label. A
  template's `classified` template carries `classified: true` and has no
  inputs. Semantics, validation and late events: [alert catalog](../features/alert-catalog/README.md#rule-conditions).
  The `massread` template is listed, previewed and activated only once an
  instance has sent row counts (otherwise absent, 404).
- **Rule shape.** `alarmRuleResponse`: `id`, `name`, `filter`, `group_by`,
  `threshold`, `window_seconds`, `silence_minutes`, `notify_channel`,
  `notify_target`, `channels`, `enabled`, `created_at`, and `template_key`
  (only on rules activated from a template; `PUT` and `PATCH` keep it and
  reject it in the body). `channels` is the list
  of notification channels of the rule, `[{id, name, type}]` ordered by name
  (`[]` when the rule only logs). `notify_target` is returned only for
  `email`; it is `""` for webhook, Slack and Teams because those URLs carry a
  secret token. `POST /api/alarm-rules` accepts
  `name`, `filter`, `group_by`, `threshold`, `window_seconds`,
  `silence_minutes`, `channel_ids`, and the legacy `notify_channel`,
  `notify_target` (`createAlarmRuleRequest`) and answers 201 with the rule.
- **Rule channels** (notification-channels S8). `channel_ids` lists existing
  notification channels (at most 50, repeats ignored); an unknown id is a 400
  `channel_ids must reference existing notification channels` and nothing is
  stored. On `PUT` it replaces the rule's channels (`[]` clears them). A rule
  with no channels only logs. The legacy `notify_channel` / `notify_target`
  are accepted for one version: a webhook, Slack or email target is converted
  to a channel (reusing the channel that already has the same target, so
  identical targets share one channel, named like `Slack – hooks.slack.com`)
  and added to `channel_ids`; `notify_channel` may be omitted when
  `channel_ids` is sent, and a legacy channel without a target is ignored when
  `channel_ids` is sent. The URL is never stored in the rule: for a URL type
  the rule keeps `notify_channel` and an empty `notify_target`. On `PUT`, a
  `notify_channel` of `log` (or only `channel_ids`) leaves the rule with
  exactly the channels sent. A `PUT` that sends none of `channel_ids`,
  `notify_channel` and `notify_target` (an older client) keeps the rule's
  channels and legacy columns unchanged; only `channel_ids: []` or a legacy
  `log` unlinks them.
- **Notification validation** (`validNotify`, `alarms.go:209`): 400
  `notify_channel must be log, webhook, email or slack`; for webhook and slack
  `notify_target must be an http or https URL for <channel>` and a URL without
  a host is `notify_target must be an http or https URL with a host for <channel>`; for email
  `notify_target must list at least one email address for email` or
  `notify_target must be a comma-separated list of valid email addresses for email`.
  Email also requires SMTP configuration: 400
  `email notifications require SMTP configuration (Settings > SMTP)`
  (`alarms.go:256`).
- **Rule update.** `PUT /api/alarm-rules/{id}` takes the create fields
  (`name`, `filter`, `group_by`, `threshold`, `window_seconds`,
  `notify_channel`, `notify_target`) plus optional `enabled` and
  `silence_minutes` (`updateAlarmRuleRequest`, `alarms.go:79`); omitted
  `enabled` / `silence_minutes` keep their stored values, and `id` /
  `created_at` are preserved (`store.UpdateRule`,
  `control-plane/internal/store/alarms.go:182`). It repeats the create checks
  (notification target, SMTP for email, non-negative `silence_minutes`) and
  answers 400 with the store's validation message, 404
  `{"error":"alarm rule not found"}`, or 200 with the updated rule
  (`alarms.go:424` `handleUpdateAlarmRule`).
- **Rule patch.** Body `{"enabled": bool, "silence_minutes": int}`; 400
  `enabled or silence_minutes is required` or
  `silence_minutes must be non-negative`; 200 with the updated rule; 404
  `{"error":"alarm rule not found"}`; DELETE answers 204 with no body
  (`alarms.go:handleAlarmRuleByID`).
- **Preview.** `POST /api/alarm-rules/preview` body: `filter`, `group_by`,
  `threshold`, `window_seconds`, `range` (`previewAlarmRuleRequest`). The saved
  preview takes `?range=`. Both answer `alarmPreviewResponse`: `range`
  (`from`, `to`), `matched`, `total`, `threshold`, `window_seconds`,
  `group_by`, `groups` (`key`, `count`, `last_at`, `breaching`),
  `breaching_groups`, `sample` (events). An invalid range is 400
  `{"error":"range must be 1h, 24h, 7d, 30d or all"}` (`alarms.go:302`, message at `alarms.go:307`).
- **Incidents list.** Query: `status` (`open`, `ack`, `resolved`, `all`;
  default is open plus acknowledged) and `rule_id`; a bad status is 400
  `{"error":"status must be open, ack, resolved or all"}` (`alarms.go:501`).
  Response items: `id`, `rule_id`, `rule_name`, `group_key`, `status`,
  `event_count`, `opened_at`, `last_event_at`, `closed_at`, and the nullable
  `acknowledged_by`, `acknowledged_at`, `resolved_by`, `resolved_at`
  (`incidentResponse`; null until the action happens and for incidents that
  predate them). The stored status `acknowledged` is exposed as `ack`
  (`alarms.go:136`).
- **Incident detail.** `GET /api/incidents/{id}` returns the incident list
  fields plus `rule` (snapshot of `name`, `filter`, `group_by`, `threshold`,
  `window_seconds`, `silence_minutes`, `notify_channel`), `group` (the group key
  as an object, e.g. `{"principal":"EXAMPLE\\x","client_host":"172.16.1.9"}`),
  `range` (`from` = `opened_at` minus the rule window, `to` = `closed_at` or now,
  half-open), `notified_at`, `activity`, `notes`, the additive
  `changes` array and the additive `distinct_statements`. `changes` is always
  present: `[]` for normal event incidents, for an incident of the
  `baseline` template one entry per covered change
  `{id, detected_at, section, database_name, key, before, after, rollback}`
  (oldest first; `rollback` nullable) from `alarm_incident_changes`, and for an
  incident of the `config` template synthesized from its matching events. The
  config changes parse the event statement for `sp_configure 'option', value`
  (including `EXEC`, `N'…'`, quoted/escaped literals, commas and numeric values;
  `@variable` forms are ignored); when the event is only `RECONFIGURE`, they look
  for a companion `dml EXECUTE` on `sys.sp_configure` (or statement naming
  `sp_configure`) in the same instance, session (`raw.session_id`, falling back
  to the stored session), principal when present and within 2 minutes. `before`
  is the latest `baseline_changes` row for that option with `detected_at` up to
  15 minutes after the event whose `after` matches the new value (using its
  `before`), otherwise the current `baseline_items` value only when parseable
  and different from the new value, otherwise null. `rollback` is the
  `sp_configure` statement (with `show advanced options` when advanced in the
  baseline or mentioned in the statement) or null when `before` is unknown.
  When no option can be parsed the entry is `{key: "configuración", before:
  null, after: null, rollback: null}`; stored baseline changes are merged too.
  `distinct_statements` counts the statements ([split statements](#split-statements)) among
  the incident's related events (same conditions as the related-events list),
  i.e. statements rather than audit parts. `event_count` keeps its stored value
  and is not recomputed. `activity` is the ordered history of
  `{type,by,at}`: `opened` (`by` `sistema`, `at` = `opened_at`), `acknowledged`
  and `resolved`; `by` is null when the actor was not recorded (incidents
  resolved before attribution existed). `notes` lists
  `{id,author,text,created_at}`, oldest first (newest last). Unknown id is 404
  `{"error":"incident not found"}`.
- **Incident related events.** `GET /api/incidents/{id}/events` returns the
  events the engine counts for that rule filter, group values and `range`
  (same conditions as `CountGroups`), newest first, in the `/api/events` shape
  (`items`, `total`, `limit`, `offset`). Batch/RPC_COMPLETED rows are hidden
  from ordinary incidents; a `rows_over` (massread) incident lists the access
  events linked to its batches instead of the batch rows, and its
  `event_count` follows that view. Linked access events carry the derived
  `query_rows`/`query_ms` or `query_unlinked` fields like `/api/events`.
  Query: `limit` (default 50, max 500),
  `offset`, `format=json|csv`. Each JSON item also carries the additive
  `split_part` marker described under `GET /api/events` (one grouped query per
  page). `format=csv` answers `text/csv` as an
  attachment with the header `id,occurred_at,instance_id,database_name,category,action,principal,client_host,object_name,success,severity,application_name,statement`;
  `limit` defaults to and is capped at 10000 rows, and cells that start with
  `=`, `+`, `-` or `@` get a leading `'`. Bad values are 400 with the
  `/api/events` limit/offset messages or `format must be json or csv`.
- **Incident breakdown.** `GET /api/incidents/{id}/breakdown` returns `range`,
  `total`, the additive `distinct_statements` (same count as the incident
  detail), `tops` (`actions`, `objects`, `databases`, `client_hosts`,
  `principals`: up to 5 `{value,count}` each, empty values skipped) and
  `series` (`bucket_seconds`, `threshold`, `points` of `{at,count}`). It uses
  the same view as related events (hidden batches; massread access events) and
  the bucket is one minute and grows in whole minutes so a series never exceeds
  240 points; empty buckets are included.
- **Incident actor.** Ack and resolve record who did it: the session display
  name (username when it has none), the API token `name`, or
  `token de administrador` for the admin token; the engine's auto-resolve
  records `sistema`.
- **Incident notes.** `POST /api/incidents/{id}/notes` with
  `{"text":"..."}` (`application/json`) trims the text and requires 1 to 2000
  characters, else 400 `{"error":"text must be 1 to 2000 characters"}`; an
  unknown incident is 404 `{"error":"incident not found"}`; non-POST is 405
  with `Allow: POST`; viewers get 403 and anonymous callers 401. Success is
  201 with the note `{id,author,text,created_at}`, the author being the actor
  above. Deleting a rule deletes its incidents' notes.
- **Incident actions.** Non-POST is 405 with `Allow: POST`; a malformed path is
  404; an unknown incident is 404 `{"error":"incident not found"}`; a resolved
  incident is 409 `{"error":"incident already resolved"}`; a race between read
  and update is 409 `{"error":"incident state changed"}`; success is 200 with
  the updated incident (`alarms.go:handleIncidentSub`).

### Instances, agents and databases

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, POST | `/api/instances` | read-only | `handler.go:195` → `handler.go:515` `handleInstances` |
| GET, PATCH | `/api/instances/{id}` | instances | `handler.go:196` → `factory.go:220` `handleInstanceSub` |
| GET | `/api/instances/{id}/certificates` | instances (admin only) | `factory.go:238` → `factory.go:341` `handleCertificates` |
| POST | `/api/instances/{id}/revoke` | instances (admin only) | `factory.go:238` → `factory.go:341` `handleCertificates` |
| GET | `/api/instances/{id}/scripts` | instances (viewer allowed) | `factory.go:242` → `factory.go:474` `handleScripts` |
| GET | `/api/instances/{id}/scripts/{name}` | instances (admin only) | `factory.go:242` → `factory.go:474` `handleScripts` |
| GET | `/api/instances/{id}/agent-bundle` | instances (admin only) | `factory.go:251` → `factory.go:220` `handleInstanceSub` |
| GET | `/api/instances/{id}/agent-installer` | instances (admin only) | `factory.go:251` → `factory.go:412` `serveInstaller` |
| GET | `/api/agents` | read-only | `handler.go:203` → `handler.go:592` `handleAgents` |
| GET, POST | `/api/agents/{id}/orders` | GET read-only, POST admin | `agent_orders.go` `handleAgentOrders` |
| POST, DELETE | `/api/agents/{id}/update` | admin | `handler.go` → `agent_update.go` `handleAgentSub` |
| GET | `/api/update` | read-only | `handler.go:322` → `update.go:36` `handleUpdate` |
| POST | `/api/update/check` | admin | `handler.go:323` → `update.go:49` `handleUpdateCheck` |
| GET | `/api/update/installer` | admin | `handler.go:324` → `update.go:96` `handleUpdateInstaller` |
| POST | `/api/update/apply` | admin | `handler.go:325` → `update.go:144` `handleUpdateApply` |
| GET | `/api/databases` | read-only | `handler.go:197` → `handler.go:552` `handleDatabases` |

- **Release notes.** `GET /api/update` and `POST /api/update/check` also answer:

  ```json
  {"notes":[{"version":"0.1.43","date":"2026-05-02",
             "groups":[{"title":"Mejoras","items":["Texto con **negrita** y `código`."]}]}],
   "current_notes":{"version":"0.1.42","date":"2026-04-01",
             "groups":[{"title":"Correcciones","items":["..."]}]}}
  ```

  `notes` is always an array, newest first, with every version strictly newer than
  `current_version` that the verified `latest.json` publishes (it holds recent versions, up to
  64 KiB). It is empty when up to date, when the check failed, on `dev` builds and when the
  release publishes no usable notes; it does not depend on `update_available`.
  `current_notes` is the same object for the running version, built into the binary (no
  internet needed); the field is omitted when there is none. `date` is `YYYY-MM-DD`. Group
  titles are `Novedades`, `Mejoras`, `Correcciones` or `Antes de actualizar`, but clients
  must show any title. Items are plain text that may contain `**bold**` and `` `code` ``
  marks: render them as text and simple lists, never as HTML.
- **Instance list.** `GET` returns an array of `instanceResponse`: `id`,
  `name`, `engine`, `host`, `port`, `environment`, `categories`,
  `event_count`, `last_event_at`, `agent_status`, `agent_last_seen_at`,
  `revoked`, `revoked_at` (`handler.go:499`). `POST` creates one through the
  agent factory (`factory.go:121` `handleCreateInstance`).
- **Agents.** Array of `agentResponse`: `id`, `instance_id`, `version`,
  `status`, `online`, `last_seen_at`, `latest_version`, `update_available`,
  `revoked`, `revoked_at`, `update_target` (`handler.go` `agentResponse`).
  `online` means the agent was seen within `agentOnlineWindow` (2 minutes,
  `handler.go:70`). `update_target` is the version the operator asked the
  agent to update to, empty when none; the other fields are unchanged.
  `health` (additive) is the audit health from the agent's last heartbeat:
  `status` (`ok`, `warn`, `critical` or `unknown`), `reasons[]`
  (`code`, `message`, `path`; `message` follows the request language:
  `Accept-Language`, then `SQLAUDIT_LANG`, default Spanish), `audits[]` (`path`, `audit_name`,
  `enabled`, `status_desc`, `newest_event_at`, `lag_seconds`,
  `disk_free_bytes`, `disk_total_bytes`, `last_error` `{code, message}`,
  `audit_files`, `oldest_file_unix_ms`, `total_file_bytes`, `max_file_size_bytes`,
  `max_rollover_files`, `degraded_message`, `reading_mode`, `notice`; unmeasured
  values are `null` except `reading_mode`, which is always present and `""`
  when unknown (including older agents), otherwise `per_file`, `whole_pattern`
  or `full_scan_fallback`, and `notice`, always present and `""` when none
  (informational reading notices capped at 512 UTF-8 bytes; real read errors
  remain in `last_error`) and `reported_at`. An agent that never reported (older agent)
  is `unknown` with the single reason `no_data` ("sin datos de salud"), empty
  `audits` and `reported_at` null. Reason codes (Spanish example messages below;
  English is served when negotiated): `audit_disabled`,
  `audit_stopped`, `read_error`, `audit_notice` (warn when `notice` is non-empty:
  message `Aviso de lectura de auditoría: <notice>` / `Audit reading notice: <notice>`,
  independent from `read_error` so both can appear together; older agents that
  put notice text in `last_error_message` still show `read_error`), `lag`, `disk_low`, `agent_offline` (critical: last heartbeat
  older than 5 minutes, "Agente sin reportar desde hace N min"), `no_data`,
  `exclusions_degraded` (warn, message = `degraded_message`: reduced exclusion rules
  retry in the background, never critical `read_error`; old agents that put the text in
  `last_error_message` still show `read_error`), `reading_degraded` (warn when
  `reading_mode` is `whole_pattern` or `full_scan_fallback`: single-cursor reading of
  the whole pattern, message `El agente lee la ruta de auditoría con un solo cursor en
  lugar de archivo por archivo` / `The agent reads the audit path with a single cursor
  instead of file by file`, or incremental read failure scanning every file, message
  `El agente está releyendo todos los archivos de auditoría porque falló la lectura
  incremental` / `The agent is re-reading all audit files because the incremental read
  failed`; `per_file` and unknown produce no reason), `coverage_at_risk` (warn when the agent
  is behind by at least half of the coverage window) and `coverage_exceeded` (critical
  when behind by the full coverage window, so audit files may already be rolling over and
  losing events); both coverage messages include hours with one decimal (e.g.
  "Cobertura de auditoría: ~10.0 h; el agente está atrasado 6.0 h") and use the last known
  audit health of the newest active path, also while the agent is offline. Configuration
  drift (from `HeartbeatRequest.audit_spec_state`): `audit_drift` (critical: missing or
  disabled platform specification, missing server group, missing xp_cmdshell specification
  in master), `audit_drift_extra` (warn: extra group on the server specification),
  `audit_script_outdated` (informative, does not raise the status:
  `LOGIN_CHANGE_PASSWORD_GROUP` or `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP` is
  missing and was never reported, because the instance was set up with an older
  script; password changes/unlocks or table permission changes are not audited
  until `server-spec` is applied again) and
  `drift_unknown` (warn, "Sin permiso para verificar la configuración": the agent could not
  read the catalog). An agent that never sent spec state has no drift reason. `health` also
  has `followed_coverage[]` (`instance`, `database`, `schema`, `table`, `covered_by_spec`):
  per followed object (table or procedure; `table` carries the object name) of the agent's
  instance, `covered_by_spec` is `true` when at least one stored event of that instance,
  database and object (`schema.name`, case-insensitive) at or after the follow `created_at`
  exists (the same rule as the API status `covered`), and `false` while `pending`. It no
  longer depends on a platform database audit specification and is reported for every
  followed object of the instance, even when the agent never sent spec state; the field
  name is kept for compatibility. Drift counts in `GET /api/overview` `agents_health` too.
  Rules and thresholds: `docs/features/agents/README.md`.

  Coverage window model: with retention facts
  `capacity = max_rollover_files * max_file_size_bytes` and
  `total_file_bytes > 0`, the average ingest rate is `total_file_bytes / elapsed`
  (`elapsed = now - oldest_file_unix_ms`) and the estimated window is
  `capacity * elapsed / total_file_bytes`; when capacity or total file bytes is missing/0
  the window falls back to plain `elapsed`. A few small files therefore give days or
  weeks, and files full at capacity approach `elapsed`. Rate-based messages say
  `Cobertura estimada de auditoría: ~10.0 h; el agente está atrasado 6.0 h` (hours with
  one decimal); `coverage_at_risk` is at 50% of the window and `coverage_exceeded` at
  100%. A future `newest_event_unix_ms` falls back to `lag_seconds`; a future or missing
  `oldest_file_unix_ms` gives no coverage reason.
- **Remote actions.** `POST /api/agents/{id}/orders` (admin) with
  `{"action":"restart"}` or `{"action":"read_inventory"}` (no other value, no free
  commands) returns `202` with the order:
  `{"id","action","state","requested_by","requested_at","expires_at","received_at","completed_at","agent_started_at"}`
  (the last three are `null` until reported; `completed_at` is also set for `not_possible`
  and `cancelled`). `state` is `requested`, `received`, `done`, `not_possible` (the agent
  stayed running), `cancelled` (a restart replaced this inventory read) or `expired` (10 minutes after the request, by the server's clock; an expired order is
  never delivered). `GET /api/agents/{id}/orders` (any role) returns
  `{"agent_id","started_at","actions":{"restart":{"available","code","message","restart_blocker"},"read_inventory":{...}},"manual_commands":[{"os","command"}],"orders":[...]}`,
  newest order first, at most 10. `code` and `message` are `""` when available.
  `restart_blocker` is additive and omitted unless the action is `restart` blocked with
  a reported blocker code: `not_a_service`, `recovery_not_configured` or
  `recovery_unverified` (older agents omit it).
  Errors: `400 invalid_action`; `404` `agent not found`; `401` anonymous; `403` viewer
  POST. A refused order is `409` (`429` for `restart_too_soon`)
  `{"error","code","manual_commands"}` with `code` one of `agent_revoked`,
  `agent_offline`, `agent_unsupported` (update the agent first),
  `restart_not_supported` (`error` says why: not a service, recovery not configured, or
  not verified; the body also carries `restart_blocker` with `not_a_service`,
  `recovery_not_configured` or `recovery_unverified` when known, omitted otherwise),
  `inventory_not_supported`,
  `order_pending` (a restart is not blocked by a pending inventory read: it cancels it),
  `restart_too_soon` (one restart per 5 minutes). `code` and `error` stay unchanged for
  legacy clients. `GET /api/agents` items carry
  `update_blocked` (`not_a_service`, `recovery_not_configured`, `recovery_unverified`)
  only while an update target is waiting for that reason.
  `manual_commands` holds the command for the agent's OS, or both when it never
  reported one. See `docs/operations/remote-agent-actions.md`.
- **Agent update target.** `POST /api/agents/{id}/update` (admin; `{id}` is the
  agent `id` of `GET /api/agents`) sets the agent's update target to the version of the
  agent binary the control plane currently serves (the version that binary
  reports with `--version`, the same as `GetAgentUpdateInfo`, not the control
  plane's own version) and returns `202`
  `{"agent_id":"<id>","target_version":"<version>"}`. An unknown agent is `404`
  `{"error":"agent not found"}`; an agent whose reported version is not strictly
  older than the served version, or a served version that is unknown, is `409` `{"error":"agent is up to date"}` and
  nothing is stored. `DELETE /api/agents/{id}/update` (admin) clears the target
  and returns `204` with no body. The target is stored in `agents.update_target`
  (migration `0014`, additive) and survives a restart; the agent receives it as
  `HeartbeatResponse.apply_update_version` on its next heartbeat (see
  `grpc-audit.md`).
- **Update status.** `GET /api/update` returns `updateResponse` (`update.go:16`):
  `current_version` (running `controld` version), `latest_version` (the
  signature-verified descriptor version or empty), `update_available`,
  `checked_at` (RFC3339 UTC or empty), `error` (a short reason or empty),
  optional `asset`, optional `last_apply`, `notes` (always an array) and
  optional `current_notes`; the response never includes key material, the
  signature or descriptor bytes. `update_available` is true only when
  `error` is empty, `latest_version` is strictly newer than `current_version`
  as a semantic version (`version.StrictlyNewer`, `version.go:23`; a leading
  `v` is accepted and equal, older, unparsable and `dev` versions never
  count), and the release offers a host update (`Status.OffersHost`,
  `update.go:75`, `update/assets.go:80-85`): on Windows always (the legacy
  installer fields), on other hosts only when the descriptor lists a
  `controld` asset for the host's `runtime.GOOS`/`runtime.GOARCH` (a
  descriptor without `assets`, from before multi-platform releases, keeps the
  strictly-newer answer). When the release lists the host's asset and an
  update is available, the response adds `asset` naming that release file
  (`update.go:24,87-89`; the `platform-installer` asset on Windows, the
  `controld` tarball elsewhere); it is omitted otherwise. `notes` and
  `current_notes` are described under
  [Release notes](#instances-agents-and-databases); when the host installer has
  recorded a result in `<data dir>\logs\platform-setup.log`, the response adds
  `last_apply` (`update.ReadLastApply`): `{"result":"ok"|"failed","at":"<RFC3339 UTC>","error":"<short reason>"}`
  (`error` only when failed); it is omitted when the log is missing, unreadable
  or has no result line. `controld` refreshes the cached status at startup and
  hourly (`update.Cache.Run`, `cache.go:52`). When no check has completed,
  `latest_version`, `checked_at` and `error` are empty.
- **Databases.** `?instance=<id>` filters; response items are `instance_id`,
  `database_name`, `event_count`, `last_event_at` (`handler.go:545`).
- **Instance detail.** `GET /api/instances/{id}` answers
  `createdInstanceResponse` or 404 `{"error":"instance not found"}`;
  `PATCH` accepts the pointer fields `name`, `host`, `port`, `environment`,
  `sql_username`, `sql_password`, `categories`, `audit_path`, `sql_auth`
  (`updateInstanceRequest`, `factory.go:49`) and answers 200 with the detail
  or 404. Both require the agent factory to be configured; otherwise 503
  `{"error":"agent factory is not configured"}` (`factory.go:77`).
- **Certificates and revoke.** `GET .../certificates` returns
  `certificatesResponse`: `instance_id`, `revoked`, `revoked_at`,
  `revoked_reason`, `certificates` (`serial`, `kind`, `identity`,
  `not_before`, `not_after`, `issued_at`, `revoked_at`, `revoked_reason`).
  `POST .../revoke` takes `{"reason": "..."}` (trimmed, required, at most 200
  runes: 400 `reason is required` / `reason must be at most 200 characters`)
  and then returns the same certificate listing (`factory.go:handleCertificates`).
- **Scripts.** `GET .../scripts` returns the catalogue as JSON from
  `factory.Scripts()`. `GET .../scripts/{name}?<options>` returns T-SQL as
  `text/plain; charset=utf-8`; `download=1` adds a
  `Content-Disposition: attachment` header. Unknown script names are 404
  `{"error":"script not found"}`; option validation errors are 400
  (`factory.go:474-520`). The `permission` category of `server-spec` includes
  `LOGIN_CHANGE_PASSWORD_GROUP` and `SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP`
  (table GRANT/REVOKE/DENY); older scripts must be re-applied. A database audit
  specification named `SqlAuditPlatform_DB` bound to a previous audit (`audit_guid
  IS NULL` or another audit) is switched `WITH (STATE = OFF)` when enabled,
  dropped and recreated for the current audit by the master xp_cmdshell section
  (also in the bundle `setup-sql-audit.sql`), instead of failing with THROW
  50005; a missing server audit still raises THROW 50004. `setup-sql-audit.sql`
  contains only that guarded `DROP DATABASE AUDIT SPECIFICATION` (it never drops
  the server audit or its specification). The catalogue payload and the option names are owned
  by `control-plane/internal/factory`; request/response detail beyond the
  content types is TBD (owner: factory package). `server-audit` never reads the
  exclusion rules and never writes, replaces or removes the audit `WHERE`
  predicate; it leaves an existing predicate untouched and its guidance comments
  show how to restore the operator's own filter.
- **Agent downloads.** Both require `?os=windows|linux` (400
  `os must be windows or linux`), a known instance (404
  `instance not found`), and the binary on disk (503
  `agent binary not available: expected <path>`;
  `setup stub not available: expected <path>` for the Windows installer).
  The bundle is `application/zip` named
  `sqlaudit-agent-<id>-<os>.zip`; the installer is
  `application/vnd.microsoft.portable-executable` named
  `sqlaudit-agent-setup-<id>.exe` on Windows or `application/x-sh` named
  `sqlaudit-agent-<id>.run` on Linux. Both set `Cache-Control: no-store`
  (`factory.go:handleInstanceSub`, `factory.go:serveInstaller`).

#### Host update endpoints

`GET /api/update` is covered by [Update status](#instances-agents-and-databases)
and [Release notes](#instances-agents-and-databases). `POST /api/update/check`
(admin; other methods 405 with `Allow: POST`) forces a fresh check, subject to
the check cooldown, and answers with the same body as `GET /api/update`
(`update.go:49-63`). `POST /api/update/check`, `GET /api/update/installer` and
`POST /api/update/apply` are `accessAdmin`: an admin bearer token or admin
session is required; viewers get 403 and anonymous callers 401.

- **Installer stream.** `GET /api/update/installer` (admin; `requireGET`, so
  another method is 405 with `Allow: GET`) streams the platform installer named
  by the current verified check without writing it to disk. It resolves the
  installer from the cached status (`update.InstallerAsset`): a check error,
  nothing strictly newer, or a missing/unsafe platform `.exe` name or an empty
  URL answers 404 `{"error":"no update available"}`. When the installer cannot
  be opened from the release host (non-https URL, upstream error, timeout, unsafe
  redirect or size over the downloader cap), it answers 502
  `{"error":"update download failed"}` without leaking upstream details. On
  success it answers 200 with `Content-Type: application/octet-stream`,
  `Content-Disposition: attachment; filename="<name>"`, `Cache-Control:
  no-store`, `Content-Length` when the upstream declared one, and the exact
  installer bytes copied through a 32 KiB buffer (`update.go:96-130`; downloader
  defaults: 5 minute timeout, 256 MiB cap). If the stream fails after the
  headers are sent, the handler only logs it and the body ends early.
- **Apply.** `POST /api/update/apply` (admin; no request body is read; another
  method is 405 with `Allow: POST`) stages and verifies the installer named by
  the verified descriptor before answering. The verified file is written under
  `update-staging-*` in the data directory and its sha256 is checked against
  the signed descriptor. On Windows it answers 202
  `{"target_version":"X.Y.Z","status":"applying"}` and launches the staged
  installer detached with `/quiet` only after the response is flushed, so the
  host can stop `controld` and restart the installation; a launch failure is
  logged after the response. On any non-Windows host nothing is launched: it
  answers 200
  `{"target_version":"X.Y.Z","status":"staged","staged_path":"<path>"}` and the
  verified `controld` tarball stays for the operator to apply; staging does not
  hold the apply lock, so it can be repeated. Any failure to stage (nothing
  newer offered, a download or sha256 verification failure, or a concurrent
  Windows apply already in progress, or no applier configured) answers 409
  `{"error":"no update available"}` (`update.go:144-178`,
  `control-plane/internal/update/apply.go`). The staging directory keeps the
  verified installer for manual rollback.

### Exclusions

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, POST | `/api/exclusions` | read-only | `handler.go:344` → `exclusions.go:210` `handleExclusions` |
| GET, POST, PATCH, DELETE | `/api/exclusions/preview`, `/api/exclusions/suggestions`, `/api/exclusions/overview`, `/api/exclusions/{id}` | read-only | `handler.go:345` → `exclusions.go:288` `handleExclusionSub` |

| Method | Path | Dispatch |
|---|---|---|
| POST | `/api/exclusions/preview` | `exclusions.go:293` → `exclusions.go:335` `handleExclusionPreview` |
| GET | `/api/exclusions/suggestions` | `exclusions.go:295` → `exclusions.go:385` `handleExclusionSuggestions` |
| GET | `/api/exclusions/overview` | `exclusions.go:297` → `exclusions.go:260` `handleExclusionOverview` |
| PATCH, DELETE | `/api/exclusions/{id}` | `exclusions.go:299` → `exclusions.go:303` `handleExclusionByID` |

- **Rule shape.** `exclusionResponse`: `id`, `scope`, `instance_id`, `field`,
  `pattern`, `conditions`, `enabled`, `note`, `created_at`, `updated_at`,
  `created_by`, `updated_by`, `server_side`. `server_side` is kept for
  compatibility with older clients and is always `false`: rules are applied
  only by the agent, never in the SQL Server audit `WHERE` (`server_side` is
  never a validation error). `conditions` is a list of
  `{field, pattern}` and is always filled; an event is excluded only when all of
  them match, and any matching rule excludes. `field` and `pattern` repeat the
  single condition and are `""` when there are several. Fields: `principal`,
  `database`, `action`, `object`, `client_host` (IP address), `application`,
  `host_name` (machine name; sent by the client program, so it can be forged).
  `created_by`/`updated_by` are `""` on rules older than this.
- **Create.** `POST` takes `scope`, `instance_id`, `enabled`, `note` and either
  `field` + `pattern` or `conditions`, never both; answers 201. A pattern of
  only spaces is 400.
- **Change.** `PATCH` takes `pattern` (one-condition rules only), `conditions`
  (replaces them all), `enabled`, `note`; an empty patch is 400
  `pattern, conditions, enabled or note is required`. `DELETE` answers 204.
  Every create, change and delete records user and time
  (`exclusion_rule_changes`).
- **Limits.** Any number of conditions, a field may repeat, exact duplicates are
  rejected. The enabled rules one instance receives (global plus its own) may
  hold 2000 conditions in total, one SQL parameter each; creating or enabling
  past that is 400 `invalid exclusion: too many exclusion conditions for one SQL
  Server query: <used> of 2000 are already used by the enabled rules, <free>
  available, this rule needs <n>`. Bodies over 64 KiB are accepted only with
  `conditions` (up to 4 MiB).
- **Absent values.** A condition on a value the event does not have never
  matches, except in a one-condition rule on a field other than `host_name`,
  where the value counts as empty text (so `*` matches it).
- **Preview.** Body `field` + `pattern` or `conditions`, plus `instance_id`,
  `range` (`24h` default, `7d`, `30d`). Response: `matched`, `total`, `range`;
  `conditions` (`field`, `pattern`, `matched` for that condition alone);
  `samples` (`value`, `count`; one-condition rules only, else `[]`); `events`
  (newest 5 hidden: `id`, `occurred_at`, `instance_id`, `category`, `action`,
  `success`, `principal`, `database_name`, `object_name`, `client_host`,
  `application_name`, `host_name`; absent values are `null`); `warnings`
  (`code`, `count`, and `accounts` or `fields`); `alarm_rules` (enabled alarm
  rules that would lose events: `id`, `name`, `events`); `partial` and
  `covered_from` (below).
- **Warning codes.** `failed_logins`, `permission_changes`, `audit_changes`
  (`count` = hidden events); `admin_account` (`accounts`: every event of theirs
  in the range would be hidden and at least one is evidence of administration:
  a `permission` action other than `CHANGE_OWN_PASSWORD`, `RESET_OWN_PASSWORD`
  and `IMPERSONATE`, or a listed server-administration action such as
  `ALTER_SETTINGS`, `BACKUP`, `RESTORE`, `DBCC` or `SERVER_SHUTDOWN`; the
  `admin` category alone is not enough, see `administrativeEvent` in
  `store/exclusions.go`; `count` = all the events of those accounts);
  `matches_any_value` (`fields` whose pattern matches
  anything, empty included, such as `*`; `count` = `matched`).
- **How text is compared.** The preview, its per-condition counts, samples,
  warnings and affected alarm rules, and the `excluded` badge of suggestions use
  one matcher (`store/exclusion_match.go`), which follows the agent's
  `Latin1_General_CI_AS`: trimmed texts; case, width and kana ignored; accents
  significant; an action also matched by its raw `action_id` or, for events
  stored without one, the id its name stands for (`GRANT`, `REVOKE` and `DENY`
  stand for two each, so their ids do not count those events).
- **Where it differs from the agent.** It may report more than the agent hides:
  several readings of a text are tried (composed and decomposed accents, `ß`,
  `æ` and `œ` as two letters, a supplementary character as one or two
  characters or as nothing, format characters as nothing) and any one matching
  counts; an object's bare name is also tried after every dot. It may report
  less in rare cases: characters of the basic plane the old collation gives no
  weight (added to Unicode after it) and equivalences not listed above, such as
  other ligatures, superscript or circled forms, or control characters inside a
  value.
- **Partial previews.** A preview counts from the newest events backwards for
  about 5 seconds. When that does not reach the start of the range it answers
  200 with `partial` true: `matched`, `total`, the per-condition counts,
  samples, events, warnings and alarm rules then cover only the events since
  `covered_from` (RFC 3339 UTC). Otherwise `partial` is false and `covered_from`
  is the start of the range. A partial result is a floor: older events may add
  warnings or alarm rules. `admin_account` judges only the covered events.
- **Time limit.** Only when not even the newest part can be counted in 20
  seconds does it answer 422 `exclusion preview took too long after 20s: use a
  shorter range, one instance or fewer conditions`. A client that disconnects
  stops the work.
- **Server-side rules.** None. `server_side` stays in the JSON for compatibility
  but is always `false`; creating, changing, disabling or deleting a rule takes
  effect in the agent within ~60 s, with no script to re-run. A predicate an
  operator wrote into the SQL Server audit `WHERE` belongs to the operator: the
  `server-audit` script leaves it untouched, and a predicate written by an
  earlier version has to be restored or removed by the operator (see
  `docs/features/noise-exclusions/README.md`). Excluded events still remain in
  the `.sqlaudit` files on disk.
- **Suggestions.** Query `instance`, `range`; response `range`, `total`,
  `fields` (each field, now including `host_name`, maps to items `value`,
  `count`, `excluded`). `excluded` is true only when a rule hides every event
  with that value, so a rule that also tests another field does not set it.
- **Overview.** `GET /api/exclusions/overview?instance_id=&range=24h|7d|30d|all`
  (viewer allowed; default `range` `24h`; invalid range is 400
  `range must be 24h, 7d, 30d or all`) returns `{range, active_rules,
  hidden_events, affected_alarms, partial, covered_from}`. `active_rules` is
  the number of enabled rules in scope (global rules plus the instance's rules
  when `instance_id` is given, or every enabled rule when omitted).
  `hidden_events` is the count of distinct stored events in the range matched
  by any enabled rule in scope (the same matcher as preview; an instance-scoped
  rule only applies to its own instance, and rules are unioned without double
  counting). `affected_alarms` is the number of distinct enabled alarm rules
  that would lose at least one hidden event, using each rule's filter and
  conditions. It counts newest chunks backwards under the preview time budget;
  when the budget runs out it answers 200 with `partial: true` and counts only
  events since `covered_from` (RFC 3339 UTC), otherwise `partial: false` and
  `covered_from` is the start of the range. Empty data answers zeros and
  `partial: false`. A bad range is 400 `range must be 24h, 7d, 30d or all`;
  when the newest chunk exceeds the time limit it answers 422.
- **Errors** (`exclusionErr`): 400 with the store's validation message, 400
  `range must be 24h, 7d, 30d or all` for a bad overview range (the overview
  accepts `24h`, `7d`, `30d` and `all`), 400 `range must be 24h, 7d or 30d` for
  a bad range from `exclusionErr`, 404 `instance not found`, 404 `exclusion rule
  not found`.

### Settings

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, PUT | `/api/settings/timezone` | read-only (viewer GET; PUT is admin-only) | `handler.go` → `timezone.go` `handleTimezone` |
| GET | `/api/timezones` | read-only | `handler.go` → `timezone.go` `handleTimezones` |
| GET, PUT | `/api/settings/archive` | admin | `handler.go` → `archive_settings.go` `handleArchiveSettings` |
| GET | `/api/settings/archive/public-key` | admin | `handler.go` → `archive_settings.go` `handleArchivePublicKey` |
| GET | `/api/archive/days` | admin | `handler.go` → `archive_days.go` `handleArchiveDays` |
| POST | `/api/archive/days/{day}/verify` | admin | `handler.go` → `archive_days.go` `handleArchiveDaySub` |
| POST | `/api/archive/consult` | admin | `handler.go` → `archive_consult.go` `handleArchiveConsult` |
| GET | `/api/archive/consult/{session}/events` | admin | `handler.go` → `archive_consult.go` `handleArchiveConsultSub` |
| DELETE | `/api/archive/consult/{session}` | admin | `handler.go` → `archive_consult.go` `handleArchiveConsultSub` |
| GET, PUT | `/api/settings/smtp` | admin | `handler.go:214` → `settings.go:89` `handleSMTPSettings` |
| POST | `/api/settings/smtp/test` | admin | `handler.go:215` → `settings.go:192` `handleSMTPTest` |
| GET, PUT | `/api/settings/health` | admin | `handler.go:350` → `health_settings.go:34` `handleHealthSettings` |
| GET, PUT | `/api/settings/tls` | admin | `handler.go` → `portal_tls.go` `handlePortalTLS` |
| GET, PUT | `/api/settings/ldap` | admin | `handler.go:216` → `ldap_settings.go:86` `handleLDAPSettings` |
| POST | `/api/settings/ldap/test` | admin | `handler.go:217` → `ldap_settings.go:215` `handleLDAPTest` |
| GET | `/api/settings/ldap/groups` | admin | `handler.go` → `ldap_settings.go` `handleLDAPGroups` |

- **Platform time zone.** One IANA zone for the whole platform, stored in the
  database (so backups and restores carry it); `America/Tegucigalpa` until an
  admin saves another. `PUT` takes `{"timezone": "<IANA name>"}` and answers
  like `GET`; an empty, unknown or `Local` name is 400
  `timezone must be a valid IANA time zone` and nothing is stored. A change
  applies to the next request and notification, without a restart. A stored
  value that is no longer valid reads as the default and is logged. `GET`:

  ```json
  {"timezone": "America/Tegucigalpa",
   "offsets_from": "2000-01-01T00:00:00Z", "offsets_to": "2029-01-01T00:00:00Z",
   "periods": [
     {"from": "2000-01-01T00:00:00Z", "offset_seconds": -21600, "abbreviation": "CST"},
     {"from": "2006-05-07T06:00:00Z", "offset_seconds": -18000, "abbreviation": "CDT"},
     {"from": "2006-08-07T05:00:00Z", "offset_seconds": -21600, "abbreviation": "CST"}]}
  ```

  `periods` is ordered by `from` (a UTC instant) and covers
  `[offsets_from, offsets_to)` without gaps; `periods[0].from` is
  `offsets_from`. A period lasts until the next one starts. The span starts in
  2000, before any retained data, and ends on 1 January of the third year after
  the current one, so it always reaches more than two years ahead; it holds at
  most about two periods per year. `abbreviation` is the zone database's and may
  be numeric (`+1030`); `offset_seconds` is local minus UTC and need not be a
  whole hour.

  To show an instant, add the offset of the last period whose `from` is not
  after it. An instant outside the span uses the first or last period. To read a
  local wall time (a date filter), take for each period the instant
  `wall - offset_seconds` and keep those that fall inside that period: with two
  (a repeated time) use the earlier; with none (a skipped time) use the `from`
  of the period that skips it, which matches the server's local day bounds.
- **Time zone list.** `GET /api/timezones` answers
  `[{"name": "America/Tegucigalpa", "offset_seconds": -21600}, ...]` sorted by
  name, each offset (local minus UTC) as of the request. It lists the
  region/city names of IANA `zone.tab` plus `UTC`, without deprecated aliases or
  `Etc/` entries; a saved valid name outside that list is added. Another method
  is 405 for an admin and 403 for a viewer.
- **SMTP.** `GET` returns `host`, `port`, `user`, `password_set`, `from`,
  `tls` and, only on load failure, `load_error` (`smtpResponse`,
  `settings.go:27`). `PUT` accepts any of `host`, `port`, `user`, `password`,
  `from`, `tls` (`smtpPutRequest`). Empty host clears the settings. Port must
  be 1-65535, TLS one of `starttls`, `tls`, `none` (empty means `starttls`), and
  changing host, port or user with a stored password requires resending it:
  400 `password required when host, port or user changes` (`settings.go:putSMTP`).
  While stored settings are unreadable, only an explicit clear is accepted:
  503 `smtp settings unavailable; restart controld after fixing the database`
  (`settings.go:37`). `POST .../test` takes optional `{"to": "..."}`; errors
  are 400 `SMTP is not configured`,
  400 `no recipient: provide to, or configure from or user`, 400
  `to must be a comma-separated list of valid email addresses`, and 502
  `SMTP test failed: <category>`; success is `{"ok": true}`
  (`settings.go:handleSMTPTest`).
- **Audit health notifications.** `GET /api/settings/health` returns
  `{"channel_ids": []}` by default (the notification channels audit health changes
  are sent to, in the order saved, duplicates removed). `PUT /api/settings/health`
  takes `{"channel_ids": ["<id>", ...]}` (at most 50 ids before deduplication, each
  an existing notification channel; `[]` turns the notifications off) and answers
  200 with the stored value `{"channel_ids": [...]}`. The legacy body
  `{"channel": "none"|"email"|"webhook"|"slack", "target": "..."}` is still
  accepted for one version: `none` clears the channels, the other types are
  converted to a channel (or reuse the channel that already has the same target)
  and become the only health channel. Sending both shapes is a 400, and unknown
  JSON fields or malformed JSON are 400 `invalid JSON body`. Rejections are 400
  (`channel_ids must reference existing notification channels`, `channel_ids
  must list at most 50 channels`, `send either channel_ids or the legacy channel
  and target, not both`, `channel must be none, email, webhook or slack, or send
  channel_ids`, `target must be a comma-separated list of valid email
  addresses`, `target must be an http or https URL`) and leave the stored
  settings unchanged. Both methods are admin only (viewers get 403); for an
  admin, another method is 405 with `Allow: GET, PUT`. controld notifies when an
  agent's health changes to
  `warn`/`critical`, when a kind of reason (its code) not yet seen since the
  agent was last `ok` appears under the same status (codes accumulate while the
  agent is not `ok`, so a real `read_error` that appears while `audit_notice` is
  present is notified as a new problem within the notice window), and when it
  recovers to `ok`, to every enabled channel; see `docs/features/agents/README.md` and
  `docs/features/notification-channels/README.md`.
- **LDAP.** `GET` returns `enabled`, `url`, `start_tls`,
  `insecure_skip_verify`, `ca_pem`, `bind_dn`, `bind_password_set`, `base_dn`,
  `user_filter`, `admin_group_dn`, `viewer_group_dn`, `session_hours`
  (`ldapResponse`, `ldap_settings.go:26`); the bind password is never
  returned. `PUT` accepts those fields as pointers except the password, which
  is write-only (`ldapPutRequest`). Validation messages (`validateLDAP`,
  `ldap_settings.go:182`) include `user_filter must contain {username}`,
  `ca_pem must contain a PEM certificate`,
  `session_hours must be between 1 and 720`, `base_dn is required when enabled`
  and `admin_group_dn or viewer_group_dn is required when enabled`; changing
  URL or bind DN requires resending the bind password
  (`bind_password required when url or bind_dn changes`). `POST .../test`
  takes `{"username": "...", "password": "..."}` and answers 200
  `{"ok": true, "user": ...}`, 400 `directory is not configured`, 400
  `username and password are required`, 401
  `invalid username or password`, 403
  `user is not in an allowed group`, or 502 `directory test failed: <err>`
  (`ldap_settings.go:215-250`). Every error from `POST .../test` also carries
  a stable machine `code` next to the unchanged `error` text:
  `not_configured`, `credentials_required`, `ambiguous_user`,
  `invalid_credentials`, `not_in_group`, and for the 502 case `unreachable`
  (server not reachable), `tls` (certificate/TLS failure), `bind_failed`
  (service account rejected) or `directory_error` (anything else). When a
  `tls` failure is a certificate hostname mismatch (also inside StartTLS
  errors), the body adds `"cert_hosts": [...]`: the certificate's DNS names,
  deduplicated, at most 5 (the subject CN if it has no SAN), so clients can
  suggest the right server name; `cert_hosts` is absent for every other
  error. The group search 502 carries it the same way.
  `GET .../groups?q=<text>` (admin only) searches AD groups (`objectClass=group`)
  whose `cn` contains the trimmed query, under `base_dn`, with the saved
  server and service account (same TLS settings, 10 s timeout and bind as
  login). It answers 200 `{"groups": [{"name": "<cn>", "dn": "<DN>"}],
  "truncated": false}` (at most 25 groups, sorted by name; `truncated` is true
  when more matched), 400 `query must be at least 2 characters` (code
  `query_too_short`), 400 `query must be at most 128 characters` (code
  `query_too_long`; the trimmed query is capped at 128 characters), 400 `directory is not configured` (`not_configured`),
  or 502 `directory group search failed: <err>` with code `unreachable`,
  `tls`, `bind_failed` or `directory_error`; 503
  `directory group search is not available` (code `unavailable`) if the
  directory client cannot search groups. The query is escaped per RFC 4515
  before it is placed in the filter.
- **Portal TLS certificate.** `GET /api/settings/tls` (admin only) reports the
  certificate `controld` serves when HTTPS is configured with
  `--http-tls-cert`/`--http-tls-key`. Without those files it answers `200`
  `{"managed": false, "reason": "controld does not terminate TLS"}` (plain HTTP
  or TLS terminated by IIS/a reverse proxy). With HTTPS it answers `200`
  `{"managed": true, "host_matches": bool, "certificate": {"subject",
  "issuer", "dns_names": [...], "not_before", "not_after",
  "fingerprint_sha256", "days_remaining"}}`: `not_before`/`not_after` are
  RFC3339 UTC, `fingerprint_sha256` is the lowercase hex SHA-256 of the leaf
  DER, `days_remaining` is the whole days remaining until `not_after` on the
  server clock (negative once expired), and `host_matches` is `true` for
  loopback requests, otherwise whether the leaf verifies the request `Host`
  (port stripped, lowercased). No private key material is returned. The served
  certificate is hot-reloaded from the configured files when they change, and
  `PUT` refreshes it immediately.

  `PUT /api/settings/tls` takes `{"cert_pem": "...", "key_pem": "..."}`
  (full chain PEM + private key PEM) with `Content-Type: application/json`
  (missing or different media type is 415 `content type must be application/json`),
  at most 256 KiB (413 `request body too large`) and no unknown fields
  (malformed JSON or extra fields are 400 `invalid JSON body`). It is available
  only when controld terminates TLS; otherwise it answers 409 `portal tls is
  not managed by controld`. Validation rejects with 400 `invalid certificate`,
  400 `invalid private key`, 400 `certificate and key do not match`, 400
  `certificate is not yet valid`, 400 `certificate is expired`, or 400
  `certificate does not match host <host>` (non-loopback requests whose `Host`
  the leaf does not verify; loopback requests skip that check). Rejected input
  changes neither the configured files nor the served certificate. On success
  the handler atomically replaces the configured certificate and key files with
  rollback (preserving existing modes, new key `0600` on Unix), swaps the live
  TLS holder immediately, records an admin audit entry with method, path and
  status only, and answers `200 {"ok": true, "host_matches": bool,
  "certificate": {...}}` with the same certificate metadata as `GET`; the key
  is never returned or logged. Another method is 405 with `Allow: GET, PUT`;
  viewers get 403.

### Cold archive settings

- **`GET /api/settings/archive`** returns `{"enabled": bool, "destination": string}` (disabled and empty until configured), plus `key_error` (string) only when the archive signing key cannot be opened (wrong master key or corrupted file).
- **`PUT /api/settings/archive`** takes `{"enabled": bool, "destination": string}` (`enabled` required). When `enabled` is true,
  `destination` must be an absolute path (local folder or UNC share such as `\\server\share\folder`) that exists, and controld
  probes it by writing, reading back and deleting a small file as the service account; the archive signing key is also
  created if needed. Errors are 400 `enabled is required`,
  `destination is required when archiving is enabled`, `destination must be an absolute path (...)`,
  `destination is not usable: <cause>` (for example `the service account cannot write to <dir>: ...`,
  `destination folder <dir> does not exist or is not reachable`, `destination <dir> is not a folder`) and 503
  `archive signing key is unavailable: <cause> (restore the original archive-signing.key.enc and master key)`. A rejected request leaves the stored value unchanged. Disabling needs no probe.
- **`GET /api/settings/archive/public-key`** returns the Ed25519 signing public key as a PKIX `PUBLIC KEY` PEM
  (`application/x-pem-file`, `Cache-Control: no-store`) so auditors can verify manifest signatures. 503 when the key cannot be
  opened.

All three are admin-only. Details: [Storage and retention § Cold archive](../features/storage-and-retention/README.md#cold-archive).

### Cold archive days, verification and consult

All admin-only. Operations guide: [Archive runbook](../operations/runbooks/archive.md).

- **`GET /api/archive/days?limit=&offset=`** lists archived days and late segments, newest first (by day, a late
  segment before its day file), paginated like `/api/events` (`limit` default 50, max 500). Response
  `{"items": [...], "total": n, "limit": n, "offset": n}`; each item is
  `{"day": "YYYY-MM-DD", "segment": 0, "rows": n, "bytes": n, "status": "verified"|"archived"|"failed", "reason": "", "verified_at": "RFC3339"|null, "path": "<.jsonl.gz>"}`
  (`segment` 0 is the day file, n > 0 a late segment; `reason` is set for `failed`; `verified_at` is null when it never verified). 400 for a bad `limit`/`offset`.
- **`POST /api/archive/days/{day}/verify`** re-verifies the day file and its late segments (manifest signature, key id,
  SHA-256, row count, and the hash recorded when it was exported). Response
  `{"day", "ok": bool, "files": [{item fields above, "ok": bool, "error": "..."}]}`, one entry per file set; `ok` is
  false when any verification failed (the request is still 200). A unit that never produced files (\`rows\` 0 and empty \`path\`, for example a failed export) is not verified: its file entry has \`"skipped": "not exported"\`, and its status and reason are left untouched. Each unit's `verified_at` is set on success; on failure it becomes
  `failed` with the reason (rows and hash are kept, so the retention job re-checks it and it recovers after the files are
  restored; a unit that failed after being verified and verifies again returns to `verified`). 400 `day must be YYYY-MM-DD`,
  404 `no archived files for <day>`, 405 for a method other than POST, 503 when the signing key cannot be opened.
- **`POST /api/archive/consult`** with `{"from_day": "YYYY-MM-DD", "to_day": "YYYY-MM-DD"}` (both required, at most 31 days
  inclusive) verifies the archived files of the range and loads them read-only into a temporary SQLite database
  (`<data-dir>/archive-consult/consult-<id>.db`, never the main database). 201
  `{"session", "archived": true, "from_day", "to_day", "rows", "units": [{"day","segment","rows"}], "expires_at", "idle_timeout_seconds": 1800}`.
  Errors: 400 (missing/invalid/reversed days, more than 31 days), 404 `no archived days between <a> and <b>`, 422 when a
  file does not verify (`archive file <day> failed verification: <cause>`, nothing is loaded) or the selection exceeds
  1,000,000 events, 429 `too many archive consult sessions` (at most 3 at once), 503 when the key or data directory is unavailable.
- **`GET /api/archive/consult/{session}/events`** takes the same query parameters and returns the same shape as
  `GET /api/events` (filters, `limit`, `offset`, same 400 messages), over the loaded archive only, plus `"archived": true`
  and `"session"`, and the header `X-Archived-Data: true`. `q` is a case-insensitive substring match (LIKE), without the
  search index. With `grouped=1` it returns the same [Grouped audit list](#grouped-audit-list) contract over the archived rows
  (validation, bounded recent window and `scan_capped`, logical group counting/pagination, collapsed split statements and
  batch parents with linked children); as with the flat archive response, the live row-count annotation pass is not run,
  so `query_rows`/`query_ms`/`query_unlinked` are absent. Every call resets the 30-minute idle timer; 404 `archive consult session not found or expired`.
- **`DELETE /api/archive/consult/{session}`** drops the session and its temporary file (204, or 404 as above). Idle sessions
  expire after 30 minutes (a background task checks every minute), all are dropped when controld shuts down, and leftovers are removed at startup.

### Notification channels

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, POST | `/api/notification-channels` | admin | `handler.go` → `notification_channels.go` `handleNotificationChannels` |
| GET, PUT, PATCH, DELETE | `/api/notification-channels/{id}` | admin | `notification_channels.go` `handleNotificationChannelByID` |
| POST | `/api/notification-channels/{id}/test` | admin | `notification_channels.go` `handleNotificationChannelTest` |

All of them are admin only (recipients are PII and URLs hold secret tokens).
A channel is `{id, name, type, recipients, url_host, url_set, enabled,
created_at, updated_at}`; `type` is `email`, `webhook`, `slack` or `teams`.
The URL (token included) is write-only: it is sealed with the master key and
never returned, only its host (`url_host`) and whether one is stored
(`url_set`).

- **Create** (`POST`, 201) takes `name` (1-100 characters, unique), `type`, and
  either `recipients` (email: 1-50 valid addresses, no `url`) or `url`
  (webhook, Slack, Teams: `http`/`https` with a host, at most 2048
  characters, no `recipients`). New channels are enabled.
- **Replace** (`PUT`, 200) takes the same body. An omitted or empty `url`
  keeps the stored one, except that changing the type of a URL channel
  requires a new `url`. `enabled` is not part of the body.
- **Enable** (`PATCH`, 200) takes `{"enabled": true|false}`.
- **Delete** (`DELETE`, 204). A channel used by an alarm rule or by the health
  notifications is not deleted: 409 `{"error": "notification channel is in use
  and cannot be deleted", "used_by": [{"kind": "rule", "id": "...", "name":
  "..."}, {"kind": "health"}]}` (rules by name, then health). Deleting a rule
  removes its links; delivery history of a deleted channel is kept without the
  channel.
- **Errors**: 400 with a validation message (leaves the data unchanged), 404
  `notification channel not found`, 409 `a notification channel with that name
  already exists` (or the in-use answer above), 405 for other methods.
- **Test** (`POST .../test`, no body) sends a test message through the same
  delivery path real notifications use, also for disabled channels, and
  answers 200 `{"status": "sent"|"failed", "category": "...", "message":
  "..."}`. `category` is `ok` or one of `configuration`, `network`, `timeout`,
  `http_4xx`, `http_5xx`, `rate_limited`, `smtp_connection`, `smtp_tls`,
  `smtp_auth`, `smtp_temporary`, `smtp_rejected`, `error`. `message` is a
  short safe text: it never holds the URL, tokens or SMTP server replies.
  Slack, Teams and email are retried up to 3 times on transient errors; see
  `docs/features/notification-channels/README.md`. The result is also recorded
  in the delivery history with source `test`.

### Notification deliveries

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/notification-deliveries` | admin | `handler.go` → `notification_deliveries.go` `handleNotificationDeliveries` |

The delivery history, newest first: `{"items": [...], "total": n}`. Each item is
`{id, channel_id, channel_name, source, source_id, status, category, message,
attempts, created_at}`; `channel_id` and `channel_name` are `null` when the
channel was deleted or no longer existed. `source` is `alarm` (`source_id` is
the incident id), `health` (the agent id), `test` (the channel id) or `report` (the schedule id); `status`
is `sent`, `failed` or `suppressed` (the channel was disabled). `category` and
`message` are the safe delivery result (never the URL, token or SMTP server
text). Filters: `status`, `source`, `channel_id`; `limit` (1-500, default 50) and
`offset` page through the matches and `total` counts all of them. Bad values are
400 (`status must be sent, failed or suppressed`, `source must be alarm, health, test or
report`, `limit must be an integer from 1 to 500`, `offset must be a
non-negative integer`). Rows older than 30 days are purged by the retention job.

### Storage and backup

| Method | Path | Access | Handler |
|---|---|---|---|
| GET, PATCH | `/api/storage` | read-only | `handler.go:350` → `storage.go:92` `handleStorage` |
| POST | `/api/backup` | admin | `handler.go:351` → `storage.go:184` `handleBackup` |
| GET, PUT | `/api/backup-schedule` | admin | `handler.go:352` → `backup_schedule.go:119` `handleBackupSchedule` |
| GET | `/api/backups` | admin | `handler.go:353` → `backup_schedule.go:208` `handleBackups` |
| POST | `/api/backups/run` | admin | `handler.go:354` → `backup_schedule.go:249` `handleBackupRun` |

- **Storage.** `GET` returns `events`, `db_bytes`, `wal_bytes`,
  `oldest_event_at`, `newest_event_at`, `retention_days`, and the search index
  fields `search_index_state` (`building`, `ready` or `unavailable`) and
  `search_index_percent` (0-100 build progress) and `archive_late_rows` (events of already archived days waiting to be archived in a late segment) (`storageResponse`). `PATCH` takes `{"retention_days": n}` (required
  integer from `0` to `3650`; this is the **días en caliente** field: how many days stay in SQLite, `0` keeps everything) and returns `{"retention_days": n}`; errors are 415
  `content type must be application/json`, 400
  `retention_days is required`, `retention_days must be an integer` or
  `retention_days (hot days) must be an integer between 0 and 3650; 0 keeps everything` (also for non-integers and out-of-range values, `storage.go:decodeRetentionPatch`). A rejected value leaves the stored one unchanged.
- **Backup.** `POST` takes `{"passphrase": "..."}` (64 KiB body cap, unknown fields
  rejected) and returns an encrypted archive as `application/octet-stream`, attachment
  `sqlaudit-backup-<YYYYMMDD-HHMMSS>.sqlbackup`, `Cache-Control: no-store` and
  `Content-Length`.
  There is no in-memory size cap: the snapshot and ZIP are built on disk in a private
  `backup-staging-*` directory inside the data directory (directory `0700`, files `0600`,
  stale directories older than 1 h removed before each backup), the ZIP is encrypted with
  streaming format version 2 (1 MiB AES-256-GCM chunks, `backup.EncryptFile`) to a temp file
  in that directory, and the response is streamed from the file; the staging directory is
  removed after the response and on every error path (`handleBackup`,
  `BuildBackupArchive`). Limits are disk space and the filesystem. Passphrase length errors
  are 400 `passphrase must be at least 12 characters` /
  `passphrase must be at most 1024 characters`; a snapshot, ZIP, encryption or disk failure
  is 500 `failed to create backup` (`storage.go:handleBackup`). The archive contents
  (`controld.db` snapshot, `ca.crt`, `ca.key.enc`, optional `master.key`, optional
  `archive-signing.key.enc`, `manifest.json`) are built in `storage.go:316`
  `BuildBackupArchive` (shared with scheduled and run-now backups) and described by
  `backupManifest`. The passphrase comes in the request body on every call; nothing is
  stored. Version 2 `.sqlbackup` files cannot be read by `controld` 0.1.64 or older; legacy
  version 1 files and plain `.zip` archives still restore.
- **Backup schedule.** `GET /api/backup-schedule` (admin) returns
  `{enabled, cadence, weekday, time_of_day, destination, retention_count,
  passphrase_configured, timezone, last_run_at, last_status, last_error, last_file}`.
  Defaults for an unconfigured store: `enabled: false`, `cadence: "daily"`, `weekday: null`,
  `time_of_day: "00:00"`, `destination: ""`, `retention_count: 7`, `passphrase_configured:
  false`, `last_status/last_error/last_file: ""`, `last_run_at: null`. `timezone` is the
  platform time zone (`platform.timezone` setting, default `America/Tegucigalpa`);
  `passphrase_configured` is true when `CONTROLD_BACKUP_PASSPHRASE` is non-blank. The response
  never contains the passphrase, and the passphrase is never logged or stored.
  `PUT /api/backup-schedule` (admin) takes `{enabled, cadence, weekday, time_of_day,
  destination, retention_count}` (unknown fields rejected; body capped at 64 KiB). It
  replaces the schedule; an omitted `enabled` means `false` and an omitted `retention_count`
  keeps the stored value. `weekday` is `0`=Sunday..`6`=Saturday, required for `weekly`, and
  must be `null` or omitted for `daily`. `destination` must be an existing absolute
  directory writable by `controld` (write probe at save time). Errors: 415
  `content type must be application/json`, 400 `invalid JSON body`, 400 forwarded
  `invalid backup schedule: <detail>` (`cadence must be daily or weekly`,
  `weekday is required for weekly cadence`, `weekday must be null for daily cadence`,
  `weekday must be between 0 and 6`, `time_of_day must be HH:MM`, `destination is required`,
  `destination must be an absolute path`, `retention_count must be between 1 and 50`), plus
  `destination must be an existing directory` and `destination directory is not writable`.
  A rejected `PUT` leaves the stored schedule unchanged; `405` with `Allow: GET, PUT` for
  other methods. The schedule is stored in the `settings` table (`backup.schedule`) and the
  last run outcome in `backup.state` (`control-plane/internal/store/backup_schedule.go`).
- **Backup list.** `GET /api/backups` (admin) returns `{directory, backups:[{name,
  size_bytes, created_at}]}` with `backups` newest first (name descending). Only regular files
  matching `^sqlaudit-backup-\d{8}-\d{6}\.sqlbackup$` are listed; `created_at` is the file
  modification time in UTC RFC 3339. With no destination configured it answers 200
  `{"directory":"","backups":[]}`; an unreadable destination is 400
  `backup destination is not readable`; `405` with `Allow: GET` for other methods.
- **Backup run now.** `POST /api/backups/run` (admin, no body) builds the archive with the
  shared disk-streaming builder and encrypts it into a `0600` temp file in the destination
  (`backup.EncryptFile`, streaming format version 2) with `CONTROLD_BACKUP_PASSPHRASE`,
  fsyncs and renames it to `sqlaudit-backup-<UTC YYYYMMDD-HHMMSS>.sqlbackup` (temp removed on
  failure), prunes older platform files beyond `retention_count` (other files untouched) and
  records `last_run_at`, `last_status=ok`, `last_error=""`, `last_file`. Answer 200
  `{name, size_bytes, created_at}`. Errors: 400
  `backup destination is not configured` or `backup passphrase is not configured` (both leave
  the stored state unchanged), 409 `a backup is already running` (same process-wide lock as
  schedulers; state unchanged), 500 `failed to create backup` (failure recorded as
  `last_status=error`, `last_error` up to 500 characters, `last_file` preserved); `405` with
  `Allow: POST` for other methods. A viewer gets 403 `{"error":"forbidden"}` on all three
  backup-schedule routes.
- **Scheduled backups.** `controld` runs the scheduler every minute in the platform time
  zone (`cmd/controld/backup_scheduler.go`). A due schedule runs once per local date after
  `time_of_day` (weekly only on `weekday`), with the same wall-clock rules as scheduled
  reports: spring-forward gap runs after the time passes, a repeated fall-back hour runs once,
  a period missed while down runs once later the same local date. A failed run records
  `last_status=error`/`last_error` and keeps `last_file`; the ticker continues and the next
  period retries. Scheduled and run-now backups share the run lock, the disk-streaming build
  and version 2 encrypted format, the file name pattern and count-based retention; neither
  has an in-memory size cap.

### Inventory and followed tables

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/inventories/databases` | read-only | `handler.go:301` → `tables.go:162` `handleInventoryDatabases` |
| GET | `/api/inventories/tables` | read-only | `handler.go:302` → `tables.go:187` `handleInventoryTables` |
| GET, POST, DELETE | `/api/followed-tables` | read-only | `handler.go:303` → `tables.go:238` `handleFollowedTables` |
| GET | `/api/followed-tables/summary` | read-only | `handler.go:304` → `tables.go:348` `handleFollowedTablesSummary` |

- **Inventories.** `GET /api/inventories/databases` returns
  `{"items": [{"instance_id", "database_name", "tables", "columns", "updated_at", "status", "reported_at"}]}`
  (`tables.go`). `status` is `read`, `no_permission`, `offline`, `system`, `error`, or
  `unknown` when the instance's agent never reported its database list (older agent);
  `reported_at` is then `null`. A database without a snapshot has `tables: 0` and
  `updated_at: ""`; one that stopped being readable keeps its last counts. With a
  reported list, only the databases in the latest one are listed. `GET /api/inventories/tables?instance_id=<id>&database_name=<name>`
  requires both parameters (400
  `instance_id and database_name are required`) and returns
  `{"items": [{"schema_name", "table_name", "columns", "followed"}], "total": n}`
  (`tables.go:handleInventoryTables`); columns carry `name`, `ordinal`, `data_type`,
  `nullable`, `is_computed`, `sensitivity_label`,
  `sensitivity_information_type`, `sensitivity_rank`; `followed` is `null` or the
  followed-table summary with `object_type` (`tables.go:57`).
- **Followed objects (tables and procedures).** `GET` returns `{"items": [...]}`
  with items `instance_id`, `database_name`, `schema_name`, `table_name` (the
  object name; table name or procedure name), `object_type` (`table` or
  `procedure`), `actions`, `label`, `created_at`, `updated_at`, `status`,
  `last_event_at`, `events_since_followed` (`tables.go:79`). `POST` takes the
  four key fields plus optional `object_type` (default `table`), `label` and
  `actions`; `actions` is accepted for compatibility but ignored and not
  required. Errors: 400
  `instance_id, database_name, schema_name and table_name are required`,
  400 `object_type must be table or procedure`, 400
  `label must be at most 64 characters`, 404 `table not found in inventory`.
  For `object_type=table` the table must exist in the stored inventory (else 404);
  for `object_type=procedure` no inventory check is done, only valid identifiers:
  `database_name`, `schema_name` and `table_name` are rejected with 400
  `<field> must not be empty`, `<field> is longer than 128 bytes`,
  `<field> contains control characters` or `<field> must not contain ]`
  (`tables.go:handleCreateFollowedTable`). `DELETE` takes the four key fields as
  query parameters, answers `{"deleted": true}` or 404
  `followed table not found` (`tables.go:327`). Following is only a platform
  bookmark: the events come from the general server audit the agent ingests.
- **Summary.** Query `instance_id`, `database_name`, `schema_name`,
  `table_name` (all required; the object name works for tables and procedures)
  and `range` (default 24h, validated by
  `store.ValidTableSummaryRange`; bad values are 400
  `range must be 1h, 24h, 7d, 30d or all`). Response: `range`, `events`,
  `last_event_at`, `by_action`, `by_principal` (`tables.go:94`); `by_action`
  shows `EXECUTE` etc. for a followed procedure.
- **No table audit script.** The former `GET /api/followed-tables/script`
  route is removed and answers 404 `not found`; there is no per-table database
  audit specification.

### Baseline

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/baseline` | read-only (viewer) | `handler.go` → `baseline.go` `handleBaseline` |
| GET | `/api/baseline/changes` | read-only (viewer) | `handler.go` → `baseline.go` `handleBaselineChanges` |

- **Current snapshot.** `GET /api/baseline?instance_id=&section=&database_name=`
  returns the current stored baseline items as an array of
  `{instance_id, section, database_name, key, value, updated_at}` ordered by
  instance, section, database and key. All filters are optional; an unknown
  section is 400 `section must be one of server_config, server_permissions,
  server_roles, logins, databases, db_permissions, db_roles, db_principals`.
  Sections and value encodings are documented in the gRPC API and audit
  ingestion docs.
- **History.** `GET /api/baseline/changes?instance_id=&range=` returns the
  recorded differences newest first as an array of
  `{id, instance_id, detected_at, section, database_name, key, before, after,
  rollback}`. `range` is `1h`, `24h` (default), `7d`, `30d` or `all`; anything
  else is 400 `range must be 1h, 24h, 7d, 30d or all`. `before` is null for an
  added item and `after` is null for a removed one. `rollback` is the derived
  T-SQL to restore the before state, or null when it cannot be derived safely
  (malformed/unknown encoding, added server config, invalid object permission,
  etc.). Hints: `server_config` → `EXEC sp_configure N'<name>', <before>;
  RECONFIGURE;` (prefixed with `show advanced options` when advanced; null when
  the before value lacks `is_advanced`);
  `databases` (key = database name) → `ALTER DATABASE [db] SET
  TRUSTWORTHY|DB_CHAINING|AUTO_CLOSE|READ_ONLY ON|OFF;` for each changed flag;
  `server_roles`/`db_roles` → `ALTER SERVER ROLE [role] ADD|DROP MEMBER
  [member];` or `USE [db]; ALTER ROLE [role] ADD|DROP MEMBER [member];`;
  `server_permissions`/`db_permissions` with class `SERVER`/`DATABASE` →
  `GRANT|DENY <permission> TO [grantee];` or `REVOKE ... FROM [grantee];`
  (with `WITH GRANT OPTION` when before was that state); a state change emits
  `REVOKE` then the before state for every permission class. `db_permissions` with
  class `OBJECT_OR_COLUMN` uses the value's `schema`, `object` and optional
  `column` fields: `REVOKE|GRANT|DENY <permission> ON
  OBJECT::[schema].[object]` (column-level adds ` ([column])`) `FROM|TO
  [grantee];`. An added grant is revoked, a removed one restores the before
  state, and a state change emits `REVOKE` then the before `GRANT`/`DENY`;
  absent or invalid schema/object/column fields yield null. Identifiers are
  bracket-quoted (a `]` is doubled). Retention keeps the
  latest 5,000 changes per instance and at most 90 days.

### Integrity and reconciliation

**Operating procedure:** see [Audit integrity](../operations/audit-integrity.md) (sealing job, manual seal, verify, off-site export, failure steps, gap rule, reconciliation and coverage reading).

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/integrity/reconciliation` | read-only (viewer) | `integrity.go` `handleIntegrityReconciliation` |
| GET | `/api/integrity/seals` | read-only (viewer) | `integrity.go` `handleIntegritySeals` |
| POST | `/api/integrity/seal` | admin | `integrity.go` `handleIntegritySeal` |
| GET | `/api/integrity/verify` | read-only (viewer) | `integrity.go` `handleIntegrityVerify` |

- **Reconciliation.** `GET /api/integrity/reconciliation?instance_id=` (viewer;
  missing `instance_id` is 400 `instance_id is required`) compares what the agent
  reports delivered per audit file with what the platform stored. Response:
  `{instance_id, started_at, rows:[{file_name, delivered, stored, difference}],
  summary:{files, delivered, stored, ok}}`. `delivered` is `agent_file_counts.rows_delivered`
  from the latest heartbeat; `stored` counts stored `audit_events` of that instance
  whose `raw` has `file_name` equal to the file and whose `received_at` is at or after
  the newest stored `agents.started_at` (the agent process start reported in the
  heartbeat); `difference` is `stored - delivered`; `ok` is true when every difference is
  0. When no agent start is stored (older agent or before its first heartbeat carrying
  `started_unix_ms`), `started_at` is null and all stored events of the file count,
  a reference independent of server restarts. Limits: only files the agent reports
  (at most 200 per instance, zero-row files omitted, in-memory counts reset on agent
  restart) are listed. Rows still buffered on the agent or not yet accepted appear as
  delivered-only (negative difference) until sent; stored-only rows (positive difference)
  can appear after an agent restart, from events stored before the reported start, or
  from files beyond the cap.
- **Seals.** A seal covers a closed UTC hour `[period_start, period_end)` of one
  instance's stored events, ordered by `sequence_no`. The canonical event hash is
  SHA-256 over the length-prefixed fields `id`, `sequence_no`, `received_at`,
  `occurred_at`, `instance`, `database` (nullable), `category`, `action`, `principal`,
  `success` and `raw`; the seal hash is
  SHA-256(`prev_hash` 32 bytes || concatenated event hashes), and `prev_hash` is the
  previous seal's `hash` for that instance (or 32 zero bytes for the first seal).
  Hours without stored events are skipped (no seal is created) and the next seal chains
  from the last seal before the gap. The current open hour is never sealed. The
  background job in `controld` seals missing completed hours every ~15 minutes, at most
  24 hours per instance per run.
- **Seal creation.** `POST /api/integrity/seal` (admin; JSON body, unknown fields
  rejected, `application/json` required) with optional `instance_id`, `from` and `to`
  (RFC3339). Omitting `instance_id` seals every instance with stored events. `to`
  defaults to the current UTC hour start; `from` defaults to after the latest seal (or
  the beginning). Both must be exact UTC hours, `from < to`, and `to` must not be after
  the current hour start, so the open hour is never sealed; invalid input is 400
  (`from must be RFC3339`, `to must be RFC3339`, `to must be a closed UTC hour not in the
  current hour`, `from must be an exact UTC hour before to`). Success is 200
  `{"created": n}`; repeating it is idempotent and returns `created: 0`. Seals are
  append-only: only missing hours after the latest seal are sealed, so an earlier
  missing hour is not backfilled (it would break the existing chain).
- **Seal list and export.** `GET /api/integrity/seals?instance_id=&from=&to=&format=json`
  (viewer) returns the seals ordered by instance and `period_start`, filtered by
  optional `instance_id`, `from` and `to` (RFC3339 bounds on `period_start`, `[from, to)`).
  `format` defaults to and accepts only `json` (anything else 400 `format must be json`);
  `format=json` adds a `Content-Disposition` attachment for exporting them. Each seal is
  `{id, instance_id, period_start, period_end, event_count, prev_hash, hash, created_at}`.
  Keep exports off-site: deleting events, changing rows, rebuilding the database or
  losing seals breaks the chain against exported seals and cannot be repaired.
- **Verification.** `GET /api/integrity/verify?instance_id=&from=&to=` (viewer;
  missing `instance_id` is 400 `instance_id is required`, invalid dates 400
  `from must be RFC3339` / `to must be RFC3339`) recomputes every sealed hour in range
  from the currently stored events, compares `event_count`, `hash` and previous-seal
  continuity, and answers `{valid, checked, mismatches:[{period_start, period_end, reason}]}`.
  Reasons are `event_count_mismatch` (events added or removed), `hash_mismatch` (event
  content changed) and `prev_hash_mismatch` (chain discontinuity or invalid previous
  hash). No seals in range is valid with `checked: 0`.

### Management reports

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/reports/principal` | read-only | `handler.go` → `reports.go` `handleReportPrincipal` |
| GET | `/api/reports/instance` | read-only | `handler.go` → `reports.go` `handleReportInstance` |
| GET | `/api/reports/risk` | read-only | `handler.go` → `reports.go` `handleReportRisk` |
| GET | `/api/reports/export` | read-only | `handler.go` → `reports_export.go` `handleReportExport` |
| GET, POST | `/api/reports/decisions` | read-only (viewer GET; POST is admin-only) | `handler.go` → `reports.go` `handleReportDecisions` |
| DELETE | `/api/reports/decisions/{id}` | admin | `handler.go` → `reports.go` `handleReportDecisionByID` |
| GET, POST | `/api/report-schedules` | read-only (viewer GET; POST admin) | `handler.go` → `report_schedules.go` `handleReportSchedules` |
| PUT, DELETE | `/api/report-schedules/{id}` | admin only | `handler.go` → `report_schedules.go` `handleReportScheduleByID` |
| GET | `/api/report-schedules/{id}/latest` | read-only | `handler.go` → `report_schedules.go` `handleReportScheduleLatest` |

The principal, instance and risk reports, and the export, share the period
parameters and `instance` (optional).

- `timezone`: IANA zone name, default the platform time zone
  (`/api/settings/timezone`). A bad name (or
  `Local`) is 400 `timezone must be a valid IANA time zone`. The zone
  database is embedded in the server. The zone drives the day and hour buckets,
  off-hours, the range presets and the exported dates.
- `range`: `today`, `7d` or `30d`; any other value is 400
  `range must be one of today, 7d, 30d`. The server resolves it: from local
  midnight 0, 6 or 29 days ago up to now.
- `from`/`to`: the alternative to `range`; sending either with `range` is 400
  `range cannot be combined with from or to`. Without `range` both are
  required. They accept RFC3339 or `YYYY-MM-DD`; a date-only `from` is 00:00 UTC
  and a date-only `to` covers that whole UTC day, whatever the zone. The range
  must be at most 366 days and `to` must be after `from`.
- `from_day`/`to_day`: local days of `timezone`, `YYYY-MM-DD`, `to_day`
  included: from the local midnight that starts `from_day` to the one that ends
  `to_day`, so a DST day lasts 23 or 25 hours. Sending either with `range`,
  `from` or `to` is 400 `from_day and to_day cannot be combined with range, from
  or to`. Other errors: `from_day is required`, `to_day is required`,
  `from_day must be YYYY-MM-DD`, `to_day must be YYYY-MM-DD`, `to_day must not
  be before from_day` and `range must be at most 366 days`. The previous period
  is the same number of local days immediately before.

**Local times.** A field named `<field>_local` carries the same instant as
`<field>`, as RFC3339 with the offset of the report zone (`Z` when the offset is
zero); `<field>` itself stays UTC. They are:
`range.from_local`, `to_local`, `previous_from_local`, `previous_to_local`;
`summary.first_seen_local`, `last_seen_local`; the same pair in each
`by_instance` row; `rows[].occurred_at_local`; and `created_at_local`,
`range_from_local`, `range_to_local` of a decision. A summary or instance
`_local` field is `null` when its field is; the decision range ones are omitted
when the decision has no range.

Unknown query parameters are 400 `unknown parameter: <name>`
(`reports.RejectUnknown`). Every report response is
`{range, ..., latest_decision}`. `range` has `from`, `to`, `previous_from`,
`previous_to` (RFC3339 UTC, the resolved half-open bounds) and `timezone`.
With `range` the previous period is the same local clock window 1, 7 or 30
days earlier (`today` 00:00-12:00 compares with yesterday 00:00-12:00); with
`from`/`to` it is the same length immediately before `from`.
`latest_decision` is the newest saved decision for the subject or `null`.

- **Export (S7).** Query: `kind` (`principal`, `instance`, `risk`,
`trends`) and `format` (`csv`, `pdf`), plus the same filters as the matching
report: `principal` for the principal report; `instance`, `range` or
`from`/`to`, and `timezone` for every kind; `preset` and `dba` for the risk
report. `trends` uses the instance
report filters and exports its day/hour series and previous period. A bad or
missing `kind` is 400 `kind must be one of principal, instance, risk, trends`;
a bad or missing `format` is 400 `format must be csv or pdf`; the report filter
errors apply unchanged and unknown parameters are rejected. The response is an
attachment with `Content-Type` `text/csv; charset=utf-8` or `application/pdf`,
`Cache-Control: no-store` and
`Content-Disposition: attachment; filename="<kind>-<from>-<to>.<ext>"` (the day
of each bound: local with `range`, UTC with `from`/`to`; with
`from_day`/`to_day`, those two days). Top list sections end
in `(Top 10)`; a cut per-instance section is named
`Por instancia (truncado: 100 de N)`.
CSV is machine readable: UTF-8 with CRLF records and RFC 4180 quoting, every
table starts with a `# <section>` line and a header row, sections are separated
by a blank line, and the first one (`# Informe` in Spanish, `# Report` in
English) holds the metadata, including the zone (`zona_horaria`/`timezone`).
Dates are RFC3339 with the offset of the report
zone, numbers have no grouping separators and categories, presets, reasons and
decision states keep their API values; section and field labels follow the
resolved language (`Accept-Language`, then `SQLAUDIT_LANG`, default Spanish). A
cell starting with `=`, `+`, `-`,
`@`, tab or CR is prefixed with `'`, except plain numbers and percentages
(`-5.9%`).
PDF is for reading: A4 portrait, Helvetica/Helvetica-Bold with WinAnsi
encoding; its titles and labels follow the resolved language
(`Accept-Language`, then `SQLAUDIT_LANG`, default Spanish). The Spanish title
is `SQL Audit · Informe de usuario` (or `de instancia`, `de actividad para
revisar`, `de tendencias`); English uses `SQL Audit · User report` (`Instance
report`, `Activity to review report`, `Trends report`). The header box
holds the period, the previous period, the zone and the filters; there is no
`Informe`/`Report` section. Dates are `2026-12-23 12:09:57` in that zone,
including the generation stamp; an hour bucket in a repeated DST hour adds its
offset (`(UTC-05:00)`). Counts have thousands separators; categories, presets,
risk reasons, decision states and field labels are translated as in the web
console, and unknown values print as they are. A change against an empty
previous period is `nuevo` (English `new`), or `—` when there are no events now
either. A section without rows says `Sin datos en este periodo.` (English `No
data in this period.`). Risk rows omit the event ID (it is in the CSV). Table
cells wrap and are never cut; every page has a `Página N de M` footer (English
`Page N of M`) with the filtered instance.

- **Principal (S2).** Query: `principal` (required; exact value or a Noise
glob, escaped with the same rules as an exclusion pattern), `from`, `to`,
`instance`, `range`, `timezone`. Errors: 400 `principal is required`, 400
`principal must be a valid glob pattern`, plus the range errors `from is
required`, `to is required`, `from must be RFC3339 or YYYY-MM-DD`, `to must be
RFC3339 or YYYY-MM-DD`, `to must be after from` and `range must be at most 366
days`. Response: `summary` (`total`, `by_category`, `failed`,
`successful_logins`, `failed_logins`, `ddl`, `permission`, `admin`,
`first_seen`, `last_seen`), `top_actions`, `top_objects`, `top_databases`,
`top_client_hosts`, `by_instance` (`instance_id`, `events`, `failed`,
`first_seen`, `last_seen`), `by_instance_total` (every matching instance),
`by_instance_truncated` (`by_instance` keeps only 100), `trends` and
`latest_decision`. Each `top_*` list holds at most 10 values.
- **Instance (S3).** Query: `instance` (optional; empty means the whole
fleet), `from`, `to`, `range`, `timezone`. Response: `summary`, `top_principals`, `top_objects`,
`top_failed_principals`, `top_failed_actions`, `trends`, `latest_decision`
(subject is the instance id, or `*` when no instance is filtered).
- **Trends (S5).** `trends` is `{day, hour, previous}`. `day`/`hour` are sparse
buckets `{t, end, total, by_category}` in ascending order: the local days and
hours of the report zone. `t` and `end` are RFC3339 with the zone offset
(`Z` for UTC) and bound the bucket half-open `[t, end)`, so
`/api/events?from=t&to=end` selects the whole bucket. A DST day lasts 23 or 25
hours and a repeated hour gives two buckets with different offsets. A bucket at
the edge of the range keeps its full bounds but counts only events inside the
range. `previous` is `{total, by_category, change_percent}` for the previous
period described above; `change_percent` has a `total` key and one key per category, and a
`null` value means the previous count was zero.
- **Risk (S4).** Query: `preset` (required), `from`, `to`, `instance`,
`range`, `timezone`, `dba`. `preset` is one of `brute_force_success`,
`off_hours_permission_change`, `ddl_by_non_dba`, `first_access_sensitive`,
`xp_cmdshell_use`; a bad or missing preset is 400 `preset must be one of
brute_force_success, off_hours_permission_change, ddl_by_non_dba,
first_access_sensitive, xp_cmdshell_use`. `brute_force_success` counts the
failures of the previous 5 minutes; a successful login uses them up. Logouts are
neither a failure nor a login. Principal and client host are
matched ignoring ASCII case.
Off-hours is evaluated in the report zone.
`dba` is a comma-separated DBA principal allowlist for `ddl_by_non_dba`
(default empty, matched case-insensitively). Response: `preset`, `range`,
`instance`, `rows` (`event_id`, `occurred_at`, `instance_id`, `principal`,
`client_host`, `object_name`, `action`, `reason`, and `reason_es`: the reason in
Spanish; the PDF prints the reason in its resolved language, and the web and
desktop show `reason_es` in ES and `reason` in EN), `total`, `limit` (500) and
`latest_decision`. `total` counts every match; `rows` keeps at most 500.
- **Decisions (S6).** `POST` body: `{scope, subject, status, comment,
range_from, range_to}` (`reportDecisionRequest`). `scope` is `principal`,
`instance` or `risk`; `status` is `revisado`, `justificado` or
`requiere_accion`; `subject` is required; `comment` is trimmed and at most 2000
characters; `range_from`/`range_to` are optional but must be sent together.
The author is the session display name (or the admin-token label) and
`created_at` comes from the server clock. `GET` filters by `scope`, `subject`,
`status`, `pending`, `limit` (default 50, max 200) and `offset`, and takes an
optional `timezone` (validated as above, empty or absent means the platform time
zone) for the decision `_local` fields; the `POST` answer has none.
`pending=true`
keeps only the latest decision of each subject when it is still
`requiere_accion` and cannot be combined with `status`. The response is
`{items, total, limit, offset}`. Validation errors are 400 and leave the stored
decisions unchanged; `DELETE /api/reports/decisions/{id}` answers 204 or 404
`report decision not found`.

### Maintenance windows

Maintenance windows silence alarm notifications for planned work without
stopping incident creation/coverage.

- `GET /api/maintenance-windows` (viewer) returns an array of
  `{id, instance_id, starts_at, ends_at, note, created_by, created_at, active}`.
  `instance_id` is `null` for all instances; `active` is computed server-side on
  the half-open interval `[starts_at, ends_at)`.
- `POST /api/maintenance-windows` (admin) takes
  `{instance_id?, starts_at, ends_at, note?}`; timestamps are RFC3339, stored in
  UTC and `ends_at` must be after `starts_at` (400 otherwise); a non-null
  `instance_id` must reference an existing instance (400 otherwise).
- `PUT /api/maintenance-windows/{id}` (admin, partial) updates the supplied
  fields; sending `instance_id: null` makes the window global. Validation
  errors are 400 and leave the stored window unchanged.
- `DELETE /api/maintenance-windows/{id}` (admin) answers 204 or 404.

While a window is active the rules engine still opens, updates and covers
incident events, but does not send the incident notification and logs the
suppression. A window matches when `instance_id` is null, when the rule filter
`instance_id` equals it, or when the rule groups by `instance_id` with that
group value. An unscoped rule (no instance filter and no `instance_id` group)
matches only a global window. Health notices are not affected; after the window
ends behaviour returns to normal and `silence_minutes` is unchanged.

### Real-time stream (SSE)

| Method | Path | Access | Handler |
|---|---|---|---|
| GET | `/api/stream` | read-only (viewer GET, admin always) | `handler.go:336` → `stream.go:92` `handleStream` |

`GET /api/stream` is a Server-Sent Events stream carrying in-process, best-effort
state-change notifications for the web and desktop consoles. It shares the
existing HTTP listener, bearer authentication and route policy: any
authenticated principal (admin token, scoped API token or directory session) may
subscribe with `GET`. A missing, malformed, expired or revoked credential is
`401 {"error":"unauthorized"}` before the stream opens; another method is `405`
with `Allow: GET`; the static UI and every other API route are unchanged.

**Query and replay headers.**

| Input | Meaning |
|---|---|
| `topics=a,b` | Optional comma-separated topic filter (trimmed, empty entries ignored). Absent or empty means all topics; the topics are `audit`, `alarms`, `agents`, `backups`, `reports`, `archive`, `integrity`, `settings` and `security`; an unknown topic matches no events. `ready` and `resync` are always delivered. |
| `Last-Event-ID` header | Optional numeric id of the last received event; replay starts after it when it is still inside the ring. Takes precedence over `last_event_id`. |
| `last_event_id` query | Optional replay id used when the header is absent. A non-numeric value triggers `resync` with `last_event_id_expired`. |

**Response headers and frames.** Success is `200` with
`Content-Type: text/event-stream; charset=utf-8`,
`Cache-Control: no-cache, no-transform`, `Connection: keep-alive` and
`X-Accel-Buffering: no`, flushed after every frame. A heartbeat comment
`: ping\n\n` is written every 20 seconds (`defaultStreamHeartbeat`). Frames carry
`id: <uint>`, `event: <type>`, `data: <one-line JSON>` and a blank line; the
first frame also carries `retry: 3000`:

- `ready` on connect: `data` is `{"id":<head>,"ts":"<RFC3339>"}` (no envelope).
- Event frames: `data` is the envelope `{"id":<uint>,"type":"<type>","ts":"<RFC3339 UTC>","data":{...}}`.
- `resync` (always delivered): an envelope with `type: "resync"` and `data` `{"reason":"last_event_id_expired"|"slow_consumer"}`.

**Event types and topics.**

| Type | Topic | `data` |
|---|---|---|
| `audit.events` | `audit` | `{"instance_id":"...","count":N}` (`instance_id` omitted when empty); coalesced about every 500 ms per instance |
| `incident.opened`, `incident.updated`, `incident.acknowledged`, `incident.closed` | `alarms` | `{"incident_id","rule_id","rule_name","status","event_count"}`; `status` is `open`, `ack` or `resolved` |
| `agent.status` | `agents` | `{"agent_id","instance_id","status"}`; forced updates add `order_state`/`order_id` or `reason` (`cert_renewed`) |
| `backup.started`, `backup.finished`, `backup.failed` | `backups` | `{"status","file","last_run_at"}` plus `error` on failure; `status` is `running`, `ok` or `error` |
| `report.generated` | `reports` | `{"schedule_id","format"}` (scheduled reports only) |
| `archive.updated` | `archive` | `{"date"}` (`YYYY-MM-DD`) |
| `integrity.seal_created`, `integrity.seal_failed` | `integrity` | `{"count"}` or `{"error"}`, plus `instance_id` when the manual seal targeted one instance |
| `settings.changed` | `settings` | `{"scope"}`; emitted scopes: `timezone`, `smtp`, `backup`, `archive`, `report`, `health`, `channels`, `ldap`, `delivery` |
| `security.changed` | `security` | `{"scope","action"}`; `token` created/updated/revoked, `session` created/revoked, `mfa` created/updated/deleted, `ldap` updated |
| `resync` | — | `{"reason"}` |

Payloads never include passwords, tokens, session hashes, statement text or raw
SQL. Events are published after the successful state change; preflight failures
of `POST /api/backup/run` also publish `backup.failed`.

**Replay, capacity and slow consumers.** The hub is in-process and keeps a ring
of the last 512 events. Replay after a `Last-Event-ID` works while the id is
inside the ring; if the id is ahead of the head, older than the ring or
non-numeric, the server sends `ready` then `resync` (`last_event_id_expired`) and
continues live. Each subscriber has a bounded queue of 64 events and the hub
admits up to 64 concurrent subscribers. When a subscriber falls behind, the
server drains its queue, sends `resync` (`slow_consumer`) and keeps the live
stream; publishers never block. The 65th subscriber gets `503
{"error":"too many stream subscribers"}` before the stream opens; a closed hub
answers `503 {"error":"event stream unavailable"}`. The connection closes on
client disconnect, hub close or write failure.

**Publication notes.** Hooks exist for ingest, rules/baseline incidents,
acknowledge/close/notes, authentication and security mutations, settings,
backup scheduler and run-now, scheduled reports, archive runs, integrity seals
and agent status/order/renewal/revocation. Not published today: an agent
going offline is not synthesized on disconnect (status is `online` on first
heartbeat/accepted event/transition, plus forced order, renewal and revocation
events); manual report export is not hooked (scheduler only); a concurrent
backup conflict (`a backup is already running`, 409) does not publish; the
offline `controld mfa-reset` CLI cannot publish; and there is no password-change
HTTP route (LDAP bind password updates publish `security.changed` with scope
`ldap`, action `updated`).

**Errors and proxies.** Before the stream opens, errors use the normal JSON
envelope: `401 unauthorized`, `403 forbidden`, `405 method not allowed` with
`Allow: GET`, and the 503 cases above. Once a stream started, failures end the
connection and the client reconnects. The server sends `X-Accel-Buffering: no`,
but a reverse proxy in front of the API must not buffer responses and must keep
idle connections open longer than the 20-second heartbeat; otherwise events
arrive late and clients reconnect repeatedly. No extra port is opened: the
stream rides the existing HTTPS or loopback HTTP listener.

### Catch-all

| Method | Path | Access | Handler |
|---|---|---|---|
| any | `/api/`, `/api` | any role | `handler.go:218-219` → `handler.go:290` `handleNotFound` |

Unmatched `/api` paths answer 404 `{"error":"not found"}`. Because the policy
is `accessAnyRole`, an authenticated viewer sees the same 404 as an admin; no
authentication still yields 401 first (`auth.go:106-107`).

### Scheduled reports

Scheduled reports run inside `controld` every minute in the platform time zone.

- `GET /api/report-schedules` (viewer) returns an array of schedules with
  `id, name, kind (principal|instance|risk), instance_id, range (24h|7d|30d|all),
  cadence (daily|weekly), weekday (0=Sunday..6=Saturday, null for daily),
  time_of_day (HH:MM), format (csv|pdf), channel_ids, enabled, last_run_at,
  last_status, last_file, principal/preset (optional selectors), created_at,
  created_by, updated_at`.
- `POST /api/report-schedules` (admin) validates the same fields; `weekday` is
  required for `weekly` and must be null for `daily`; `channel_ids` must
  reference existing notification channels (unknown channel is 400); `preset` and
  `principal` use the report validators (invalid preset or glob is 400); and
  `instance_id` must reference an existing instance (400 otherwise).
- `PUT /api/report-schedules/{id}` (admin, partial) updates only supplied
  fields; `weekday: null` clears the weekday when switching to daily. Invalid
  input is 400 and leaves the schedule unchanged; unknown id is 404.
- `DELETE /api/report-schedules/{id}` (admin) answers 204 or 404.
- `GET /api/report-schedules/{id}/latest` (viewer) downloads the last generated
  file as an attachment (`text/csv` or `application/pdf`); 404 when the schedule
  never generated a report or the file is missing.

Each due schedule runs once per period, claimed atomically through
`last_run_at`, so concurrent ticks never double-run or duplicate notifications.
Due compares local wall-clock time and local date (not `time.Date`), so a
spring-forward gap runs after the local time passes rather than early; a
fall-back repeated hour runs once; a period missed while down runs once on the
next tick later that local date after the scheduled time. The report
is built with the same report builders as `/api/reports/export` and saved under
`<data-dir>/report-runs/<schedule-id>/<UTC timestamp>.<ext>`; only the newest 5
files per schedule are kept. A successful run sends a notification through the
configured channels with source `report` (recorded in notification deliveries),
subject `Informe programado: <name>` (English `Scheduled report: <name>`) and
summary lines (name, kind, range, generated_at, file name and "descargue desde
Informes programados", English "download it from Scheduled reports") in the
server language (`SQLAUDIT_LANG` or the scheduler's injected language, default
Spanish). Generation
failures are recorded in `last_status`/`last_run_at` and do not stop the loop or
other schedules; they are retried in the next period.

## UI mount

The embedded web UI is mounted at `/` on the same mux:
`mux.Handle("/", newStaticHandler())` (`handler.go:230`). `staticFS` embeds the
`static` directory (`//go:embed static`, `handler.go:23`) and contains
`index.html`, `assets/` (the built SPA JS and CSS), `favicon.ico`,
`favicon.svg` and `apple-touch-icon.png` (`control-plane/internal/api/static/`).
`newStaticHandler` serves it with `http.FileServer(http.FS(sub))`
(`handler.go:280`): it is public (no token), still subject to the Host check,
and there is no SPA fallback in the handler, so a path that is not a real file
is the file server's 404.

## Common conventions

- **JSON envelope.** Success bodies are the objects and arrays described
  above. Errors are always `{"error": "<message>"}` (`writeError`,
  `handler.go:712`), with `Content-Type: application/json` (`writeJSON`,
  `handler.go:706`).
- **Method errors.** 405 carries an `Allow` header (`requireGET`,
  `handler.go:294`; `methodNotAllowed`, `alarms.go:184`).

