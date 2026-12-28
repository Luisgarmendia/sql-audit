# IIS certificate picker in the setup wizard

## Specs
- S1 User request (verbatim): "pero porque tengo que poner una huella mucho tramite, el instalador me debe de dar ami cual seleccionar y que cumpla con todo. esque para mi el instalador debe de ser lo mas practico para instalar, y ayudarme ami como usuario en el proceso"
- S2 Wizard IIS mode discovers LocalMachine\My certificates for the current public host (from PUBLIC_URL) and shows a practical selection UI: eligible certificates (private key, valid dates, Server Authentication EKU, SAN/CN host match) are listed with readable name + thumbprint + expiry and can be selected by click/Enter/Space; the selected certificate fills `iis_cert_thumbprint` (preflight unchanged). If current thumbprint is empty or not eligible and exactly one eligible cert exists, auto-select it; if several eligible, keep a valid current selection or let the user pick. Invalid certificates may be shown disabled with a short clear reason (e.g. lacks Server Authentication, no private key, expired, host mismatch) so the user understands why they cannot be used. A visible refresh control rescans; scanning must not show any console/PowerShell window (hidden PowerShell CREATE_NO_WINDOW on Windows) and must never output private keys. Changing PUBLIC_URL/host updates eligibility without requiring a rescan (filter cached probes) or rescans safely. If scanning fails, show a clear Spanish message and keep manual/unattended path available; no panic.
- S3 Helpful UX/i18n: all new copy in ES (default) and EN with dictionary parity; existing IIS preflight/provision semantics unchanged; unattended `IIS_CERT_THUMBPRINT` still works; tests cover cert list script/parser, eligibility filter/reasons, auto-selection, selection click/keyboard, no valid certs message, refresh, and existing tests stay green.
- S4 Release v0.1.80: notes/bump/sign, closure tests, CI, tag, Release and 9 assets verification (parent).

## Tasks
- T1 (S2-S3) Implement certificate discovery/parsing + wizard picker/auto-selection/i18n/tests. Writer.
- T2 (S4) Release v0.1.80. Parent.

## Log
- L1 User asked for practical installer certificate selection instead of pasting a thumbprint (S1); design S2-S3; release S4.
- L2 T1 complete by writer (166 platform_setup tests, parity 1 passed; change committed after parent); T2 release notes prepared, parent handles sign/CI/tag/Release.
