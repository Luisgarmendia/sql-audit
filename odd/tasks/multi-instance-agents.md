# Several SQL Server instances on one host
Allow auditing several SQL Server instances (default + named, e.g. HOST\INST1, HOST\INST2) on the same machine with one agent service per instance, without one install replacing another.

## Specs
- S1 User question (verbatim): "al listar las base de darls me salen agrupadas por su servidor o instancia, y un motor tiene n insgancias es una instalación independiente o el mismo agente deberia de poder verlo ?" Decision: "Un servicio por instancia (recomendado)".
- S2 Each agent install is per platform instance: Windows service name `SqlAuditAgent$<suffix>` and Linux unit `sqlaudit-agent@<suffix>` (or `sqlaudit-agent-<suffix>`), install dir `…\SQL Audit Platform\agent\<suffix>`, its own agent.conf, buffer/cursor/data files and client certificate. The suffix is derived safely from the instance id (filesystem/service-name-safe, bounded length). The first/default install keeps working: an existing `SqlAuditAgent` service is upgraded in place (not deleted) when it belongs to the same instance id; installing a different instance never stops or deletes another instance's service.
- S3 Installers (factory-generated Windows and Linux install scripts, desktop agent setup `desktop/src/bin/setup`) and the self-update path use the per-instance service name and directory; uninstall removes only that instance's service and files.
- S4 Named instance connection: agent.conf supports connecting to a named instance (host\instance or explicit port); the console instance form documents both.
- S5 Docs: operations guide explains one service per instance, how to list them (`sc query type= service | findstr SqlAuditAgent`), and upgrade behaviour.

## Tasks
- M1 S2,S3,S4,S5 factory install scripts + agent bundle paths + desktop setup + self-update — pending

## Log
- L1 (S1 question verbatim above)
- L2 Investigation: one agent process = one INSTANCE_ID and one SQL host; Windows installer uses fixed service name SqlAuditAgent and deletes an existing service before reinstalling (control-plane/internal/factory/prepare.go:507-522); systemd SERVICE_NAME=sqlaudit-agent (prepare.go:423,440); desktop setup default single install dir (desktop/src/bin/setup/core.rs:15-17); one client cert per instance id (prepare.go:86,117).
- L3 Verifier M1: S2 UNMET — blockers: (1) legacy migration deletes the old service (sc.exe delete / systemctl rm / remove_existing_service) and removes its binary/certs BEFORE moving state and creating the new service; a mid-way failure leaves no agent and orphaned buffer/cursor/certs, and a re-run cannot recover (detection needs the legacy service). Required order: stop legacy (no delete) → copy state + stage new files → create+start new → only then delete legacy service/dir; restart legacy on any failure; detect leftover legacy dir by agent.conf even without service. (2) PowerShell/sh Move-Item -Force / mv overwrite the new instance data when both exist (Rust skips; match it). Should-fix: sh INSTANCE_ID extractor fails on BOM and CRLF; PowerShell -eq is case-insensitive (use -ceq); find_legacy misses custom AgentBinaryName / missing INSTANCE_ID (leave legacy running → document or detect by conf); uninstall scripts ignore a same-instance legacy service. S4 console instance-form docs not implemented (move to E4 UI). platform_unix.rs not compiled (no linux target installed).
