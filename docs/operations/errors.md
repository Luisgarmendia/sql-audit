---
title: Error surfaces
owner: TBD
sources:
  - control-plane/internal/api/*.go
  - control-plane/internal/config/*.go
  - control-plane/internal/store/migrate.go
  - control-plane/cmd/controld/*.go
  - control-plane/internal/svc/*.go
  - agent/crates/agent-bin/src/*.rs
  - desktop/src/api.rs
  - desktop/src/i18n/tables/api.rs
  - desktop/src/bin/platform_setup/args.rs
  - desktop/src/bin/platform_setup/plan.rs
  - desktop/src/bin/platform_setup/iis.rs
  - desktop/src/i18n/tables/platform_setup.rs
verified: f37c951
status: current
---

# Error surfaces

Where the platform produces errors, what it emits at each surface, and which code raises
it. This is not an error taxonomy: the HTTP API has no general error codes (only the directory test and group search add a `code`), and the daemon and
agent report failures through exit codes, log lines and returned error chains. Messages are
reproduced exactly as the code declares them. Operator-visible messages in `controld`
(e.g. health/network notices, PDF report labels and notifications) and the agent CLI follow
`SQLAUDIT_LANG=es|en`: Spanish is the default and `en` selects English.

## HTTP API

### Response envelope

`control-plane/internal/api/handler.go:writeError` is the JSON error writer (`writeCodedError` adds a `code` for the directory test and group search):

```go
writeJSON(w, status, map[string]string{"error": msg})
```

`control-plane/internal/api/handler.go:writeJSON` sets `Content-Type: application/json`,
writes the status code and encodes the value with `json.NewEncoder`, so a response body is
`{"error":"<message>"}` followed by a newline. There is no error code field; clients only
get the HTTP status and the message.

The embedded web UI is the exception: `control-plane/internal/api/handler.go:newStaticHandler`
answers with `http.Error(w, "static files unavailable", http.StatusInternalServerError)`
(plain text) when the embedded files cannot be served.

### Before the route: host and authentication

Every `/api` request passes `requireAllowedHosts` and then `authenticate`
(`control-plane/internal/api/handler.go:newHandler`).

| HTTP | Message | Extra headers | Raised in | When |
|---|---|---|---|---|
| 403 | `host not allowed` | - | `control-plane/internal/api/handler.go:requireAllowedHosts` | `Host` is neither a loopback host nor listed in `--http-hosts` |
| 401 | `unauthorized` | `WWW-Authenticate: Bearer` | `control-plane/internal/api/auth.go:authenticate` | missing or malformed `Authorization: Bearer`, unknown/expired/revoked API token, unknown session, expired session, session role other than admin/viewer, or no admin token configured and no API token/session |
| 403 | `forbidden` | - | `control-plane/internal/api/auth.go:authenticate` | the authenticated role may not call the route (see the policy table in `control-plane/internal/api/handler.go:routes`) |
| 500 | `internal server error` | - | `control-plane/internal/api/auth.go:authenticate` (`resolvePrincipal` returned 500) | loading an API token or session from the store fails |
| 404 | `not found` | - | `control-plane/internal/api/handler.go:handleNotFound` | unknown `/api/...` path, `/api`, or `GET /api/events/` without an id |
| 405 | `method not allowed` | `Allow` | `control-plane/internal/api/handler.go:requireGET`, `control-plane/internal/api/alarms.go:methodNotAllowed` | wrong HTTP method for the route |

Non-`/api` paths skip authentication and go straight to the static file handler
(`control-plane/internal/api/auth.go:authenticate`).

### Read endpoints

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 400 | `unknown category` | `category` query parameter outside `login`, `ddl`, `dml`, `permission`, `admin` | `control-plane/internal/api/handler.go:handleEvents` |
| 400 | `success must be true or false` | `success` query parameter is neither `true` nor `false` | `control-plane/internal/api/handler.go:handleEvents` |
| 400 | `grouped must be 0 or 1` | `grouped` query parameter is neither `0` nor `1` | `control-plane/internal/api/handler.go:handleEvents` |
| 400 | `from must be RFC3339` | unparsable `from` query parameter | `control-plane/internal/api/handler.go:handleEvents`, `control-plane/internal/api/handler.go:handleOverview` |
| 400 | `to must be RFC3339` | unparsable `to` query parameter | `control-plane/internal/api/handler.go:handleEvents`, `control-plane/internal/api/handler.go:handleOverview` |
| 400 | `limit must be a positive integer` | `limit` is not an integer greater than zero | `control-plane/internal/api/handler.go:handleEvents` |
| 400 | `offset must be a non-negative integer` | `offset` is not an integer greater than or equal to zero | `control-plane/internal/api/handler.go:handleEvents` |
| 404 | `event not found` | `store.ErrEventNotFound` for `GET /api/events/{id}` | `control-plane/internal/api/handler.go:handleEventByID` |
| 500 | `internal server error` | any store failure in `/api/events`, `/api/events/{id}`, `/api/instances`, `/api/databases`, `/api/agents`, `/api/overview`; the real cause is logged with `slog`, never returned | `control-plane/internal/api/handler.go` |

### Real-time stream (SSE)

`GET /api/stream` answers with the JSON error envelope (and normal middleware) until the stream opens; after the `200 text/event-stream` response starts, failures end the connection and the client reconnects.

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 401 | `unauthorized` | missing, malformed, expired or revoked bearer credential (existing authentication, before the handler) | `control-plane/internal/api/auth.go:authenticate` |
| 403 | `forbidden` | viewer sending a non-GET method to the read-only route | `control-plane/internal/api/auth.go:authenticate` |
| 405 | `method not allowed` | method other than GET (admin; `Allow: GET`) | `control-plane/internal/api/handler.go:requireGET`, `control-plane/internal/api/stream.go:handleStream` |
| 503 | `too many stream subscribers` | the hub already has 64 live subscribers | `control-plane/internal/api/stream.go:handleStream` (`stream.ErrTooManySubscribers`) |
| 503 | `event stream unavailable` | the event hub is closed or unavailable | `control-plane/internal/api/stream.go:handleStream` |

### Instances and agent bundles

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 400 | `invalid JSON body` | body is not JSON or has unknown fields | `control-plane/internal/api/factory.go:decodeInstanceRequest` |
| 413 | `request body too large` | body over `maxCreateBodyBytes` (64 KiB, `control-plane/internal/api/factory.go:maxCreateBodyBytes`) | `control-plane/internal/api/factory.go:decodeInstanceRequest` |
| 415 | `content type must be application/json` | missing or different `Content-Type` | `control-plane/internal/api/factory.go:decodeInstanceRequest` |
| 400 | `<validation message>` | instance input rejected by `factory.ValidationError` | `control-plane/internal/api/factory.go:handleCreateInstance` (see [Forwarded validation messages](#forwarded-validation-messages)) |
| 409 | `instance already exists` | a register/create hit an existing instance | `control-plane/internal/api/factory.go:handleCreateInstance` |
| 404 | `instance not found` | unknown instance id in get, update, revoke, bundle, installer or scripts | `control-plane/internal/api/factory.go` |
| 400 | `os must be windows or linux` | `os` query parameter for a bundle or installer | `control-plane/internal/api/factory.go` |
| 503 | `agent binary not available: expected <path>` | the OS-specific agent binary is missing from `--agent-binary-dir` | `control-plane/internal/api/factory.go` |
| 503 | `setup stub not available: expected <path>` | the Windows setup stub `sqlaudit-agent-setup.exe` is missing | `control-plane/internal/api/factory.go:handleInstanceSub` |
| 503 | `agent factory is not configured` | the handler was built without factory dependencies | `control-plane/internal/api/factory.go` |
| 500 | `failed to prepare agent bundle` | packaging the bundle failed; the cause is logged | `control-plane/internal/api/factory.go:handleInstanceSub` |
| 500 | `failed to prepare installer` | building the installer failed; the cause is logged | `control-plane/internal/api/factory.go:handleInstanceSub` |
| 400 | `reason is required` | revoking without a reason | `control-plane/internal/api/factory.go:handleInstanceSub` |
| 400 | `reason must be at most 200 characters` | revocation reason too long | `control-plane/internal/api/factory.go:handleInstanceSub` |
| 404 | `script not found` | unknown script name (`factory.ErrUnknownScript`) | `control-plane/internal/api/factory.go:handleScripts` |
| 500 | `internal server error` | store, factory, bundle or installer failure | `control-plane/internal/api/factory.go` |

### Settings

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 400 | `invalid JSON body` | body is not JSON or has unknown fields | `control-plane/internal/api/settings.go:decodeStrict` |
| 413 | `request body too large` | body over 64 KiB | `control-plane/internal/api/settings.go:decodeStrict` |
| 503 | `smtp settings unavailable; restart controld after fixing the database` | stored SMTP settings could not be loaded | `control-plane/internal/api/settings.go:handleSMTPSettings`, `control-plane/internal/api/settings.go:handleSMTPTest` |
| 400 | `host must not be blank` | SMTP host cleared | `control-plane/internal/api/settings.go:handleSMTPSettings` |
| 400 | `port must be between 1 and 65535` | SMTP port out of range | `control-plane/internal/api/settings.go:handleSMTPSettings` |
| 400 | `tls must be starttls, tls or none` | unknown SMTP TLS mode | `control-plane/internal/api/settings.go:handleSMTPSettings` |
| 400 | `password required when host, port or user changes` | SMTP password missing while changing connection fields | `control-plane/internal/api/settings.go:handleSMTPSettings` |
| 400 | `host is not an allowed outbound target` | SMTP host rejected by the target guard (link-local, multicast or unspecified) | `control-plane/internal/api/settings.go:putSMTP` |
| 503 | `smtp settings storage is not available` | no SMTP store wired into the handler | `control-plane/internal/api/settings.go:handleSMTPSettings` |
| 400 | `SMTP is not configured` | test requested without an SMTP host | `control-plane/internal/api/settings.go:handleSMTPTest` |
| 400 | `SMTP host is not an allowed outbound target` | stored SMTP host rejected by the target guard on test | `control-plane/internal/api/settings.go:handleSMTPTest` |
| 400 | `no recipient: provide to, or configure from or user` | test mail has no recipient | `control-plane/internal/api/settings.go:handleSMTPTest` |
| 400 | `to must be a comma-separated list of valid email addresses` | invalid recipient list | `control-plane/internal/api/settings.go:handleSMTPTest` |
| 502 | `SMTP test failed: <category>` | delivery failed; category is `connection failed`, `TLS handshake failed`, `authentication failed`, `sender or recipient rejected` or the default `send failed` | `control-plane/internal/api/settings.go:handleSMTPTest`, `control-plane/internal/rules/notify.go:SMTPFailure` |
| 400 | `<validation message>` | directory settings rejected by their validator | `control-plane/internal/api/ldap_settings.go:handleLDAPSettings` |
| 400 | `bind_password required when url or bind_dn changes` | bind password omitted while changing URL or bind DN | `control-plane/internal/api/ldap_settings.go:handleLDAPSettings` |
| 503 | `directory settings storage is not available` | no directory store wired into the handler | `control-plane/internal/api/ldap_settings.go:handleLDAPSettings` |
| 400 | `directory is not configured` | test or group search requested with no stored directory settings | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 400 | `username and password are required` | directory test without credentials | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 400 | `user filter matched more than one entry; check user_filter` | ambiguous directory search | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 401 | `invalid username or password` | directory rejected the credentials | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 403 | `user is not in an allowed group` | user matched no admin/viewer group | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 502 | `directory test failed: <error>` | directory bind or search failed; on a TLS certificate hostname mismatch the body also has `cert_hosts` (certificate DNS names, max 5, CN if no SAN) next to `code: "tls"` | `control-plane/internal/api/ldap_settings.go:handleLDAPTest` |
| 400 | `query must be at least 2 characters` | group search with a query under 2 characters (code `query_too_short`) | `control-plane/internal/api/ldap_settings.go:handleLDAPGroups` |
| 400 | `query must be at most 128 characters` | group search with a query over 128 characters (code `query_too_long`) | `control-plane/internal/api/ldap_settings.go:handleLDAPGroups` |
| 502 | `directory group search failed: <error>` | directory connect, bind or search failed during group search; `cert_hosts` is added on a TLS hostname mismatch, as for the test | `control-plane/internal/api/ldap_settings.go:handleLDAPGroups` |
| 503 | `directory group search is not available` | directory client cannot search groups (code `unavailable`) | `control-plane/internal/api/ldap_settings.go:handleLDAPGroups` |

#### Portal TLS settings (`/api/settings/tls`)

`GET` returns `200` with `managed:false` and `reason:"controld does not terminate TLS"`
when HTTP TLS is not configured; that is not an error. `GET` and `PUT` are admin only (viewers
get `403 forbidden`). Private key material is never returned or logged.

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 405 | `method not allowed` (`Allow: GET, PUT`) | method other than GET or PUT | `control-plane/internal/api/portal_tls.go:handlePortalTLS` |
| 415 | `content type must be application/json` | `PUT` with missing or different media type | `control-plane/internal/api/portal_tls.go:decodePortalTLSBody` |
| 413 | `request body too large` | `PUT` body over 256 KiB (`maxPortalTLSBodyBytes`) | `control-plane/internal/api/portal_tls.go:decodePortalTLSBody` |
| 400 | `invalid JSON body` | malformed JSON or unknown fields | `control-plane/internal/api/portal_tls.go:decodePortalTLSBody` |
| 400 | `invalid certificate` | empty or malformed certificate PEM, or no parsable certificate in the chain | `control-plane/internal/api/portal_tls.go:validatePortalPair` (`parsePortalCertChain`) |
| 400 | `invalid private key` | empty, malformed or unsupported private key PEM | `control-plane/internal/api/portal_tls.go:validatePortalPair` (`validatePortalPrivateKeyPEM`) |
| 400 | `certificate and key do not match` | certificate and private key are not a pair (`tls.X509KeyPair`) | `control-plane/internal/api/portal_tls.go:validatePortalPair` |
| 400 | `certificate is expired` | leaf `NotAfter` is at or before the server clock | `control-plane/internal/api/portal_tls.go:validatePortalPair` |
| 400 | `certificate is not yet valid` | leaf `NotBefore` is after the server clock | `control-plane/internal/api/portal_tls.go:validatePortalPair` |
| 400 | `certificate does not match host <host>` | non-loopback request whose `Host` the leaf does not verify; loopback skips the host check | `control-plane/internal/api/portal_tls.go:validatePortalPair` |
| 409 | `portal tls is not managed by controld` | `PUT` while HTTP TLS is not configured | `control-plane/internal/api/portal_tls.go:putPortalTLS` |
| 500 | `internal server error` | no loaded certificate, or writing/rolling back the configured files failed; cause logged | `control-plane/internal/api/portal_tls.go:getPortalTLS`, `putPortalTLS`; `internalError` |

Rejected input leaves the configured files and the served certificate unchanged.

### Notification channels, rule channels and deliveries

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 409 | `notification channel is in use and cannot be deleted` | `DELETE /api/notification-channels/{id}` for a channel used by an alarm rule or the health notifications; the body also has `used_by`: `[{"kind":"rule","id","name"}, {"kind":"health"}]` | `control-plane/internal/api/notification_channels.go:channelErr`, `control-plane/internal/store/notification_channels.go:DeleteNotificationChannel` |
| 400 | `channel_ids must reference existing notification channels` | an alarm rule or the health setting names a channel that does not exist; nothing is stored | `control-plane/internal/api/alarms.go:planRuleNotify`, `control-plane/internal/api/health_settings.go:putHealthSettings` |
| 400 | `channel_ids must list at most 50 channels` | more than 50 ids | `control-plane/internal/api/alarms.go:planRuleNotify`, `control-plane/internal/api/health_settings.go:putHealthSettings` |
| 400 | `send either channel_ids or the legacy channel and target, not both` | `PUT /api/settings/health` with both shapes | `control-plane/internal/api/health_settings.go:putHealthSettings` |
| 400 | `channel must be none, email, webhook or slack, or send channel_ids` | health body with neither a valid channel_ids nor a legacy channel | `control-plane/internal/api/health_settings.go:legacyHealthChannels` |
| 400 | `status must be sent, failed or suppressed`, `source must be alarm, health or test`, `limit must be an integer from 1 to 500`, `offset must be a non-negative integer` | bad filter on `GET /api/notification-deliveries` | `control-plane/internal/api/notification_deliveries.go:handleNotificationDeliveries` |

Delivery results are not HTTP errors: they are recorded in `notification_deliveries` with a
`category` (`ok`, `disabled`, `configuration`, `network`, `timeout`, `http_4xx`, `http_5xx`,
`rate_limited`, `smtp_connection`, `smtp_tls`, `smtp_auth`, `smtp_temporary`, `smtp_rejected`,
`error`) and a safe `message`. `configuration` also covers a channel that was deleted or whose
sealed URL cannot be opened. Details are in the controld log (`notify failed`,
`open notification channel failed`, `record notification delivery failed`).

### Alarms, incidents and dashboard

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 400 | `<message>` | `notify_channel`/`notify_target` rejected: `notify_target must be an http or https URL for webhook`, `notify_target must be an http or https URL for slack`, `notify_target must list at least one email address for email`, `notify_target must be a comma-separated list of valid email addresses for email`, `notify_target must be an http or https URL with a host for <channel>`, `notify_channel must be log, webhook, email or slack` | `control-plane/internal/api/alarms.go:validNotify`, `control-plane/internal/api/alarms.go:planRuleNotify` |
| 400 | `email notifications require SMTP configuration (Settings > SMTP)` | email rule without an SMTP host | `control-plane/internal/api/alarms.go:handleCreateAlarmRule`, `control-plane/internal/api/alarms.go:handleUpdateAlarmRule` |
| 400 | `silence_minutes must be non-negative` | negative silence on create or update | `control-plane/internal/api/alarms.go` |
| 400 | `enabled or silence_minutes is required` | PATCH without any editable field | `control-plane/internal/api/alarms.go:handleAlarmRuleByID` |
| 400 | `invalid alarm rule: <detail>` | rule rejected by the store validator | `control-plane/internal/api/alarms.go` (see [Forwarded validation messages](#forwarded-validation-messages)) |
| 400 | `range must be 1h, 24h, 7d, 30d or all` | unknown preview/dashboard range | `control-plane/internal/api/alarms.go:alarmPreviewErr`, `control-plane/internal/api/dashboard.go:handleDashboard` |
| 404 | `alarm rule not found` | `store.ErrAlarmNotFound` on get, update or delete | `control-plane/internal/api/alarms.go:alarmErr` |
| 400 | `status must be open, ack, resolved or all` | unknown incident status filter | `control-plane/internal/api/alarms.go:handleIncidents` |
| 404 | `incident not found` | `store.ErrAlarmNotFound` on an incident action | `control-plane/internal/api/alarms.go:alarmErr` |
| 409 | `incident already resolved` | acknowledging or resolving a resolved incident | `control-plane/internal/api/alarms.go:handleIncidentSub` |
| 409 | `incident state changed` | optimistic-lock failure while updating an incident | `control-plane/internal/api/alarms.go:handleIncidentSub` |
| 500 | `internal server error` | store failure in any alarm, incident or dashboard handler | `control-plane/internal/api/alarms.go:internalError`, `control-plane/internal/api/dashboard.go` |

### Exclusions, storage, inventory

| HTTP | Message | Cause | Raised in |
|---|---|---|---|
| 400 | `invalid exclusion: <detail>` | exclusion rule rejected by the store validator (`store.ErrInvalidExclusion`) | `control-plane/internal/api/exclusions.go:exclusionErr` |
| 400 | `range must be 24h, 7d or 30d` | unknown noise/preview range (`store.ErrInvalidDashboardRange`) | `control-plane/internal/api/exclusions.go:exclusionErr` |
| 404 | `instance not found` | preview/suggestion for an unknown instance (`store.ErrExclusionInstanceNotFound`) | `control-plane/internal/api/exclusions.go:exclusionErr` |
| 404 | `exclusion rule not found` | unknown exclusion rule (`store.ErrExclusionNotFound`) | `control-plane/internal/api/exclusions.go:exclusionErr` |
| 400 | `pattern, enabled or note is required` | PATCH without any editable field | `control-plane/internal/api/exclusions.go:handleExclusionSub` |
| 415 | `content type must be application/json` | retention, backup or backup-schedule request with another content type | `control-plane/internal/api/storage.go`, `control-plane/internal/api/backup_schedule.go` |
| 400 | `retention_days is required` | missing field | `control-plane/internal/api/storage.go` |
| 400 | `retention_days must be an integer` | wrong JSON type | `control-plane/internal/api/storage.go` |
| 400 | `retention_days must be 0 or a positive integer` | negative value | `control-plane/internal/api/storage.go` |
| 400 | `passphrase must be at least 12 characters` | backup passphrase too short | `control-plane/internal/api/storage.go` |
| 400 | `passphrase must be at most 1024 characters` | backup passphrase too long | `control-plane/internal/api/storage.go` |
| 500 | `failed to create backup` | snapshot, disk staging, ZIP, streaming encryption or destination write failure (for example disk full or missing CA files); the cause is logged | `control-plane/internal/api/storage.go:handleBackup`, `control-plane/internal/api/backup_schedule.go:handleBackupRun` |
| 400 | `invalid backup schedule: <detail>` | `PUT /api/backup-schedule` rejected by the validator (see [Forwarded validation messages](#forwarded-validation-messages)); nothing stored | `control-plane/internal/store/backup_schedule.go:ValidateBackupSchedule` |
| 400 | `destination must be an existing directory` | `PUT /api/backup-schedule` destination does not exist or is not a directory | `control-plane/internal/api/backup_schedule.go:validateBackupDestination` |
| 400 | `destination directory is not writable` | `PUT /api/backup-schedule` write probe in the destination failed | `control-plane/internal/api/backup_schedule.go:validateBackupDestination` |
| 400 | `backup destination is not readable` | `GET /api/backups` cannot read the configured destination | `control-plane/internal/api/backup_schedule.go:handleBackups` |
| 400 | `backup destination is not configured` | `POST /api/backups/run` before a destination is saved (state unchanged) | `control-plane/internal/api/backup_schedule.go:handleBackupRun` |
| 400 | `backup passphrase is not configured` | `POST /api/backups/run` with `CONTROLD_BACKUP_PASSPHRASE` missing or blank; a scheduled run records the same message in `last_error` | `control-plane/internal/api/backup_schedule.go:handleBackupRun`, `control-plane/cmd/controld/backup_scheduler.go` |
| 409 | `a backup is already running` | `POST /api/backups/run` while another manual or scheduled backup holds the run lock (state unchanged) | `control-plane/internal/api/backup_schedule.go:handleBackupRun` |
| 400 | `instance_id and database_name are required` | inventory request without identifiers | `control-plane/internal/api/tables.go` |
| 400 | `instance_id, database_name, schema_name and table_name are required` | table/follow request without identifiers | `control-plane/internal/api/tables.go` |
| 400 | `invalid action` | unknown follow action | `control-plane/internal/api/tables.go` |
| 400 | `label must be at most 64 characters` | followed-table label too long | `control-plane/internal/api/tables.go` |
| 404 | `table not found in inventory` | following a table the agent never inventoried | `control-plane/internal/api/tables.go` |
| 404 | `followed table not found` | unfollowing a table that is not followed | `control-plane/internal/api/tables.go` |
| 400 | `range must be 1h, 24h, 7d, 30d or all` | unknown summary range | `control-plane/internal/api/tables.go` |
| 404 | `no followed tables` | script requested with nothing followed | `control-plane/internal/api/tables.go` |
| 404 | `instance not found` | script requested for an unknown instance | `control-plane/internal/api/tables.go` |

### Login and sessions

| HTTP | Message | Extra headers | Cause | Raised in |
|---|---|---|---|---|
| 405 | `method not allowed` | `Allow: POST` | login/logout without POST | `control-plane/internal/api/login.go` |
| 503 | `directory login is not configured` | - | no enabled directory settings | `control-plane/internal/api/login.go:handleLogin` |
| 429 | `too many failed login attempts; try again later` | `Retry-After: <seconds>` | per-user or per-IP throttle locked | `control-plane/internal/api/login.go:handleLogin` |
| 401 | `invalid username or password` | - | empty credentials, bad password, unknown user or ambiguous user match (the log names the real cause) | `control-plane/internal/api/login.go:handleLogin` |
| 401 | `mfa_required` | - | confirmed MFA enrollment and missing or empty `code`; no session is created and the throttle counters are not incremented | `control-plane/internal/api/login.go:handleLogin` |
| 401 | `mfa_invalid` | - | confirmed MFA enrollment and an invalid, expired, replayed or already consumed TOTP/recovery code; no session is created and the failure counts in the user and IP login throttle | `control-plane/internal/api/login.go:handleLogin` |
| 403 | `user is not in an allowed group` | - | user matched no admin/viewer group | `control-plane/internal/api/login.go:handleLogin` |
| 502 | `directory unavailable` | - | directory bind/search failed or returned an unknown role | `control-plane/internal/api/login.go:handleLogin` |
| 401 | `unauthorized` | - | `/api/auth/me`, `/api/auth/logout` or any `/api/auth/mfa*` route without a principal | `control-plane/internal/api/login.go`, `control-plane/internal/api/mfa.go` |
| 500 | `internal server error` | - | session/API token generation, creation, rotation, revocation or deletion failed, or MFA enrollment load/accept/consume/delete failed | `control-plane/internal/api/login.go`, `control-plane/internal/api/admin_security.go`, `control-plane/internal/api/mfa.go` |

Failed and locked logins are logged as `login failed`, `login rejected` or `login lockout`
with `event`, `username`, `client_ip` and `reason` attributes
(`control-plane/internal/api/login.go:handleLogin`). MFA outcomes log `reason=mfa_required` or
`reason=mfa_invalid`; the TOTP/recovery code itself is never logged.

### MFA (directory sessions only)

| HTTP | Message | Extra headers | Cause | Raised in |
|---|---|---|---|---|
| 403 | `mfa requires a directory session` | - | any `/api/auth/mfa*` request whose principal was not created by directory login (admin token, admin/read API token) | `control-plane/internal/api/mfa.go:requireMFADirectorySession` |
| 405 | `method not allowed` | `Allow: GET` (`/api/auth/mfa`) or `Allow: POST` (enroll, confirm, disable) | wrong method from a directory session (non-directory callers get the 403 first) | `control-plane/internal/api/mfa.go` |
| 409 | `mfa is already enrolled` | - | `POST /api/auth/mfa/enroll` while a confirmed enrollment exists; stored state unchanged | `control-plane/internal/api/mfa.go:handleMFAEnroll` |
| 400 | `no pending enrollment` | - | `POST /api/auth/mfa/confirm` with no pending row (absent, already confirmed, or confirmed concurrently) | `control-plane/internal/api/mfa.go:handleMFAConfirm` |
| 400 | `invalid code` | - | confirm with a not-current/replayed TOTP code, or disable with an invalid/replayed TOTP or unknown/consumed recovery code; stored state unchanged | `control-plane/internal/api/mfa.go:handleMFAConfirm`, `handleMFADisable` |
| 400 | `mfa is not enrolled` | - | `POST /api/auth/mfa/disable` with no confirmed enrollment (absent or still pending) | `control-plane/internal/api/mfa.go:handleMFADisable` |
| 415 | `content type must be application/json` | - | confirm or disable without a JSON `Content-Type` | `control-plane/internal/api/alarms.go:decodeJSONBody` (used by `mfa.go`) |
| 400 | `invalid JSON body` | - | confirm or disable with malformed JSON or unknown fields | same |
| 413 | `request body too large` | - | confirm or disable body over the 64 KiB cap | same |

### Forwarded validation messages

Some handlers return `err.Error()` from a validator instead of a fixed message. These
messages have no HTTP-specific prefix of their own:

| Source | Prefix / example | Raised in |
|---|---|---|
| Alarm rule validator | `invalid alarm rule: <detail>`, e.g. `invalid alarm rule: name is required`, `invalid alarm rule: threshold must be positive, got 0`, `invalid alarm rule: window_seconds must be positive, got 0`, `invalid alarm rule: group_by needs at least one field`, `invalid alarm rule: group_by field "x" not allowed`, `invalid alarm rule: silence_minutes must be non-negative, got -1`, `invalid alarm rule: filter key "category": ...` | `control-plane/internal/store/alarms.go:validateRule`, `control-plane/internal/store/alarm_filter.go` |
| Instance validator | no prefix, e.g. `instance id or name is required`, `engine must be sqlserver, got "oracle"`, `host must not be empty`, `port must be between 1 and 65535, got 0`, `sql_auth must be windows or sql, got "x"`, `sql_username is required when sql_auth is sql`, `audit_path must be a file pattern such as F:\SQLAudit\*.sqlaudit (not just the folder)`, `unknown category "x" (allowed: login, permission, ddl, dml, admin)` | `control-plane/internal/factory/register.go:validateInput` |
| Backup schedule validator | `invalid backup schedule: <detail>`, e.g. `invalid backup schedule: cadence must be daily or weekly`, `invalid backup schedule: weekday is required for weekly cadence`, `invalid backup schedule: weekday must be null for daily cadence`, `invalid backup schedule: weekday must be between 0 and 6`, `invalid backup schedule: time_of_day must be HH:MM`, `invalid backup schedule: destination is required`, `invalid backup schedule: destination must be an absolute path`, `invalid backup schedule: retention_count must be between 1 and 50` | `control-plane/internal/store/backup_schedule.go:ValidateBackupSchedule` |

The complete message sets live in those validators; only the shape is documented here.

## Control plane startup and migrations

### Exit codes

`control-plane/cmd/controld/main.go:main` decides the exit code:

| Exit | Log line | When |
|---|---|---|
| 0 | usage printed to stdout | `-h`/`--help` (`flag.ErrHelp`) |
| 0 | - | `--version` prints the version |
| 2 | `invalid configuration` | `config.Load` rejected the flags/environment |
| 1 | `controld failed` | `run` returned an error |
| 1 | `<command> failed` (`issue-agent failed`, `restore-backup failed`, `verify-archive failed`, `verify-evidence failed`, `mfa-reset failed`, `service failed`, `install-service failed`, `uninstall-service failed`, `status failed`) | a subcommand returned an error |
| 1 | - | `status` found neither a running service nor a reachable HTTP API (`os.Exit(1)` in the `status` branch) |

```mermaid
flowchart TD
    A[controld] --> B{first argument}
    B -->|"--version"| C[print version, exit 0]
    B -->|`"issue-agent, restore-backup, verify-archive, verify-evidence, mfa-reset, service, install-service, uninstall-service, status"`| D["log `<command> failed`, exit 1"]
    B -->|"flags"| E[config.Load]
    E -->|"-h or --help"| F[print usage, exit 0]
    E -->|invalid| G["log `invalid configuration`, exit 2"]
    E -->|valid| H[run]
    H -->|error| I["log `controld failed`, exit 1"]
    H -->|"SIGINT or SIGTERM"| J[graceful shutdown, exit 0]
```

The branches are in `control-plane/cmd/controld/main.go:main`; `status` exits 1 when the
control plane is not running.

### Startup sequence

`run` (`control-plane/cmd/controld/main.go:run`) wraps each startup step with context, so
the `controld failed` line carries a chain such as:

| Wrapped prefix | Underlying cause |
|---|---|
| `load http tls certificate/key: ` | unreadable, missing or mismatched `--http-tls-cert`/`--http-tls-key` at startup (`control-plane/internal/api/portal_tls.go:NewPortalTLS`) |
| `master key: ` | master key unreadable, undecodable or bound to another machine |
| `load CA: ` | CA files under the data directory cannot be loaded or created |
| `open store: ` | `store.Open` failed: `open sqlite <path>: <err>` or `migrate <path>: <err>` |
| `ensure server certificate: ` | server certificate could not be minted or renewed |
| `seed retention days: ` | initial retention setting could not be stored |
| `seed smtp settings: ` | SMTP settings from flags could not be stored |
| `migrate notification targets: ` | the one-time conversion of legacy notification targets into channels failed (database error or an unreadable channel URL); invalid legacy targets are only logged as warnings (`control-plane/cmd/controld/notify_migration.go`) |
| `listen <addr>: ` | gRPC listener could not bind |
| `listen http <addr>: ` | HTTP listener could not bind |
| `configure mTLS: ` | server certificate or CA unreadable (`ingest.ServerTLS`) |
| `admin token: ` | admin token file could not be read or created (`control-plane/internal/config/admintoken.go:AdminToken`) |

After startup, failures of the background servers come back through `run` and are logged as
`controld failed`: `rules engine: <err>`, `grpc serve: <err>`, `http serve: <err>`
(`control-plane/cmd/controld/main.go:run`). A server that stops without an error reports
`server stopped`.

Startup also logs non-fatal warnings: `INSECURE MODE: plaintext gRPC, no mTLS and no agent authentication; development only` for `--insecure`, and `custom server certificate paths: automatic renewal does not apply to them; replace the files and restart controld` when the TLS paths are not the data-directory defaults.

While running, the HTTP TLS holder logs `portal tls certificate reload failed; keeping previous certificate` with `cert`, `key` and `error` when a replacement fails to load (the previous certificate stays served; key material is never logged), `portal tls certificate reloaded` after picking up changed files, and `portal tls certificate updated` after `PUT /api/settings/tls`, both with `subject` and `not_after`.

### Migration failures

Migrations run automatically in `store.Open` before the daemon serves anything
(`control-plane/internal/store/store.go:Open`). A failure aborts startup; each migration runs
in its own transaction, so a failed migration is rolled back. Wrapping, outermost first:

| Message | Raised in |
|---|---|
| `migrate <path>: <err>` | `control-plane/internal/store/store.go:Open` |
| `create schema_migrations: <err>` | `control-plane/internal/store/migrate.go:migrate` |
| `read embedded migrations: <err>` | `control-plane/internal/store/migrate.go:loadMigrations` |
| `migration <name>: want NNNN_name.sql` | `control-plane/internal/store/migrate.go:loadMigrations` |
| `migration <name>: bad version: <err>` | `control-plane/internal/store/migrate.go:loadMigrations` |
| `read migration <name>: <err>` | `control-plane/internal/store/migrate.go:loadMigrations` |
| `check migration <name>: <err>` | `control-plane/internal/store/migrate.go:migrate` |
| `begin migration <name>: <err>` | `control-plane/internal/store/migrate.go:applyMigration` |
| `apply migration <name>: <err>` | `control-plane/internal/store/migrate.go:applyMigration` |
| `record migration <name>: <err>` | `control-plane/internal/store/migrate.go:applyMigration` |
| `commit migration <name>: <err>` | `control-plane/internal/store/migrate.go:applyMigration` |

Migrations are forward-only: a failed or partially written migration is fixed by adding a
new migration, never by editing a released one (`docs/engineering-standards.md`, section 6).

### Master key and admin token

These fail startup with their own messages:

- `CONTROLD_MASTER_KEY: <err>`; `must decode to 32 bytes, got <n>`; `not valid base64`
  (`control-plane/internal/config/masterkey.go:decodeKey`).
- `master key file cannot be unprotected: <path> is bound to the machine and data directory
  that created it (...); restore the data directory from a backup or set CONTROLD_MASTER_KEY
  to the original key; no new key is generated because that would orphan the CA key and
  stored secrets` (`control-plane/internal/config/masterkey.go:ErrMasterKeyBound`).
- `CONTROLD_ADMIN_TOKEN: admin token must be at least 32 characters` and
  `admin token file <path>: admin token must be at least 32 characters`
  (`control-plane/internal/config/admintoken.go:AdminToken`).

### MFA reset (`controld mfa-reset`)

Recovery command for a directory user who lost the authenticator device and cannot use a
TOTP or recovery code (`control-plane/cmd/controld/mfa_reset.go:mfaResetCommand`). It runs
locally against the daemon database, needs no master key, never creates a missing database
(`store.OpenExisting`), and deletes the `mfa_enrollments` row for the trimmed, lowercased
username idempotently.

```text
controld mfa-reset --username <name> [--data-dir <dir>] [--db-path <file>]
```

- Flags accept one or two dashes (`-username` / `--username`); `--data-dir` defaults to
  `CONTROLD_DATA_DIR` or the service data directory and `--db-path` defaults to
  `CONTROLD_DB_PATH` or `<data-dir>/controld.db`.
- Success prints to stdout, one line: `MFA reset for <normalized>` when a row was deleted,
  or `MFA reset for <normalized> (no enrollment found)` when there was none (still exit 0).
  `<normalized>` is the trimmed, lowercased username passed through `auth.MFAIdentity`.
- Errors log `mfa-reset failed` with the wrapped error and exit 1: `--username is required`
  (empty or whitespace-only value), `unexpected argument "<arg>"` (positional argument),
  `open store (is --data-dir/--db-path the daemon's?): <err>` (missing or unreadable
  database), and `delete mfa enrollment: <err>` for a store failure. The command prints no
  usage text because its flag set discards output.
- The next login of that account is password-only again; an already enrolled user who wants
  new recovery codes disables MFA from Ajustes › Seguridad or is reset and re-enrolls.

### Scheduled backup errors

Runtime errors of the minute backup scheduler and run-now endpoint
(`control-plane/cmd/controld/backup_scheduler.go`, `control-plane/internal/api/backup_schedule.go`):
`scheduled backup failed` with the `error` attribute when a due run fails (missing passphrase or
destination, disk staging, archive build, encryption or write — the error text is also stored in
`last_error`, for example `build backup archive: ...`); `backup scheduler failed` when loading the
schedule, reading the platform time zone or saving the failure state fails; `manual backup
failed` when `POST /api/backups/run` answers 500 `failed to create backup`; `prune backups
failed` when pruning old files fails (the new backup is kept and the error is logged); and
`record backup run state failed` when the outcome could not be persisted. None stops the
ticker. Per the passphrase contract, the passphrase never appears in logs or state; the last
failure is exposed in `GET /api/backup-schedule` as `last_status=error` and `last_error`
(bounded to 500 characters).

## Agent runtime and logs

### Where the agent writes

| Mode | Destination | Source |
|---|---|---|
| Foreground (`agent-bin`, also `--check` and `--peek`) | stderr, `tracing_subscriber::fmt` text | `agent/crates/agent-bin/src/main.rs:run_foreground` |
| Windows service (`agent-bin service`) | `<dir>\logs\agent.log`, no ANSI, no console window | `agent/crates/agent-bin/src/service.rs:log_path`, `agent/crates/agent-bin/src/service.rs:windows::serve` |

On non-Windows platforms `agent-bin service` simply runs in the foreground
(`agent/crates/agent-bin/src/service.rs`, the non-Windows `run`), so it logs to stderr like
the foreground mode.

On Linux the pipeline takes an abstract Unix socket lock per canonical data directory before
opening the buffer. A second pipeline run (foreground or `service`) fails fast with
`An agent is already running for the data directory <dir>.`
(`Ya hay un agente en ejecución para el directorio de datos <dir>.` in Spanish), or
`Could not lock the agent instance (<error>)`
(`No se pudo bloquear la instancia del agente (<error>)`). Management commands are not
blocked. A verified startup update rollback writes its notice before tracing initialization
to the same sink: stderr in a foreground/journal run, `agent.log` in the Windows service.

`<dir>` is the directory of the file given by `--config`, else the executable's directory
(`agent/crates/agent-bin/src/service.rs:log_path`). The log file is capped at
`MAX_LOG_BYTES = 5 * 1024 * 1024`; when the cap is reached it is renamed to `agent.log.1`
(replacing the previous one) and a fresh file starts
(`agent/crates/agent-bin/src/logfile.rs:SizeCappedLog`). The level filter comes from the
environment (`EnvFilter::try_from_default_env`, i.e. `RUST_LOG`) and falls back to `info`
(`agent/crates/agent-bin/src/main.rs:run_foreground`).

A returned error ends the process with a non-zero exit code and the error chain printed by
Rust's `Termination` implementation for `Result<ExitCode>`; `--check` exits with
`ExitCode::FAILURE` when the check reports a problem
(`agent/crates/agent-bin/src/main.rs:run_foreground`).

### Startup and configuration errors

Configuration rejections surface as `invalid configuration: <cause>` (context added in
`agent/crates/agent-bin/src/main.rs:run_foreground` and
`agent/crates/agent-bin/src/service.rs:serve`). The full set of settings is in
[Configuration](config.md); examples of the causes in
`agent/crates/agent-bin/src/config.rs`:

| Message | Cause |
|---|---|
| `config line <n>: expected KEY=VALUE` | malformed `agent.conf` line |
| `config line <n>: unknown key <key>` | warning, not fatal: unknown `agent.conf` key |
| `unknown argument: <flag>` / `missing value for <flag>` | bad command line |
| `--peek needs a positive number of events` | `--peek 0` or a non-number |
| `controld address must start with https:// (mTLS is mandatory)` | plaintext controld address |
| `source must be mock or sqlserver` | unknown `SOURCE` |
| `AUDIT_PATH (--audit-path) is required for the sqlserver source` | SQL Server source without an audit path |
| `SQL_AUTH=windows is only supported on Windows; use SQL_AUTH=sql with SQL_USER and SQL_PASSWORD` | Windows auth elsewhere |
| `SQL_USER and SQL_PASSWORD are required when SQL_AUTH=sql` | incomplete SQL credentials |
| `SQL_AUTH must be windows or sql` | unknown auth mode |
| `SQL_PORT must be a port number` | port 0 or not a number |
| `SQL_TRUST_CERT must be true or false` | non-boolean trust setting |
| `instance id must not be empty` | blank `INSTANCE_ID` |
| `buffer max bytes must be greater than zero` / `buffer max size must be a positive integer` / `buffer max size is too large` | bad buffer cap |
| `poll seconds must be a positive integer` / `poll seconds must be greater than zero` | bad poll interval |
| `START_FROM must be now or beginning` | unknown start position |
| `unknown category <name>: use login, ddl, dml, permission, admin` | unknown category |
| `reading config file <path>` | explicit config file unreadable |

### Pipeline runtime errors

`runner::run` and `runner::collect` wrap their failures
(`agent/crates/agent-bin/src/runner.rs`):

| Message | Cause |
|---|---|
| `sqlserver source needs SQL connection settings and an audit path` | SQL Server source without connection settings or audit path |
| `sqlserver source needs SQL connection settings` | reporter inventory without a connection |
| `opening on-disk buffer` | `BUFFER_PATH` cannot be opened for the configured cap |
| `opening SQL Server source` | SQL Server source construction failed |
| `reading source` | the audit source failed while reading a batch |
| `committing source position` | the source cursor could not be advanced after a buffered batch |
| `appending to buffer` | the disk buffer rejected the batch |
| `signalling shutdown`, `report task`, `collect task` | shutdown or task-join failure |
| `buffer full; applying backpressure` (warning) | the buffer is full; the agent holds the batch and retries every 500 ms, dropping nothing |

### Service control errors in the agent

`agent-bin service` on Windows is the SCM entry point
(`agent/crates/agent-bin/src/service.rs:windows`):

- Outside the SCM: `` `service` is the Windows Service Control Manager entry point and
  cannot run from a console; run agent-bin without a subcommand to run in the foreground,
  or use `agent-bin install` ``.
- `registering the service control handler`, `reporting StartPending`, `locating the
  executable`, `opening the log file`, `invalid configuration`, `starting the async
  runtime`, `reporting Running`, `waiting for the Stop request`, `reporting StopPending`:
  returned error contexts.
- A failed service body is logged as `agent stopped with an error` with the full error chain
  and reported to the SCM as `ServiceSpecific(1)`; the process exits 1
  (`agent/crates/agent-bin/src/service.rs:windows::service_main`).

`agent-bin install`, `uninstall` and `status` add contexts such as `install needs --config
<path>`, `config file <path> not found`, `creating the service`, `starting the service`,
`stopping the service`, `deleting the service`, and on Unix `this command requires root
privileges: re-run it with sudo`
(`agent/crates/agent-bin/src/install.rs`, `agent/crates/agent-bin/src/platform_windows.rs`,
`agent/crates/agent-bin/src/platform_unix.rs`). Starting a service also fails if it does not
stay Running/active for 4 seconds:
`the service did not stay Running for 4 seconds after starting; see <log>` (Windows) or
``the service did not stay active for 4 seconds after starting; see `journalctl -u <unit>` `` (Linux).
The factory bundle scripts fail with
`service <name> stopped within N seconds of starting` (Windows) or
`<name> stopped within N seconds of starting` (Linux).

## Service control (controld)

`controld install-service`, `uninstall-service`, `service` and `status` report errors through
the `commandError` prefixes listed above and exit 1
(`control-plane/cmd/controld/main.go:commandError`).

Privilege errors:

| Message | Platform | Raised in |
|---|---|---|
| `this command requires administrator privileges: run this command from an elevated prompt (Run as administrator)` | Windows | `control-plane/internal/svc/platform_windows.go:requirePrivileges` |
| `this command requires root privileges: re-run it with sudo` | Unix | `control-plane/internal/svc/platform_unix.go:requirePrivileges` |

Service manager errors (Windows):

| Message | Raised in |
|---|---|
| `connect to service control manager: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `open service <name>: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `query service <name>: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `stop service <name>: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `delete service <name>: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `service <name> is still marked for deletion; close tools that hold it open (services.msc) and retry` | `control-plane/internal/svc/platform_windows.go` |
| `wait for service <name> removal: <err>` | `control-plane/internal/svc/platform_windows.go` |
| `service <name> did not reach <state> within <timeout>` | `control-plane/internal/svc/platform_windows.go` |
| `wait for service <name> state: <err>` | `control-plane/internal/svc/platform_windows.go` |

Service manager errors (Unix):

| Message | Raised in |
|---|---|
| `systemctl failed: <err>: <output>` / `systemctl failed: <err>` | `control-plane/internal/svc/platform_unix.go` |
| `unit <path> already exists with a different ExecStart "<cmd>"; refusing to modify it` | `control-plane/internal/svc/platform_unix.go` |
| `read systemd unit <path>: <err>`, `stat systemd unit <path>: <err>` | `control-plane/internal/svc/platform_unix.go` |

Install option validation (`control-plane/internal/svc/plan.go:validateInstallOptions`):

- `install directory must not be empty`
- `data directory must not be empty`
- `agent binary directory must not be empty`
- `grpc listen address %q must be host:port: %w`
- `grpc listen address %q must include a port between 1 and 65535`

Install readiness (`control-plane/internal/svc/commands.go:waitForServiceHTTP`): after
installing, the command probes `GET /api/session` until it answers HTTP 401, and fails with
`wait for service at <url>: <err>`, `service did not answer HTTP 401 at <url> within
<timeout>: <err>` or `service answered HTTP <code> at <url>, expected 401 within <timeout>`.
The install command prints `admin token file: <path>` but never the token
(`control-plane/internal/svc/commands.go:InstallService`).

`controld status` prints, per line: `Service <name>: unknown (<err>)`, `Service <name>: not
installed`, `Service <name>: <state>`, `HTTP <url>: up (HTTP <code>)`, `HTTP <url>:
unreachable (<err>)`, `HTTP <url>: down (HTTP <code>)` and `Admin token: <path>`; it exits 1
when neither the service is running nor the API is up
(`control-plane/internal/svc/commands.go:Status`, `control-plane/cmd/controld/main.go:main`).

Uninstall errors: `data directory must not be empty`, `refusing to remove unsafe data
directory "<path>"`, `remove data directory <path>: <err>`
(`control-plane/internal/svc/commands.go:UninstallService`).

## Desktop console (API client)

Transport failures of the desktop API client (`desktop/src/api.rs`) are classified as a
timeout or a connection failure and logged redacted (`logging::redact_path`,
`logging::redact`/`short_error`, 300-character limit):

| Surface | Spanish (default) | English (`SQLAUDIT_LANG=en`) |
|---|---|---|
| Timeout message | `El plano de control no respondió a tiempo en {base}` | `The control plane did not respond in time at {base}` |
| Timeout log line | `API {method} {path} -> tiempo de espera agotado: {error}` | `API {method} {path} -> timeout: {error}` |
| Connection failure message | `El plano de control no está accesible en {base} — en este host inicia el servicio: sc start SqlAuditPlatformControl` | `The control plane is not reachable at {base} — on this host start the service: sc start SqlAuditPlatformControl` |
| Connection failure log line | `API {method} {path} -> sin conexión: {error}` | `API {method} {path} -> offline: {error}` |

The timeout classification inspects the ureq transport error text and source chain for
timeout/deadline markers (including `TimedOut`/`WouldBlock`); `{error}` is the actual
redacted ureq error. A real connection failure keeps the unreachable message and the
`sc start` hint. HTTP 401 and other HTTP status errors keep their own messages and log
lines. Audit event list reads (flat, grouped and snapshot events) use a 20 s timeout
(`AUDIT_READ_TIMEOUT`); other desktop calls keep their existing timeouts.

If the log shows `API {method} {path} -> sin conexión: ... tls connection init failed:
received corrupt message of type InvalidContentType` while the service is running on
loopback, the desktop was using `https://127.0.0.1:8080` against the plain-HTTP service
installed on `http://127.0.0.1:8080` (the v0.1.70 default). Since v0.1.71 the desktop reads
the effective URL written by the platform installer to `%APPDATA%\SQL Audit Platform\api-base.txt`;
rerun the platform installer to write that file, or pass `--api http://127.0.0.1:8080` (or
set `SQLAUDIT_API`) explicitly.

### Remote server settings (`server.conf`)

Validation and persistence errors of the desktop server connection
(`desktop/src/api.rs:validate_api_base`, `save_server_settings`,
`probe_server_settings`, `resolve_token_for_connection`). URL and CA validation run before
anything is written; the URL/CA shown to the user are Spanish by default and English with
`SQLAUDIT_LANG=en`:

| Surface | Spanish (default) | English (`SQLAUDIT_LANG=en`) |
|---|---|---|
| Empty URL (`api.api_base_empty`) | `La URL del servidor no puede estar vacía` | `Server URL cannot be empty` |
| Invalid URL (`api.api_base_invalid`) | `URL del servidor no válida: {url} (usa http:// o https://)` | `Invalid server URL: {url} (use http:// or https://)` |
| Plaintext HTTP to remote host (`api.api_base_http_remote`) | `No se permite http:// sin cifrar para el host remoto {host}; usa https:// o una dirección local (127.0.0.1, ::1, localhost)` | `Plaintext http:// is not allowed for remote host {host}; use https:// or a loopback address (127.0.0.1, ::1, localhost)` |
| CA file load (`api.ca_file_load_failed`) | `no se pudo cargar el certificado CA {path}: {err}` | `could not load the CA certificate {path}: {err}` |
| CA config removal (`api.server_config_remove_ca_failed`) | `no se pudo eliminar el certificado CA importado {path}: {err}` | `could not remove imported CA certificate {path}: {err}` |
| `server.conf` write (`api.server_config_write_failed`) | `no se pudo escribir la configuración del servidor {path}: {err}` | `could not write server configuration {path}: {err}` |
| Config directory create (`api.server_config_create_dir_failed`) | `no se pudo crear la carpeta de configuración {path}: {err}` | `could not create configuration folder {path}: {err}` |
| Probe HTTP status (`api.probe_http_status`) | `el servidor {base} respondió HTTP {status} al probar la conexión` | `server {base} answered HTTP {status} while probing the connection` |

The token transport refusal is not localized (`desktop/src/api.rs:token_transport_check`):
`refusing to send the bearer token over plaintext http:// to non-loopback host {host}; use https:// or a loopback address (127.0.0.1, ::1, localhost) instead`. Plaintext loopback
with a token logs one warning per run:
`warning: sending the bearer token over plaintext http:// to a loopback host; use https:// when possible`.

## Platform setup (Windows installer)

The modular installer validates the role, client server URL and portal TLS configuration
before installing anything (`desktop/src/bin/platform_setup/plan.rs:InstallConfig::validate`).
Validation failures are returned to the wizard or, in `/quiet` mode, printed as
`sqlaudit-platform-setup: <message>` and written to the setup log; exit code 2 means the
arguments or configuration were rejected.

| Condition | Spanish (default) | English (`SQLAUDIT_LANG=en`) |
|---|---|---|
| Invalid role value | `rol inválido: {value} (use full, server o client)` | `invalid role: {value} (use full, server or client)` |
| Role change on an existing install | `No se puede cambiar el rol de esta instalación de {current} a {requested}; desinstale primero o use el mismo rol` | `Cannot change this installation from {current} to {requested}; uninstall first or keep the same role` |
| Missing client server URL | `La URL del servidor es obligatoria` | `Server URL is required` |
| Invalid client server URL | `La URL del servidor debe ser una URL http:// o https:// válida` | `Server URL must be a valid http:// or https:// URL` |
| Plaintext HTTP remote client/public URL | `HTTP sin cifrar solo se permite para servidores locales (loopback); use https:// para servidores remotos` | `Plain http is only allowed for loopback servers; use https:// for remote hosts` |
| Invalid `PUBLIC_URL` | `PUBLIC_URL debe ser una URL http:// o https:// válida` | `PUBLIC_URL must be a valid http:// or https:// URL` |
| `https` `PUBLIC_URL` without TLS pair (Local/Direct) | `PUBLIC_URL usa https; indique HTTP_TLS_CERT y HTTP_TLS_KEY` | `PUBLIC_URL uses https; provide HTTP_TLS_CERT and HTTP_TLS_KEY` |
| Non-loopback bind without `PUBLIC_URL` | `PUBLIC_URL es obligatoria cuando HTTP_ADDR enlaza una dirección no local` | `PUBLIC_URL is required when HTTP_ADDR binds a non-loopback address` |
| Non-loopback bind with non-`https` `PUBLIC_URL` | `PUBLIC_URL debe ser https cuando HTTP_ADDR enlaza una dirección no local` | `PUBLIC_URL must be https when HTTP_ADDR binds a non-loopback address` |
| Non-loopback bind without TLS | `HTTP_ADDR {addr} no es local; indique HTTP_TLS_CERT y HTTP_TLS_KEY o enlace 127.0.0.1` | `HTTP_ADDR {addr} is not loopback; provide HTTP_TLS_CERT and HTTP_TLS_KEY or bind 127.0.0.1` |
| Invalid entry in `HTTP_HOSTS` | `Host HTTP inválido: {value}` | `Invalid HTTP host: {value}` |
| Unreadable CA (`CA_CERT`/`CLIENT_CA_CERT`) | `No se puede leer el certificado CA: {path}` | `CA certificate is not readable: {path}` |
| Only one TLS file | `El certificado y la clave TLS HTTP deben indicarse juntos` | `HTTP TLS certificate and key must be provided together` |
| Unreadable TLS certificate/key | `No se puede leer el certificado TLS: {path}` / `No se puede leer la clave TLS: {path}` | `TLS certificate is not readable: {path}` / `TLS key is not readable: {path}` |
| Unsupported certificate bytes | `Certificado TLS no válido (use PEM o DER .cer/.crt): {path}` | `Invalid TLS certificate (use PEM or DER .cer/.crt): {path}` |
| Key not PEM | `La clave TLS debe estar en formato PEM: {path}` | `TLS key must be PEM: {path}` |
| Direct mode without TLS pair | `El modo Directo requiere HTTP_TLS_CERT y HTTP_TLS_KEY` | `Direct mode requires HTTP_TLS_CERT and HTTP_TLS_KEY` |
| Local mode with TLS paths | `El modo Solo local no usa HTTP_TLS_CERT ni HTTP_TLS_KEY; use Directo o IIS` | `Local-only mode does not use HTTP_TLS_CERT or HTTP_TLS_KEY; use Direct or IIS` |
| Invalid `PORTAL_MODE` | `modo de publicación inválido: {value} (use local, direct o iis)` | `invalid publication mode: {value} (use local, direct or iis)` |
| IIS missing `PUBLIC_URL` | `El modo IIS requiere PUBLIC_URL con https://` | `IIS mode requires PUBLIC_URL with https://` |
| IIS non-`https` `PUBLIC_URL` | `PUBLIC_URL debe ser una URL https:// en modo IIS` | `PUBLIC_URL must be an https:// URL in IIS mode` |
| Invalid IIS public host | `Host público no válido en PUBLIC_URL: {host}` | `Invalid public host in PUBLIC_URL: {host}` |
| IIS with `HTTP_TLS_CERT`/`HTTP_TLS_KEY` | `El modo IIS gestiona el certificado en IIS; no indique HTTP_TLS_CERT ni HTTP_TLS_KEY` | `IIS mode manages the certificate in IIS; do not set HTTP_TLS_CERT or HTTP_TLS_KEY` |
| IIS non-loopback `HTTP_ADDR` | `En modo IIS, HTTP_ADDR debe escuchar solo en loopback (por ejemplo 127.0.0.1:8080), no {addr}` | `In IIS mode, HTTP_ADDR must listen on loopback only (for example 127.0.0.1:8080), not {addr}` |
| Invalid IIS certificate thumbprint | `Huella de certificado IIS inválida (se esperan 40 o 64 hex): {value}` | `Invalid IIS certificate thumbprint (expected 40 or 64 hex): {value}` |
| Invalid IIS site name | `Nombre de sitio IIS inválido: {value}` | `Invalid IIS site name: {value}` |
| Managed certificate staging failure | `no se pudo escribir el certificado TLS administrado {path}: {error}` | `cannot write managed TLS certificate {path}: {error}` |
| Managed key staging failure | `no se pudo escribir la clave TLS administrada {path}: {error}` | `cannot write managed TLS key {path}: {error}` |
| Managed TLS rollback failure | `no se pudo restaurar un archivo TLS anterior: {error}` | `could not restore previous TLS file: {error}` |
| PKCS#12/PFX bundle | `Paquete PKCS#12 no soportado; exporte el certificado y la clave como PEM` | `PKCS#12 bundles are not supported; export the certificate and key as PEM` |
| Invalid time zone name | `Zona horaria IANA inválida: {value}` | `Invalid IANA time zone: {value}` |
| File picker failed to open | `No se pudo abrir el selector de archivos: {error}` | `Could not open the file picker: {error}` |
| File picker unavailable (non-Windows) | `El selector de archivos solo está disponible en Windows` | `File picker is only available on Windows` |

IIS mode preflight runs at install start before stopping services, copying files or changing
configuration; every preflight error below leaves the server unchanged and appends `No se
realizaron cambios.` / `No changes were made.` (the ownership/conflict messages include it
too). In `/quiet` mode configuration/argument validation exits with code 2 and prints
`sqlaudit-platform-setup: <message>` and writes the setup log; a preflight or provisioning
failure exits with code 1 and is also written to `%TEMP%\sqlaudit-platform-setup.log` and,
for `full`/`server`, `<DATA_DIR>\logs\platform-setup.log`.

| Condition (`iis.rs` / `platform_setup.iis.*`) | Spanish (default) | English (`SQLAUDIT_LANG=en`) |
|---|---|---|
| `appcmd.exe` missing or IIS config unreadable | `IIS no está disponible: no se pudo ejecutar appcmd.exe. Instale IIS (Características de Windows) y vuelva a intentarlo. No se realizaron cambios.` | `IIS is not available: appcmd.exe could not be run. Install IIS (Windows Features) and try again. No changes were made.` |
| W3SVC missing/not responding | `El servicio IIS (W3SVC) no está instalado o no responde. Habilite IIS y vuelva a intentarlo. No se realizaron cambios.` | `The IIS service (W3SVC) is not installed or not responding. Enable IIS and try again. No changes were made.` |
| URL Rewrite missing | `Falta el módulo URL Rewrite de IIS (RewriteModule o sección system.webServer/rewrite). Instálelo y vuelva a intentarlo. No se realizaron cambios.` | `IIS URL Rewrite is missing (RewriteModule module or system.webServer/rewrite section). Install it and try again. No changes were made.` |
| ARR missing | `Falta Application Request Routing (ARR) de IIS (ApplicationRequestRouting o sección system.webServer/proxy). Instálelo y vuelva a intentarlo. No se realizaron cambios.` | `IIS Application Request Routing (ARR) is missing (ApplicationRequestRouting module or system.webServer/proxy section). Install it and try again. No changes were made.` |
| Existing site not owned | `El sitio IIS {site} ya existe pero no pertenece a este instalador (falta la marca de propiedad). No se modificó; use otro IIS_SITE_NAME o elimínelo manualmente. No se realizaron cambios.` | `IIS site {site} already exists but is not owned by this installer (missing ownership marker). It was not modified; use another IIS_SITE_NAME or remove it manually. No changes were made.` |
| Existing app pool not owned | `El grupo de aplicaciones IIS {pool} ya existe y no pertenece a este instalador. No se realizaron cambios.` | `IIS application pool {pool} already exists and is not owned by this installer. No changes were made.` |
| No existing binding and no `IIS_CERT_THUMBPRINT` | `No hay un enlace HTTPS existente para {host}:{port} y no se indicó IIS_CERT_THUMBPRINT. Instale o seleccione un certificado en IIS (LocalMachine\My con clave privada) o indique su huella. No se realizaron cambios.` | `There is no existing HTTPS binding for {host}:{port} and IIS_CERT_THUMBPRINT was not set. Install or select a certificate in IIS (LocalMachine\My with private key) or provide its thumbprint. No changes were made.` |
| Existing binding certificate differs from thumbprint | `El enlace HTTPS existente para {host}:{port} usa el certificado {existing}, distinto de {requested}. Use la huella existente o cambie el enlace en IIS. No se realizaron cambios.` | `The existing HTTPS binding for {host}:{port} uses certificate {existing}, different from {requested}. Use the existing thumbprint or change the binding in IIS. No changes were made.` |
| PowerShell missing | `No se pudo ejecutar PowerShell para inspeccionar el certificado. No se realizaron cambios.` | `PowerShell could not be run to inspect the certificate. No changes were made.` |
| Certificate probe failed | `No se pudo consultar el certificado {thumbprint}: {error}. No se realizaron cambios.` | `Could not inspect certificate {thumbprint}: {error}. No changes were made.` |
| Certificate not found in `LocalMachine\My` | `El certificado {thumbprint} no existe en LocalMachine\My. No se realizaron cambios.` | `Certificate {thumbprint} does not exist in LocalMachine\My. No changes were made.` |
| Returned thumbprint mismatch | `El certificado devuelto no coincide con la huella solicitada {thumbprint}. No se realizaron cambios.` | `The returned certificate does not match the requested thumbprint {thumbprint}. No changes were made.` |
| Certificate without private key | `El certificado {thumbprint} no tiene clave privada en LocalMachine\My. No se realizaron cambios.` | `Certificate {thumbprint} has no private key in LocalMachine\My. No changes were made.` |
| Certificate expired | `El certificado {thumbprint} está vencido (venció {not_after}). No se realizaron cambios.` | `Certificate {thumbprint} is expired (expired {not_after}). No changes were made.` |
| Certificate not yet valid | `El certificado {thumbprint} aún no es válido (válido desde {not_before}). No se realizaron cambios.` | `Certificate {thumbprint} is not valid yet (valid from {not_before}). No changes were made.` |
| Invalid certificate dates | `El certificado {thumbprint} tiene fechas inválidas. No se realizaron cambios.` | `Certificate {thumbprint} has invalid validity dates. No changes were made.` |
| Missing `serverAuth` EKU | `El certificado {thumbprint} no permite autenticación de servidor (serverAuth). No se realizaron cambios.` | `Certificate {thumbprint} does not allow server authentication (serverAuth). No changes were made.` |
| SAN/CN host mismatch | `El certificado {thumbprint} no coincide con el host {host} (SAN/CN). No se realizaron cambios.` | `Certificate {thumbprint} does not match host {host} (SAN/CN). No changes were made.` |
| Provisioning step failed (runtime, rolls back created IIS objects and restores ARR) | `Error en el paso IIS {step}: {error}. Se revirtieron los cambios IIS creados en este intento.` | `IIS provisioning step {step} failed: {error}. IIS changes created in this attempt were rolled back.` |
| Rollback warning | `[WARN] no se pudo revertir el paso IIS {step}: {error}` | `[WARN] could not roll back IIS step {step}: {error}` |
| Install state write failure | `no se pudo escribir el estado de instalación {path}: {error}` | `could not write install state {path}: {error}` |
| Uninstall cleanup step warning | `[WARN] no se pudo ejecutar la limpieza IIS {step}: {error}` | `[WARN] IIS cleanup step {step} failed: {error}` |

Localized IIS `{step}` labels are `iniciar W3SVC`, `configurar ARR`, `grupo de aplicaciones
IIS`, `sitio IIS`, `certificado SSL de IIS`, `autenticación del sitio IIS`, `permisos
IIS_IUSRS`, `directorio web IIS`, `marca de propiedad IIS` and `web.config de proxy IIS`
(`start W3SVC`, `configure ARR`, `IIS application pool`, `IIS site`, `IIS SSL certificate
binding`, `IIS site authentication`, `IIS_IUSRS permissions`, `IIS web directory`, `IIS
ownership marker`, `IIS proxy web.config` in English).

The wizard selects the platform time zone from a dropdown (419 IANA zones plus **Mantener
la actual** / **Keep current**), so the invalid-name error only applies to `/quiet`
`PLATFORM_TIMEZONE` or non-wizard input. The wizard file fields open the Windows file picker
with **Examinar…** / **Browse…**; cancelling leaves the field unchanged and picker failures
show the messages above.

Non-fatal after-install steps are logged as warnings in the setup log and do not fail the
install: firewall rule creation (`[WARN] could not create firewall rule for TCP port {port}: {error}`),
missing admin token for the time-zone update (`[WARN] could not apply time zone: admin token missing at {path}`)
and time-zone update failure (`[WARN] could not apply time zone {timezone}: {error}`).

## Open questions

- Document owner: TBD (owner: SQL Audit Platform maintainers).
- Whether the HTTP API error envelope will gain a stable machine-readable code: TBD
  (owner: control-plane API maintainers). Today `writeError` sends only `error`; `writeCodedError` (directory test and group search) also sends `code`.
- Whether agent exit codes beyond success/failure are part of the supported contract: TBD
  (owner: agent maintainers). The code only distinguishes success, `--check` failure and a
  returned error.
- Ingest (gRPC) error statuses are not covered here: TBD (owner: control-plane ingest
  maintainers).
