# Open advisories from the 0.1.43 verification
None blocks the release. From the independent verifier at 19a161c.

1. **Installers accept the first `Running`** (`agent-bin install`, `install-windows.ps1`). The buffer and event source open after it, so an agent that dies a moment later can be reported as installed and a legacy one removed. Require `Running` to hold for a few seconds. Read in code, not reproduced. Do first.
2. An update that crashes before the startup rollback (config, logging) is never rolled back.
3. The CI scenario `crashingUpdateRollsBack` would pass even if the guard failed; assert the guard result in the log.
4. A recovery list emptied on purpose (`actions= ""`) looks like never configured and gets restarts.
5. Coverage pruning: a clock set backwards near a 7-day window can repeat an alert; 100 rows per evaluation may lag behind heavy growth; the position resets on restart.
6. Case folding looks up past incidents of a rule without a usable index: measure with a large spray.
7. `restart_not_supported` gives its reason only as English text; add a reason code so the consoles translate it.

## Added at release preparation

- **DONE in 0.1.44** (per-audit file list and clock step back). **FIRST after 0.1.43 (user's design): per-audit file list.** Read only own files, keeping one
  position per audit GUID, and compare the files listed in the folder with those already read. An
  unknown file is read from the start if it belongs to this instance (`server_instance_name`); files
  of old audits are drained; a file that disappears unfinished raises a warning. Fixes two audits in
  one folder (3150 of 7202 rows lost live; `sqlserver.rs:307`, `sqlserver_paging.rs:205`) and a
  clock step back that hides a file (`sqlserver.rs` `source_sql`, paging order).
- **DONE in 0.1.44.** Backlog read cost on 343 MB: 215 s vs 113 s, and 80 s vs 31 s of CPU. A page query takes 2.7 s
  with a 66 MB grant; try a bounded `varbinary(n)` instead of `varbinary(max)`.
- Inventory with an invalid name: `sqlserver_inventory.rs:177` (the database shows an error) and
  `:322` (the whole instance list stops, the `read_inventory` order stays `received`, further
  orders get 409). Read names as `varbinary` and fail only that database.
- After an audit is dropped and recreated, `server-spec` fails with 50005 at the master
  specification bound to the old audit (`control-plane/internal/factory/scripts.go:465`).
- `health/monitor.go`: the unreadable-record notice and a real read error share `read_error`, so
  the second is not notified within 10 minutes.
- `store/incident_events.go`: the incident of an unreadable record lists no events.
- Recover the rows skipped by versions before 0.1.43 without duplicates (`.reread` stores
  everything again and re-fires alarms).
- **DONE in 0.1.44.** Regression test: identical repeated rows are all delivered at page sizes 1, 2, 3 and 50 across a
  restart.
- The desktop should show `statement_incomplete`.

## Open after 0.1.44

- The reading mode (fallback to the previous reading) is visible only in the agent log; it needs a
  field in `AuditHealth`.
- There is no agent lock on Linux.
- Idle CPU of 1.28 s per minute with 16 open files after a SQL Server restart on a quiet audit.
