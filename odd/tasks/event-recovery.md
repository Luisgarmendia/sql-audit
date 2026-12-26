# Recover rows skipped by pre-0.1.43 agents (event recovery)

Safe recovery of rows skipped by agent versions before 0.1.43: re-read surviving audit files without duplicating stored events, without re-firing alarms, and without losing legitimate repeated rows.

## Specs
- S1 Advisory (odd/backlog/verifier-advisories-0.1.43.md): "Recover the rows skipped by versions before 0.1.43 without duplicates (`.reread` stores everything again and re-fires alarms)."
- S2 Root facts: pre-0.1.43 single cursor skipped rows (shared-offset page loss fixed 0.1.43; second audit file moving cursor 3150/7202 fixed 0.1.44); surviving audit files must be re-read; deleted/rolled-off files are unrecoverable; server cannot know missing interior rows. `.reread` marker (`sqlserver.rs:1944-1963`) resets cursor with new sequence numbers → duplicates + alarm re-eval; keep `.reread` as explicit debug/re-read semantics, add safe recovery marker `<cursor>.recover`.
- S3 Design (parent-decided):
  - Proto: additive `bool recovered` on `AuditEvent` (next free field, default false for old agents).
  - Agent: `<cursor file>.recover` marker (parallel to `.reread`), sets persisted `recovering` flag in cursor, resets position like reread; while recovering every emitted event has `recovered=true`; flag persists across crashes/restarts and clears once the full pass completes (all due files drained); marker removed at start; logs a recovery notice. Real-time rows read during the pass also carry recovered=true; after clearing, normal events.
  - Server store: migration 0046 adds `recovered INTEGER NOT NULL DEFAULT 0` and `source_key TEXT` (nullable) on `audit_events`, backfills `source_key` for existing rows, index `(instance_id, source_key)`; normal ingest populates `source_key` (position key from `raw.file_name`/`audit_file_offset`/`sequence_number`, hex-encoded canonical; fallback content key from stable stored columns when position is missing) and `recovered=0`; recovered batches insert only rows whose multiset count exceeds existing count for `(instance_id, source_key)` (legitimate identical repeated rows preserved by counts; second recovery pass idempotent), inserted rows carry `recovered=1` and `source_key`.
  - Alarm suppression: rule evaluation, after_failures counting and first-seen learning exclude `recovered=1` rows; recovered rows remain visible in events/reports/coverage/evidence/export/archive (not added to archive record schema or event API/FTS).
  - No cleanup of duplicates already created by past `.reread` runs; documented limitation.
- S4 Tests: agent marker/flag/emission/clear/crash-resume; store migration/backfill/source_key/dedup multiset/idempotence/unchanged normal insert; rules no alarm/incident/first-seen for recovered while visible in queries; archive/report regression; suites green.
- S5 Docs: audit-ingestion data.md (`.reread` vs `.recover` procedure + limitations), grpc-audit.md (`AuditEvent.recovered`), api/http/features as needed; closure release v0.1.62 (notes ES, bump, tag, Release, 9 assets).

## Tasks
- T1 Proto `AuditEvent.recovered` + pb Go — done (d2c08e7; field 19; buf lint/breaking ok). (S3)
- T2 Agent recovery marker/cursor flag/emission + tests — done (9e93bea; workspace 276 tests, clippy/fmt). (S3, S4)
- T3 Go migration 0046, source_key, recovery multiset insert, ingest mapping + tests — done (68d0597; go test ./... + vet). (S3, S4)
- T4 Go alarm suppression (ruleConditions, successAfterFailures, first-seen) + tests — done (4d65672; go test ./... + vet). (S3, S4)
- T5 Docs + closure + publish v0.1.62 — done (6cfd8d5 notes, 9f718a2 bump, 3defdce docs; ci-linux 51955292056 green; Release 51955573441 success; gh release v0.1.62 9 assets; main only, clean). (S5, S4)

## Log
- L1 User: "Recuperación de filas saltadas pre-0.1.43: DEFERRED (documentada en el triage). Este como lo hacemos"
- L2 Exploration (explorer): pre-0.1.43 skipped rows cause; event raw carries file_name/audit_file_offset/sequence_number since early versions; store has only id/sequence unique; alarm engine runs periodic Evaluate (not per-ingest) over ruleConditions/after_failures/first-seen; `.reread` agent-side only; recommended proto recovered flag, `.recover` marker + cursor flag, migration with recovered + source_key multiset dedup, rules filters recovered=0; archive/FTS unaffected.
- L3 Published v0.1.62 (tag 3defdce): safe recovery `.recover` marker per cursor path, persisted Cursor.recovering, recovered=true events, complete-pass criterion, bypass backoff; migration 0046 recovered/source_key/backfill/index; multiset dedup (400-key chunks) idempotent; alarm exclusion in ruleConditions/successAfterFailures/firstLoginConds while visible in events/reports/evidence/coverage/archive; docs + notes. Verification: closure suites all exit 0 (agent workspace, go test ./..., go vet, desktop cargo test, web tests); CI green; Release success; 9 assets. Residual: old `.reread` duplicates not cleaned; deleted/rotated audit files unrecoverable (documented); docs/features/audit-log/data.md still lacks recovered/source_key/index row (stale outside surfaces).
