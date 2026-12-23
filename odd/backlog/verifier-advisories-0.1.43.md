# Open advisories from the 0.1.43 verification
None blocks the release. From the independent verifier at 19a161c.

1. **Installers accept the first `Running`** (`agent-bin install`, `install-windows.ps1`). The buffer and event source open after it, so an agent that dies a moment later can be reported as installed and a legacy one removed. Require `Running` to hold for a few seconds. Read in code, not reproduced. Do first.
2. An update that crashes before the startup rollback (config, logging) is never rolled back.
3. The CI scenario `crashingUpdateRollsBack` would pass even if the guard failed; assert the guard result in the log.
4. A recovery list emptied on purpose (`actions= ""`) looks like never configured and gets restarts.
5. Coverage pruning: a clock set backwards near a 7-day window can repeat an alert; 100 rows per evaluation may lag behind heavy growth; the position resets on restart.
6. Case folding looks up past incidents of a rule without a usable index: measure with a large spray.
7. `restart_not_supported` gives its reason only as English text; add a reason code so the consoles translate it.
