# Settings navigation redesign (v0.1.65)

## Specs
- S1 User request (verbatim): "revisemos la pantalla de ajustes como podemos mejorarla porque ya es un solo chorizo hacia abajo" → selected recommendation A: "Ajustes con sub-navegación lateral agrupada y un solo panel activo, igual en web y escritorio."
- S2 User approval (verbatim): "Haz los cambios eb ajustes para que salga en la 65" — implement the grouped settings navigation in web and desktop and ship it in v0.1.65 (notes/changelog updated before release).
- S3 Layout: Ajustes keeps its page header, then splits into a left **sub-navigation rail** (grouped items, independently scrollable if needed) and a single **active section pane** on the right showing only the selected section, with its own scroll resetting to top on tab change. Active item visibly highlighted; all existing section components/forms/actions keep their behavior. No section is rendered in a hidden stacked list that turns the page into one long scroll.
- S4 Groups (labels ES/EN via i18n; show only groups/items that exist on that platform):
  - **General**: Apariencia (desktop theme + language; web only if present), Servidor (API/version/update).
  - **Datos**: Almacenamiento y retención, Zona horaria, Archivo firmado, Registros (desktop logs).
  - **Copias de seguridad**: Copia manual (download backup), Copias programadas (scheduled backups).
  - **Acceso y seguridad**: Directorio (LDAP), MFA, Tokens API, Sesiones activas, Auditoría administrativa.
  - **Avisos y canales**: Correo (SMTP), Canales, Entregas, Salud de canales.
  - **Sistema**: Salud/diagnóstico and any remaining existing section not listed above.
  Existing web wrappers (`SecuritySettings` composes Tokens/Sessions/MFA/Audit; `BackupSettings`, `ZoneSettings`, `ArchiveSettings`, `SmtpSettings`, `ChannelsSettings`, `DeliveriesSettings`, `HealthSettings`, `LdapSettings`) and desktop render functions are the source of truth for available sections; split security into its existing subsection components/functions as separate rail items (do not duplicate/rewrite their logic). Viewer/no-mutate behavior stays as today (only allowed tabs/items; admin-required notice preserved).
- S5 Header/shortcuts: remove the long run-on subtitle/hint line (desktop `app.settings.subtitle` / `app.settings.hint` that truncates keyboard shortcuts; web equivalent if present). Header subtitle becomes short and truthful (e.g. "Configuración del plano de control" / "Control plane settings") and keyboard shortcuts move into a small accessible **Atajos / Shortcuts** help button (dialog/popover toggled by click, closes with Escape/outside, focusable, aria-expanded/aria-controls). Existing shortcuts keep working: desktop `z` time zone, `e` retention, `c` mail, `l` directory, `s` save retention, `b` backup, `g` log folder, `o` open log, `F2` theme, `r` refresh; if focus is on another settings tab, the shortcut switches to the corresponding tab first and then performs/focuses the existing action (retention field, etc.).
- S6 Deep links & keyboard: web keeps `view=settings` and stores the selected tab in the URL hash (`#settings/<tab-id>`) restoring it on load/hashchange; unknown ids fall back to default. Rail uses semantic navigation (`<nav>` + buttons/links, `aria-current="true"`/`aria-selected`, visible focus, Enter/Space/arrow key navigation as appropriate). Desktop rail is clickable and keyboard/focus reachable (Tab/Enter), with selected state reflected in theme colors; switching tabs resets the right pane scroll and keeps focus on the selected item. Default tab: first available item.
- S7 Responsive/accessibility: web below ~900px turns the rail into a compact horizontal scrollable tab strip (or select) above the active pane; 44px touch targets, no clipped labels (short labels + title), prefers-reduced-motion honored for any transition, WCAG AA contrast using existing design tokens (`design/system.md` tokens only for web). Desktop handles narrow windows (`min-width: 0`, ellipsis/wrap) and light/dark themes. All sections, forms, errors and save feedback remain reachable and unchanged.
- S8 i18n: ES/EN keys for group headings, nav labels not already covered, short subtitle, Atajos/Shortcuts button + dialog title/close, and any accessibility labels; dictionaries stay at parity (`dictionary_parity_across_all_tables` / web parity tests).

## Tasks
- T1 (S3-S8) Web Ajustes sub-navigation shell, responsive rail/hash deep links/shortcuts help popover, ES/EN keys, styles and tests. Commit separately.
- T2 (S3-S8) Desktop Ajustes sub-navigation rail/active pane, state, shortcut routing across tabs, shortcuts help dialog, ES/EN keys and tests. Commit separately.
- T3 (S2, S8) Update docs/CHANGELOG 0.1.65 notes with the Ajustes navigation; run closure suites; publish v0.1.65. Parent owns.

## Log
- L1 User request (S1) and approval to include in v0.1.65 (S2).
- L2 Recommendation A selected (grouped settings rail), scope S3-S8 and tasks T1-T3.
- L3 T1 web done commits 68e2870 + bundle ecdedd0 (479 web tests green); T2 desktop done commit f319966 (lib 390 / bin 391 green); T3 changelog/nfr doc commit (latest docs).

- L4 v0.1.65 published with settings navigation: commits f319966 desktop, 68e2870 + ecdedd0 web/bundle, notes in 3d90ef4 updated by 7d11c3f, CI green on a429af8, tag v0.1.65 at a429af8, Release success, 9 assets; nfr.md updated.
