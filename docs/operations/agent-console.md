---
title: Agent console and automation subcommands
owner: TBD
sources:
  - agent/crates/agent-bin/src/console/mod.rs
  - agent/crates/agent-bin/src/command.rs
  - agent/crates/agent-bin/src/confedit.rs
  - agent/crates/agent-bin/src/install.rs
  - agent/crates/agent-bin/src/safefs.rs
verified: db5df24
status: current
---

# Agent console and automation subcommands

`agent-bin console` is a full-screen terminal UI to manage the agent on Linux and Windows
(including Windows Server Core). It needs only a terminal: it works over SSH, uses the keyboard
only, fits 80×24 and honors `NO_COLOR` (colors off; meaning is carried by text, bold and
reverse video). The console is bilingual Spanish/English: Spanish is the default and keeps
the existing text, and `en` selects English. The language is chosen with `--lang es|en`,
the `SQLAUDIT_LANG` environment variable or `LANGUAGE=es|en` in `agent.conf`, or switched
live from the **Configuración** screen (saved as `LANGUAGE` with `s`, like the other
fields); an invalid value falls back to Spanish.

## Open it: `sqlaudit-agent console`

Installing an agent adds the command `sqlaudit-agent` to the host:

- **Windows:** open a **new** terminal *as administrator* and run `sqlaudit-agent console`, or use
  the Start menu entry **SQL Audit - Consola del agente** (it asks for elevation and leaves the
  command prompt open after the console closes).
- **Linux:** `sudo sqlaudit-agent console`.

Every subcommand passes through unchanged (`sqlaudit-agent status`, `sqlaudit-agent config show`).
Without a subcommand it runs the agent in the foreground, like `agent-bin`: do not do that while
the service is running. Without administrator/root it only says that it needs them.

With several instances on the host, name one; otherwise the command lists them and does nothing:

```
sqlaudit-agent --instance sql-prod-01 console
```

| | Windows | Linux |
|---|---|---|
| Command | `%ProgramFiles%\SQL Audit Platform\bin\sqlaudit-agent.exe` | `/usr/bin/sqlaudit-agent` |
| Also | that folder appended to the machine `Path`; all-users Start menu entry | — |

The command is a copy of the agent in a folder only administrators/root can write. It holds no
configuration or secret: it reads the registered agent services (older single-instance installs
included) and picks the instance.

### Why use it, and what it runs

**Linux.** The instance folder belongs to the `sqlaudit` service account (self-update needs it),
so anything in it, `agent-bin` included, can be replaced by that account. **Do not run
`sudo <instance dir>/agent-bin ...`**: it would run that file as root. `sudo sqlaudit-agent`
never runs, loads or follows anything in that folder. It runs `console`, `status`, `check`,
`discover`, `config`, `install` and `uninstall` itself:

- files are read only when they are plain files (no symbolic or hard link, device or pipe);
- `check`, `discover`, the console and `install` work on a private, verified copy of
  `agent.conf`, the TLS files and the password key. `TLS_CERT`, `TLS_KEY` and `TLS_CA` must name
  files in the same folder as that `agent.conf`;
- writes never go through a link, and `uninstall` removes a planted link, not its target;
- running the agent itself (`service`, no subcommand, `--peek`) is refused: the service does that.

**Windows.** The command runs the instance's own `agent-bin.exe`, after checking that only
administrators and SYSTEM can write it and its folder, and that nobody else can replace it
through a parent folder; otherwise it refuses, lists who can and prints the `icacls` commands
that fix it. A file or folder owned by a single account, even an administrator's, counts:
`icacls "<path>" /setowner *S-1-5-32-544`.

What an install does with such a location:

| Case | Result |
|---|---|
| Brand-new install into it | refused with the explanation; no service is created |
| Update of an installed agent (`install`, the setup) | continues; the folder and files are handed to Administrators where possible; what is still unsafe is printed as a warning |
| Self-update | continues; the restarted service hardens its folder where possible and logs a warning |

With `--install-dir` use a folder under Program Files, or one directly on a drive root such as
`D:\SqlAuditAgent`; a folder inside an ordinary data folder (`D:\Agents\sql-01`) is unsafe until
the parent is restricted or the agent is moved.
Without a subcommand `sqlaudit-agent` runs the agent in the foreground: do not do that while the
service is running.

### Version difference (Linux)

A self-update replaces the instance's agent but cannot update `/usr/bin/sqlaudit-agent`. The
command then prints both versions on every run (and the console shows a warning on **Estado**).
It is never refreshed from the instance folder: the updater's hash record lives there too, so it
proves nothing to root. Refresh it from the release package of the agent's version:

```sh
sha256sum -c sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz.sha256
tar -xzf sqlaudit-agent-X.Y.Z-linux-amd64.tar.gz
sudo ./sqlaudit-agent-X.Y.Z-linux-amd64/agent-bin command install
```

(The release's signed `latest.json` lists the same SHA-256; see [release.md](release.md).) The
installers refresh it too. `command install` refuses to copy a binary from an instance folder.

`install` (and the console's update), `install-systemd.sh` and `install-windows.ps1` never replace
a newer agent with an older one: they stop and change nothing. The installed version is read from
the file, without running it. Install from the newer release package instead.

`status` and the console's log view show the service's lines with terminal control characters
removed or escaped.

### Which installs add it

| Install path | Command |
|---|---|
| Windows agent setup, `agent-bin install` (Windows and Linux) | added |
| Generated bundle `install-systemd.sh` / `install-windows.ps1` | added |
| Self-update of an older Windows agent | added when the updated service starts; sign out and in (or restart) if a new terminal does not see it |
| Self-update of an older Linux agent | **not added**: run `command install` once from the downloaded release package (above) |

A failure to create it is printed as a warning and never fails the install; `command install`
(as administrator/root) retries it. Uninstalling the last agent removes the command and the
Start menu entry; uninstalling one of several keeps them. On Windows the `bin` folder and its
`Path` entry are shared with `sqlaudit-tui`, and stay while either is installed.

## Run it from the agent binary

```
agent-bin console [--config <agent.conf>] [--lang es|en]
```

The config file defaults to the `agent.conf` next to the executable (the installed copy runs
from its install directory). `console` needs an interactive terminal; in scripts use the
subcommands below.

Language precedence for the console and the agent's operator/service messages is
`--lang es|en` > `SQLAUDIT_LANG=es|en` > `LANGUAGE=es|en` in `agent.conf` > Spanish
default; an invalid value is ignored.

## Privileges

Read-only screens (Estado, Conexión, Logs, discovery) work without admin/root, as long as the
user can read `agent.conf` and the service logs. Writing the configuration, the audit paths and
install/uninstall need **administrator (Windows) or root (Linux, use `sudo`)**. Without them the
action is refused and the notice line explains why; nothing is changed.

## Screens

Switch screens with `Tab` / `Shift+Tab`, `←` / `→` or `1`–`6`. `q` quits (it is plain text while
you are typing in a field or in the log filter). The help bar at the bottom always lists the keys
of the current screen. The screen names below are shown as in Spanish (the default); with `en`
the labels are translated and the keys stay the same.

| Screen | What it does | Keys |
|---|---|---|
| **Estado** | Service state (via the same code as `status`), agent version, last heartbeat, and a health summary from local checks: `agent.conf` valid, TLS files present, password host key present, source, service running. No network. | `r` refresh |
| **Configuración** | Edits the `agent.conf` fields. The language row switches ES/EN live; `s` saves `LANGUAGE` to `agent.conf`. Values are validated with the agent's own rules; an invalid value stays in the editor with the error. `SOURCE`, `SQL_AUTH`, `SQL_TRUST_CERT` and `START_FROM` cycle their options. The password field is hidden (`*` while typing, `******** (cifrada)` afterwards). `INSTANCE_ID` is read-only: it names the service and keys the password encryption. Saving keeps comments and order and stores the password as `SQL_PASSWORD_ENC` (AES-256-GCM, host key file next to the config). A `*` in the title marks unsaved changes. | `↑↓` field, `Enter` edit/cycle, `Esc` cancel, `s` save, `r` reload |
| **Conexión** | Runs the same diagnostics as `--check` (SQL Server login, audit path, controld mTLS) and streams the result. | `Enter` run, `↑↓` scroll |
| **Rutas de auditoría** | Runs discovery of the SQL Server audits, lets you tick the file audits and writes the chosen paths to `AUDIT_PATH` (`;`-separated). Enabled file audits start ticked; audits not backed by files cannot be selected. | `d` discover, `Space` tick, `g` write `AUDIT_PATH` |
| **Instalar/Desinstalar** | Install, update (reinstall with this executable), uninstall, uninstall keeping the buffer and cursor. Each action opens a confirmation dialog (default **No**) and then streams the output of the same code as `agent-bin install` / `uninstall`. | `↑↓` choose, `Enter` run; dialog: `←→`, `Enter`, `s` Sí, `n`/`Esc` No |
| **Logs** | Tail of the agent log: `journalctl -u <unit>` on Linux, `<install dir>\logs\agent.log` on Windows, with a case-insensitive text filter. | `/` filter (`Enter` apply, `Esc` clear), `r` reload, `↑↓`/`PgUp`/`PgDn` scroll, `End` latest |

## Non-interactive subcommands

With the agent installed, use `sqlaudit-agent` in place of `agent-bin` below (on Linux always).

All of them can be scripted; errors go to stderr with a non-zero exit code. `--config <file>`
selects the config file (default: `agent.conf` next to the executable). `--lang es|en` and
`SQLAUDIT_LANG` apply to their output with the same precedence.

| Command | Purpose |
|---|---|
| `agent-bin status [--instance <id>]` | Service state and last heartbeat (exit 0 only when running). |
| `agent-bin check [flags]` | Same as `--check`: diagnose SQL Server, audit path and controld. |
| `agent-bin discover [flags]` | Same as `--discover-audits`: the SQL Server audits as JSON on stdout. |
| `agent-bin config show` | Prints `agent.conf` with `SQL_PASSWORD` / `SQL_PASSWORD_ENC` values masked (`********`). Secrets are never printed. |
| `agent-bin config set KEY=VALUE` | Validates the value (same rules as the agent) and sets it, keeping comments and order. Nothing is written when validation fails. Refuses `INSTANCE_ID` and the password keys. Warns on stderr when the whole file is still incomplete. Needs admin/root. |
| `agent-bin config set-password` | Reads the SQL password from the terminal without echo (or one line from stdin when piped) and stores it only as `SQL_PASSWORD_ENC`. Needs admin/root. Example: `printf '%s\n' "$PW" \| sudo sqlaudit-agent config set-password`. |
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
