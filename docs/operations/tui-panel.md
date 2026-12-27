---
title: TUI panel (sqlaudit-tui)
owner: TBD
sources:
  - desktop/Cargo.toml
  - desktop/src/bin/tui/main.rs
  - desktop/src/bin/tui/automation.rs
  - desktop/src/bin/tui/connection.rs
  - desktop/src/bin/tui/profile.rs
verified: db5df24
status: current
---

# TUI panel (`sqlaudit-tui`)

`sqlaudit-tui` is a keyboard-only, full-screen terminal client for the SQL Audit
console API. It is meant for servers reached over SSH or Windows Server Core,
where the GPUI desktop console cannot run. Stage 1 is read-only: Panel, Audit
log, Alarmas and Agentes, plus the agent logs view opened from Agentes. Screens,
menus, key hints and errors are available in Spanish (default) and English.

## Install

On Windows, `sqlaudit-tui.exe` ships with the SQL Audit Platform installer: it
is installed next to `sql-audit-desktop.exe` in the install directory, replaced
on upgrade and removed on uninstall.

The installer also adds the Start menu entry **SQL Audit - Consola TUI** for the installing
user, opening elevated (as administrator). Uninstalling removes it. If it cannot be created the
installer logs a warning and continues.

`sqlaudit-tui` also works from any new terminal: the installer copies it to
`%ProgramFiles%\SQL Audit Platform\bin`, writable only by administrators, and appends that folder to
the machine `Path`. The folder is shared with the agent's `sqlaudit-agent`: uninstalling one of the
two keeps the folder and the `Path` entry, uninstalling both removes them.

To manage an **agent** instead, see [Agent console](agent-console.md) (`sqlaudit-agent console`).

On Linux there is no desktop installer artifact yet, so build it from source.
The binary is a target of the desktop Rust package (`desktop/Cargo.toml`, source
in `desktop/src/bin/tui/`):

```sh
cd desktop
cargo build --release --bin sqlaudit-tui
```

The result is `desktop/target/release/sqlaudit-tui` (`sqlaudit-tui.exe` on
Windows). Copy it anywhere on `PATH`.

It needs an interactive terminal (80x24 minimum). `NO_COLOR` disables colors.

## Connect

| Flag | Environment | Meaning |
|---|---|---|
| `--url <URL>` | `SQLAUDIT_URL` | control-plane API base URL, e.g. `https://cp:8443` |
| `--token-file <path>` | `SQLAUDIT_TOKEN_FILE` | file holding the administrator token |
| `--insecure` | — | accept an invalid TLS certificate (tests only) |
| `--view <view>` | — | first screen: `panel`, `audit`, `alarms` or `agents` |
| `--incident <id>` | — | open the audit log on that incident |
| `--lang <es\|en>` | `SQLAUDIT_LANG` | interface language: `es` (default) or `en`; invalid values fall back to `es` |

Precedence: flags, then environment, then the saved profile, then the installer
API base file, then blank. The language uses the same precedence (`--lang` >
`SQLAUDIT_LANG` > `lang` in the profile > `es`). The installer file is
`%APPDATA%\SQL Audit Platform\api-base.txt` on Windows and
`$XDG_CONFIG_HOME/sql-audit/api-base.txt` (falling back to
`$HOME/.config/sql-audit/api-base.txt`) on Unix; when `--url`, `SQLAUDIT_URL` and the
profile have no URL, a valid `http://` or `https://` value from that file prefills the
connection URL. Without enough settings (or when the login fails) the connection screen
appears: URL, token (hidden), a save-profile option and "Probar", which shows the
control-plane version and the login result in plain language.

The token is never shown or logged: the connection screen masks it and the
profile is written with owner-only permissions (0600 on Unix).

## Profile file

| OS | Path |
|---|---|
| Linux/macOS | `~/.config/sql-audit/tui.conf` |
| Windows | `%APPDATA%\SQL Audit Platform\tui.conf` |

Format (`key=value`, `#` comments, last value wins):

```ini
url=https://cp:8443
token=<administrator token>
lang=en
```

The optional `lang=es|en` key stores the interface language; the `L` key
switches it live and saves it. The file holds the token in clear text, so keep
its owner-only permissions and treat it as a secret. Saving from the connection
screen rewrites it, preserving the saved language.

## Keys

Global:

| Key | Action |
|---|---|
| `1`–`4` | switch screen (Panel, Audit log, Alarmas, Agentes) |
| `Tab` / `Shift+Tab` | next/previous focus |
| `j`/`k`, arrows | move the selection |
| `Enter` | open/close the detail |
| `/` | filter (edit the focused field) |
| `Esc` | close the detail, filter or logs view |
| `r` | refresh now |
| `L` | switch language (ES/EN) live and save it in the profile |
| `?` | help overlay |
| `q` | quit (asks first when filter text is unsaved) |

Per screen:

| Screen | Keys |
|---|---|
| Panel | `Enter` on a health card opens Agentes filtered by that instance |
| Audit log | `Tab`/`←`/`→`/`Enter` in the filter form, `x` clear filters, `n`/`p` page, `e` related events (when opened from an incident), `c` copy the event JSON (OSC52), `o` open the same filtered view in the browser |
| Alarmas | `t` switch incidents/rules, `/` filter, `Enter` detail, `n`/`p` page the related events, `a`/`x`/`s`/`n`/`e` actions (disabled until stage 2) |
| Agentes | `Enter` detail, `l` agent logs for the selected instance, `f` only followed coverage without a spec, `Esc` clear the instance filter |
| Agent logs | `/` filter, `Enter` apply, `n`/`p` page, `Esc` back to Agentes |

Requests are synchronous: before each one the screen shows "Cargando…" (the
status bar says "cargando…") and the request timeout is bounded, so a slow
server is visible instead of a frozen terminal.

`o` derives the console URL from the configured control-plane URL. It opens the
filtered view with the system browser (`cmd /C start "" <url>` on Windows,
`xdg-open` on Linux, `open` on macOS) using `std::process::Command`. When the
opener is missing or fails, the URL is shown in the audit log so it can be copied.

## Automation flags

They never start the interactive terminal, so scripts and pipes can use them
without a TTY.

| Flag | Output | Exit code |
|---|---|---|
| `--help` | usage with every flag and environment variable | 0 |
| `--version` | `sqlaudit-tui <version>` | 0 |
| `--print-config` | resolved `url=` and `token=` (masked) | 0 |
| `--check-config` | `ok: plano de control <version>` or `error: <message>` | 0 / 1 |

```sh
sqlaudit-tui --check-config --url https://cp:8443 --token-file /run/secrets/admin.token
# ok: plano de control v0.1.35
echo $?   # 0
```

```sh
sqlaudit-tui --check-config --url http://127.0.0.1:1
# error: No se pudo conectar: El plano de control no está accesible en http://127.0.0.1:1 ...
echo $?   # 1
```

`--print-config` and `--check-config` share the same resolution as the
interactive mode, so they also help diagnose what the TUI would use.
`--lang es|en` and `SQLAUDIT_LANG` also apply to automation output, with the
same precedence.

## Troubleshooting

- **"No autorizado: revisa el token de administrador."** The token is wrong or
  expired: regenerate it in the control plane and update the token file/profile.
- **"No se pudo conectar: ..."** Check the URL, that `controld` is running, and
  the port/firewall. `--check-config` prints the same error and exits 1.
- **TLS certificate error.** Install the control-plane CA, or use `--insecure`
  only for a test. `--insecure` is never the production answer.
- **"La terminal es demasiado pequeña".** Resize to at least 80x24.
- **Garbled colors.** Set `NO_COLOR=1` or use a UTF-8 terminal.
- **`o` does not open the browser.** Expected on a headless server: the audit log
  shows the URL instead. Copy it to a machine with a browser. On Linux install
  `xdg-open` (xdg-utils) when a desktop is available.
- **`c` says OSC52 is unsupported.** The terminal cannot reach the clipboard;
  open the detail and copy the JSON by hand, or run over SSH with a terminal that
  supports OSC52.
- **No profile found.** The connection screen appears; enter URL and token and
  enable "guardar perfil" to create it.
