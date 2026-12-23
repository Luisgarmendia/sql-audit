# Agent console and automation subcommands

`agent-bin console` is a full-screen terminal UI to manage the agent on Linux and Windows
(including Windows Server Core). It needs only a terminal: it works over SSH, uses the keyboard
only, fits 80×24 and honors `NO_COLOR` (colors off; meaning is carried by text, bold and
reverse video). The UI text is Spanish, like the desktop app.

```
agent-bin console [--config <agent.conf>]
```

The config file defaults to the `agent.conf` next to the executable (the installed copy runs
from its install directory). `console` needs an interactive terminal; in scripts use the
subcommands below.

## Privileges

Read-only screens (Estado, Conexión, Logs, discovery) work without admin/root, as long as the
user can read `agent.conf` and the service logs. Writing the configuration, the audit paths and
install/uninstall need **administrator (Windows) or root (Linux, use `sudo`)**. Without them the
action is refused and the notice line explains why; nothing is changed.

## Screens

Switch screens with `Tab` / `Shift+Tab`, `←` / `→` or `1`–`6`. `q` quits (it is plain text while
you are typing in a field or in the log filter). The help bar at the bottom always lists the keys
of the current screen.

| Screen | What it does | Keys |
|---|---|---|
| **Estado** | Service state (via the same code as `status`), agent version, last heartbeat, and a health summary from local checks: `agent.conf` valid, TLS files present, password host key present, source, service running. No network. | `r` refresh |
| **Configuración** | Edits the `agent.conf` fields. Values are validated with the agent's own rules; an invalid value stays in the editor with the error. `SOURCE`, `SQL_AUTH`, `SQL_TRUST_CERT` and `START_FROM` cycle their options. The password field is hidden (`*` while typing, `******** (cifrada)` afterwards). `INSTANCE_ID` is read-only: it names the service and keys the password encryption. Saving keeps comments and order and stores the password as `SQL_PASSWORD_ENC` (AES-256-GCM, host key file next to the config). A `*` in the title marks unsaved changes. | `↑↓` field, `Enter` edit/cycle, `Esc` cancel, `s` save, `r` reload |
| **Conexión** | Runs the same diagnostics as `--check` (SQL Server login, audit path, controld mTLS) and streams the result. | `Enter` run, `↑↓` scroll |
| **Rutas de auditoría** | Runs discovery of the SQL Server audits, lets you tick the file audits and writes the chosen paths to `AUDIT_PATH` (`;`-separated). Enabled file audits start ticked; audits not backed by files cannot be selected. | `d` discover, `Space` tick, `g` write `AUDIT_PATH` |
| **Instalar/Desinstalar** | Install, update (reinstall with this executable), uninstall, uninstall keeping the buffer and cursor. Each action opens a confirmation dialog (default **No**) and then streams the output of the same code as `agent-bin install` / `uninstall`. | `↑↓` choose, `Enter` run; dialog: `←→`, `Enter`, `s` Sí, `n`/`Esc` No |
| **Logs** | Tail of the agent log: `journalctl -u <unit>` on Linux, `<install dir>\logs\agent.log` on Windows, with a case-insensitive text filter. | `/` filter (`Enter` apply, `Esc` clear), `r` reload, `↑↓`/`PgUp`/`PgDn` scroll, `End` latest |

## Non-interactive subcommands

All of them can be scripted; errors go to stderr with a non-zero exit code. `--config <file>`
selects the config file (default: `agent.conf` next to the executable).

| Command | Purpose |
|---|---|
| `agent-bin status [--instance <id>]` | Service state and last heartbeat (exit 0 only when running). |
| `agent-bin check [flags]` | Same as `--check`: diagnose SQL Server, audit path and controld. |
| `agent-bin discover [flags]` | Same as `--discover-audits`: the SQL Server audits as JSON on stdout. |
| `agent-bin config show` | Prints `agent.conf` with `SQL_PASSWORD` / `SQL_PASSWORD_ENC` values masked (`********`). Secrets are never printed. |
| `agent-bin config set KEY=VALUE` | Validates the value (same rules as the agent) and sets it, keeping comments and order. Nothing is written when validation fails. Refuses `INSTANCE_ID` and the password keys. Warns on stderr when the whole file is still incomplete. Needs admin/root. |
| `agent-bin config set-password` | Reads the SQL password from the terminal without echo (or one line from stdin when piped) and stores it only as `SQL_PASSWORD_ENC`. Needs admin/root. Example: `printf '%s\n' "$PW" \| sudo agent-bin config set-password`. |
| `agent-bin install --answers <file> [--install-dir <dir>] [--skip-check]` | Unattended install. The answers file uses the `agent.conf` syntax (`--answers` and `--config` are the same input; use only one). A plain `SQL_PASSWORD` in it is stored encrypted in the installed `agent.conf`. Needs admin/root. |

Example answers file:

```
INSTANCE_ID=sql-prod-01
CONTROLD_ADDR=https://controld.example:50051
TLS_CERT=client.crt
TLS_KEY=client.key
TLS_CA=ca.crt
SOURCE=sqlserver
SQL_HOST=localhost
SQL_AUTH=sql
SQL_USER=audit_reader
SQL_PASSWORD=change-me
AUDIT_PATH=/var/opt/mssql/audit/*.sqlaudit
```

Relative TLS paths resolve against the answers file's directory.

## After changing the configuration

The service reads `agent.conf` only when it starts. After `config set`, `config set-password` or a
save in the console, restart it:

- Linux: `sudo systemctl restart sqlaudit-agent-<suffix>` (the unit is named after the instance).
- Windows: `Restart-Service 'SqlAuditAgent$<suffix>'`.

Writes keep the owner and permissions of `agent.conf` (and the host key file gets the same
owner), so the service account can still read its configuration after a root/administrator edit.

## Answers files and plain passwords

`install --answers <file>` stores the password encrypted in the *installed* `agent.conf`, but the
answers file itself is left untouched: if you put a plain `SQL_PASSWORD` in it, it stays there in
clear text. Delete the answers file after the install (or keep the password out of it and run
`config set-password` afterwards).
