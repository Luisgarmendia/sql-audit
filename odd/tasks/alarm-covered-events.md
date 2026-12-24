# Alarm incidents cover their events for every rule
Every alarm rule, not only those with a condition, must cover the events its incidents were evaluated over so resolved incidents never count again.
Base: released v0.1.45 (9dd41dc); builds on `odd/tasks/alert-catalog.md` and replaces the sticky resolution of `odd/tasks/incident-reopen.md` for every rule.

## Specs
- S1 User request (verbatim): "mira hay que agregar para esta verion algo muy importante, los eventos que entran a esa regla y cuando se resuelva no se vuelva a evaluar. esque ahotita si resuelvo una y llega 1 mas no entra como un nuevo lote sino que toma los mimos eventos ya verificados".
- S2 Every incident of every rule covers the events it was evaluated over in `alarm_incident_events`, including rules without a condition (`brute`, `spray`, `drop`, custom rules...). Once the incident is resolved, manually or by the engine, those events never count again: not toward `threshold`, not in `event_count`, notifications, breakdown or the related events of a later incident, after a restart or after widening the rule window either.
- S3 A new incident opens only when uncovered events reach the rule threshold on their own (a new batch of at least `threshold` events), including late-delivered events whose occurrence time is older than the covered ones. `ContinueIncident` and the 24 h `sigue ocurriendo` escalation are removed for every rule: a resolved incident is never refreshed, never sends a notification and never escalates; `silence_minutes` still applies to new incidents as configured.
- S4 Acknowledged incidents stay active as today: they are refreshed while their group breaches and are never reopened as new incidents.
- S5 Storage and pruning: every rule limits `window_seconds` to at most 604800 (7 days), so covered rows are kept while an event could still fall in any window and are pruned once the event is gone or older than the widest window (7 days, or the stored window of a legacy rule wider than it) and no other incident of the group spans it; cleanup stays bounded to 100 rows per evaluation. Deleting a rule deletes its covered rows as today.
- S6 Upgrade: resolved incidents created before this change have no covered rows. Their events that are still inside a window may count once and open one more incident, which then covers them; there is no backfill because the events an old incident was actually evaluated over cannot be reconstructed safely from the current rule (rules can be edited and conditions depend on history). Documented as an upgrade note.
- S7 UI (web and desktop incident screens): no "sigue ocurriendo" / "desde el cierre" / "since resolution" texts remain. The incident shows its own evaluated events and, while acknowledged, the count since acknowledgement; a later incident is how the console shows new events after a resolution.
- S8 Tests: replace the engine tests that assert the old sticky resolution with the new behaviour (threshold 3 opened with 3 events, resolved, 1 new event opens nothing and notifies nothing; 3 new events open a new incident with `event_count` 3 whose related events are only the new ones; a late event older than the covered ones still counts; cleared mark semantics; escalation never fires for a rule without a condition; incident detail/breakdown totals agree); existing conditional-rule tests stay unchanged; docs updated.

## Tasks
- T1 S2,S3,S4 store coverage for every rule, wider-window validation and per-rule pruning cutoff - pending
- T2 S2,S3,S4 rules engine covers every rule and removes continuation/escalation - pending
- T3 S7 web and desktop remove resolution-since counters - pending
- T4 S5,S6,S8 docs, upgrade note and tests with RED then GREEN - pending

## Log
- L1 (S1 verbatim)
