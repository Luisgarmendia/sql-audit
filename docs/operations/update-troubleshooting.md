---
title: Update troubleshooting
owner: TBD
sources:
  - agent/crates/agent-bin/src/runner.rs
  - agent/crates/agent-bin/src/main.rs
  - agent/crates/agent-core/src/apply.rs
  - agent/crates/agent-core/src/update.rs
  - control-plane/internal/api/agent_update.go
  - control-plane/internal/update/check.go
  - control-plane/internal/update/lastapply.go
  - control-plane/internal/packhost/packhost.go
  - desktop/src/app.rs
verified: 932eb39
status: current
---

# Update troubleshooting

Manual fixes for host and agent updates, taken from the 0.1.20 field incident
and the 0.1.21 field test. How the update works is in
[Agent self-update](agent-update.md) and [Release](release.md); this page is
what to do when it goes wrong. Run every command from an **elevated**
PowerShell (see [Diagnostics notes](#6-diagnostics-notes)).

| # | Symptom | Section |
| --- | --- | --- |
| 1 | Agent restarts every ~90 s | [Agent update loop](#1-agent-update-loop) |
| 2 | Desktop shows a failed last apply, or component versions differ | [Partial host upgrade](#2-partial-host-upgrade) |
| 3 | Row shows "actualización pendiente → old version", no "Actualizar agente" | [Stale agent target](#3-stale-agent-target) |
| 4 | Agent ignores the update for up to an hour | [Agent does not stage](#4-agent-ignores-the-update-for-up-to-an-hour) |
| 5 | Host does not show a new version | [Host update check](#5-host-does-not-show-a-new-version) |

## 1. Agent update loop

Fixed in 0.1.21 (a staged binary whose version differs from the target is
rejected, and a mismatched `pending.json` is rolled back). An agent **older
than 0.1.21** still loops and must be stopped by hand.

**Symptom.** `C:\Program Files\SQL Audit Platform\agent\logs\agent.log`
repeats about every 90 s:

```text
agent updated to X; exiting so service recovery restarts it
```

and after each restart:

```text
ignoring update request
```

with `version=X` and `error=update not applied: no staged update`.

**Confirm.**

```powershell
$u = 'C:\Program Files\SQL Audit Platform\agent\agent-update'
Get-Content "$u\pending.json"    # from == running version, to != running version
& 'C:\Program Files\SQL Audit Platform\agent\agent-bin.exe' --version
Select-String -Path 'C:\Program Files\SQL Audit Platform\agent\logs\agent.log' -Pattern 'exiting so service recovery restarts it' | Select-Object -Last 3
```

The loop is confirmed when `from` equals the running version and `to` (X)
does not: the binary that was swapped in is not X, so it never confirms.

**Fix.** Reject X, drop the pending state and the staged file, start the
service. Replace `X` with the `to` version.

```powershell
$u = 'C:\Program Files\SQL Audit Platform\agent\agent-update'
$a = 'C:\Program Files\SQL Audit Platform\agent'
Stop-Service 'SqlAuditAgent$<suffix>' -Force
[IO.File]::WriteAllText("$u\rejected.json", '{"versions":["X"]}', (New-Object Text.ASCIIEncoding))   # ASCII, no BOM
Remove-Item "$u\pending.json" -ErrorAction SilentlyContinue
Remove-Item "$a\agent-bin.exe.staged" -ErrorAction SilentlyContinue
Start-Service 'SqlAuditAgent$<suffix>'
```

Do not use `Set-Content -Encoding UTF8` in Windows PowerShell 5.1: it writes a
BOM. If `rejected.json` already lists versions, keep them in the array.

**Verify.**

```powershell
Start-Sleep 120
Select-String -Path "$a\logs\agent.log" -Pattern 'was rolled back and is rejected' | Select-Object -Last 2
(Get-Service 'SqlAuditAgent$<suffix>').Status      # Running, with no new restart
```

The log shows `version X was rolled back and is rejected` and
`agent updated to X; exiting...` no longer appears. A newer version than X is
still staged and applied normally.

**Undo.** Delete `$u\rejected.json` (or only X from the array) and restart the
service; X can be staged again.

## 2. Partial host upgrade

**Symptom.** The desktop shows a failed last apply, or `controld`, the
desktop console and the served `agent-bin.exe` report different versions
(the 0.1.20 case: `controld.exe` was new, `sql-audit-desktop.exe` stayed old
because the exiting desktop still held it open, and `agent-bin.exe` was never
replaced).

**Confirm.**

```powershell
$log = 'C:\ProgramData\SQL Audit Platform\platform\logs\platform-setup.log'
Select-String -Path $log -Pattern 'result:' | Select-Object -Last 1
Select-String -Path $log -Pattern '\[FAIL\]' | Select-Object -Last 5
```

`result: failed` with the `[FAIL]` lines before it (for example a copy that
failed with `os error 32`) confirms it. Compare the installed files with the
manifest of the release (`sqlaudit-platform-setup-X.Y.Z.manifest.json`, with
`files[].name` and `files[].sha256`):

```powershell
$m = Get-Content .\sqlaudit-platform-setup-X.Y.Z.manifest.json -Raw | ConvertFrom-Json
$m.files | Format-Table name, sha256
Get-FileHash '<install dir>\controld.exe', '<install dir>\sql-audit-desktop.exe',
  '<install dir>\sqlaudit-tui.exe',
  'C:\ProgramData\SQL Audit Platform\platform\agent-bin\agent-bin.exe' -Algorithm SHA256
```

`<install dir>` is the folder of the `SqlAuditPlatformControl` service binary:
`(Get-CimInstance Win32_Service -Filter "Name='SqlAuditPlatformControl'").PathName`.
A hash that differs from the manifest entry of the same file is a file that
was not upgraded.

**Fix.** Close the desktop console, then run the published installer of the
target version again (download it from the release and check it against its
`.sha256` first, see [Release](release.md)). The 0.1.21 and later installers
wait for the stopped processes, retry locked files, rename a still-locked
destination aside, and roll the whole upgrade back if any file fails (all or
nothing). A host on 0.1.20 or older upgrades with the old installer logic, so
close the desktop before running it.

**Verify.** The last `result:` line of `platform-setup.log` is `result:
success`, the hashes above match the manifest, and the desktop footer shows
the target version with no failed last apply.

## 3. Stale agent target

Known gap until T12 (`odd/tasks/auto-update.md`): a stored target that is no
longer the served version hides the button.

**Symptom.** The agent row shows `actualización pendiente → <old version>`
and no "Actualizar agente" button.

**Confirm.** The version in the row is older than the one the host serves
(the `controld.exe` version).

**Fix.** Re-target with the admin token. Read it without storing it in the
history:

```powershell
$sec = Read-Host 'Admin token' -AsSecureString
$tok = [Net.NetworkCredential]::new('', $sec).Password
$id  = '<agent id>'
Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:8080/api/agents/$id/update" `
  -Headers @{ Authorization = "Bearer $tok" }
```

Expected response (HTTP 202): `{"agent_id":"<agent id>","target_version":"<served version>"}`.
`409 agent is up to date` means the agent already runs the served version;
`404 agent not found` means a wrong id.

To clear a target instead (HTTP 204, no body):

```powershell
Invoke-RestMethod -Method Delete -Uri "http://127.0.0.1:8080/api/agents/$id/update" `
  -Headers @{ Authorization = "Bearer $tok" }
```

**Verify.** The row shows `actualización pendiente →` the served version;
continue with [section 4](#4-agent-ignores-the-update-for-up-to-an-hour).
Drop the token afterwards: `Remove-Variable tok, sec`.

## 4. Agent ignores the update for up to an hour

Known gap until T12: the agent stages a download only at startup and then
hourly, not when the target is set.

**Symptom.** The agent log shows, while the target is X:

```text
ignoring update request
```

with `version=X` and `error=update not applied: no staged update`.

**Confirm.** `agent-update\staged.json` and `agent-bin.exe.staged` do not exist.

**Fix.** Restart the service. `Start-Service` does nothing on a running
service, so use:

```powershell
Restart-Service 'SqlAuditAgent$<suffix>' -Force
Start-Sleep 150
```

**Verify.** The log shows, in order:

```text
agent update staged; it will be applied by the operator trigger     (version=X)
agent updated to X; exiting so service recovery restarts it
starting agent ...
agent update confirmed by a successful heartbeat                    (version=X)
```

Service recovery restarts the agent about 60 s after the exit. If instead the
loop of [section 1](#1-agent-update-loop) appears, apply that fix.

## 5. Host does not show a new version

**Symptom.** A release is published but the desktop does not show it.

**Cause.** The host checks GitHub at startup and then hourly. "Buscar
actualización" only re-reads the cached status; it does not query GitHub.

**Fix.** Force a check by restarting the host service:

```powershell
Restart-Service SqlAuditPlatformControl
```

**Verify.** After a few seconds "Buscar actualización" shows the new version.
A 404 on `latest.json` shows `no update descriptor published`: the latest
release has no update descriptor, so there is nothing to find (publish it, see
[Release](release.md)).

## 6. Diagnostics notes

- The agent directory (`C:\Program Files\SQL Audit Platform\agent`) and the
  data directories are readable only by SYSTEM and Administrators. Use an
  elevated PowerShell; from a normal one the files look missing.
- A non-elevated `Get-Service` can be misleading; check
  `(Get-Service 'SqlAuditAgent$<suffix>').Status` and `sc.exe query` elevated.
- Agent log: `C:\Program Files\SQL Audit Platform\agent\logs\agent.log`.
  Host setup log: `C:\ProgramData\SQL Audit Platform\platform\logs\platform-setup.log`.
- Version of an agent binary: `agent-bin.exe --version` prints it and exits.
- Version strings of any binary that cannot be run (for example a served or
  staged file):

  ```powershell
  $f = 'C:\ProgramData\SQL Audit Platform\platform\agent-bin\agent-bin.exe'
  [regex]::Matches([IO.File]::ReadAllText($f, [Text.Encoding]::GetEncoding(28591)), "0\.1\.\d\d") |
    Group-Object Value | Select-Object Name, Count
  ```
