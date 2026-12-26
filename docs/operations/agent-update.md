---
title: Agent self-update
owner: TBD
sources:
  - control-plane/internal/store/agents.go
  - control-plane/internal/ingest/ingest.go
  - control-plane/internal/ingest/update.go
  - agent/crates/agent-core/src/update.rs
  - agent/crates/agent-core/src/apply.rs
  - agent/crates/agent-bin/src/main.rs
  - agent/crates/agent-bin/src/runner.rs
  - agent/crates/agent-bin/src/service.rs
verified: 8b945da
status: current
---

# Agent self-update

How a SQL Audit agent applies a staged update of its own binary, confirms it
and rolls it back. Staging (download and verification) is described by the
agent update RPCs; this page covers what happens once a binary is staged.
The control plane names a version in the heartbeat response:
`HeartbeatResponse.apply_update_version` is the agent's operator-set update
target (`POST /api/agents/{id}/update`) while the reported `agent_version` is
strictly older than it (`version.StrictlyNewer`) and the target equals the
version of the currently served binary; otherwise it is empty, and a heartbeat
reporting the target or a newer version clears the stored target
(`control-plane/internal/store/agents.go` `ResolveAgentUpdateTarget`,
`control-plane/internal/ingest/ingest.go` `Heartbeat`). The agent stages the
named version and applies it once the staged file verifies (see Apply below).
See the [HTTP API](../api/http.md#instances-agents-and-databases) and
[gRPC API](../api/grpc-audit.md#heartbeat).

## Which binary the agent gets (per OS and architecture)

Both update RPCs (`GetAgentUpdateInfo`, `DownloadAgentUpdate`) carry the gRPC metadata
`x-agent-os` and `x-agent-arch` with the agent's own platform in Go spelling (`windows` /
`linux` / `darwin`, `amd64` / `arm64`). controld serves the matching binary from
`--agent-binary-dir` (default `<data-dir>/agent-bin`), looking in this order, first in the
configured directory and then in `agent-bin/` next to the controld executable:

1. `<dir>/<os>-<arch>/<name>` - for example `linux-amd64/agent-bin`,
   `windows-amd64/agent-bin.exe` (`agent-bin.exe` on Windows, `agent-bin` elsewhere);
2. `<dir>/<name>` - the original flat layout, **only for the architecture controld itself
   runs on**, because a flat file carries no architecture. Existing Windows installations
   keep working unchanged.

An agent that sends no metadata (an older agent) gets controld's own platform, as before.
Malformed metadata (anything other than lowercase letters, digits and `_`, or only one of
the two keys) is rejected with `InvalidArgument`. A platform with no binary answers
`Unavailable` naming the file it looked for, and the agent keeps running its current version.

The version announced for a binary of another platform than controld's cannot be learned by
running it, so controld announces its own product version (a release builds every binary
from the same version). The agent still runs the downloaded file with `--version` before
staging and before applying (see below), so a wrong announcement is rejected, not applied.
The sha256 and size are always those of the exact served bytes.

To serve Linux agents from a Windows host (or the reverse), extract the agent tarball of the
release into the per-platform directory, for example:

```sh
mkdir -p <agent-binary-dir>/linux-amd64
tar -xzf sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz --strip-components=1 -C <agent-binary-dir>/linux-amd64 \
  sqlaudit-agent-X.Y.Z-linux-amd64/agent-bin
```

The agent downloads from the control plane over mTLS and never from GitHub; a new version
reaches agents once the matching binary is in the directory controld serves.

## Files

All state sits in `agent-update/` under the agent data directory (the parent
of the disk buffer), next to the binary the agent runs:

| File | Meaning |
| --- | --- |
| `agent-bin.exe.staged` + `staged.json` | Verified download and its version, size and sha256. |
| `pending.json` | `{"from":"<old>","to":"<new>","attempts":N}` while the new binary is unconfirmed. |
| `rejected.json` | `{"versions":[...]}` rolled back or version-mismatched versions; never staged or applied again, a newer version is. |

Next to `agent-bin.exe` the agent keeps `agent-bin.exe.previous` (the binary
before the last update) and, after a rollback, `agent-bin.exe.failed`.

## Apply

When a heartbeat response names a version equal to the staged version, the
agent re-verifies the staged file's size and sha256, then:

1. stops collection and reporting through the normal shutdown path (an
   in-flight flush completes, an in-flight download is cancelled; the disk
   buffer is kept);
2. copies the running `agent-bin.exe` to a temp name, verifies the copy and
   renames it to `agent-bin.exe.previous`, so a valid `.previous` exists
   before and after the swap;
3. writes `pending.json` with `attempts` 0, before touching the executable,
   so a new binary is never untracked;
4. renames `agent-bin.exe` to `agent-bin.exe.replaced` and moves the staged
   file to `agent-bin.exe`;
5. exits with a non-zero code.

Any other named version, a rejected version or a failed re-verification
applies nothing and is logged. If a step fails, the agent tries to restore the
original `agent-bin.exe` (rename `.replaced` back, then copy `.replaced`,
then copy `.previous`; every fallback is tried even if an earlier one fails),
removes `pending.json` only once the original is back, and keeps running the
current version. The only moment without an `agent-bin.exe` is between step 4's two
renames; a crash there, or a restore where every fallback fails, can leave no
`agent-bin.exe`, and a crash or failure in the middle of a copy fallback can
leave a partial, non-runnable file. In that case the agent logs the exact state of
`agent-bin.exe`, `.replaced`, `.previous` and the staged file, and
`pending.json` stays. Recover by copying `agent-bin.exe.previous` to
`agent-bin.exe` (see Manual rollback). The service is never removed or
re-registered; leftover `.replaced` and `*.tmp` files are removed at the next
start.

## Version check of the binary (S42)

The announced version is only a claim; the binary itself is asked. Before a
download is staged and again before it is applied, the agent runs the file with
`--version` (10 second limit) and proceeds only when the printed version equals
the announced one. A mismatch, a timeout or a failed start stages and applies
nothing, removes the downloaded file (and `staged.json`), records the announced
version in `rejected.json` and logs both versions, for example
`update binary reports version 0.1.0, announced 0.2.0`. A newer version that is
not rejected is still staged and applied normally.

## Startup that finds the old version (S43)

When `pending.json` has `from` equal to the running version and `to` different
from it, the swap put back a binary of the old version. The agent records `to` in
`rejected.json`, removes `pending.json`, logs it and keeps running; it never
tries that version again. This is not a rollback and does not exit.

## Restart through service recovery

The agent exits as a service failure, so the Windows service
`SqlAuditAgent$<suffix>` (the service of that instance; `<suffix>` is derived from the instance id, see [one service per instance](runbooks/reinstall-an-agent.md#several-instances-on-one-host)) is restarted by its configured recovery action, after
about 60 seconds. The Service Control Manager logs this as a service
failure exit (service-specific code 1) in the System event log, and the agent
log records `agent updated to <version>; exiting so service recovery restarts it`.
This is expected, not a crash.

## Confirmation and automatic rollback

On start, when `pending.json` targets the running version, the agent
increments `attempts` before connecting. This check runs before configuration
validation and logging/tracing initialization, in both the foreground and
Windows service paths, using the data directory derived from `BUFFER_PATH` and
the config file path without requiring a valid configuration. An update that
reaches the rollback threshold and also fails during config or logging startup
is therefore rolled back first; a verified rollback writes its notice before
exiting to stderr in a foreground/journal run or to `agent.log` in the Windows
service (for example `previous agent version restored; the restart guard
verified that service recovery will start the agent again`). The applier is
reused for the rest of
the run, so a process start is counted once. The first successful heartbeat
confirms the update: `pending.json` is removed and `agent-bin.exe.previous` is
kept.

Confirmation is final for the running process: if removing `pending.json`
fails, it is retried on later heartbeats and the 10-minute timeout does not
apply any more.

The agent rolls back when `attempts` exceeds 3, or when 10 minutes pass after
start without a successful heartbeat while unconfirmed. The same rollback runs
at the early startup check when `attempts` already exceeds 3. It records the
version in `rejected.json`, copies `agent-bin.exe.previous` to a temp name,
renames the running binary to `agent-bin.exe.failed` and the copy to
`agent-bin.exe` (if that rename fails it falls back to copying `.previous`,
then to putting the failed binary back), removes
`pending.json` and exits non-zero so service recovery restarts the previous
binary.

Failure behavior of the rollback:

- `pending.json` is removed only when the rollback succeeded.
- When the copy of `.previous` cannot be made, `agent-bin.exe.previous`
  itself is moved into place, so it is no longer kept afterwards.
- A crash between `agent-bin.exe` → `.failed` and the restored copy →
  `agent-bin.exe` leaves no `agent-bin.exe`, like the apply crash window.
  Recover by copying `agent-bin.exe.previous` to `agent-bin.exe` (see
  Manual rollback).
- If every rollback fallback fails, `agent-bin.exe` is absent, `.failed` and
  `.previous` remain, `pending.json` is kept and the file state is logged.
  Recover the same way.
- A crash or failure in the middle of a copy can leave a partial,
  non-runnable file at the copy's destination, including `agent-bin.exe`
  during a copy fallback. Re-copy from `.previous` (or `.failed`).
- A rollback or a failed restore ends in a non-zero service exit (service
  specific code 1), and recovery restarts the service after about 60 s.

## Manual rollback

To go back to the previous version by hand, on the database server:

1. Stop the service: `sc stop 'SqlAuditAgent$<suffix>'`.
2. Rename the running `agent-bin.exe` to `agent-bin.exe.failed` and
   `agent-bin.exe.previous` to `agent-bin.exe`.
3. Delete `agent-update\pending.json` if it exists, and add the bad version to
   `agent-update\rejected.json` (`{"versions":["X.Y.Z"]}`) so it is not
   applied again.
4. Start the service: `sc start 'SqlAuditAgent$<suffix>'`.

If an update misbehaves (agent restart loop, partial host upgrade, stale
target), see [Update troubleshooting](update-troubleshooting.md).
