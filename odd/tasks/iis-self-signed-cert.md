# Installer self-signed IIS certificate creation

## Specs
- S1 User request (verbatim): "O sea: la CA no se crea sola; se elige el certificado de la máquina. Si querés, el próximo paso puede ser agregar al asistente un botón “Crear certificado autofirmado” para que el instalador lo genere él mismo cuando no haya ninguno válido, sin usar PowerShell. esto seria bueno y que se cree todo y se llene todo lo necesario"
- S2 In the setup wizard IIS mode certificate picker, add a visible button "Crear certificado autofirmado" / "Create self-signed certificate" that:
  - Requires a valid IIS public host from PUBLIC_URL (https://host[:port]); if missing/invalid show clear error asking for PUBLIC_URL.
  - Runs hidden PowerShell (CREATE_NO_WINDOW, -NoProfile -NonInteractive -ExecutionPolicy Bypass, -WindowStyle Hidden) `New-SelfSignedCertificate` into `Cert:\LocalMachine\My` for the current host with SAN DNS=host, `-Type SSLServerAuthentication` (so EKU 1.3.6.1.5.5.7.3.1), `-KeyExportPolicy Exportable`, friendly name "SQL Audit Platform <host>", validity 1 year; no console window, never outputs private key. Quote/escape host safely; validate host first. Failure (e.g. not elevated/NTE_PERM) shows clear Spanish/English error without panic.
  - On success: automatically refresh the certificate list, auto-select the new certificate (fills `iis_cert_thumbprint` used by preflight/install), show success feedback and the certificate details; if the same host already has a valid certificate, still allow creating a new one (button explicit) and select the new cert; no accidental creation on mode switch (only on button click).
  - Also export the public certificate (no private key) as PEM to a stable readable path under the platform data dir (e.g. `<DATA_DIR>/portal-selfsigned.pem`, or if DATA_DIR unavailable config fallback) and show that path in the picker/success note so clients can use it for the desktop CA certificate (or import into Trusted Root). Export failure should not undo cert creation; report warning with path/error. Do not write private key anywhere. Keep existing manual selectable list/invalid reasons/refresh and unattended `IIS_CERT_THUMBPRINT` behavior; preflight/provision semantics unchanged.
- S3 All new UI copy ES/EN with dictionary parity; tests cover script/command quoting/hidden flags, PEM export parse, success refresh/auto-select, missing host error, command failure error, i18n parity; existing platform_setup tests green.
- S4 Release v0.1.82 includes this plus desktop log viewer and desktop HTTP 411 fix notes/CI/tag/Release (parent).

## Tasks
- T1 (S2-S3) Implement self-signed certificate creation button/backend/export/i18n/tests. Writer.
- T2 (S4) Release v0.1.82. Parent.

## Log
- L1 User requested one-click self-signed cert creation filling everything needed; spec S2-S3.
- L2 T1 completed: 181 platform_setup tests passed with parity 1; code committed by parent. T2 release notes prepared.
