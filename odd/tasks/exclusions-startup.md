# Exclusions applied from the first poll

The agent must never read SQL Server audit rows without the current exclusion
rules, so excluded events do not leak on every agent start. Writers read this
document until `## Log`; everything after it is history.

## Specs

S1. The SQL Server source never runs a poll with rules older than those the agent
last knew. At startup it waits for the first successful config fetch, bounded by
30 seconds; if the fetch has not succeeded by then, it uses the rules persisted on
disk; if there are none, it does not poll and keeps waiting for a successful
fetch. Waiting never advances the cursor, so no audit row is skipped.

S2. Every time the agent receives a rule set that differs from the last one, it
persists it atomically next to the buffer (temporary file, then rename), and it
loads that file at startup. A missing or corrupt file counts as no persisted rules
and is logged.

S3. The first poll after a start applies the rules: an event that matches a rule
is excluded from that poll. A test drives an agent start with rules that exclude
an event and asserts the event is not emitted, and fails on the current code.

S4. The log states which rule source the first poll used (fetched, persisted or
waiting), and `docs/` describes the startup behavior and the persisted file.

S5. A one-click exclusion (web and desktop) creates a rule that matches exactly
the clicked value and nothing else: `*`, `?` and `[` in the value are escaped as
`[*]`, `[?]` and `[[]`, the agent's literal tokens.

S6. The control plane's glob matching (preview counts, the "excluded" badge in
suggestions) interprets `[*]`, `[?]` and `[[]` exactly as the agent does, so the
preview never claims a value is excluded when the agent would not exclude it.

## Tasks

- T1 (S1-S4) writer, gate the first poll on known rules and persist them, commit: pending
- T2 (S5-S6) writer, exact one-click patterns and preview parity with the agent, commit: pending

## Log

L1 (user, verbatim): "tengo una duda la parte de exclucion veo que no es tan del todo bien, porque mira que yo tengo varias reglas pero siempre llegan a registro de auditoria"
L2 (user, verbatim): "pero esque las reglas se crean a un click no puedo fallar"
L3 (evidence): rules `database = EvoTempDb` and `principal = ZAMORANO\pserviciosevolution`
are enabled for all instances, yet events with both values arrived "hace 12 min",
matching the agent restart at 01:19 UTC after the 0.1.21 update. The agent log on
every start shows the poll before the rules: `sql poll: read=734 emitted=734
filtered=0` at 21:41:25.182, then `exclusions changed for the SQL poll; ...
rules=10 ignored=0` at 21:41:25.189. The first poll after each start runs with no
rules; during the 0.1.20 update loop the agent restarted every ~90 s, so almost
every event of that period leaked. The one-click round trip itself holds for the
six fields (explorer); separate small gaps (values containing `*`, `?`, `[`, and
preview bracket parity) are tracked apart.
