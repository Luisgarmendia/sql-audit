# Table tracking and classification
Follow specific tables per database, see who touched them and how, and classify tables/columns.
Read-only towards SQL Server: the platform generates scripts, a DBA applies them.

## Specs
- S1 User request (verbatim): "yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- S2 Decision (user, 2026-12-16): who applies table-level audit → "Script para el DBA (recomendado)": the platform never modifies SQL Server; it detects whether the spec was applied.
- S3 Decision (user, 2026-12-16): classification source → "Ambas (recomendado)": read SQL Server native classification (sys.sensitivity_classifications, 2019+) and allow platform labels on top.
- S4 Flow shown to the user (sequence "table-tracking-flow"): agent inventories tables/columns/classifications read-only → controld stores inventory → user picks a table in Bases de datos → "Seguir" with actions SELECT/INSERT/UPDATE/DELETE and a label → controld generates DATABASE AUDIT SPECIFICATION script → DBA runs it → agent reads fn_get_audit_file as today (object_name, statement, principal) → controld shows coverage (pending until events arrive) → table view: who, when, what, statements, trend; alarm rules per table.

## Tasks
- T1 S4 proto + agent: inventory message (tables, columns, native classification) — route: writer (proto + agent) — commit: pending
- T2 S4 controld: inventory storage, followed tables, labels API, script generator — pending
- T3 S2,S4 coverage detection (followed table without events/spec) — pending
- T4 S4 web + desktop: Bases de datos → tables, follow, table view, labels — pending
- T5 S3 classification UI (native + own labels), filter events by label — pending

## Log
- L1 "ok el punto 1 es muy importante, el 3 esta muy bien y deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion  veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo, y dime que funcionalidad principal no hace falta, a mira se me ocurrio una, por ejemplo yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- L2 Decisions S2, S3 answered via questionnaire.
