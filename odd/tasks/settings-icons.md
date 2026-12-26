# Settings sub-navigation icons (v0.1.66)

## Specs
- S1 User report (verbatim): "ok pero no le pusiste iconos a ese sub menu de ajustes pucha" — add Lucide-style icons to every item of the grouped Ajustes sub-navigation on web and desktop (shipped in v0.1.65 without icons).
- S2 Icon mapping (same semantics both platforms; Lucide 24x24 stroke=currentColor, ISC, matching existing icon system):
  - Apariencia → `palette`
  - Servidor → `server`
  - Almacenamiento y retención → `database`
  - Zona horaria → `clock`
  - Archivo firmado → `archive`
  - Registros → `file-text`
  - Copia manual → `download`
  - Copias programadas → `calendar-clock`
  - Directorio (LDAP) → `users`
  - MFA → `shield-check`
  - Tokens API → `key-round`
  - Sesiones activas → `monitor`
  - Auditoría administrativa → `scroll-text`
  - Correo (SMTP) → `mail`
  - Canales → `webhook`
  - Entregas → `send`
  - Salud de canales → `activity`
  - Sistema/AdminOnly → `lock`
  Group headings remain text-only (no icons); each rail item (web sidebar/mobile selector and desktop rail) renders its icon before the label, `aria-hidden`, 15-16px, color follows text/active state.
- S3 Web: add missing paths to `web/src/lib/icons/Icon.svelte` (reuse existing paths where exact), add `icon` to each entry in `web/src/lib/settingsNav.js`, render `<Icon name={tab.icon} size={15} />` inside rail buttons and mobile select labels; tests assert every tab has an icon, all referenced names exist, and rail renders icons.
- S4 Desktop: add missing Lucide SVG files under `desktop/assets/icons/` and register them in `desktop/src/app/sidebar.rs` (`ICONS`/`EXTRA_ICONS`) so `sidebar::icon` loads them; add `section_icon(SettingsSection) -> &'static str` in `desktop/src/app/settings_nav.rs` and render the icon in the rail item/button with active/disabled colors; tests assert every section maps to a registered icon asset. Compile + tests (`cargo test --lib`, `cargo test --bin sql-audit-desktop`, checks).
- S5 Release: include in v0.1.66 with CHANGELOG notes, rebuilt web bundle, closure suites and publish.

## Tasks
- T1 (S2, S3) Web settings nav icons + tests. Commit separately (parent).
- T2 (S2, S4) Desktop settings nav icons + assets + tests. Commit separately (parent).
- T3 (S1, S5) Bundle, release notes/bump 0.1.66, docs if needed, closure suites and publish. Parent.

## Log
- L1 User report verbatim (S1); selected v0.1.66 hotfix scope S2-S5.
- L2 T1 web done commit aeb8a7c + bundle e47a386 (482 web tests green); T2 desktop done commit eda8523 (lib 390 / bin 393 green); notes/bump latest commits.

- L3 v0.1.66 published: commits eda8523 (desktop icons), aeb8a7c (web icons), e47a386 (bundle), 020c313 (notes), 02f217f (bump), 142cc23 (tracking); ci-linux green on 142cc23; tag v0.1.66; Release success; gh release v0.1.66 9 assets verified.
