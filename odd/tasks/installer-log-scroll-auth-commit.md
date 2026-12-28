# Installer log pane scroll/copy + IIS auth appcmd commit

## Specs
- S1 User request (verbatim): "mira esto [Image #1] no puedo ver el error y tampoco puedo escrolear ni copiar el log que salto arreglalo"
- S2 IIS provisioning bug from real log: at step IIS site authentication, appcmd exits 33: `Can not set attribute "enabled" to value "true". Reason: This configuration section cannot be used at this path. This happens when the section is locked at a parent level.` The anonymous/windows authentication site commands must commit to applicationHost.config (`/commit:apphost`), like `appcmd set config <site> -section:system.webServer/security/authentication/anonymousAuthentication /enabled:true /commit:apphost` and same for windowsAuthentication `/enabled:false /commit:apphost`; tests assert exact args and rollback behavior remains safe.
- S3 Installer output log pane must be usable: vertically scrollable with mouse wheel/trackpad and keyboard PageUp/PageDown/Home/End while visible on Install/Running/Failed screens; long lines wrap inside the pane so the full error can be read; auto-follow the tail while new output arrives, but user can scroll up to read earlier output without being forced back until they return to bottom; a visible "Copiar registro" button copies the complete log text to the system clipboard, plus Ctrl+C copies it when the log pane has focus (or globally on log screens when no text field is active), with brief copied feedback or status; errors on the failed screen remain visible and the log is never truncated by the viewport. All new copy in ES/EN with dictionary parity.
- S4 Release v0.1.81 notes/bump/sign/tests/CI/tag/Release/9 assets (parent).

## Tasks
- T1 (S2-S3) Fix IIS auth appcmd commit + implement scrollable/wrapping/copyable installer log pane with tests + i18n. Writer.
- T2 (S4) Release v0.1.81. Parent.

## Log
- L1 User screenshot/report S1; root causes/fixes S2-S3; release S4.
- L2 T1 complete by writer (173 platform_setup tests, parity 1, code committed by parent); T2 release notes/bump prepared; parent handles sign/CI/tag/Release.
- L3 Follow-up included in v0.1.81: desktop/TUI bodyless HTTP Content-Length fix (commit 42717df) addressing IIS HTTP 411 seen in remote settings; notes updated, parent signs/commits.
