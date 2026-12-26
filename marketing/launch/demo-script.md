# Demo script — 60–90 s screen recording / GIF

A short, honest product walkthrough for the README, site, posts and Product Hunt
gallery. Target length: **75–90 seconds** (a 60-second cut is noted below).
Record **1440×900** at 30 fps. Show one console consistently (native desktop
console recommended; the web console has the same views if you prefer browser
capture).

## 1. What to prepare (before recording)

### Demo environment and data

- Use a **disposable demo control plane** (its own `--data-dir` / demo host), never
  a production installation or a copy of production data. Keep real company names,
  server names, IPs, domains, SQL logins, e-mail addresses, ticket numbers and SQL
  text literals out of the capture.
- Use synthetic names. The existing captures use `SQL-DEV-01` / `SQL-DEV-02` and
  `Administrator`; keep consistent naming (`SQL-LAB-01`, synthetic logins like
  `demo_app`, `demo_dba`, synthetic databases like `DemoDB`).
- **Populated audit log (recommended):** run a lab SQL Server instance with a
  synthetic database/users and an audit specification, install the agent and
  generate a small set of representative events:
  - a couple of failed logins and one successful login;
  - one `CREATE TABLE` / `ALTER TABLE` and one `GRANT` / `DENY` (DDL and permission);
  - a short multi-statement batch (to show a **Consulta/lote** parent with child
    statements);
  - if practical, a long statement that SQL Server splits across audit rows (to
    show numbered parts and offsets).
- **`benchseed` note:** `control-plane/cmd/benchseed` is a development benchmark
  tool, not a demo seeder. It creates a temporary SQLite database in the system
  temp directory, seeds synthetic events (`-n`, `-days`, `-runs`), prints query
  timings and deletes the temp directory on exit. It does **not** populate the
  `controld` database served by the console, and its instance ids are synthetic
  (`inst-1`/`inst-2`). Do not point it at production; for the video, prefer real
  synthetic lab events or the existing demo data. If a scene needs populated
  screens, record it from the disposable lab environment where those events exist.
- **Alarms/incidents:** activate one recommended rule or create a demo rule and
  generate enough events to open an incident before recording, or capture the
  rules + recommended catalog + maintenance-window area if no incident is open.
  Never fake an incident in post-production without labeling it.
- **Integrity seals:** seal closed UTC hours from the demo instance (in the
  Integridad view with **Sellar ahora**, or with `POST /api/integrity/seal` for a
  past closed range) so the seals table is not empty; then run **Verificar**.
  If the demo hour has not closed yet, record the view showing 0 seals and say so,
  or pre-seal a previous closed hour from earlier demo events.
- **Settings:** configure demo values only (synthetic directory host/domain, dummy
  SMTP host, no real webhooks). Leave SMTP/LDAP passwords and webhook URLs masked
  or blurred. Do not create real API tokens on camera; list only pre-created
  synthetic token names.

### Screen hygiene (no secrets, no real names)

- Close terminals, password managers, chat apps, e-mail, browser tabs and OBS
  dock windows before recording. Turn on Do Not Disturb / Focus Assist and disable
  desktop notifications.
- Never show: `admin.token`, `master.key`, backup passphrases, SMTP/LDAP
  passwords, webhook/Slack/Teams URLs, TOTP secrets or recovery codes, real SQL
  passwords, connection strings, real customer names/hosts, or production SQL
  statement text.
- In **Ajustes › Acceso y seguridad** show MFA status and enrolled/not-enrolled
  state without revealing secrets; show only token names and scopes, never a secret
  (secrets are only returned once at creation and are masked/irrelevant here).
- In **Copias de seguridad** do not type a passphrase on camera; show the schedule,
  destination path (use a demo path), retention count and the backup controls.
  If a passphrase field is visible, keep it empty/masked.
- Use a neutral desktop background, hide taskbar icons of unrelated apps, hide
  bookmarks bar, set display scaling to **100%** and a **1440×900** capture
  region. Keep the mouse cursor visible; move slowly and pause briefly on each
  state you want viewers to read.

### Capture setup

- **Canvas:** 1440×900, 30 fps, 16:10. Record in OBS Studio (Display or Window
  Capture), trim dead air, export H.264 MP4; make a GIF from the same cut.
- Avoid fast scrolling and rapid cursor travel; captions must be readable in a
  GIF at 12–15 fps. Keep essential content away from the very bottom edge.
- Record 2–3 takes; pick one where every caption lands on the right screen.
- Do not add fake counters, fake customer names or synthetic UI overlays. If you
  annotate with callouts, keep them truthful and outside the app chrome.

## 2. Shot-by-shot (75–90 s core)

Times are targets; a **60-second cut** can drop the second half of shot 5 and
shorten shot 1.

| # | Time | Screen / actions | On-screen caption (ES) | On-screen caption (EN) |
|---|---|---|---|---|
| 1 | 0:00–0:08 | Start on **Panel** (global, 24 h). Move slowly across the attention band (`Requiere atención`), integrity/delivery/baseline cards, failed-login and fleet widgets. | **Panel operativo**: atención, integridad, entregas y flota en una sola vista. | **Operational dashboard**: attention, integrity, deliveries and fleet in one view. |
| 2 | 0:08–0:32 | Open **Registro de auditoría**. Show grouped mode hint (`agrupado por consulta/lote`) and a **Consulta/lote base** parent row with child statements. Expand the children; open the event detail; show full SQL; click **Copiar SQL** (briefly show the copied confirmation/button, avoid clipboard content); show numbered parts/offsets if the demo has a split statement; toggle **Vista plana** to show one event per row, then back. | **Registro agrupado**: consulta/lote padre + sentencias hijas, SQL completo, partes reconstruidas, **Copiar SQL** y **Vista plana**. | **Grouped audit log**: query/batch parent + child statements, full SQL, reconstructed parts, **Copy SQL** and **Flat view**. |
| 3 | 0:32–0:48 | Open **Alarmas**. Show the incidents area (or its empty state if none), the configured rule row, **Ventanas de mantenimiento** and the **Recomendadas** catalog. If an incident exists, open its detail briefly and show related events/notes and **Evidencia firmada**; otherwise highlight one recommended template. | **Alarmas e incidentes**: reglas, catálogo recomendado, ventanas de mantenimiento y evidencia del incidente. | **Alarms and incidents**: rules, recommended catalog, maintenance windows and incident evidence. |
| 4 | 0:48–1:06 | Open **Integridad**. Select the demo instance. Show **Reconciliación**, **Sellos de integridad**, the seal count and the actions **Sellar ahora**, **Exportar JSON**, **Verificar**. Click **Verificar** and let the valid result appear. Mention that seals are exported off-site and evidence ZIPs verify offline with `controld verify-evidence`. | **Integridad y evidencia**: reconciliación, sellos SHA-256 por hora, verificación y exportación para anclar fuera del servidor. | **Integrity and evidence**: reconciliation, hourly SHA-256 seals, verification and export for off-site anchoring. |
| 5 | 1:06–1:24 | Open **Ajustes**. Under **Acceso y seguridad** show **MFA**, **Tokens API**, **Sesiones** and **Auditoría administrativa** (statuses/list names only, no secrets). Then open **Copias de seguridad**: show **Copias programadas** (schedule/destination/retention count) and **Copia manual**; do not type or reveal a passphrase. | **Acceso y copias**: MFA TOTP, tokens con alcance, sesiones y auditoría administrativa; copias programadas cifradas con retención y copia manual. | **Access and backups**: TOTP MFA, scoped tokens, sessions and admin audit trail; encrypted scheduled backups with retention and manual backup. |
| 6 | 1:24–1:30 | End card over the app or logo: `SQL Audit` + logo, MIT, release URL, site URL, "Feedback welcome". | **SQL Audit** · Autoalojado · MIT · github.com/Luisgarmendia/sql-audit/releases/latest | **SQL Audit** · Self-hosted · MIT · github.com/Luisgarmendia/sql-audit/releases/latest |

### Adapting if the demo state is sparse

- If the lab has no split statement, keep the grouped parent/children + full SQL +
  Copy SQL + Vista plana beats; skip the parts close-up and do not claim split
  reconstruction is shown.
- If no incident is open, show rules + maintenance windows + recommended catalog
  and move on. Do not fabricate an incident.
- If seals are empty, either pre-seal a closed demo hour or caption the view as
  the setup state and still show **Sellar ahora** / **Verificar**.

## 3. Alt text and captions

**GIF/MP4 alt text (EN):**
"Screen recording of the SQL Audit console: dashboard, grouped audit log with
parent and child statements, full SQL and Copy SQL, flat view, alarms and
recommended catalog, integrity seals and verification, then Settings with MFA,
API tokens, sessions, admin audit trail and encrypted backups."

**GIF/MP4 alt text (ES):**
"Grabación de pantalla de la consola de SQL Audit: panel, registro de auditoría
agrupado con sentencia padre e hijas, SQL completo y Copiar SQL, vista plana,
alarmas y catálogo recomendado, sellos de integridad y verificación, y Ajustes
con MFA, tokens de API, sesiones, auditoría administrativa y copias cifradas."

**Suggested short captions for social posts:**

- EN: "75-second tour: grouped SQL Server audit log, alarms, integrity seals and encrypted backups — self-hosted and MIT."
- ES: "Recorrido de 75 segundos: registro de auditoría agrupado de SQL Server, alarmas, sellos de integridad y copias cifradas — autoalojado y MIT."

**Per-shot alt text (if you publish stills separately):**

1. Dashboard: "SQL Audit dashboard with the attention band, integrity and delivery cards, failed-login and fleet panels."
2. Audit log: "Grouped audit log with a query/batch parent row, expanded child statements, full SQL detail and flat view toggle."
3. Alarms: "Alarms view with incident list, configured rules, maintenance windows and recommended alarm templates."
4. Integrity: "Integrity view with reconciliation, integrity seals and Seal now, Export JSON and Verify actions."
5. Settings: "Settings access and security sections for MFA, API tokens, sessions and admin audit trail, plus scheduled backup settings."

(For the four still screenshots used in the README and site, use the exact
captions/alt text in `screenshots.md`.)

## 4. Tool tips (optional)

### OBS Studio

- Settings → Video: Base and Output canvas **1440×900**, FPS **30**.
- Add a Display Capture or Window Capture, crop/scale to fit the canvas; hide the
  preview or move OBS to a second display so it is not captured.
- Output: recording format MP4, encoder hardware or x264, quality high enough that
  SQL text stays readable.
- In Settings → Audio, disable desktop audio unless you plan narrated voiceover.

### PowerShell (clean capture folder and check still sizes)

Run from a scratch folder outside the repository (for example
`$env:TEMP\sqlaudit-demo-captures`), not inside the worktree:

```powershell
New-Item -ItemType Directory -Force "$env:TEMP\sqlaudit-demo-captures" | Out-Null

# Optional: verify dimensions of PNG stills before uploading
Add-Type -AssemblyName System.Drawing
Get-ChildItem "$env:TEMP\sqlaudit-demo-captures\*.png" | ForEach-Object {
  $img = [System.Drawing.Image]::FromFile($_.FullName)
  "{0}: {1}x{2}" -f $_.Name, $img.Width, $img.Height
  $img.Dispose()
}
```

- Set Windows display scaling to 100% and resolution at least 1440×900 before
  capturing; use Focus Assist / Do Not Disturb to block notifications.
- For a quick still, `Win+Shift+S` or Snipping Tool works; crop to 16:10 only if
  you keep the UI readable.

### ffmpeg (optional MP4 cut and GIF)

```sh
# Trim and normalize to 1440x900 H.264 MP4
ffmpeg -i raw.mp4 -t 90 -vf "scale=1440:900:flags=lanczos,fps=30" \
  -c:v libx264 -pix_fmt yuv420p -movflags +faststart sqlaudit-demo-1440x900.mp4

# GIF from the same cut (keep it under ~10–15 s per GIF or split into two)
ffmpeg -i sqlaudit-demo-1440x900.mp4 -vf "fps=14,scale=960:-1:flags=lanczos" \
  -loop 0 sqlaudit-demo.gif
```

Review the result at 100% and on a phone-sized viewport. If text is unreadable in
the GIF, split it into two shorter clips or use the MP4 as the primary asset and a
shorter GIF as the preview.
