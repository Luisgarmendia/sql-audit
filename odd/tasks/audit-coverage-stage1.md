# SQL Server audit coverage — stage 1
Close the main audit gaps on the SQL Server side: generate the missing audit action groups, capture principal/target attribution columns, and fix silent statement truncation.

## Specs
- S1 User request (verbatim): "ok analicemos con lo que tenemos ahorita a nivel de SQL que podemos mejorar" then "ok hagamos la etapa 1".
- S2 Factory groups (control-plane/internal/factory prepare.go categoryGroups + scripts): add to the generated server audit specification —
  admin: AUDIT_CHANGE_GROUP, TRACE_CHANGE_GROUP, DBCC_GROUP, SERVER_OBJECT_CHANGE_GROUP, USER_DEFINED_AUDIT_GROUP;
  permission: SERVER_PRINCIPAL_CHANGE_GROUP, DATABASE_PRINCIPAL_CHANGE_GROUP, SERVER_OBJECT_OWNERSHIP_CHANGE_GROUP, DATABASE_OWNERSHIP_CHANGE_GROUP, DATABASE_OBJECT_OWNERSHIP_CHANGE_GROUP, SCHEMA_OBJECT_OWNERSHIP_CHANGE_GROUP, SERVER_PRINCIPAL_IMPERSONATION_GROUP, DATABASE_PRINCIPAL_IMPERSONATION_GROUP;
  ddl: SENSITIVITY_CLASSIFICATION_CHANGE_GROUP (SQL Server 2019+ only: the script must add it conditionally on the server version so older servers do not fail).
  The generated script stays re-runnable on a server that already has the previous spec (spec altered/recreated safely, audit kept), and verify reports the new groups.
- S3 Agent attribution columns: read from sys.fn_get_audit_file and keep in the event `raw` JSON (no proto/contract change): session_server_principal_name, server_principal_sid (hex), database_principal_name, target_server_principal_name, target_database_principal_name, permission_bitmask (hex), is_column_permission, transaction_id, affected_rows, response_rows, duration_milliseconds, host_name. Columns that do not exist on older SQL Server versions must not break the query (detect available columns once per connection or per version).
- S4 Statement truncation: read statement and additional_information without the nvarchar(4000) cast (nvarchar(max)), then apply the existing 4096-byte cap in normalize so the `[truncated]` marker appears whenever text was cut.
- S5 Category mapping: every action_id the S2 groups emit maps to the intended category in agent sqlserver_map.rs (admin/permission/ddl as in S2), so the agent's SQL category filter includes them; unknown IDs keep the current admin catch-all.
- S6 Event detail (web and desktop): when present in raw, show labeled fields "Sesión como" (session_server_principal_name), "Usuario de BD" (database_principal_name), "Destinatario" (target_server_principal_name / target_database_principal_name), "Filas afectadas", "Duración (ms)", "Host" (host_name), "Transacción".
- S7 Docs: the operator must regenerate and run the server-spec script on each SQL Server to get S2; document this in the release/operations docs and the factory feature docs.

## Tasks
- T1 S2,S7 control plane factory groups + version-gated sensitivity group + verify + docs — done (this commit; T-SQL not executed against a server)
- T2 S3,S4,S5 agent columns, truncation, mapping — done (this commit)
- T3 S6 web + desktop event detail fields — done (this commit)

## Log
- L1 "ok analicemos con lo que tenemos ahorita a nivel de SQL que podemos mejorar" / "ok hagamos la etapa 1"
- L2 Evidence (explorer, spot-checked): agent SELECT casts statement/additional_information to nvarchar(4000) (agent/crates/agent-core/src/sqlserver.rs:40-41) before the 4096-byte truncate, so the marker never appears; categoryGroups in control-plane/internal/factory/prepare.go lacks audit/trace change, DBCC, server object, principal change, ownership, impersonation, user-defined and sensitivity groups; server audit uses ON_FAILURE = CONTINUE (scripts.go:283). Stage 1 = items 1–3 of the analysis.
- L3 T2 note: CR/AL/DR are shared across object classes, so server object and principal creates/alters/drops stay in ddl (class-based mapping deferred). T3 web shows both targets in one row joined by ", "; desktop joins with " · ".
