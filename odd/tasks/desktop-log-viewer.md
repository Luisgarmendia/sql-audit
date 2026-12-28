# Desktop settings log viewer

## Specs
- S1 User request (verbatim): "mira esta seccion debe de ser mejor un visor porque no puedo estar entrando para ver los log"
- S2 Desktop `Ajustes › Registros` must show an embedded log viewer for the desktop log (`logging::log_path()`, normally `%LOCALAPPDATA%\SQL Audit Platform\logs\desktop.log`) instead of only the path and Open folder/Open log buttons: scrollable monospace log pane (mouse wheel, trackpad, PageUp/PageDown/Home/End and scrollbar/affordance), line wrapping or readable long lines, tail of current log (bounded safely, e.g. last ~1000 lines / 256 KiB, lossy UTF-8, never freeze on multi-MB file), auto-refresh about every 1–2 s while the Registros section is visible with follow-tail behavior (auto-scroll to bottom while new lines arrive; if user scrolls up, keep their position while content refreshes until they return to bottom or press Follow/Seguir), manual Refresh/Actualizar, Pause/Reanudar optional, Copy all (Copiar registro) to clipboard with brief copied feedback, and clear error/empty states (file missing, unreadable). Keep existing Open folder / Open log buttons and log path info; log rotation note stays. New UI text in ES + EN with dictionary parity.
- S3 Robustness/tests: pure helper in `logging.rs` to read current log tail bounded with tests for small/large files, line boundaries, invalid UTF-8, missing file; viewer state/actions tests (follow-tail on/off, refresh updates, copy text exact, pause) and existing tests stay green. Do not change logging format/rotation semantics.

## Tasks
- T1 (S2-S3) Implement embedded desktop log viewer + helpers/i18n/tests. Writer.
- T2 Release v0.1.82 (with desktop 411 fix already in 0.1.81? parent decides) notes/tests/CI/tag/Release. Parent.

## Log
- L1 User asked for in-app log viewer in Ajustes › Registros; spec S2-S3.
- L2 T1 completed: desktop log viewer implemented with lib tests 454 and bin tests 418; commit 2125500. T2 release notes prepared; pending parent sign/CI/tag/Release.
