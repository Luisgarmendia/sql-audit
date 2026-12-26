---
title: Alarms — flows
owner: TBD
sources:
  - control-plane/internal/rules/engine.go
  - control-plane/internal/rules/notify.go
  - control-plane/internal/store/alarms.go
  - control-plane/internal/store/alarm_filter.go
  - control-plane/internal/api/alarms.go
verified: 1769dc3
status: current
---

# Flows

## Periodic evaluation

`controld` starts one engine goroutine (`control-plane/cmd/controld/main.go:295-305`)
and calls `Run` with `--rules-interval` (`CONTROLD_RULES_INTERVAL`, default
`30s`, `control-plane/internal/config/config.go:52`).

```mermaid
sequenceDiagram
    autonumber
    participant M as controld main
    participant E as Engine
    participant S as Store
    participant N as Notifier
    M->>E: Run(ctx, RulesInterval)
    E->>E: time.NewTicker(interval)
    loop every tick until ctx is cancelled
        E->>E: Evaluate(ctx, Clock())
        E->>S: ListRules()
        S-->>E: rules, oldest first
        loop each rule with Enabled
            E->>S: CountGroupsFrom(rule, now-window, now, 1)
            S-->>E: groups of events not covered by resolved incidents, count >= 1
            E->>S: ListIncidents(rule, open, acknowledged)
            S-->>E: active incidents
            loop each breaching group (count >= threshold)
                alt an active incident exists
                    E->>S: UpdateIncident(id, count, lastEventAt)
                    E->>S: CoverIncident(rule, id, group, window)
                else no active incident
                    E->>S: OpenIncident(rule, group, count, now, lastEventAt)
                    E->>S: CoverIncident(rule, id, group, window)
                    opt notification not silenced
                        E->>N: Notify(Notification)
                        N-->>E: nil or error
                    end
                end
            end
            loop each active incident
                opt group not breaching and now-lastEventAt at least window
                    E->>S: ResolveIncidentBy(id, "sistema", now)
                    E->>S: MarkIncidentCleared(id, now)
                end
            end
            E->>S: ListLatestResolvedIncidents(rule, limit)
            loop each resolved latest incident with no uncovered event and not cleared
                E->>S: MarkIncidentCleared(id, now)
            end
        end
        E->>E: errors.Join of per-rule errors
        E->>E: on error, log "rules evaluation failed"
    end
    E-->>M: ctx.Err() after cancellation
```

- Disabled rules are skipped (`engine.go:40`); one rule's error does not stop
  the others, errors are joined per rule (`rule <id>: ...`) and logged by
  `Run` (`engine.go:130`).
- `Run` rejects a non-positive interval with
  `run rules engine: interval must be positive, got <d>`; configuration
  validation already rejects it (`control-plane/internal/config/config.go:190`).
- Cancellation returns `ctx.Err()` and is not logged as a failure.
- Each `Evaluate` tick advances the persisted coverage watermark and cleans
  covered events with `PruneCoveredEvents` in at most ten 100-row steps
  (`pruneStep`, `pruneBudget` = 1000), saving `rules.coverage_prune_cursor`
  after each moved batch. Cleanup uses the watermark as its effective now; a
  rule clamps to the watermark only when a backward clock step could expose
  already-pruned coverage (`evaluationTime`, see
  [Data](data.md#alarm_incident_events)).

## Incident open and close

```mermaid
sequenceDiagram
    autonumber
    actor O as Operator
    participant UI as Web UI
    participant API as HTTP API
    participant E as Engine
    participant S as Store
    participant N as Notifier
    E->>S: OpenIncident(ruleID, groupKey, count, now, lastEventAt)
    alt no active incident for rule and group
        S-->>E: Incident with status open
        alt SilenceMinutes above 0 and a notification within the silence
            E->>E: log "notification suppressed", no notification
        else not silenced
            E->>N: Notify(Notification)
            alt delivered
                N-->>E: nil
                E->>S: MarkIncidentNotified(incidentID, now)
            else failed or no notifier for the channel
                N-->>E: error
                E->>E: log "notify failed" or "no notifier for channel"
            end
        end
    else active incident exists
        S-->>E: ErrIncidentActive
        E->>E: join rule error, no notification
    end
    Note over E,S: later ticks refresh event_count and last_event_at
    opt group not breaching and now-lastEventAt at least window
        E->>S: ResolveIncident(incidentID, now)
    end
    O->>UI: acknowledge or resolve
    UI->>API: POST /api/incidents/id/ack or /resolve
    API->>S: GetIncident(id)
    alt unknown incident
        API-->>UI: 404 "incident not found"
    else status resolved
        API-->>UI: 409 "incident already resolved"
    else resolve on open or acknowledged
        API->>S: ResolveIncidentBy(id, actor, now)
        API-->>UI: 200 incident, status resolved
    else ack on open
        API->>S: AckIncidentBy(id, actor, now)
        API-->>UI: 200 incident, status ack
    else ack on acknowledged
        API-->>UI: 200 unchanged incident
    end
```

- Opening is guarded twice: the engine skips a group that already has an
  active incident in its map, and the `INSERT ... WHERE NOT EXISTS` in
  `OpenIncident` rejects a second active incident for the same rule and group
  with `ErrIncidentActive` (`alarms.go:554-567`). The engine treats that error
  as a rule evaluation error and logs it.
- A suppressed or failed notification leaves `notified_at` NULL. Notification
  is only attempted when an incident is opened, so an active incident whose
  delivery failed is not retried on later ticks; the update branch continues
  before the notify step (`engine.go:69-91`).
- Resolution by the engine needs both: the group is no longer above the
  threshold, and `now - last_event_at` is at least the window
  (`engine.go`). It also records `cleared_at`, since a full quiet window means
  the condition cleared.
- Every incident (of every rule, with or without a condition) covers the
  events it was evaluated over through `CoverIncident`; `CountGroupsFrom` and
  the incident detail/breakdown leave out events covered by resolved incidents
  (and each incident leaves out events covered by its other incidents). A
  resolved incident never counts its covered events again, including after a
  restart or a wider window.
- A resolved incident is never continued or escalated, so a new incident opens
  only when uncovered events (including late-delivered ones) reach the
  threshold on their own. `cleared_at` is still recorded the first time an
  evaluation finds no uncovered matching event after resolution
  (`ListLatestResolvedIncidents` is bounded by `latestIncidentScan`), but it no
  longer decides whether a new incident may open.
- Acknowledged incidents remain active: they are refreshed like open ones and
  never reopened as new incidents.

## SMTP notification

The `email` channel is served by `EmailNotifier`, which reads the live
`*rules.SMTPSettings` on every send (`NewLiveEmailNotifier`,
`control-plane/internal/rules/notify.go`).

```mermaid
sequenceDiagram
    autonumber
    participant E as Engine
    participant N as EmailNotifier
    participant L as SMTPSettings
    participant SM as SMTP server
    E->>N: Notify(ctx, Notification)
    N->>L: Get()
    L-->>N: SMTPConfig
    alt Host empty
        N-->>E: error "smtp host is not configured"
    else Host set
        N->>N: parseEmailTargets(rule.NotifyTarget)
        alt target empty or invalid
            N-->>E: error "email notify_target must list at least one address" or "invalid email address ..."
        else recipients valid
            N->>N: sendMail with 10s timeout, port 587 by default, from = From or User
            alt TLS mode tls
                N->>SM: TLS dial, TLS 1.2 minimum
            else starttls or none
                N->>SM: TCP dial
            end
            alt dial fails
                N-->>E: SMTPFailure "connection failed" or "TLS handshake failed"
            else connected
                opt TLS mode starttls
                    N->>SM: STARTTLS
                    alt STARTTLS unsupported or handshake fails
                        N-->>E: SMTPFailure "TLS handshake failed"
                    end
                end
                opt User set
                    N->>SM: AUTH PLAIN
                    alt authentication fails
                        N-->>E: SMTPFailure "authentication failed"
                    end
                end
                N->>SM: MAIL FROM
                N->>SM: RCPT TO for each recipient
                alt sender or recipient rejected
                    N-->>E: SMTPFailure "sender or recipient rejected"
                end
                N->>SM: DATA message
                N->>SM: QUIT
                N-->>E: nil
            end
        end
    end
    alt Notify returned nil
        E->>E: caller marks the incident notified
    else error
        E->>E: log "notify failed", notified_at stays NULL
    end
```

Delivery differences by channel (`control-plane/internal/rules/notify.go`):

| Channel | Attempts | Timeout | Retried on |
|---|---|---|---|
| `log` | 1 | none | never fails |
| `webhook` | up to 3 | 5s for the whole chain | network errors and 5xx, backoff 300ms then 1s; 4xx is final |
| `slack` | 1 | 5s | not retried |
| `email` | 1 | 10s | not retried |

Email details:

- The subject is `[SQL Audit] <rule>: <group> (<n> events)`; rule and group are
  sanitized to one line (`notificationSubject`, `sanitizeLine`).
- The sender is `From`, falling back to `User`; the default TLS mode is
  `starttls` and the default port is `587` (`sendMail`).
- `SMTPFailure.Category` is a short safe classification
  (`connection failed`, `TLS handshake failed`, `authentication failed`,
  `sender or recipient rejected`); its `Error()` text may contain server
  replies and is only logged.
- An admin can send a test mail from the UI: `POST /api/settings/smtp/test`
  calls `SendTestEmailLang` with the request language (Spanish by default;
  English `Test email` when negotiated via `Accept-Language`/`SQLAUDIT_LANG`)
  and answers `502` with
  `SMTP test failed: <category>` on failure
  (`handleSMTPTest`, `control-plane/internal/api/settings.go`).

## Alarm filter application

`alarmFilterConditions` compiles the stored filter to SQL and is shared by
`CountGroups` (evaluation threshold) and `PreviewAlarmRule` (preview)
(`control-plane/internal/store/alarm_filter.go:515`).

```mermaid
sequenceDiagram
    autonumber
    actor U as Admin
    participant API as HTTP API
    participant E as Engine
    participant S as Store
    participant F as AlarmFilter
    participant DB as audit_events
    U->>API: POST /api/alarm-rules with filter
    API->>S: CreateRule(rule)
    S->>F: validateRule then validateAlarmFilter
    alt invalid filter
        F-->>S: ErrInvalidAlarmRule wrapped with the offending key
        S-->>API: "create alarm rule: invalid alarm rule: ..."
        API-->>U: 400 with the message
    else valid
        S->>DB: INSERT alarm_rules with filter and group_by JSON
        S-->>API: rule with generated id
        API-->>U: 201 alarmRuleResponse
    end
    Note over S,DB: later, engine evaluation or preview
    S->>F: alarmFilterConditions(filter)
    F->>F: decode plain string, operator object or operator array
    F-->>S: SQL conditions and args
    S->>DB: SELECT group columns, COUNT(*), MAX(occurred_at) ... HAVING COUNT(*) >= threshold
    DB-->>S: groups
    S-->>E: []GroupCount
    S-->>API: AlarmPreview
```

Filter decoding examples (`AlarmFilter`, `parseAlarmText`):

- `{"category":"dml"}` is the legacy form: exact `category = 'dml'`.
- `{"category":{"eq":"DML"}}` is the operator form: folded, case-insensitive.
- `{"principal":{"contains":"admin"}}` becomes a folded `LIKE '%admin%'`.
- `{"principal":[{"ne":"sa"},{"not_contains":"svc"}]}` is AND-combined and each
  negation requires the field to be present.
- An empty filter matches every event; unknown keys are recorded and reported
  as `filter key "<key>": unknown key`.

The filter shape, operator list and limits are in [Data](data.md#alarm-filter).
Group keys are rendered as an ordered JSON object by `GroupKey`
(`control-plane/internal/store/alarms.go`), so `group_by` order is part of the key.
