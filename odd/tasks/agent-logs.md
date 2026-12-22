# Agent logs in the console
See each agent's own log from web and desktop without logging into the server.

## Specs
- S1 User request (verbatim): "veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo"
- S2 Proposed design: agent ships its own log lines (level, time, target, message; secrets redacted) to controld over the existing mTLS channel; lines written while disconnected are buffered locally (bounded) and uploaded on reconnect; controld keeps a bounded per-agent ring (by count and age); web and desktop get a "Logs" view per agent with level filter and live tail; connection loss is still shown by heartbeat status.

## Tasks
- T1 S2 proto + agent: log shipping with bounded buffer — writer-done
- T2 S2 controld: per-agent log storage + API — writer-done
- T3 S1 web + desktop: agent Logs view — pending

## Log
- L1 "ok el punto 1 es muy importante, el 3 esta muy bien y deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion  veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo, y dime que funcionalidad principal no hace falta, a mira se me ocurrio una, por ejemplo yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- L2 Contract decision (logs backend slice): client-streaming `ReportLogs(stream ReportLogsBatch) returns (ReportLogsSummary)`; `AgentLogEntry{timestamp_unix_ms, level, target, message}`; defaults 5,000 entries / 2 MiB in memory, 2 MiB spool, 30-day / 200,000-row-per-instance retention, API limit 100 (max 500) with `before` = item id cursor.
