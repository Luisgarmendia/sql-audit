# Installer timezone selector (v0.1.75)

## Specs
- S1 User request (verbatim): "la zona horaria debe de ser un selected o algo asi"
- S2 Platform setup wizard timezone field (`Item::Timezone`, currently free text) becomes a real select/dropdown control in Server/Full role config: shows current selection (or "Mantener la actual / Keep current" for empty), opens an accessible option list of valid IANA timezones (full list parity with control-plane `reports.TimeZoneNames`, including America/Tegucigalpa and all offered zones), supports mouse click, keyboard (Enter/Space opens, arrows move, typing filters/jumps, Enter selects, Escape closes, Tab moves on), scrolls long list, highlights current, respects theme/panel geometry. Quiet mode `PLATFORM_TIMEZONE=...` still validated via existing `validate_iana_timezone`; invalid values still rejected. No timezone text editing in the wizard.
- S3 Validation/tests: pure timezone list constant extracted from `control-plane/internal/reports/timezones.go` (sorted unique, includes default), selector state/open/filter/move/select/clear helpers unit-tested; form apply/validate unchanged; quiet parser/tests unchanged; `sqlaudit-platform-setup` tests green, lib i18n parity green; ES/EN labels for dropdown ("Zona horaria", "Mantener la actual", search placeholder/filter, no matches) with parity.
- S4 Release v0.1.75: docs/config/local-setup mention selector (quiet key unchanged), CHANGELOG notes/bump/embedded copy, closure suites, publish (tag/Release 9 assets).

## Tasks
- T1 (S2-S3) Implement timezone selector + full zone list + tests. Writer; allowed desktop/src/bin/platform_setup/**, desktop/src/i18n/tables/platform_setup.rs.
- T2 (S4) Docs/notes/bump v0.1.75, suites, publish. Parent.

## Log
- L1 User request S1; scope S2-S4.
- L2 Addendum (same release v0.1.75): file fields in the wizard (TLS cert, TLS key, client CA, server CA) must be selectable via a Browse/Examinar button (native Windows file picker, filters for PEM/CRT/CER/KEY; typed/pasted path still allowed; non-Windows fallback clear message); all text/file fields show an info icon (i) with description of what belongs there (tooltip and/or clickable hint, ES/EN); HTTPS default port becomes 443 (not 8443): wizard default/auto HTTPS bind `0.0.0.0:443`, PUBLIC_URL examples `https://host` (port 443 implicit), firewall opens 443; custom ports remain allowed when explicitly entered; docs/examples updated from :8443 to 443.

- L3 v0.1.75 published: commit 2e6f9b8 (timezone select, browse, info, 443) + notes/bump/docs cb7baa1/1124459/d96aa5b; CI green on d96aa5b; tag v0.1.75; Release success 16m11s; gh release v0.1.75 9 assets verified.
