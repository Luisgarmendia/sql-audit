# Streaming disk-based backups (v0.1.65)

## Specs
- S1 User report (verbatim): "[Image #1]" (desktop UI Screenshot, Ajustes › Copia de seguridad): "Frase de contraseña configurada en el servidor; las copias se cifran." / "Estado: error" / "Último error: build backup archive: database too large for an in-memory backup" / "No se pudo crear la copia: El plano de control devolvió HTTP 500 para /api/backups/run: failed to create backup".
- S2 Current limitation: `control-plane/internal/api/storage.go` caps database+WAL at `defaultMaxBackupDBBytes = 1<<30` and builds the ZIP in a `bytes.Buffer`, then `backup.Encrypt` builds the whole ciphertext in memory again; scheduled and run-now backups pass `[]byte` through `writeBackupAtomic`. Databases over 1 GiB (or even smaller with WAL + ciphertext memory) cannot be backed up; the only workaround is stopping the service and copying the data directory.
- S3 Requirement: backups must work for databases larger than 1 GiB without holding the archive/ciphertext in memory. Build the ZIP and encrypted `.sqlbackup` on disk in bounded chunks; return/download and scheduled writes stream from/to files; restore must still authenticate the whole file before modifying the live data directory and must still accept existing v1 `.sqlbackup` and legacy plain `.zip` files.
- S4 Format: keep v1 `.sqlbackup` decrypt support unchanged. New encrypted files use format version 2 (same magic, KDF id/params, salt and base nonce); plaintext is encrypted in fixed bounded chunks (1 MiB) with AES-256-GCM using unique per-chunk nonces and AAD binding the header, chunk index and final flag; a final empty chunk authenticates end-of-file so truncation/reordering/trailing bytes fail with the same wrong-passphrase/corrupted error; header/length fields bounds-checked before allocation.
- S5 Behavior: remove the in-memory cap and `database too large for an in-memory backup` error; no new artificial size cap (limits are disk space and filesystem); on failures temporary plaintext/ciphertext files are removed; scheduled backups write atomically via a temp file in the destination directory; manual `POST /api/backup` response headers/status remain the same when successful and `400` validation/`500 failed to create backup` error conventions remain.
- S6 Scope: Go backend (`internal/backup`, `internal/api/storage.go`, `internal/api/backup_schedule.go`, restore CLI) and tests; docs (backup-and-restore, http, errors, config, data-classification, storage-and-retention) and release notes follow separately.

## Tasks
- T1 (S1-S5) Implement streaming ZIP/encrypt/decrypt path and use it in manual backup, scheduled/run-now backups and restore; remove in-memory cap; tests for v1 compatibility, v2 chunked roundtrip/corruption/truncation/wrong passphrase/reordered chunks, large multi-chunk streaming, atomic cleanup and API/scheduled behavior. Commit.
- T2 (S6) Docs and release notes/bump v0.1.65 + publish. Pending.

## Log
- L1 User report verbatim (S1).
- L2 Root cause confirmed: `defaultMaxBackupDBBytes = 1<<30` (`control-plane/internal/api/storage.go:245`) and in-memory ZIP + encrypt; fix scope S3-S5 proposed for v0.1.65.
- L3 T1 done commit f3f55d7 (streaming v2 format, disk staging, manual/scheduled/restore, tests; go test ./... + vet green); docs commit ccafd70; release notes 3d90ef4/b002fce; nfr.md fix latest docs commit.

- L4 v0.1.65 published: commits f3f55d7 (backups v2), 3d90ef4/b002fce (notes/bump), ccafd70 (backup docs), bdd09c8 (spec), f319966 (desktop settings rail), 68e2870/ecdedd0 (web settings rail + bundle), 3359b84 (tracking), a429af8 (flaky test fix); final ci-linux on a429af8 green (rerun after flaky test fix); tag v0.1.65 at a429af8; Release success; gh release v0.1.65 has 9 assets.
