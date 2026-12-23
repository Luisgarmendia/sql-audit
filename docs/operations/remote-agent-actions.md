# Remote agent actions

An administrator can ask a running agent to **restart** or to **read the database
inventory now**, without access to its server. API: `docs/api/http.md`.

## Requirements

- The agent is online (heartbeat within 2 minutes) and new enough to support the
  actions. Otherwise update it first, or act on the server.
- Restart needs the agent running as a service (Windows service, or a systemd unit).
  A foreground agent does not offer it.

## States

`requested` → `received` → `done`, or `expired` 10 minutes after the request. An
expired order is never delivered. One order runs once, also across restarts. One
pending order per agent; one restart per 5 minutes.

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
