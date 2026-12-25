# Inventory tracking: grouped view, agent-only follow, stored procedures

Table tracking now follows the table through the general SQL Server audit
(the agent filters) instead of per-database audit specifications, the
Bases de datos view is grouped by instance, and stored procedures can be
followed to watch their executions.

## Specs

- S1 User request (verbatim): "Hay que analizar el seguimiento de tablas que en este momento son son específicaciones de la base de datos, y si le doy seguir a una talaba que me muestre sus altes insert, select o deletes o demas alter o drop ontruncate lo que sea de esa tabla pero que salga de la auditoria general no de cada base"
- S2 User request (verbatim): "Ok mira mejoremos la vista donde estan las base de datos ahorita salen todas y deben de salir agrupadas por instancia, al explandir la instancias mostrarme las bases y al entrar a la base. Y tambies poder seguir los SP o STORE PORCEDURE las ejecuciones mas que todo."
- S3 User rule (verbatim): "Siempre busca la documentación oficial para que no tengamos problemas"
- S4 Follow a table is only a bookmark in the platform (no DATABASE AUDIT SPECIFICATION script, no `sqlaudit_tables`, no per-table setup). Its events come from the general server audit: every stored event of that instance and database whose object is `schema.table` (any action: SELECT, INSERT, UPDATE, DELETE, ALTER_TABLE, DROP_TABLE, CREATE_TABLE and others). Without `dml` category the view shows DML only if the instance audits it (a notice names the missing category: dml or ddl).
- S5 Follow a stored procedure is a bookmark of kind `procedure` (`schema.name`, validated identifiers, no inventory requirement); its panel shows the executions (EXECUTE) and any other stored event whose object is that procedure; the same notice rule for the `dml` category applies.
- S6 Followed objects replace the action checkboxes: `actions` is accepted for compatibility but no longer required nor controls what SQL Server audits; the summary counts by action as today.
- S7 Bases de datos (web and desktop) lists instances grouped; expanding an instance shows its databases; entering a database shows its tables and a section for followed procedures plus a "Seguir procedimiento…" form. Search keeps working across groups.
- S8 Remove the followed-tables script endpoint, the UI script button and the factory `table_script.go`; the health followed-coverage reason no longer depends on per-database platform specifications (coverage comes from stored events as today).
- S9 Live check on SQL Server 2022 (official Microsoft docs consulted, cited in docs/features): TRUNCATE TABLE, ALTER/DROP TABLE, index/statistics DDL and procedure EXECUTE through the general audit produce events with the expected object and action; state observed object/action limits in the docs and UI.

- S10 API contract (v0.1.47): followed objects keep the `followed_tables` store; migration 0037 adds `object_type` TEXT NOT NULL DEFAULT 'table' (table | procedure). Every followed row (POST response, GET /api/followed-tables, `followed` inside GET /api/inventories/tables) gains `object_type`. POST /api/followed-tables body: instance_id, database_name, schema_name, table_name (object name), label?, object_type?; `actions` accepted but ignored (not required); for object_type=table the table must exist in inventory (404 `table not found in inventory` as today); for procedure only valid identifiers are required (no inventory requirement). DELETE unchanged. GET /api/followed-tables/summary unchanged; by_action shows EXECUTE etc. Coverage: any stored event of that instance, database and object (`object_name` = schema.name, case-insensitive) with occurred_at >= created_at => `covered`; procedures mainly show EXECUTE. GET /api/followed-tables/script removed (route gone, 404; no factory table_script.go). Health followed_coverage (health/drift.go, api/overview.go) no longer requires a platform database audit spec: covered when the followed object is covered per stored events; keep field names. Web/desktop: no action checkboxes, follow calls send no actions, script button/download removed; following works for tables and procedures; UI says events come from the general audit (dml category for DML/EXECUTE, ddl for DDL) and shows a notice when the instance lacks dml/ddl in its categories config.

## Tasks

- T1 Probe SQL Server 2022 live: general audit groups ddl+dml; capture action, category, object_name, statement for TRUNCATE, ALTER TABLE, DROP TABLE, CREATE INDEX, ALTER INDEX, sp EXECUTE; report values. Route: live-check worker.
- T2 control-plane: migration object_type on followed tables (table default, procedure), API accept/filter kind, handleFollowedTablesScript removal, factory table_script removal, coverage summary by object for both kinds, health followed-coverage rework, docs, tests. Route: Go writer.
- T3 web: Bases de datos grouped by instance (expand → databases → enter database), follow table without script/actions, follow procedure form, procedure panel with executions, notices, i18n, docs, tests. Route: web writer (after T2 contract).
- T4 desktop: same as T3 in desktop/src. Route: desktop writer.
- T5 Independent verifier on the full branch.
- T6 Notes, CI with ci-completo, merge, tag v0.1.47.

## Log

- L1 "Hay que analizar el seguimiento de tablas que en este momento son son específicaciones de la base de datos, y si le doy seguir a una talaba que me muestre sus altes insert, select o deletes o demas alter o drop ontruncate lo que sea de esa tabla pero que salga de la auditoria general no de cada base"
- L2 "Ok mira mejoremos la vista donde estan las base de datos ahorita salen todas y deben de salir agrupadas por instancia, al explandir la instancias mostrarme las bases y al entrar a la base. Y tambies poder seguir los SP o STORE PORCEDURE las ejecuciones mas que todo."
- L3 "Siempre busca la documentación oficial para que no tengamos problemas"
- L4 Official docs (learn.microsoft.com, SQL Server Audit Action Groups and Actions): SCHEMA_OBJECT_ACCESS_GROUP = object permission used in the schema; SCHEMA_OBJECT_CHANGE_GROUP = CREATE/ALTER/DROP on schema objects; SELECT/UPDATE/INSERT/DELETE/EXECUTE are database-level actions; server audit specification records schema access in any database, database audit specification only its own database and allows detailed filtering (e.g. SELECT on Customers); TRUNCATE is not listed as an audit action.
- L5 Design: design/inventory-tracking-v2/ (artboard 01-grouped-tree.html: instancias agrupadas → bases → base abierta con tablas seguidas, procedimientos seguidos con ejecuciones y formulario "Seguir un procedimiento"); other artboards none.
- L6 Design aligned with the existing console shell (52 px icon rail + topbar with breadcrumb, same color tokens and table/button components from design/system.md); only the grouped tree, agent-only follow and followed procedures are new.
- L7 Artboard corrected after opening the real Bases de datos page: keeps the current table/toolbar/columns, groups rows by instance (group header row), expands a database row with tables and followed procedures; data uses the real 9 rows.
