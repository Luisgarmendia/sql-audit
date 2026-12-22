# Desktop sidebar footer redesign
Declutter the desktop console sidebar footer (GPUI, `desktop/src/app.rs`): live status to the status bar, account in a compact menu, version/update to Settings, shortcuts follow nav order.

## Specs
- S1 User request (verbatim): "revisa el diseño web que podemos mejorar, en cuestion de UX y el destop mas que todo la seccion [Image #1] de ese panel ya que todo se esta acumulando abajo"
- S2 Status bar (`render_status_bar`): shows the connection state (same states as today: conectado / actualizando… / conectando… / sin conexión / no autorizado / inactivo, with its colored dot), the data freshness ("Actualizado hace …" from `last_updated`), and a small "↻" refresh control with the `r` hint. The API base URL (e.g. "http://127.0.0.1:8080") is no longer a permanent sidebar line; it is shown in the status bar connection item (tooltip or compact text) and in Settings.
- S3 Sidebar footer becomes a single compact account row: user name + role badge. Activating it opens a menu with the login method (no duplicated role text, i.e. not "Administrador · Token de administrador" under "Administrador"), the theme toggle (label "Tema: claro/oscuro (F2)", F2 still works), and "Cerrar sesión" (same behavior as today).
- S4 Version and update move to Settings: "plano de control vX", "comprobado hace … · <exact UTC>", "↻ Buscar actualización", failure line, and when an update is offered the "actualización disponible → …" line with its apply/installer/cancel buttons (same behavior as today). The sidebar shows only a compact accent notice "Actualización disponible → vX" when `offered_latest()` is set; activating it navigates to Settings.
- S5 Refresh (`r` key and the status-bar ↻) reloads the active view's data only; it no longer triggers the update check (`refresh_update`). The update check still runs on startup and on "Buscar actualización".
- S6 Shortcuts follow visual nav order: the number shown next to each nav item and the `1`–`9` keys are derived from the position in `View::ALL` (Panel 1, Registro de auditoría 2, Instancias 3, Bases de datos 4, Agentes 5, Registros de agentes 6, Alarmas 7, Ruido / Exclusiones 8, Ajustes 9). Any help text, status-bar hints, or docs listing the old numbers are updated.
- S7 The layout must remain usable at the minimum window size 900×600 without the footer colliding with the nav list.

## Tasks
- T1 S6 shortcuts derived from nav position (+tests, docs) — done (this commit)
- T2 S2,S3,S5,S7 status bar + compact account footer + refresh decoupled — done (this commit; S2 Settings API line moved to T3; S7 visual check pending)
- T3 S4 (+S2 API base in Settings) version/update moved to Settings + sidebar update notice — done (this commit; T1 9c019bb, T2 3dd40e9)

## Log
- L1 "revisa el diseño web que podemos mejorar, en cuestion de UX y el destop mas que todo la seccion [Image #1] de ese panel ya que todo se esta acumulando abajo"
- L2 Screenshot footer contents: "● conectado", "plano de control v0.1.26", "comprobado hace 5 min · 2026-12-22 16:21:41 UTC", "↻ Buscar actualización", "Actualizado hace 9 s", "Administrador", "Administrador · Token de administrador", "Cerrar sesión", "Tema: claro (F2)", "↻ Actualizar (r)", "http://127.0.0.1:8080". Nav shows "Registros de agentes 9" in 6th position.
- L3 Decisions: shortcuts → "Renumerar 1–9 según posición"; scope → "Todo el rediseño del pie (1–5)".
