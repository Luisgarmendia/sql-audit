# SQL Audit Console — Design System

> **Current production system — captured by Design System Sync as of commit `5794f7c`.**
> This file records the design system currently shipped by the Svelte console. It was read-only extracted from `web/src/app.css`, with component names verified against `web/src/App.svelte` and `web/src/lib/*.svelte`. No values are invented, and no project source was modified.

Sources read:
- `web/src/app.css` — tokens, typography, layout, animation and component styles (all values below)
- `web/src/App.svelte`, `web/src/lib/NavPanel.svelte`, `web/src/lib/Filters.svelte`, `web/src/lib/EventsTable.svelte`, `web/src/lib/EventDrawer.svelte`, `web/src/lib/Overview.svelte`, `web/src/lib/constants.js` — component names, semantics and labels only

Theme: dark only (`color-scheme: dark` on `:root`). Base canvas: `--bg`, base text: `--text`, base font: `--sans` at `13px` / `1.45`.

## Colors

All custom properties below are declared in `web/src/app.css`.

| Token | Value | Role / usage | Source |
| --- | --- | --- | --- |
| `--bg` | `#0b0f14` | Page background (`html`, `body`), `.raw-json` background | `web/src/app.css` |
| `--surface` | `#11161d` | Cards and panels: `.sidebar`, `.mobile-bar`, `.topbar` stage, `.overview-strip`, `.filters-panel`, `.table-wrap`, `table.data td`, `.drawer`, `.nav-drawer` | `web/src/app.css` |
| `--surface-2` | `#161d26` | Controls and raised rows: `.btn`, `.icon-btn`, control fields (`.search-input`, `.field select`), `.filter-chip`, `table.data th`, clickable row hover, skeleton shimmer base | `web/src/app.css` |
| `--surface-3` | `#1c2531` | Hover/active control state, `.toggle-track`, `.count-badge`, focus-visible table row, skeleton shimmer highlight | `web/src/app.css` |
| `--border` | `#243040` | Standard 1px borders (cards, inputs, buttons, drawer edge, table header) | `web/src/app.css` |
| `--border-subtle` | `#1a222d` | Internal dividers: table row borders, sidebar footer top border, stat separators, detail rows | `web/src/app.css` |
| `--text` | `#e6edf5` | Primary text, table cell text, drawer body text | `web/src/app.css` |
| `--muted` | `#93a4b8` | Secondary text, labels, placeholders, default nav text, icons, default `.status-dot` | `web/src/app.css` |
| `--muted-strong` | `#b7c5d6` | `.empty-query` (applied with `!important`) | `web/src/app.css` |
| `--accent` | `#4c9aff` | Focus outline, brand mark text, `.clear-link`, active count badge text, checked toggle thumb | `web/src/app.css` |
| `--accent-soft` | `#152a44` | Active nav item background, selected table row, checked toggle track, `.brand-mark` background, active `.count-badge` background | `web/src/app.css` |
| `--accent-border` | `#2b4b74` | Accent borders: active nav item, checked toggle track, control hover, `.brand-mark` | `web/src/app.css` |
| `--ok` | `#4ade80` | `.status-dot.tone-ok` (connection OK) | `web/src/app.css` |
| `--warn` | `#f2c14e` | `.status-dot.tone-warn`, `.freshness.stale` | `web/src/app.css` |
| `--danger` | `#ff7b72` | `.error-banner` text, `.status-dot.tone-bad` | `web/src/app.css` |
| `--danger-soft` | `#331a1d` | `.error-banner` background | `web/src/app.css` |
| `--danger-border` | `#5c2a2e` | `.error-banner` border | `web/src/app.css` |

### Category chip tokens (scoped custom properties)

Declared per `.cat-*` class on the chip element and read by `.category-chip` and `.cat-dot` via `var(--cat-*)` fallbacks. All in `web/src/app.css`.

| Token | Value | Scope | Source |
| --- | --- | --- | --- |
| `--cat-fg` | `#7cb7ff` | `.cat-login` | `web/src/app.css` |
| `--cat-bg` | `rgba(76, 154, 255, 0.15)` | `.cat-login` | `web/src/app.css` |
| `--cat-bd` | `rgba(76, 154, 255, 0.38)` | `.cat-login` | `web/src/app.css` |
| `--cat-fg` | `#c3a6ff` | `.cat-ddl` | `web/src/app.css` |
| `--cat-bg` | `rgba(179, 146, 240, 0.15)` | `.cat-ddl` | `web/src/app.css` |
| `--cat-bd` | `rgba(179, 146, 240, 0.38)` | `.cat-ddl` | `web/src/app.css` |
| `--cat-fg` | `#5eead4` | `.cat-dml` | `web/src/app.css` |
| `--cat-bg` | `rgba(45, 212, 191, 0.13)` | `.cat-dml` | `web/src/app.css` |
| `--cat-bd` | `rgba(45, 212, 191, 0.35)` | `.cat-dml` | `web/src/app.css` |
| `--cat-fg` | `#f5c26b` | `.cat-permission` | `web/src/app.css` |
| `--cat-bg` | `rgba(242, 193, 78, 0.14)` | `.cat-permission` | `web/src/app.css` |
| `--cat-bd` | `rgba(242, 193, 78, 0.36)` | `.cat-permission` | `web/src/app.css` |
| `--cat-fg` | `#ff9a92` | `.cat-admin` | `web/src/app.css` |
| `--cat-bg` | `rgba(255, 123, 114, 0.14)` | `.cat-admin` | `web/src/app.css` |
| `--cat-bd` | `rgba(255, 123, 114, 0.38)` | `.cat-admin` | `web/src/app.css` |

### Literal colors (not custom properties)

| Where | Value | Usage | Source |
| --- | --- | --- | --- |
| `.outcome.ok`, `.status.online` | `#6ee7a0` | Success / online label text and dot (`currentColor`) | `web/src/app.css` |
| `.outcome.bad` | `#ff9a92` | Failed label text and dot (`currentColor`) | `web/src/app.css` |
| `.nav-scrim` | `rgba(3, 6, 10, 0.65)` | Mobile navigation scrim background | `web/src/app.css` |
| `.drawer-layer .scrim` | `rgba(3, 6, 10, 0.68)` | Drawer scrim background | `web/src/app.css` |

### Contrast notes (WCAG AA)

All text tokens pass AA normal-text contrast (4.5:1) in the contexts where they are used. Lowest passing text pair: `--accent` on `--accent-soft` = 5.10:1.

Failing tokens are **non-text border tokens** under WCAG 1.4.11 (3:1 for UI component boundaries); they are decorative separators and no text or state relies on them alone:

| Pair | Ratio | Result |
| --- | --- | --- |
| `--border` on `--surface` | 1.36:1 | Fails AA non-text (3:1) |
| `--border-subtle` on `--surface` | 1.13:1 | Fails AA non-text (3:1) |
| `--accent-border` on `--surface` | 2.04:1 | Fails AA non-text (3:1) |
| `--accent-border` on `--accent-soft` | 1.63:1 | Fails AA non-text (3:1) |
| `--danger-border` on `--danger-soft` | 1.40:1 | Fails AA non-text (3:1) |
| `--cat-bd` blends vs `--surface` | 1.56:1–1.83:1 | Fails AA non-text (3:1); chip text carries meaning |

Passing key pairs: `--text`/`--surface` 15.39:1, `--muted`/`--surface` 7.13:1 (6.07:1 on `--surface-3`), `--muted-strong`/`--surface` 10.35:1, `--accent`/`--bg` 6.75:1, `--accent`/`--accent-soft` 5.10:1, `--ok`/`--surface` 10.42:1, `--warn`/`--surface` 10.82:1, `--danger`/`--danger-soft` 6.38:1, `.outcome.ok` `#6ee7a0`/`--surface` 11.76:1, `.outcome.bad` `#ff9a92`/`--surface` 8.90:1, category chip foregrounds on chip fills 6.91:1–9.56:1. Focus outline `--accent` on `--surface` = 6.38:1 (passes 3:1).

## Typography

### Font family tokens

| Token | Value | Usage | Source |
| --- | --- | --- | --- |
| `--sans` | `-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif` | Body, headings, controls, table headers, chips | `web/src/app.css` |
| `--mono` | `ui-monospace, SFMono-Regular, Menlo, Consolas, "Liberation Mono", monospace` | `.mono` utility, `.brand-mark`, table time cells, `.raw-json` | `web/src/app.css` |

Base rules: `html, body` use `font-family: var(--sans); font-size: 13px; line-height: 1.45; -webkit-font-smoothing: antialiased; text-rendering: optimizeLegibility;`. Controls inherit `font: inherit; color: inherit`. Utilities: `.mono` (`var(--mono)`), `.small` (`11px`), `.muted` (`var(--muted)`).

### Type scale (literal values, no type tokens)

| Element / class | Font | Size / line-height / weight / spacing | Source |
| --- | --- | --- | --- |
| `.page-heading h1` | `--sans` | `20px`, line-height `1.25`, weight `650`, letter-spacing `-0.01em` | `web/src/app.css` |
| `.drawer-header h2` | `--sans` | `16px`, weight `650` | `web/src/app.css` |
| `.brand-title` | `--sans` | `14px`, weight `650`, letter-spacing `0.01em` | `web/src/app.css` |
| `.empty-state h3` | `--sans` | `14px`, weight `600` | `web/src/app.css` |
| `.brand-mark` | `--mono` | `11px`, weight `700`, letter-spacing `0.02em` | `web/src/app.css` |
| `body` / `.search-input` / `.nav-item` / `.stat-value` | `--sans` | `13px`, line-height `1.45` (`.stat-value` weight `600`, line-height `1.35`) | `web/src/app.css` |
| `.raw-head h3` | `--sans` | `13px`, weight `600` | `web/src/app.css` |
| `.btn` / `.error-banner` / `table.data` / `.detail-row dd` | `--sans` | `12.5px` (`.btn` weight `500`) | `web/src/app.css` |
| `.field select` | `--sans` | `12.5px` | `web/src/app.css` |
| `.scope-subtitle` / `.freshness` / `table.data time` / `.page-info` / `.outcome` / `.status` | `--sans` (time is `--mono`) | `12px` (`.outcome`/`.status` weight `500`; `.page-info` `tabular-nums`) | `web/src/app.css` |
| `.btn-small` / `.toggle` | `--sans` | `12px` | `web/src/app.css` |
| `.raw-json` | `--mono` | `11.5px`, line-height `1.55`, `tab-size: 2` | `web/src/app.css` |
| `.filter-chip` / `.clear-link` | `--sans` | `11.5px` | `web/src/app.css` |
| `.detail-row dt` / `.small` / `.detail-sub` / `.footer-note` / `.nav-drawer-title` | `--sans` | `11px` (dt letter-spacing `0.05em`; nav-drawer-title `0.08em`; both uppercase) | `web/src/app.css` |
| `.category-chip` | `--sans` | `11px`, weight `600`, line-height `18px` | `web/src/app.css` |
| `.field` / `table.data th` / `.count-badge` | `--sans` | `10.5px` (th weight `600`, letter-spacing `0.06em`, uppercase; field letter-spacing `0.06em`, uppercase; count-badge weight `600`, line-height `1`) | `web/src/app.css` |
| `.stat-label` / `.eyebrow` / `.brand-subtitle` | `--sans` | `10px` (stat-label `0.07em`, eyebrow `0.1em`, brand-subtitle `0.12em`; all uppercase) | `web/src/app.css` |

## Spacing & layout

### Layout tokens

| Token | Value | Usage | Source |
| --- | --- | --- | --- |
| `--sidebar-width` | `232px` | `.sidebar` width and `.main` left margin | `web/src/app.css` |
| `--row-height` | `36px` | `table.data td` height | `web/src/app.css` |
| `--control-height` | `32px` | `.btn`, `.toggle`, `.search-input`, `.field select` min/height | `web/src/app.css` |

### Layout and spacing values (literal)

| Element / class | Value | Source |
| --- | --- | --- |
| `.sidebar` | `gap: 18px; padding: 16px 12px 14px; border-right: 1px solid var(--border)` | `web/src/app.css` |
| `.main` | `margin-left: var(--sidebar-width); gap: 14px; padding: 20px 24px 40px` | `web/src/app.css` |
| `.mobile-bar` | `height: 52px; gap: 10px; padding: 0 12px` (visible only `max-width: 1023px`) | `web/src/app.css` |
| `.brand` | `gap: 10px; padding: 4px 6px 8px` | `web/src/app.css` |
| `.brand-mark` | `34px × 34px`; mobile `28px × 28px` with `font-size: 10px` | `web/src/app.css` |
| `.nav` | `gap: 2px` | `web/src/app.css` |
| `.nav-item` | `min-height: 36px; padding: 7px 10px` | `web/src/app.css` |
| `.sidebar-footer` | `gap: 4px; margin-top: auto; padding: 12px 6px 2px` | `web/src/app.css` |
| `.connection` | `gap: 7px` | `web/src/app.css` |
| `.icon-btn` / `.menu-btn` | `36px × 36px` / `40px × 40px` | `web/src/app.css` |
| `.topbar` | `gap: 16px`, flex wrap, space-between | `web/src/app.css` |
| `.topbar-actions` | `gap: 10px`, flex wrap | `web/src/app.css` |
| `.overview-strip` | `padding: 8px 4px` | `web/src/app.css` |
| `.stat` / `.stat-cat` | `min-width: 84px; padding: 2px 12px; gap: 2px` / `padding: 2px 10px; gap: 5px` | `web/src/app.css` |
| `.error-banner` | `gap: 12px; padding: 9px 12px` | `web/src/app.css` |
| `.filters-bar` | `gap: 10px` | `web/src/app.css` |
| `.filters-panel` | `align-items: flex-end; gap: 10px; padding: 10px 12px` | `web/src/app.css` |
| `.search-field` | `flex: 1 1 260px; min-width: 220px`; `.search-input` left padding `31px` for icon at `left: 10px` | `web/src/app.css` |
| `.field` | `flex: 0 1 160px; min-width: 132px; gap: 4px`; select padding `4px 8px` | `web/src/app.css` |
| `.filter-chip` | `max-width: 280px; min-height: 26px; padding: 2px 8px; gap: 6px` | `web/src/app.css` |
| `.active-filters` | `gap: 6px` | `web/src/app.css` |
| `.clear-link` | `min-height: 26px; padding: 4px 6px` | `web/src/app.css` |
| `.count-badge` | `min-width: 18px; height: 18px; padding: 0 5px` | `web/src/app.css` |
| `table.data th` / `td` | th `padding: 7px 10px`; td `height: var(--row-height); padding: 5px 10px` | `web/src/app.css` |
| Table min-widths | `.events-table: 880px`, `.instances-table: 980px`, `.databases-table: 520px`, `.agents-table: 660px` | `web/src/app.css` |
| `.events-table .col-time` | `width: 112px` | `web/src/app.css` |
| `.empty-state` | `gap: 6px; padding: 32px 18px`; `p` max-width `48ch`; `.btn` margin-top `6px` | `web/src/app.css` |
| `.pagination` | `gap: 12px; padding: 2px 2px 0`; `.page-buttons` gap `8px` | `web/src/app.css` |
| `.btn` / `.btn-small` | `min-height: var(--control-height); padding: 5px 10px; gap: 6px` / `min-height: 28px; padding: 3px 8px` | `web/src/app.css` |
| `.toggle` | `min-height: var(--control-height); gap: 7px`; track `28px × 16px`, padding `1px`; thumb `12px × 12px`, checked `translateX(12px)` | `web/src/app.css` |
| `.refresh-icon` | `14px × 14px` | `web/src/app.css` |
| `.status-dot` | `7px × 7px` | `web/src/app.css` |
| `.cat-dot` / `.outcome .dot` / `.status .dot` | `6px × 6px` | `web/src/app.css` |
| `.nav-drawer` | `width: min(280px, 84vw); gap: 16px; padding: 14px 12px`; head `gap: 8px; padding: 0 4px` | `web/src/app.css` |
| `.drawer` | `width: min(480px, 100vw)`; header `gap: 12px; padding: 14px 16px`; body `padding: 14px 16px 24px` | `web/src/app.css` |
| `.detail-meta` / `.detail-row` | meta `gap: 8px; margin-bottom: 12px`; row grid `110px minmax(0, 1fr)`, `gap: 10px; padding: 7px 10px` | `web/src/app.css` |
| `.raw-section` / `.raw-head` / `.raw-json` | `margin-top: 16px`; head `gap: 10px; margin-bottom: 8px`; pre `padding: 12px; max-height: 46vh` | `web/src/app.css` |
| `.skeleton-bar` | `height: 10px; width: 70%` (`.short` 45%, `.tiny` 30%, `.wide` 85%); drawer skeleton bars height `12px`, `gap: 12px` | `web/src/app.css` |
| `.drawer-error` | `margin-bottom: 12px`; `.detail-sub` `margin-left: 8px` | `web/src/app.css` |
| Narrow screens (`@media (max-width: 1023px)`) | `.sidebar` hidden; `.mobile-bar` flex; `.main` `margin-left: 0; padding: 16px 14px 32px; gap: 12px`; `.topbar-actions` width `100%`; `.filters-panel` hidden until `.open`; `.field` `flex: 1 1 140px`; `.overview-strip` padding `6px 2px`; `.stat` padding `2px 10px`; `.drawer` width `100%`, no left border; events time column sticky left with `box-shadow: 1px 0 0 var(--border)` | `web/src/app.css` |

## Radius

| Token | Value | Usage | Source |
| --- | --- | --- | --- |
| `--radius` | `6px` | `.nav-item`, `.icon-btn`, `.btn`, `.overview-strip`, `.error-banner`, `.filters-panel`, `.search-input`, `.field select`, `.clear-link`, `.table-wrap`, `.detail-grid`, `.raw-json` | `web/src/app.css` |

Literal radii (not custom properties), all in `web/src/app.css`:

| Where | Value | Usage |
| --- | --- | --- |
| `.toggle-track`, `.count-badge`, `.filter-chip`, `.category-chip` | `999px` | Pill shapes |
| `.status-dot`, `.toggle-thumb`, `.cat-dot`, `.outcome .dot`, `.status .dot` | `50%` | Circles |
| `.brand-mark` | `7px` | Brand square |
| `.mobile-brand .brand-mark` | `6px` | Mobile brand square |
| `.skeleton-bar` | `4px` | Skeleton bar |

## Shadows

No shadow custom properties exist in `web/src/app.css`; all shadows are literal `box-shadow` declarations.

| Where | Value | Source |
| --- | --- | --- |
| `.nav-item.active` | `inset 2px 0 0 var(--accent)` | `web/src/app.css` |
| `.nav-drawer` | `12px 0 32px rgba(0, 0, 0, 0.35)` | `web/src/app.css` |
| `.drawer` | `-16px 0 40px rgba(0, 0, 0, 0.45)` | `web/src/app.css` |
| `@media (max-width: 1023px)` `.events-table th.col-time, .events-table td.col-time` | `1px 0 0 var(--border)` | `web/src/app.css` |

## Motion

No motion custom properties exist in `web/src/app.css`; durations and easings are literal values.

### Keyframes and animations

| Name | Keyframes | Applied to | Duration / easing | Source |
| --- | --- | --- | --- | --- |
| `shimmer` | `0% { background-position: 200% 0; }` → `100% { background-position: -200% 0; }` | `.skeleton-bar` | `1.4s linear infinite` | `web/src/app.css` |
| `spin` | `to { transform: rotate(360deg); }` | `.refresh-icon.spinning` | `1s linear infinite` | `web/src/app.css` |
| `drawer-in` | `from { transform: translateX(-12px); opacity: 0.6; }` → `to { transform: translateX(0); opacity: 1; }` | `.nav-drawer` | `140ms ease-out` | `web/src/app.css` |
| `drawer-in-right` | `from { transform: translateX(18px); opacity: 0.6; }` → `to { transform: translateX(0); opacity: 1; }` | `.drawer` | `160ms ease-out` | `web/src/app.css` |

### Transitions

| Where | Value | Source |
| --- | --- | --- |
| `.toggle-track` | `transition: background 120ms ease, border-color 120ms ease` | `web/src/app.css` |
| `.toggle-thumb` | `transition: transform 120ms ease, background 120ms ease` | `web/src/app.css` |

### Reduced motion

`web/src/app.css` ends with:

```css
@media (prefers-reduced-motion: reduce) {
  *,
  *::before,
  *::after {
    animation-duration: 0.001ms !important;
    animation-iteration-count: 1 !important;
    transition-duration: 0.001ms !important;
    scroll-behavior: auto !important;
  }
}
```

## Component rules

All classes and rules are defined in `web/src/app.css`; semantic usage is verified from `web/src/App.svelte` and `web/src/lib/*.svelte`.

### Shell and sidebar (`NavPanel.svelte`)

- `.app` is the root wrapper; `.sidebar` is fixed to the left, `width: var(--sidebar-width)`, `background: var(--surface)`, `border-right: 1px solid var(--border)`, `z-index: 30`.
- `.brand`: `.brand-mark` (`34px` square, `--accent-soft` background, `--accent-border` border, `--accent` text, `--mono`, `700`, `11px`, content `SQL`), `.brand-title` `14px/650` (`SQL Audit`), `.brand-subtitle` `10px`, uppercase, `0.12em`, `--muted` (`CONTROL PLANE`).
- `.nav-item`: full-width button, `min-height: 36px`, padding `7px 10px`, `1px solid transparent`, `border-radius: var(--radius)`, transparent background, `--muted` text, `13px`.
  - Hover: `background: var(--surface-2)`, `color: var(--text)`.
  - Active (`.nav-item.active`, `aria-current="page"`): `background: var(--accent-soft)`, `border-color: var(--accent-border)`, `color: var(--text)`, `font-weight: 600`, `box-shadow: inset 2px 0 0 var(--accent)`.
- `.sidebar-footer`: top divider `--border-subtle`, `margin-top: auto`; `.connection` row uses a `7px` `.status-dot` plus `12px` label; `.footer-note` is `11px` `--muted`.
- `.status-dot`: default `--muted` (idle); `.tone-ok` `--ok`; `.tone-warn` `--warn`; `.tone-bad` `--danger`.
- Mobile (≤1023px): sidebar hidden; `.mobile-bar` sticky top bar (`52px`) with `.menu-btn` (40px `.icon-btn`, `aria-label="Open navigation"`) and `.brand-mark` at 28px; `.nav-drawer` (`min(280px, 84vw)`) with `drawer-in 140ms ease-out`, `.nav-scrim` `rgba(3, 6, 10, 0.65)`. `body.overlay-open` locks scroll.

### Top bar (`App.svelte`)

- `.topbar`: flex, space-between, wrap, `gap: 16px`.
- `.page-heading h1`: `20px`, `650`, `line-height: 1.25`, `letter-spacing: -0.01em` (titles: `Audit log`, `Instances`, `Databases`, `Agents`).
- `.scope-subtitle`: `12px` `--muted`, margin `3px 0 0` (`All instances` or `Instance · Database`).
- `.topbar-actions`: flex, `gap: 10px`; `.freshness` `12px` `--muted`, `.freshness.stale` `--warn`; `.btn.refresh-btn` with `14px` `.refresh-icon` (`.spinning` uses `spin 1s linear infinite`); `.toggle` labelled `Auto 15s`.
- `.toggle`: label `12px` `--muted`; track `28px × 16px` pill `--surface-3`/`--border`; thumb `12px` `--muted`; checked track `--accent-soft`/`--accent-border`, thumb `--accent` translated `12px`; transitions `120ms ease`; `:focus-visible` on `.toggle-input` outlines `.toggle-track` (`2px solid var(--accent); outline-offset: 2px`).

### Buttons

- `.btn`: inline-flex, centered, `gap: 6px`, `min-height: var(--control-height)`, padding `5px 10px`, `1px solid var(--border)`, `border-radius: var(--radius)`, `background: var(--surface-2)`, `color: var(--text)`, `12.5px`, weight `500`, `white-space: nowrap`.
  - Hover (not disabled): `border-color: var(--accent-border); background: var(--surface-3)`.
  - Active (not disabled): `background: var(--surface)`.
  - Disabled: `opacity: 0.45; cursor: not-allowed` (`button:disabled`).
- `.btn-small`: `min-height: 28px; padding: 3px 8px; font-size: 12px` (used by Retry, Copy JSON, Prev/Next).
- `.icon-btn`: `36px × 36px`, `--surface-2`, `--border`, `18px` glyph (close ×, menu); hover `--accent-border`/`--surface-3`.
- `.clear-link`: transparent, `--accent`, `11.5px`, underline on hover.

### Error banner

- `.error-banner`: flex space-between, wrap, `gap: 12px`, padding `9px 12px`, `border: 1px solid var(--danger-border)`, `border-radius: var(--radius)`, `background: var(--danger-soft)`, `color: var(--danger)`, `12.5px`; text span wraps anywhere. Markup uses `role="alert"` and a `.btn.btn-small` Retry action. `.drawer-error` adds `margin-bottom: 12px`.

### Filters (`Filters.svelte`)

- Desktop `.filters-panel`: flex, `align-items: flex-end`, wrap, `gap: 10px`, padding `10px 12px`, `--surface`, `1px solid var(--border)`, radius `var(--radius)`.
- `.search-field`: relative, `flex: 1 1 260px`, `min-width: 220px`; `.search-icon` at `left: 10px`, `--muted`; `.search-input` height `var(--control-height)`, padding `5px 10px 5px 31px`, `--surface-2`, `--border`, radius 6, `13px`, placeholder `--muted` at `opacity: 1`. Hover border `--accent-border`; focus border `--accent` + `outline: 2px solid var(--accent); outline-offset: 1px`.
- `.field`: label `10.5px`, uppercase, letter-spacing `0.06em`, `--muted`; `select` height `var(--control-height)`, padding `4px 8px`, `--surface-2`, `--border`, radius 6, `12.5px`, `--text`, sans. Same hover/focus border rules as the search input.
- `.filter-chip`: pill (`999px`), `--surface-2`, `--border`, `11.5px`, `min-height: 26px`, padding `2px 8px`, `gap: 6px`, max-width `280px` with ellipsis text; `.chip-x` `14px` `--muted`; hover `--accent-border`/`--surface-3`. `.active-filters` row `gap: 6px`.
- `.count-badge`: `18px` min-width, pill, `--surface-3`, `--border`, `--muted`, `10.5px/600`; `.has-active` uses `--accent-soft`/`--accent-border`/`--accent`.
- Mobile (≤1023px): `.filters-head` and `.filters-toggle` shown; panel hidden unless `.filters-panel.open`.

### Table (`EventsTable.svelte`; shared `table.data`)

- `.table-wrap`: `overflow-x: auto`, `1px solid var(--border)`, radius `var(--radius)`, `--surface`.
- `table.data`: full width, `border-collapse: separate`, `border-spacing: 0`, `12.5px`.
- `th`: padding `7px 10px`, bottom border `--border`, background `--surface-2`, `--muted`, `10.5px`, weight `600`, letter-spacing `0.06em`, uppercase, left aligned, nowrap.
- `td`: height `var(--row-height)`, padding `5px 10px`, bottom border `--border-subtle`, `--surface`, `--text`, vertical middle, nowrap; last row has no border. `.num` right aligned with `tabular-nums`. Time cells and `.mono` cells use `--mono` (`time` `12px`).
- Row states: `.clickable` cursor pointer; hover cells `--surface-2`; `.selected` cells `--accent-soft`; `.clickable:focus-visible` outline `2px solid var(--accent); outline-offset: -2px` with cells `--surface-3`.
- Skeleton: `.skeleton-row td` on `--surface`; `.skeleton-bar` `10px` high, radius `4px`, linear-gradient `--surface-2` → `--surface-3` → `--surface-2`, `shimmer 1.4s linear infinite`; widths via `.short`/`.tiny`/`.wide`.
- Empty state: `.empty-state` centered, padding `32px 18px`, h3 `14px/600` `--text`, p `12.5px` `--muted` max-width `48ch`, optional `.btn`; `.empty-query` uses `--muted-strong`.
- Pagination: `.pagination` flex space-between wrap; `.page-info` `12px` `--muted` `tabular-nums`; `.page-buttons` `gap: 8px` with `.btn.btn-small`.
- Time column on ≤1023px is sticky `left: 0` with `box-shadow: 1px 0 0 var(--border)`, background follows row state.

### Category chip and outcome/status

- `.category-chip`: inline-flex, padding `1px 7px`, `1px solid var(--cat-bd, var(--border))`, pill radius `999px`, `var(--cat-bg, var(--surface-3))` background, `var(--cat-fg, var(--text))` color, `11px`, weight `600`, line-height `18px`, nowrap. Categories: Login (`cat-login`), DDL (`cat-ddl`), DML (`cat-dml`), Permission (`cat-permission`), Admin (`cat-admin`). `.cat-dot` is a `6px` circle using `var(--cat-fg, var(--muted))`.
- `.outcome`, `.status`: inline-flex, `gap: 5px`, `12px`, weight `500`, nowrap, `6px` dot in `currentColor`.
  - `.outcome.ok`, `.status.online`: `#6ee7a0`.
  - `.outcome.bad`: `#ff9a92`.
  - `.status.offline`: `--muted`.

### Drawer (`EventDrawer.svelte`)

- `.drawer-layer`: fixed inset `0`, `z-index: 50`; `.scrim` fixed full-screen `rgba(3, 6, 10, 0.68)`.
- `.drawer`: fixed right, top/bottom `0`, `width: min(480px, 100vw)`, flex column, `--surface`, `border-left: 1px solid var(--border)`, `box-shadow: -16px 0 40px rgba(0, 0, 0, 0.45)`, `animation: drawer-in-right 160ms ease-out`. Production markup: `role="dialog" aria-modal="true" aria-labelledby="event-drawer-title"`; close button focused on mount.
- `.drawer-header`: flex space-between, `gap: 12px`, padding `14px 16px`, bottom border `--border`; `.eyebrow` `10px` uppercase `--muted` (`Audit event`); h2 `16px/650` (`Event details`); `.icon-btn` close (`aria-label="Close event details"`).
- `.drawer-body`: flex 1, padding `14px 16px 24px`, `overflow-y: auto`; `.drawer-skeleton` bars height `12px`, `gap: 12px`.
- `.detail-meta`: flex wrap, `gap: 8px`, margin-bottom `12px` with category chip, outcome badge, optional `Refreshing…`.
- `.detail-grid`: `<dl>` with `1px solid var(--border-subtle)`, radius `var(--radius)`, overflow hidden; `.detail-row` grid `110px minmax(0, 1fr)`, `gap: 10px`, padding `7px 10px`, bottom border `--border-subtle` (last row none); `dt` `11px` uppercase `--muted`, letter-spacing `0.05em`; `dd` `12.5px`, wraps anywhere; `.detail-sub` `11px`, `margin-left: 8px`.
- `.raw-section`: `margin-top: 16px`; `.raw-head` with h3 `13px/600` and `.btn.btn-small` Copy JSON; `.raw-json` `<pre>` mono `11.5px`, line-height `1.55`, `tab-size: 2`, padding `12px`, `max-height: 46vh`, `--bg`, `1px solid var(--border)`, radius `var(--radius)`.
- Mobile (≤1023px): `.drawer` width `100%`, no left border.

### Global and accessibility rules

- `:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }` globally; table rows use `-2px` offset; inputs/selects use border `--accent` plus `2px` outline at `1px` offset; toggle track receives focus outline via `.toggle-input:focus-visible + .toggle-track`.
- `.sr-only`: standard visually-hidden pattern; `[hidden] { display: none !important; }`; `body.overlay-open { overflow: hidden; }`.
- `button:disabled { cursor: not-allowed; opacity: 0.45; }`.
- All animation and transitions collapse under `@media (prefers-reduced-motion: reduce)` to `0.001ms`, one iteration, and `scroll-behavior: auto`.
- Breakpoint: `max-width: 1023px` switches to mobile layout (hidden sidebar, mobile bar, collapsible filters, full-width drawer, sticky time column).
- Semantic roles in production: `<aside aria-label="Sidebar">`, `<header>`, `<main id="main-content">`, `nav` landmarks, `aria-current="page"` on active nav item, `role="alert"` on error banner, `aria-live="polite"` on table meta and copy status, `role="dialog" aria-modal="true"` on drawer and mobile nav, `tabular-nums` for numbers/times.
