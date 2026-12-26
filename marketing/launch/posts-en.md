# Ready-to-post copy — English

**Before posting**

- Publish only after v0.1.69 is live and the site + READMEs are merged.
- Replace nothing with invented numbers or customer names: there are none. Keep the
  factual scope (v1 targets SQL Server; self-hosted; Windows/Linux; MIT; optional
  directory-only MFA; SQLite file not encrypted as a whole; signed update check
  contacts GitHub Releases).
- Disclose that you are the author/maintainer. Follow each platform's rules.
- Canonical links:
  - Site: https://luisgarmendia.github.io/sql-audit/
  - Latest release: https://github.com/Luisgarmendia/sql-audit/releases/latest
  - README: https://github.com/Luisgarmendia/sql-audit/blob/main/README.md
  - Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md
  - Security: https://github.com/Luisgarmendia/sql-audit/blob/main/SECURITY.md
  - Screenshots: `docs/images/screenshots/` in the repo (or the site's gallery)

---

## Show HN

**Title**

> Show HN: SQL Audit – self-hosted SQL Server auditing (Rust + Go)

**Body**

Hi HN — I'm the maintainer of SQL Audit, a self-hosted platform for centralized
SQL Server auditing. I built it because I wanted the audit trail from several SQL
Server instances in one place I control, without shipping audit data to a hosted
service or adding an external database.

How it works:

- A small Rust agent runs on each database server. It reads SQL Server audit files
  (`.sqlaudit`) and sys catalogs read-only, keeps a cursor and a local disk buffer,
  and ships events over gRPC with mutual TLS. The control plane runs its own
  internal CA and issues/revokes one certificate per agent.
- A single Go daemon (`controld`) stores events in embedded SQLite
  (`modernc.org/sqlite`, cgo-free), serves the JSON API and an embedded Svelte 5
  web console, evaluates alarm rules and manages agent provisioning.
- There are three operator surfaces over the same API: the embedded web console, a
  native GPUI desktop console (installed on Windows), and a keyboard-only TUI
  panel for SSH/Server Core. An agent console manages the agent itself.

Things I found useful while building it:

- The audit log groups a query/batch into a parent row with expandable child
  statements, reconstructs long split statements into numbered parts, shows full
  SQL and can copy it; there is a flat view toggle if you prefer the old listing.
- Noise exclusions are glob rules pushed to the agent and applied in its SQL query,
  so excluded events stay in SQL Server's audit files but never reach the server.
- Alarms open incidents with acknowledgement, notes and related events; the
  recommended catalog is opt-in. Notifications go to SMTP, webhook, Slack or Teams
  channels with retries and a delivery history.
- Integrity seals hash closed UTC hours into a SHA-256 chain per instance;
  signed evidence ZIPs can be verified offline with `controld verify-evidence`.
  Encrypted scheduled backups use argon2id + AES-256-GCM and can be restored with
  `controld restore-backup`.

Scope and limits, honestly: v0.1.69 targets Microsoft SQL Server; the control
plane is a single-node Go daemon with embedded SQLite (no HA/cluster mode built
in); MFA is optional and applies to directory logins (the break-glass admin token
and API tokens don't use MFA); the SQLite database file is not encrypted as a
whole, though individual secrets are sealed with the master key; there is no
product telemetry, and the control plane checks GitHub Releases at startup and
hourly for the signed update descriptor. Projects are MIT-licensed, docs are in
English, and the console UI is available in Spanish and English.

I'd value feedback from people who run SQL Server audits in production: does the
audit-script/setup flow make sense, what audit categories or collection gaps
matter most to you, and what would you need before trusting it with compliance
evidence? Issues and docs feedback are welcome.

Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site: https://luisgarmendia.github.io/sql-audit/
Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md

---

## Reddit — r/SQLServer

**Title**

> I built a self-hosted SQL Server audit collector: Rust agent + Go control plane (MIT, v0.1.69)

**Body**

I'm the maintainer. I've been working on SQL Audit, a self-hosted, MIT-licensed
tool for centralizing SQL Server audit records across instances. It is early
(v0.1.69) and I'm looking for technical feedback from DBAs who actually live with
SQL Server Audit.

The DBA-relevant parts:

- The agent only reads: it collects from SQL Server audit files (`.sqlaudit`) and
  sys catalogs, keeps a cursor and local disk buffer, and reports to the control
  plane over mTLS gRPC (internal CA, one certificate per instance, revocation
  checked on RPCs and batches). The control plane never connects to SQL Server.
- The audit log groups a query/batch into one parent row with expandable child
  statements, collapses long statements split across audit rows into numbered
  parts with offsets, shows full SQL, and has a Copy SQL action and a flat view
  toggle. Grouped reads scan a bounded recent window and warn when capped.
- Noise exclusions are glob rules (principal, database, action, object,
  client_host, host_name, application) applied by the agent inside its query.
  Excluded events remain in the `.sqlaudit` files; changing a rule applies on the
  next config refresh without re-running any SQL Server script.
- Alarms/rules open incidents (ack, notes, related events, CSV), with an opt-in
  recommended catalog and maintenance windows that suppress notifications without
  stopping incident creation.
- Integrity: per-instance reconciliation, hourly SHA-256 chain seals, JSON seal
  export for off-site anchoring, signed evidence ZIPs for an incident/range, and
  offline verification with `controld verify-evidence`.
- Encrypted scheduled backups (`.sqlbackup`, argon2id + AES-256-GCM) with count
  retention and a restore command.

Current limits I'd rather state than hide: v1 targets SQL Server only; control
plane is a single Go daemon with embedded SQLite (no external DB, no HA); MFA is
optional and directory-login only (break-glass admin token/API tokens bypass it);
the SQLite file is not encrypted as a whole; no telemetry, though it checks GitHub
Releases hourly for the signed update descriptor. Windows installer + Linux
systemd tarballs; console UI Spanish/English, docs English.

What I'd especially like feedback on from this sub:

1. Does the generated audit setup/permission script match what you'd deploy?
2. Which audit categories or actions do you consider mandatory that might be
   missing?
3. How do you handle split statements / batch rows today — does the grouped view
   match your mental model?
4. What would make the evidence/seal workflow useful in an actual audit or
   compliance review?

I'm happy to answer implementation questions and will turn real gaps into issues.
Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site (with screenshots): https://luisgarmendia.github.io/sql-audit/
Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md

---

## Reddit — r/sysadmin

**Title**

> Self-hosted SQL Server auditing: Windows installer + Linux systemd, embedded SQLite, no cloud (MIT)

**Body**

I'm the maintainer of SQL Audit, a self-hosted tool for collecting SQL Server
audit events across database servers. It's MIT-licensed and currently at v0.1.69.

From an ops perspective:

- Windows: one host installer (`sqlaudit-platform-setup-0.1.69.exe`) installs
  `controld` as a service and includes the desktop console, `sqlaudit-tui`, the
  agent and the agent setup stub. Checksums and a manifest are published with it.
- Linux: static `controld` and agent tarballs; `controld install-service` and
  `agent-bin install` set up hardened systemd services with dedicated users.
- Control plane is a single Go daemon with embedded SQLite — no external database
  to run or patch. Agents talk gRPC over mTLS (internal CA, cert renewal and
  revocation); the HTTP API/web UI is loopback by default and a non-loopback bind
  requires TLS.
- Auth: AD/LDAP login with optional TOTP MFA, break-glass admin token, scoped API
  tokens with optional expiry/rotation/revocation, session list/revoke and an
  admin mutation audit trail.
- Backups: encrypted `.sqlbackup` (argon2id + AES-256-GCM streaming) on demand or
  scheduled daily/weekly with count retention; restore via `controld restore-backup`.
- No external DB or cloud dependency. No telemetry; the only built-in outbound
  check is the hourly signed update-descriptor fetch from GitHub Releases, plus
  SMTP/LDAP/webhooks/channels you configure.

Limits: v1 targets SQL Server; single-node control plane; MFA is optional and only
for directory logins; SQLite file is not encrypted as a whole (protect the data
directory); early-stage project.

I'd appreciate feedback from sysadmins on the service/installer/lifecycle side:
would you deploy this on an existing admin host, and what would you require for
backup/restore, logging and upgrades?

Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site: https://luisgarmendia.github.io/sql-audit/
Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md

---

## Reddit — r/selfhosted

**Title**

> SQL Audit: self-hosted SQL Server auditing with a Go control plane (embedded SQLite) and Rust agent (MIT)

**Body**

Hi r/selfhosted — I'm the maintainer of SQL Audit, a self-hosted, MIT-licensed
platform for centralized SQL Server auditing. It's at v0.1.69 and I'm looking for
feedback from people who self-host their infrastructure.

Why it might fit here:

- No hosted service and no external database: `controld` is a single Go binary
  with embedded SQLite that serves the API + Svelte web console; there is also a
  native desktop console and a keyboard-only TUI panel.
- Agents are small Rust binaries on the SQL Server hosts, talking gRPC over mTLS
  with certificates from the control plane's internal CA.
- Everything is on your hardware: AD/LDAP login (optional TOTP MFA), scoped API
  tokens, encrypted scheduled backups, alert channels (SMTP/webhook/Slack/Teams),
  signed evidence packages, integrity seals and a cold archive.
- Windows installer or Linux tarballs/systemd; there is no container image yet.
- No product telemetry. The control plane fetches the signed release descriptor
  from GitHub Releases at startup and hourly for update checks; otherwise outbound
  traffic is to the SMTP/LDAP/webhook endpoints you configure.

Limits up front: v1 targets SQL Server; single-node control plane with embedded
SQLite; MFA is optional and directory-only; the SQLite database file is not
encrypted as a whole (though secrets are sealed); project is early-stage.

Would this be useful in your lab/homelab? What would you expect from a
self-hosted security/audit tool (backup scripts, metrics, reverse-proxy setup,
LDAP notes)? Real feedback is more useful than upvotes.

Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site: https://luisgarmendia.github.io/sql-audit/
Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md

---

## LinkedIn — English

I've been building **SQL Audit**, a self-hosted, MIT-licensed platform for
centralized SQL Server auditing. It's now at v0.1.69.

The problem I wanted to solve: SQL Server audit trails live on each instance, and
pulling them into one place often means a hosted service or a stack of extra
infrastructure. SQL Audit runs on your hardware:

• Rust agent on each SQL Server host reads audit files (`.sqlaudit`) and reports
  over mTLS gRPC; the control plane never connects to SQL Server.
• One Go daemon with embedded SQLite serves the API, Svelte web console, alarm
  engine and internal CA — no external database.
• Grouped audit log (query/batch parent + expandable statements, full SQL,
  reconstructed split parts, copy, flat view), noise exclusions, alarms and
  incidents, notification channels, reports, timeline.
• Integrity seals, signed evidence ZIPs verified offline, encrypted scheduled
  backups with retention.
• AD/LDAP login with optional TOTP MFA, scoped API tokens, sessions and an admin
  audit trail.
• Windows installer, Linux systemd tarballs, native desktop console and TUI panel.

Current scope is Microsoft SQL Server; single-node control plane; MFA is optional
and directory-only; no telemetry (signed update check contacts GitHub Releases).

I'd value feedback from DBAs and SQL Server security/compliance folks: what would
you need to see before using something like this in an audit workflow?

Repo + docs: https://github.com/Luisgarmendia/sql-audit
Latest release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site + screenshots: https://luisgarmendia.github.io/sql-audit/

#SQLServer #DatabaseSecurity #Compliance #SelfHosted #OpenSource #Rust #Go

---

## X/Twitter — short thread

1/ I built SQL Audit: self-hosted, centralized SQL Server auditing. Rust agent,
Go control plane + embedded SQLite, web/desktop/TUI consoles. MIT, v0.1.69.
https://luisgarmendia.github.io/sql-audit/

2/ How: the agent reads SQL Server audit files (.sqlaudit) + sys catalogs
read-only, buffers on disk, ships over mTLS gRPC. The control plane runs its own
CA, one cert per agent, checks revocation. It never connects to SQL Server.

3/ Audit log: one query/batch parent row + expandable child statements. Split
long statements rebuild into numbered parts. Full SQL, Copy SQL, flat view. Noise
exclusions are agent-side glob rules; excluded events stay in SQL Server's audit
files.

4/ Alarms open incidents with notes, related events and CSV. Notifications go to
SMTP, webhook, Slack or Teams with retries + delivery history. Recommended
templates are opt-in; maintenance windows silence alerts without stopping
incidents.

5/ Integrity: hourly SHA-256 seals per instance, reconciliation,
offline-verifiable signed evidence ZIPs (`controld verify-evidence`), encrypted
scheduled backups + restore. AD/LDAP login, optional TOTP MFA, scoped API tokens,
sessions, admin audit trail.

6/ v1 targets SQL Server. Windows installer + Linux systemd tarballs. MIT.
Single-node control plane; MFA optional/directory-only; no telemetry (update check
fetches signed descriptor from GitHub Releases). Feedback from DBAs welcome!

Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site: https://luisgarmendia.github.io/sql-audit/

---

## Product Hunt

**Name:** SQL Audit

**Tagline (suggested):**
Self-hosted SQL Server auditing with signed evidence

Alternatives:
- Centralized SQL Server auditing, self-hosted
- SQL Server auditing you run yourself

**Description (short):**

Self-hosted, MIT-licensed SQL Server auditing: a Rust agent ships audit events over
mTLS gRPC to a Go control plane with embedded SQLite, web/desktop/TUI consoles,
alarms, integrity seals, signed evidence and encrypted backups. v1 targets SQL
Server; Windows and Linux.

**Gallery (upload in this order):**

1. `docs/images/screenshots/dashboard.png` — dashboard, attention band, integrity and delivery health
2. `docs/images/screenshots/alarms.png` — alarms, rules, maintenance windows, recommended catalog
3. `docs/images/screenshots/integrity.png` — reconciliation, integrity seals, export/verify actions
4. `docs/images/screenshots/agents.png` — agents view (empty state in the demo capture)
5. `site/assets/og-image.png` — 1280×640 social card (optional final slide)

Use the alt text in `screenshots.md`. Say in the gallery captions that the captures
are from a demo instance with no events yet, so the empty states are visible.

**First comment (maker comment):**

Hi Product Hunt — I'm the maintainer of SQL Audit. I built it to centralize SQL
Server audit events without a hosted service and without standing up an external
database.

What's in v0.1.69:

- Rust agent reading SQL Server audit files + sys catalogs, buffered on disk,
  reporting over mTLS gRPC; internal CA with per-agent certs and revocation.
- Go `controld` with embedded SQLite, embedded Svelte web console, native GPUI
  desktop console and a keyboard-only TUI panel.
- Grouped audit log (query/batch parent + child statements, full SQL, split-part
  reconstruction, Copy SQL, flat view), agent-side noise exclusions.
- Alarms/incidents, maintenance windows, recommended catalog, SMTP/webhook/Slack/
  Teams channels with retry + delivery history.
- Integrity seals + reconciliation, signed evidence ZIPs verified offline,
  encrypted scheduled backups with retention, AD/LDAP login + optional TOTP MFA,
  scoped API tokens, sessions and admin audit trail.

Honest limits: v1 targets Microsoft SQL Server; the control plane is a single-node
Go daemon with embedded SQLite; MFA is optional and directory-only; the SQLite file
is not encrypted as a whole; no product telemetry, though it checks GitHub Releases
hourly for the signed update descriptor. MIT-licensed; Windows installer and Linux
systemd tarballs.

I'd love feedback from DBAs and SQL Server security/compliance people: what would
make this useful in your audit workflow?

Repo: https://github.com/Luisgarmendia/sql-audit
Release: https://github.com/Luisgarmendia/sql-audit/releases/latest
Site: https://luisgarmendia.github.io/sql-audit/
Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md

---

## dev.to / Hashnode blog — draft and outline

**Title:** Centralized SQL Server auditing without the cloud: what I built and why

**Tags:** sqlserver, security, selfhosted, opensource (adjust per platform)

**Intro (draft):**

SQL Server has audit capabilities built in, but the audit trail lives per
instance. Once you have several servers, getting a single view usually means a
hosted service, a database stack, or custom scripts that are hard to maintain. I
wanted a third option: a self-hosted control plane that collects SQL Server audit
events centrally, keeps the data on infrastructure I control, and still gives
operators the details they need — including the full SQL behind a grouped event.

That's what I've been building with SQL Audit, an MIT-licensed project currently at
v0.1.69. This post explains the design, what works today, and where it is going.
It is intentionally specific about scope and limits.

**1. The problem**

- Audit files (`.sqlaudit`) are per instance; reviewing an incident across servers
  means jumping between servers or shipping files around.
- Audit rows represent audited actions, not always the query an operator thinks
  about: batches, split statements and repeated actions make the raw listing noisy.
- Compliance and security reviews ask for provenance: who changed what, when, and
  can you show the evidence was not altered?
- Hosted services are not always an option for regulated or air-gapped SQL Server
  environments.

**2. Design principles**

- **Agent collects, control plane decides.** The agent only reads SQL Server,
  buffers and reports. Correlation, rules, alarms, storage and UI live in the
  control plane.
- **mTLS by default.** Agent gRPC requires a client certificate issued by the
  control plane's internal CA; identity is the certificate, and revocation is
  checked on RPCs and batches.
- **One binary, no external database.** `controld` embeds SQLite (pure Go), the
  HTTP API, the Svelte SPA, the alarm engine and the CA.
- **Self-hosted, MIT.** Windows installer and Linux systemd tarballs; the console
  UI is Spanish/English and the technical docs are English.

**3. Architecture**

- Rust agent on each SQL Server host: reads audit files + sys catalogs, applies
  category and noise-exclusion filters inside its SQL query, keeps a cursor and a
  disk buffer, reports over mTLS gRPC, renews its certificate, sends heartbeats
  with audit health and inventory.
- Go control plane (`controld`): gRPC ingest, SQLite storage, HTTP JSON API,
  embedded web UI, alarm engine, agent factory/internal CA, signed archive key.
- Operator surfaces: web console (Svelte 5), native desktop console (Rust + GPUI),
  terminal TUI panel (`sqlaudit-tui`) and agent console (`sqlaudit-agent console`).
- Include the C4 container diagram from the repo/site
  (`docs/images/c4-containers.svg`) and link `docs/architecture/c4-containers.md`.

**4. What the audit log does**

- Grouped parent/child view: one query/batch parent + expandable statements,
  counts, chronological children.
- Split statements: SQL Server can split long SQL across audit rows; the detail
  reconstructs parts with offsets and warns about missing/incomplete parts; full SQL
  is shown by default with Copy SQL. A flat view toggle preserves the event-by-event
  listing and `GET /api/events` without `grouped=1` remains available.
- Bounded grouped reads: a recent-window scan with a visible `scan_capped` warning
  when the result is truncated.
- Noise exclusions: glob rules evaluated by the agent in its query; excluded events
  remain in the SQL Server audit files; no script re-run needed when rules change.

**5. Alarms, notifications and reports**

- Rules, threshold windows, incidents with acknowledgement/notes/related events,
  CSV export.
- Recommended catalog (opt-in), maintenance windows that suppress notifications
  without stopping incident creation.
- Channels: SMTP email, webhook, Slack, Teams; retries on transient failures and
  delivery history.
- Dashboard with attention band, reports (principal/instance/risk/trends, CSV/PDF,
  saved decisions, scheduled reports) and timeline by principal/client IP.

**6. Integrity and evidence**

- Reconciliation of delivered vs stored events per audit file.
- Integrity seals: closed UTC hours hashed into a SHA-256 chain per instance;
  verification detects changed/added/removed events and chain breaks; export JSON
  off-site to anchor seals.
- Signed evidence packages: incident or filtered range ZIP with `events.jsonl`,
  `manifest.json` and Ed25519 signature; verify offline with
  `controld verify-evidence evidence.zip --public-key archive-public.pem`.
- Cold archive with signed manifests, verified with `controld verify-archive`.

**7. Backups, access and operations**

- Encrypted `.sqlbackup` (argon2id + AES-256-GCM, streaming 1 MiB authenticated
  chunks) on demand or scheduled daily/weekly with count retention; restore with
  `controld restore-backup`.
- AD/LDAP login with optional TOTP MFA, break-glass admin token, scoped API tokens
  with expiry/rotation/revocation, session list/revoke, admin audit trail.
- Windows installer and Linux systemd deployment; docs cover local setup, deploy
  and rollback, reverse proxy/TLS, firewalling and runbooks.

**8. What v1 does not do (yet)**

- Targets Microsoft SQL Server only.
- Control plane is a single-node Go daemon with embedded SQLite (no HA/clustering
  built in); backups/restore are the recovery path.
- MFA is optional and applies to directory logins; the break-glass admin token and
  API tokens cannot use MFA by design.
- The SQLite database file is not encrypted as a whole; secrets are sealed with the
  master key, so protect the data directory with OS permissions.
- No product telemetry; the update check fetches the signed descriptor from GitHub
  Releases at startup and hourly.
- No container image yet; install is native Windows installer or Linux tarballs.

**9. Try it / feedback**

- Download: https://github.com/Luisgarmendia/sql-audit/releases/latest
- Site + screenshots: https://luisgarmendia.github.io/sql-audit/
- Docs: https://github.com/Luisgarmendia/sql-audit/blob/main/docs/README.md
- Security reports: https://github.com/Luisgarmendia/sql-audit/blob/main/SECURITY.md
- Ask: what audit categories, setup flow or evidence requirements would you need
  before using this in your environment? Open an issue or reply here.

**Closing (draft):**

SQL Audit is early, MIT-licensed, and built in the open. If you run SQL Server
audits and see a gap — in collection, the grouped view, alerts or evidence
verification — I'd like to hear about it. The release includes the Windows
installer and Linux tarballs, and the README covers local setup and the
architecture in more detail.
