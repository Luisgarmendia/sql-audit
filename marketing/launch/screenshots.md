# Real product screenshots

The four web PNGs below are **real product captures** copied into the repository from
the demo environment. They are 1920×1080 RGB PNGs of the console UI in Spanish. The
demo instance used for the captures had **no stored events and no online agents
yet**, so some views show their empty states; captions and alt text describe that
honestly.

The four `desktop-*.png` files are **real captures of the native GPUI desktop
console** (window title `SQL Audit - plano de control`, dark theme, Spanish UI) with
synthetic demo data on `SQL-DEV-01` and `SQL-PROD-01`; they are 1440×908 PNGs.

Files live in `docs/images/screenshots/` (the landing-site work also copies them
under `site/assets/screenshots/` for the published site):

| File | Size | Dimensions | SHA-256 |
|---|---:|---|---|
| `docs/images/screenshots/dashboard.png` | 114,902 bytes | 1920×1080 | `acfd325be7ac7b57af150f31549fa72f6f6ed6c38881b06d6ac13aceab5c11e2` |
| `docs/images/screenshots/alarms.png` | 141,076 bytes | 1920×1080 | `b07488df1a6272d213dfdfb40479792ea6bfac3ad5dd810c2f687b666b8bd965` |
| `docs/images/screenshots/agents.png` | 51,054 bytes | 1920×1080 | `d4a0b3963c4823dddb5165d24649765263cf972ebfb41b64bc17bc1667d7f945` |
| `docs/images/screenshots/integrity.png` | 71,896 bytes | 1920×1080 | `c9ee200476a7293798e0bb0e984b8ceb42330a388c3f2abde83ec46e56507797` |
| `docs/images/screenshots/desktop-panel.png` | 80,814 bytes | 1440×908 | `7d0242eca1d53c925367aa37c419f5c79a2b2905856f55d169d323e867308ade` |
| `docs/images/screenshots/desktop-audit.png` | 107,807 bytes | 1440×908 | `cf4025e1d8e6efda9188dd4f7160260ff8aecb8a6c1f7e9c652c6550b64bb5eb` |
| `docs/images/screenshots/desktop-alarms.png` | 55,215 bytes | 1440×908 | `7ab35bdeaa0c14c377dd85f10c380d14583d7c29c342e1401b97d8e92e0ab3a4` |
| `docs/images/screenshots/desktop-settings.png` | 56,592 bytes | 1440×908 | `56d2c58081ffa3c0fd1cc5f3ffa65fcdfe6a6ef65b7f208925a59777f59c0bce` |

Do not edit the pixels or overlay fake data. If you later capture populated
screens, replace the files and update these captions, alt texts and the READMEs
together.

## 1. `dashboard.png` — Panel (dashboard)

**What the capture shows:** the global **Panel** with the 24-hour range, the
`Requiere atención` band (`Todo en orden`), the integrity / deliveries / baseline
cards, counters for events, failures, failed logins, DDL and permission changes,
and the failed-login, alarms, recent-changes and fleet panels. The demo has two
registered instances (`SQL-DEV-01`, `SQL-DEV-02`) with no online agents and no
events in the selected window; the empty states are visible.

**Caption (EN):** Dashboard: attention band, integrity and delivery health,
failed-login and fleet panels.

**Caption (ES):** Panel: banda de atención, salud de integridad y entregas,
inicios de sesión fallidos y flota.

**Alt text (EN):** SQL Audit dashboard with the attention band, integrity and
delivery health cards, failed-login widgets and fleet panels.

**Alt text (ES):** Panel de SQL Audit con la banda de atención, tarjetas de salud
de integridad y entregas, widgets de inicios de sesión fallidos y flota.

**Where it is used:**

- `README.md` and `README.es.md` — first screenshot in the **Screenshots** section.
- `site/index.html` and `site/es/index.html` — demo/gallery first image (site copy
  at `site/assets/screenshots/dashboard.png`).
- `posts-en.md` and `posts-es.md` — attached image / gallery image #1.
- Product Hunt gallery order #1.
- `demo-script.md` — opening shot reference and GIF poster candidate.

## 2. `alarms.png` — Alarmas (alarms and incidents)

**What the capture shows:** the global **Alarmas** view with 0 open incidents (empty
state), one configured rule (`Accesos fallidos repetidos`), the maintenance-window
section (`Todas las instancias`), and the **Recomendadas** catalog (0 of 23 active)
with ready-made templates such as repeated failed logins, brute force, privileged
role changes and off-hours permission changes.

**Caption (EN):** Alarms: incidents, configured rules, maintenance windows and the
recommended alarm catalog.

**Caption (ES):** Alarmas: incidentes, reglas configuradas, ventanas de
mantenimiento y catálogo de alarmas recomendadas.

**Alt text (EN):** SQL Audit alarms view showing incidents, configured rules,
maintenance windows and the recommended alarm catalog.

**Alt text (ES):** Vista de alarmas de SQL Audit con incidentes, reglas
configuradas, ventanas de mantenimiento y el catálogo de alarmas recomendadas.

**Where it is used:**

- `README.md` and `README.es.md` — second screenshot.
- Site gallery (`site/assets/screenshots/alarms.png`).
- Gallery image #2 in `posts-en.md` / `posts-es.md`; Product Hunt gallery #2.
- Demo script shot 3 reference.

## 3. `agents.png` — Agentes (agents)

**What the capture shows:** the global **Agentes** view in its empty state (`Aún no
hay agentes registrados`) with the table columns the console populates once agents
check in: agent, instance, status, last seen, version, audit health, reported state
and actions. There are no agent rows in this capture.

**Caption (EN):** Agents: registered agent services and audit-health columns (empty
state before the first agent checks in).

**Caption (ES):** Agentes: servicios de agente registrados y columnas de salud de
la auditoría (estado vacío antes del primer reporte).

**Alt text (EN):** SQL Audit agents view with the registered agents table in its
empty state.

**Alt text (ES):** Vista de agentes de SQL Audit con la tabla de agentes
registrados en su estado vacío.

**Where it is used:**

- `README.md` and `README.es.md` — third screenshot.
- Site gallery (`site/assets/screenshots/agents.png`).
- Gallery image #3/#4 in posts; Product Hunt gallery #4.
- Good candidate to replace first once a real agent fleet capture exists, with
  sanitized names.

## 4. `integrity.png` — Integridad (integrity and evidence)

**What the capture shows:** the **Integridad** view for instance `SQL-DEV-01`,
showing the reconciliation explanation (0 seals, no reconciliation yet), the
**Sellos de integridad** section (`Sin sellos aún`) and the actions **Sellar
ahora**, **Exportar JSON** and **Verificar** plus **Actualizar (r)**. It also shows
the instance selector and the shortcut hints. The demo has no seals yet.

**Caption (EN):** Integrity: per-instance reconciliation, integrity seals and the
seal, export and verify actions.

**Caption (ES):** Integridad: reconciliación por instancia, sellos de integridad y
las acciones para sellar, exportar y verificar.

**Alt text (EN):** SQL Audit integrity view for an instance showing reconciliation,
integrity seals and seal, export and verify actions.

**Alt text (ES):** Vista de integridad de SQL Audit para una instancia con
reconciliación, sellos de integridad y acciones de sellar, exportar y verificar.

**Where it is used:**

- `README.md` and `README.es.md` — fourth screenshot.
- Site gallery (`site/assets/screenshots/integrity.png`).
- Gallery image #3 in `posts-en.md` / `posts-es.md`; Product Hunt gallery #3.
- Demo script shot 4 reference (record populated seals if available; otherwise
  keep the honest setup-state caption).

## Desktop console captures

- `desktop-panel.png` — Panel (24 h) with audit health, integrity and delivery cards,
  activity chart and synthetic demo events on `SQL-DEV-01` / `SQL-PROD-01`.
- `desktop-audit.png` — Registro de auditoría with search, filters, category tabs,
  grouped demo events and the flat-view toggle.
- `desktop-alarms.png` — Alarmas with no open incidents and one template rule
  (`Ráfaga de inicios de sesión fallidos`) enabled.
- `desktop-settings.png` — Ajustes with the grouped rail: appearance, server,
  storage, backups, security and notification channels.

Captions and alt text (EN/ES) are in the landing `#desktop` gallery, the docs
`#operations-desktop` subsection and the READMEs' **Desktop console** / **Consola de
escritorio** sections. Use the `docs/images/screenshots/desktop-*.png` copies in
READMEs and the `site/assets/screenshots/desktop-*.png` copies on the landing site.

## Gallery order and reuse notes

- **README EN/ES:** dashboard → alarms → agents → integrity, with the captions
  above.
- **Landing site:** the site uses its own copies under `site/assets/screenshots/`
  (verify the HTML references; do not reference `docs/` paths from the published
  site).
- **Product Hunt:** upload in the order dashboard, alarms, integrity, agents, then
  `site/assets/og-image.png` (1280×640 social card) as an optional final slide. Use
  the alt text above. Upload files directly — do not rely on hotlinking the GitHub
  repository.
- **Social posts (LinkedIn/X/Reddit/blog):** attach the images or link the site
  gallery; when a platform requires media upload, use the PNGs from
  `docs/images/screenshots/`. Mention that the captures are from a demo instance
  with no events yet so empty states are not mistaken for missing functionality.
- **Demo GIF/MP4:** use these stills only as reference/poster frames; record the
  live walkthrough with `demo-script.md` on sanitized demo data.
- **Do not** generate fake "populated" screenshots from these files, add fake
  numbers, customer names or SQL statements via image editing.
