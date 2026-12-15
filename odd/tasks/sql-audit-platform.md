# SQL Audit Platform — Architecture & Specification

Centralized SQL auditing platform: a lightweight agent on each database server collects
local audit events, ships them securely to a central platform, which stores them, exposes
global / per-instance / per-database views, and raises alarms on incident recurrence.

Stack: agent in **Rust**; the central platform is a **self-contained cross-platform desktop
app in Go** (Linux/Mac/Windows) that is both the control plane and the agent factory.
Target scale: **20–200 servers**. Multi-engine by design; **v1 ships SQL Server only** behind a
pluggable source abstraction.

---

## Specs

### Architecture decisions (ADRs — locked)
- **A1.** Agent/center split. The agent only collects, buffers and reports; it holds **no
  business logic**. All correlation, rules and alarms live in the central platform, so rules
  change without redeploying agents.
- **A2.** Language split: agent = Rust (minimal footprint, memory safety, static binary per
  OS), central platform = Go (mature SQL drivers, concurrency for ingestion, fast delivery),
  packaged as a **cross-platform desktop app** built with **Wails** (Go backend + web UI,
  single native installer per OS). The desktop app runs on Linux/macOS/Windows.
- **A3.** Transport: agent → platform over **gRPC with mutual TLS (mTLS)**. Each agent holds a
  client certificate; the platform authenticates every agent by certificate identity.
- **A4.** Storage: **embedded by default** via **`modernc.org/sqlite` (pure Go, cgo-free)** so
  the desktop app needs no external database and no C compiler, staying self-contained;
  time-ordered `audit_events` indexed by `instance_id` and `(category, action)`. **Optional
  external PostgreSQL** for larger deployments, selected in settings; same schema either way.
  **DuckDB** (cgo analytics) is a deferred optional add-on, not in the default build.
- **A5.** Multi-engine via a `Source` trait in the agent. Every engine normalizes into the
  **same canonical event model**; nothing downstream (store, rules, UI) knows the source
  engine. New engines are additive, never a rewrite.
- **A6.** Canonical event model is the central contract. It is defined once (proto + SQL
  schema) in Phase 0 and every other component depends on it.
- **A7.** The desktop app is the self-contained control plane: it embeds storage, ingest,
  rules engine, UI, the **agent factory**, and an **internal certificate authority (CA)**.
  No external service is required to run it. The control plane must run in **two modes**: as a
  desktop app, and as a **headless server daemon** installed from the terminal on a Linux
  server with no GUI (see S14 and Open decisions D1/D2). This requires the core logic to be
  GUI-independent; Wails is a front-end, not the core.
- **A8.** Transport is always encrypted with **mutual TLS**. Default is **mTLS over TCP**
  (gRPC / HTTP2), firewall-friendly on a single port — this is the v1 channel. **QUIC** is a
  deferred optional alternative for lossy/high-latency WAN links (still reliable), not in v1.
  Plain UDP / DTLS is **rejected** for audit
  data because it does not guarantee delivery and audit events must not be lost; the agent's
  on-disk buffer (S8) covers disconnection.
- **A9.** The internal CA mints one client certificate per agent and holds the root; the
  operator never handles certificates manually. Agent identity on the wire = its certificate.

### Functional requirements (quote the user's intent)
- **S1.** The system audits SQL instances with a **centralized audit system** — one place that
  holds the audit of every instance ("tener un sistema centralizado de auditoria").
- **S2.** An **agent on each server** manages auditing in a centralized way ("tener un agente
  en cada server que pueda gestionar de forma centralizada"). The agent reports to the center
  and receives its audit configuration remotely from the center (A1).
- **S3.** The platform provides a **global audit view** across all instances ("poder ver la
  auditoria global"). Query over all `audit_events`, filterable by time range and category.
- **S4.** The platform provides a **per-database audit view** ("la auditoria por base").
  Query `audit_events` filtered by `instance_id + database_name`. A **per-instance** view
  (`instance_id` only) is included as the natural middle level.
- **S5.** The operator can **configure alarms by incident recurrence** ("poder configurar
  alarmas segun recurrencia de insidentes"). An alarm rule is: **filter + group_by keys +
  threshold + time window + notify action**. When grouped matching events reach the threshold
  within the window, an incident opens and a notification fires. Example: `category=login AND
  action=LOGIN_FAILED`, grouped by `principal + instance`, **≥ 5 in 10 minutes** → alarm.
- **S6.** The operator has **complete control over audit management** ("control completo sobre
  todo en la gestion de las mismas"): see agent status (online/offline, version), push audit
  configuration to agents remotely, and manage alarm rules — all without redeploying agents.

### Desktop app, agent provisioning & transport
- **S10.** The platform is a **self-sufficient desktop app** installed like any normal
  application on **Linux, macOS and Windows** ("yo lo voy a instalar normal como cualquier app
  de escritorio ya sea en linux mac o windows"). It runs with no external services.
- **S11.** From the app the operator **adds a server** by entering its credentials and the
  information needed for communication, then triggers **"Preparar agente"**, which yields a
  ready-to-run, pre-configured agent ("al agregar el server agrego las credenciales, y demas
  informacion necesaria para la comunicacion y me diga preparar agente, ya eso me de el agente
  configurado y listo para la comunicacion"). The app does not recompile: it packages the
  embedded per-OS agent binary + generated config + minted certificate into a downloadable
  bundle that installs as a service. **Agent targets for v1: Windows (Windows Service) and
  Linux (systemd)**, matching the SQL Server hosts; the desktop control-plane app itself still
  runs on Linux/macOS/Windows.
- **S12.** Communication supports **encrypted connections** ("conexiones cifradas"). Default
  **mTLS over TCP (gRPC/HTTP2)**; **QUIC** optional for poor networks (A8). The user's raw
  options map as: HTTPS/TCPS → supported TLS-over-TCP; "UDPS"/DTLS → rejected for audit data,
  QUIC offered instead.
- **S13.** SQL credentials and CA keys are **stored encrypted at rest** (OS keychain or
  encrypted local vault), never in plaintext, and delivered to the agent only inside its
  protected config.
- **S14.** The control plane must be installable **headless on a Linux server, from the
  terminal, with no UI** ("si la app la quiero instalar en linux en un server sin ui debe de
  ser capaz de instalarse en la terminal"). In this mode it runs as a service/daemon, is
  managed via CLI, and exposes its UI as a **web UI reachable remotely**. Implication: the
  control-plane core (storage, ingest, rules, API, agent factory, CA) is GUI-independent and
  the GUI/web layer sits on top of it.

### Open decisions (to decide later — planted, not yet chosen)
- **D1** — Front-end strategy. **RESOLVED: Option A** — a **web UI served by the headless core**
  (single front-end for desktop and headless server; Wails becomes an optional later wrapper).
  Option B (separate Wails + web) discarded. (Was: Option A recommended vs Option B Wails+web.)
- **D2** — Linux terminal install/packaging for headless mode: `.deb` / `.rpm`, a tarball + an
  install script, or a container image, plus a **systemd** unit and a management CLI; exact
  form chosen when T16 is built.

### Scope for v1 (first delivery)
- **S7.** v1 audits **SQL Server only**. The agent reads SQL Server Audit (`.sqlaudit` files
  via `sys.fn_get_audit_file`, or Extended Events as the alternative source), starting with
  the event categories the user prioritized: **logins/access** (`login`, `permission`) and
  **schema changes** (`ddl`).
- **S8.** The agent buffers events locally and survives platform disconnection without losing
  events (bounded on-disk buffer; resume on reconnect).
- **S9.** Notifications in v1 target **email and generic webhook**; the channel is a field on
  the alarm rule so more channels are additive.

### Canonical event model (the contract — see docs/data-model)
Normalized `audit_event`: `id`, `occurred_at` (source time), `received_at` (ingest time),
`instance_id`, `database_name` (null = server level), `engine`, `category`
(`login|ddl|dml|permission|admin`), `action` (e.g. `LOGIN_FAILED`, `CREATE_TABLE`),
`principal`, `client_host`, `object_name`, `success`, `severity`, `session_id`,
`sequence_no` (ordering + dedup), `raw` (original engine payload as JSON).
Supporting entities: `instances`, `agents`, `alarm_rules`, `alarm_incidents`.

---

## Tasks

Phases are delivery milestones; each task routes to a bounded writer with tests + docs.

### Phase 0 — Contracts
- **T1** (S6, A6, A7, canonical model) — Repo layout: Cargo workspace for the agent, Go
  modules for the desktop app (Wails shell + control-plane packages), shared `proto/` for the
  gRPC contract. Route: writer. Commit: `chore:` — **done in `e07aae6`** (feat/foundation).
- **T2** (A6, S-model, A4) — Define the canonical event model as `proto/audit.proto` (events +
  config push) and the embedded-store schema/migrations for `instances, agents, audit_events,
  alarm_rules, alarm_incidents` (SQLite/DuckDB default, Postgres-compatible). Route: writer.
  Commit: `feat:` — **done**: proto `8729881`, embedded store `36ad79d` (feat/foundation).
- **T13** (S10, A2, A7) — Control-plane core + front-end shell. Build the GUI-independent core
  process; wrap it with the chosen front-end per D1 (web UI and/or Wails), cross-platform build
  targets, no external dependency to launch. Depends on D1. Route: writer. Commit: `feat:`
- **T14** (S11, S13, A9) — Agent factory + internal CA: register server (credentials stored
  encrypted at rest), mint per-agent mTLS certificate, package embedded agent binary + config
  + cert into a downloadable service bundle. Route: writer. Commit: `feat:`
- **T15** (S12, A8) — Transport layer: mTLS-over-TCP gRPC (v1 channel), certificate-based
  agent authentication. QUIC is deferred (Phase 4+). Route: writer. Commit: `feat:`
- **T16** (S14) — Headless server deployment: run the control-plane core as a daemon with no
  GUI, a management CLI, and **terminal install on Linux** (packaging per D2: `.deb`/`.rpm` or
  tarball + systemd). **Deferred** until D1 is decided. Route: writer. Commit: `feat:`

### Phase 1 — End-to-end minimum (SQL Server)
- **T3** (S2, S7, S8, A5) — Rust agent: `Source` trait + `SqlServerSource` reading SQL Server
  Audit for `login` + `ddl`, normalizing to the canonical event, with bounded on-disk buffer.
  Route: writer. Commit: `feat:`
- **T4** (S1, A3, A4) — Go ingest service: gRPC + mTLS endpoint receiving events, validating
  agent identity, persisting to PostgreSQL. Route: writer. Commit: `feat:`
- **T5** (S3, S4) — Go read API + minimal UI backend for global / per-instance / per-database
  views. Route: writer. Commit: `feat:`

### Phase 2 — Alarms
- **T6** (S5) — Rules engine: sliding-window evaluation of `alarm_rules` over `audit_events`,
  opening/updating `alarm_incidents` on threshold crossing. Route: writer. Commit: `feat:`
- **T7** (S9) — Notification dispatch (email + webhook) on incident open. Route: writer.
  Commit: `feat:`

### Phase 3 — Management
- **T8** (S6, S2) — Remote audit-config push to agents (what to audit per instance) + agent
  heartbeat/status. Route: writer. Commit: `feat:`
- **T9** (S3, S4, S6) — Polished operator UI: the three views, agent fleet status, alarm-rule
  CRUD. Route: writer. Commit: `feat:`

### Phase 4 — Multi-engine (additive)
- **T10** (A5) — `PostgresSource` (pgAudit). Route: writer. Commit: `feat:`
- **T11** (A5) — `MySqlSource` (audit plugin / binlog). Route: writer. Commit: `feat:`
- **T12** (A5) — `OracleSource` (Unified Auditing). Route: writer. Commit: `feat:`

---

## Log

- **L1** (original request, verbatim) — "estes es un proyecto en blanco el cual quiero crear
  un sistema, en RUST para que sea mas rapido y mejor o en GO ahi tu dime, pero quiero que el
  sistema pueda ver las auditorias de las instancias SQL tener un sistema centralizado de
  auditoria, y tener un control completo sobre todo en la gestion de las mismas, tener un
  agente en cada server que pueda gestionar de forma sentralizada, que pueda ver la audirotia
  global la auditoria por base y poder configurar alarmas segun recurencia de insidentes
  ayudame a centrar la idea"
- **L2** (decisions) — User chose: agent in Rust + center in Go; medium scale (20–200
  servers); multi-engine target (SQL Server, PostgreSQL, MySQL/MariaDB, Oracle); initial event
  focus on logins/access + DDL.
- **L3** (scoping) — Architect recommendation accepted: v1 ships SQL Server only behind a
  pluggable `Source` abstraction; other engines are additive (Phase 4). Writing this spec
  document before any code.
- **L4** (reshape) — User refined (verbatim intent): focus now on SQL Server; the system must
  be self-sufficient — installed like a normal desktop app on Linux/Mac/Windows — and must
  itself **create pre-configured agents** (add server + credentials + comms info → "preparar
  agente" → agent configured and ready); communication must use **encrypted connections**
  (asked about HTTPS / TCPS / UDPS). Decisions: center becomes a self-contained Go desktop app
  (A7); built-in agent factory + internal CA (A9, S11, S13); transport default mTLS/TCP with
  optional QUIC, UDP/DTLS rejected for audit data (A8, S12); storage embedded by default (A4).
  Added S10–S13 and T13–T15.
- **L5** (decisions locked) — Desktop framework: **Wails** (Go + web UI). Storage: **embedded
  SQLite (modernc.org/sqlite, pure Go) by default, optional external PostgreSQL**; DuckDB
  deferred. SQL Server hosts to audit: **Windows + Linux** (agent service bundles for both).
  Transport v1: **mTLS over TCP (gRPC/HTTP2)**; QUIC deferred.
- **L6** (toolchain) — Readiness check on the dev machine (Windows): Go 1.26, Node 24, git
  present. Installed: Wails CLI, buf + protoc-gen-go/-go-grpc (go/bin), rustup. Rust needs a
  Windows linker (no MSVC/mingw/clang found); user chose **MSVC Build Tools** (target
  x86_64-pc-windows-msvc) — installed and **verified** (a Rust binary compiles, links and runs
  from a plain shell; rustc auto-detects link.exe). Default build is cgo-free (pure-Go SQLite);
  the MSVC linker serves the Rust agent only. Toolchain is fully ready for Phase 0 and Phase 1.
- **L7** (headless requirement) — User (verbatim intent): wants to install the app on a Linux
  server **with no UI**, so it must be installable **from the terminal** — asked to leave it
  planted to decide the install later. Captured as **S14** (headless terminal install, daemon,
  web UI remote), **A7** amended (two modes, GUI-independent core), **T16** added (deferred),
  and **Open decisions D1** (front-end: web-UI-primary recommended vs Wails+web) and **D2**
  (Linux packaging: deb/rpm/tarball + systemd). Not decided yet, per user request.
- **L8** (maqueta committed) — Before coding, the system was "maquetado": single normativa
  `docs/engineering-standards.md` (10 sections), 4 project skills under `skills/`
  (conventions, go, rust-agent, proto — auto-registered as effective session skills), and the
  repo skeleton (T1): Rust Cargo workspace, Go control-plane module, `proto/` + buf, lint/format
  configs. Verified: `go build`, `go vet`, `cargo build`, `cargo fmt --check`, `cargo clippy
  -D warnings`, `buf lint` all pass (rustfmt+clippy components added to the minimal toolchain).
  Committed unsigned on feat/foundation: `05f34e2` (docs+normativa+skills), `e07aae6` (scaffold).
  Risk: none (scaffolding + docs, no behavior, data or contracts).
- **L9** (event backbone) — Headless `controld` daemon + ingest gRPC server committed on
  feat/foundation (`84f9326`): `ReportEvents`→store (idempotent, duplicates count as accepted),
  `FetchConfig` (login/permission/ddl defaults), `Heartbeat`→`UpsertAgent` (store addition,
  bootstraps instance). Pipeline agent→ingest→store verified via bufconn integration test.
  Transport is plaintext until T15; `agent_id = instance_id` until certificate identity (T15).
  Risk: low.
- **L10** (T14-A CA — reviewed & approved) — Internal CA committed `794d107`: ECDSA P-256 CA,
  AES-256-GCM encrypted key at rest, server/client cert issuance (identity in CN + URI SAN
  `sqlaudit://agent/<id>`), `controld issue-agent`, master-key via env or 0600 file. Independent
  verifier: no blockers (6 PASS, 15 tests). Native review `review-61b598cf83903fe3`: **approved**,
  authority burned. 7 non-blocking advisories tracked as CA-hardening follow-up:
  partial-write wedges startup, server cert never renewed/SAN drift, issue-agent on wrong
  data-dir silently makes a new CA, master.key regeneration footgun, WriteAgentFiles not
  retry-safe, cmd logic untested. Risk: item 2 (security).
- **L11** (T15 mTLS — wired) — mTLS enforced both sides, committed `3c78e91`: controld gRPC
  server `RequireAndVerifyClientCert` + CA pool + TLS 1.3 min; agent identity derived from the
  verified client cert (replaces agent_id=instance_id); claim≠cert-identity → PermissionDenied,
  nothing stored. Agent (tonic) connects with client cert/key + CA root, refuses non-https.
  mTLS is default; `--insecure` is a flag-only, off-by-default dev escape hatch (logs a warning;
  in-code AllowInsecure only for tests). Unit tests on both sides prove handshake accept/reject +
  identity; `controld` boots `mtls=true`. Cross-process live smoke blocked by the private-material
  guard (references client.key); behavior proven by tests. Follow-up: document `--insecure` as a
  dev-only exception in the normativa. Independent verifier: Go half green; Rust half proven by
  the cargo mTLS tests. Native review `review-ac8f66db219ab12a`: **approved**, authority burned;
  1 non-blocking advisory R3-001 (an event with empty/mismatched instance_id aborts the whole
  ReportEvents stream under mTLS instead of being counted rejected → possible agent retry-storm;
  needs an agent bug to trigger; no test) tracked as follow-up. Risk: item 2 (security).
- **L12** (read API + web UI — reviewed & approved) — Read API + embedded web UI committed
  `cf3903a` (amended from `d2e4bcd`): `/api/events` (filters instance/database/category/limit),
  `/api/instances`, `/api/databases`, `/api/agents`, `/api/overview`; vanilla HTML/CSS/JS UI
  (Global/Instances/Databases/Agents, filters, drill-down, 10s auto-refresh). Verified live in
  the browser with seeded data. Independent verifier: no blockers (SQLi/XSS/limit/static/
  lifecycle PASS). Native review `review-eaf53bbf2e66575c`: refuter found CRITICAL R1-001 (no
  Host validation + wildcard bind) → bounded correction applied (117 lines; loopback-only HTTP
  bind in config + Host-loopback check middleware in api, 403 otherwise) → validator passed →
  **approved**, authority burned. Advisory follow-ups: R2-001 (category allowlist duplicated in 4
  places), R2-002 (dead overview error check in app.js), R3-001 (stale async view race in
  app.js), R3-002 (EventStats total vs per-category not atomic). D1 resolved: Option A (web UI
  served by the headless core). Next: migrate the UI to Svelte 5 + Vite embedded via go:embed.
- **L13** (Svelte UI) — Migrated the web UI to **Svelte 5 + Vite** committed `420f9a3`: source in
  `web/`, build emitted to `control-plane/internal/api/static/` (still `//go:embed static`, one
  binary). Same views/behaviour (Global/Instances/Databases/Agents, filters, drill-down, 10s
  auto-refresh, dark theme, offline) plus stale-request guards, single error owner, one category
  constants module (addresses R2-001/R2-002/R3-001 for the UI). Makefile `web-install`/`web-build`;
  `build` now runs `web-build`. Verified live in browser (seed data, drill-down) and `go test ./...`.
  assess: risk medium, reviewDue false (under budget, no high-risk item).
- **L14** (console redesign directions) — The production Svelte console was rejected as "not
  modern, things thrown in just to have them"; three self-contained HTML redesign artboards
  were written to `design/audit-console/` with a `design.json` manifest, as alternatives for
  the user to pick from: `01-quiet-ledger.html` (Quiet ledger — light editorial ledger, inline
  row expansion), `02-signal.html` (Signal — dark observability, category ribbon, histogram
  time-brush, inspector, fleet strip), `03-deck.html` (Deck — keyboard-first dense terminal,
  j/k selection, ⌘K palette, status line). All are redesign directions offered to the user
  (alternatives); no direction has been chosen or implemented in production yet.
