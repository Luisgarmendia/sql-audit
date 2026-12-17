# CA hardening (point 1)
Harden the internal CA that issues agent mTLS certificates: revocation, registry, renewal, master-key protection.
Source: read-only exploration 2026-12-17 (ranked gaps 1–9); user marked point 1 as "muy importante".

## Specs
- S1 User request (verbatim): "ok el punto 1 es muy importante" — point 1 included "Endurecer la CA y poner timeouts al HTTP".
- S2 Issued-certificate registry: every certificate the CA issues (agent client certs, server cert) is recorded with serial (hex), kind (client|server), identity (instance id or server SANs), not_before, not_after, issued_at, and revoked_at/revoked_reason (nullable).
- S3 Agent revocation/disable: an admin can revoke an instance's certificates (`POST /api/instances/{id}/revoke` `{"reason":"..."}` → 200 with the instance's cert list; admin-only per the route policy). From then on every gRPC call (Heartbeat, ReportEvents, FetchConfig) authenticated with a revoked serial fails with PermissionDenied before any write; the agent shows as "revocado" in the UI. A certificate whose serial is unknown to the registry (issued before this change) is accepted only if its identity has never been revoked (sticky: once an instance is revoked, unregistered certificates of that identity stay rejected even after a re-prepare) and is logged once as "unregistered certificate"; revocation also applies to an already-open ReportEvents stream (checked before each batch is stored); preparing a new bundle for a revoked instance issues a fresh certificate and clears the instance's revoked state (the old serials stay revoked). `GET /api/instances/{id}/certificates` lists the registry entries (admin-only).
- S4 Server certificate renewal: controld reissues its gRPC server certificate at startup and daily when it expires within 30 days, when its SANs no longer match the configured hosts, or when it was not issued by the current CA; records it in the registry, logs reason and not_after, and hot-reloads it for new connections (custom --tls-cert/--tls-key paths: warning only, operator restarts).
- S5 Agent certificate renewal and shorter lifetime (later task): leaf lifetime 90 days with renewal over the existing mTLS channel before expiry; agents keep working without reinstall.
- S6 Master key protection (later task): on Windows the master key file is protected with DPAPI (machine scope + entropy) so a copy of the data dir to another machine cannot decrypt the CA key; transparent migration of existing plain master.key; restore of an encrypted backup re-protects it.

## Tasks
- T1 S2,S3 controld: cert registry (migration), record on issue, revocation API, check in ingest identify(), instance status — route: Go writer, then independent verify (Risk item 2) — writer done (S2,S3 backend: migration 0009, ca.Recorder, identify() check, revoke/certificates API, instance/agent `revoked` fields; tests green), independent verify pending
- T2 S4 server cert auto-renewal — route: Go writer — writer done (ca.ServerCerts: reissue on <30 days / SAN mismatch / foreign CA, daily check, hot reload via GetCertificate; tests green), independent verify pending
- T3 S3 web + desktop: "Revocar" action on instance/agent with reason, "revocado" badge, certificate list — pending
- T4 S5 agent renewal + 90-day leaves — pending
- T5 S6 DPAPI master key — pending

## Log
- L1 "ok el punto 1 es muy importante, el 3 esta muy bien y deberia de ser capaz de poder tener inicio de serion SSO o enb su defecto AD como una segundo opcion  veo que es encesario tener una seccion de los log por agente, que yo pueda ver desde el panel o web los log del mismo agente para asi no tener que entrar a revisar solo que no sea una perdida de conexcion o algo por el estilo, y dime que funcionalidad principal no hace falta, a mira se me ocurrio una, por ejemplo yo deberia de poder ver a nivel bases de datos, hacer un seguimiento a una tabla especifica o hacer una clasificacion o algo por el estilo. aterrizemos la idea de eso de las tablas y vemos el flujo para que todo funcione"
- L3 Verify of 048efb2 (2026-12-17): issue-agent defaulted to a cwd DB (wrong registry); open streams not re-checked; legacy certs re-enabled after re-prepare — parent decision: sticky legacy revocation (safer, re-prepared agents use registered serials).
- L2 Exploration findings (2026-12-17): no revocation; 1-year leaves with no renewal; master.key beside ca.key.enc; server cert never renewed; serials not recorded; no agent-side SPKI pin (deferred); NameConstraints absent (low).
