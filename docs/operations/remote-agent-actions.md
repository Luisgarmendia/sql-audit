---
title: Remote agent actions
owner: TBD
sources:
  - control-plane/internal/api/agent_orders.go
  - control-plane/internal/store/agent_orders.go
  - control-plane/internal/store/migrations/0033_agent_orders.sql
  - control-plane/internal/store/migrations/0034_agent_order_outcomes.sql
  - control-plane/internal/factory/install_templates.go
  - agent/crates/agent-bin/src/recovery.rs
  - agent/crates/agent-bin/src/platform_windows.rs
  - agent/crates/agent-bin/src/platform_unix.rs
  - agent/crates/agent-bin/src/runner.rs
  - agent/crates/agent-bin/src/main.rs
  - agent/crates/agent-bin/src/service.rs
  - scripts/ci/agent-service.mjs
verified: 8b945da
status: current
---

# Remote agent actions

An administrator can ask a running agent to **restart** or to **read the database
inventory now**, without access to its server. API: `docs/api/http.md`.

## Requirements

- The agent is online (heartbeat within 2 minutes) and new enough to support the
  actions. Otherwise update it first, or act on the server.
- Restart needs the agent running as a service whose manager it has verified will
  start it again (below). Otherwise the agent does not offer it, and the console
  shows the reason and the manual command.

## When the agent will exit

The agent never exits for a restart order, a self-update or an update rollback unless
it has verified that it will be started again. It asks on every heartbeat and again
right before exiting.

| Host | Verified when |
| --- | --- |
| Windows | Its own service has the non-crash failure flag (`sc failureflag 1`), **every** recovery action is "Restart the service", no restart waits more than 5 minutes, and the start type is not Disabled. A third action "Take no action" does not count. |
| Linux | The agent is the main process of a systemd unit whose loaded `Restart` is `always` or `on-failure`, and neither `RestartPreventExitStatus` nor `SuccessExitStatus` lists exit status 1. |

| `restart_blocker` / `update_blocked` | Meaning |
| --- | --- |
| `not_a_service` | Run by hand, not by a service manager. |
| `recovery_not_configured` | The settings were read and would not start it again. |
| `recovery_unverified` | The settings could not be read. |

While blocked, a pending self-update waits: the agent logs why, and `GET /api/agents`
returns the reason in `update_blocked`. It is applied once the settings are fixed.

The same codes are the additive `restart_blocker` of the orders API:
`GET /api/agents/{id}/orders` includes it in an action entry when restart is
blocked with a known blocker, and a refused `POST` (`code: restart_not_supported`)
includes it in the error body; it is omitted when unknown or from older agents,
and `code`/`error` stay unchanged for legacy clients. The web and desktop
consoles localize the structured `restart_blocker` code first (ES/EN) and fall
back to parsing the legacy English `restart_not_supported` message for older
servers; the web console's POST refusal still uses that legacy message because
its API client exposes only the error text (the reloaded action list carries the
structured code).

### Windows services installed by a script

At each start the service repairs its own recovery settings and logs what it
changed: it creates restart actions only when none are configured **and the
non-crash failure flag is not set** (an older install that never configured
recovery), and sets the failure flag only when every action is a restart. An
empty action list with the failure flag is a deliberate operator choice: it is
left empty, and the agent then reports `recovery_not_configured`, does not
offer restart and blocks self-update (`update_blocked`) instead of silently
re-adding restarts. Reboot, run-command, "Take no action" and mixed lists are
an administrator's choice: nothing is changed and the flag is not set. It needs
the rights to repair (LocalSystem has them) and never touches another service.

An agent **older than this repair** cannot do it. If its service has no failure flag,
its self-update stops it and nothing starts it again. Before updating such an agent,
run on its server (elevated prompt):

```powershell
sc.exe failureflag 'SqlAuditAgent$<suffix>' 1
sc.exe failure 'SqlAuditAgent$<suffix>' reset= 86400 actions= restart/5000/restart/5000/restart/5000
```

Or run the `install-windows.ps1` of a fresh bundle, which also fixes services that an
older script registered without the `service` subcommand (see
`docs/operations/deploy-and-rollback.md`).

### When an update does not start

After three starts without reaching the control plane, the new version puts the
previous binary back **first**, even if the recovery is not verified: a version that
crashes on start must not stay on disk. The startup rollback check runs before
configuration validation and logging initialization in both the foreground and
service paths, so a version that reaches the threshold and also fails during
config or log startup is still rolled back; a verified rollback writes its
notice before logging is initialized (stderr in foreground/journal, `agent.log`
in the Windows service). It then exits
only when it will be started again; otherwise it keeps running and the previous
version takes effect at the next start.

The `agent-service` workflow checks these rules against the Windows service manager
and systemd on disposable CI runners (`scripts/ci/agent-service.mjs`). It is opt-in: it
runs when the `ci-completo` label is added to a pull request, or by hand on the branch
(`gh workflow run agent-service.yml --ref <branch>`); a new push does not run it again, so
remove and add the label again
(see [Continuous integration](release.md#continuous-integration)).

## States

`requested` → `received` → `done`, or `expired` 10 minutes after the request. An
expired order is never delivered. One order runs once, also across restarts. One
pending order per agent; one restart per 5 minutes.

- `not_possible`: the agent took a restart, found right before exiting that nothing
  would start it again, and stayed running.
- `cancelled`: a restart replaced a pending inventory read (a read that cannot finish,
  for example with SQL Server down, never blocks a restart). The restarted agent reads
  the inventory when it starts.

`read_inventory` is `done` after the database list reached the control plane; if the
read fails the order stays `received` until it expires.

## How long a restart takes

The agent takes the order on its next heartbeat (up to 30 s; longer while an
inventory read is running), stops cleanly and exits with an error so its service
manager starts it again.

| Host | Service manager wait | Usually back |
| --- | --- | --- |
| Linux (systemd `RestartSec=5`) | 5 s | under 1 minute |
| Windows, installed by this version | 5 s | under 1 minute |
| Windows, installed by an earlier `agent-bin install` | 60 s | about 90 s |

An update does not change the recovery settings of an existing Windows service;
reinstalling the agent does.

Buffered events and the audit cursor stay on disk and are sent after the restart.

## When the console cannot do it

The service is stopped or hung, or the agent is offline or too old. Run on the server
(`<suffix>` comes from the instance id; the API returns the exact command):

```powershell
Restart-Service -Name 'SqlAuditAgent$<suffix>'   # elevated PowerShell
```

```bash
sudo systemctl restart sqlaudit-agent-<suffix>
```

## Permissions for the database list

Run the instance's `agent-permissions` script. On SQL Server 2022 and later it grants
`CONNECT ANY DATABASE` and `VIEW ANY DEFINITION` (older versions get `CONTROL SERVER`).
`VIEW ANY DEFINITION` also exposes the source of views, procedures, functions and
triggers and the definitions of server objects; it does not allow reading table data.
