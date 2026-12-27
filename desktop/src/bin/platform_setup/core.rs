//! UI-independent install/uninstall pipeline.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sql_audit_desktop::i18n;

use crate::log;
use crate::payload;
use crate::plan::{
    self, InstallConfig, UninstallConfig, ADMIN_TOKEN_NAME, AGENT_BIN_DIR, CONTROLD_EXE_NAME,
    DESKTOP_EXE_NAME, INSTALLER_EXE_NAME, TUI_EXE_NAME,
};
use crate::sys;
use crate::upgrade::{self, Item, Ops, RealOps};

#[derive(Debug, Clone)]
pub struct Session {
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub console_url: String,
    pub token_path: PathBuf,
    pub install_dir: PathBuf,
    pub data_dir: PathBuf,
    pub upgraded: bool,
}

impl Session {
    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// True when the test/dev knob disables the UAC relaunch (and privileged registry write).
pub fn no_elevate() -> bool {
    std::env::var_os("SQLAUDIT_SETUP_NO_ELEVATE").is_some()
}

/// Extracts the payload appended to this executable into a fresh temp dir.
pub fn log_install_config(cfg: &InstallConfig) {
    let advertise = if cfg.advertise_addr.is_empty() {
        "<empty>"
    } else {
        cfg.advertise_addr.as_str()
    };
    log::info(i18n::t_fmt(
        "platform_setup.core.config_install",
        &[
            ("http", &cfg.http_addr),
            ("grpc", &cfg.grpc_addr),
            ("install", &cfg.install_dir.display().to_string()),
            ("data", &cfg.data_dir.display().to_string()),
            ("advertise", advertise),
            ("launch", if cfg.launch { "1" } else { "0" }),
        ],
    ));
}

pub fn log_uninstall_config(cfg: &UninstallConfig) {
    log::info(i18n::t_fmt(
        "platform_setup.core.config_uninstall",
        &[
            ("install", &cfg.install_dir.display().to_string()),
            ("data", &cfg.data_dir.display().to_string()),
            ("keep", if cfg.keep_data { "1" } else { "0" }),
        ],
    ));
}

/// Copies the run log to `<DATA_DIR>\logs\platform-setup.log` (never fails the install).
pub fn persist_platform_log(data_dir: &Path) {
    if data_dir.as_os_str().is_empty() {
        return;
    }
    log::persist_to(&data_dir.join("logs").join("platform-setup.log"));
}

/// Extracts the payload appended to this executable into a fresh temp dir.
pub fn prepare() -> Result<Session, String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(i18n::t_fmt(
            "platform_setup.core.payload_read_failed",
            &[("message", &msg)],
        ));
        msg
    })?;
    log::info(i18n::t_fmt(
        "platform_setup.core.payload_bytes",
        &[("bytes", &zip.len().to_string())],
    ));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "sqlaudit-platform-setup-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_create_temp_dir",
            &[("error", &e.to_string())],
        );
        log::fail(&msg);
        msg
    })?;
    log::info(i18n::t_fmt(
        "platform_setup.core.extracting_payload",
        &[("dir", &dir.display().to_string())],
    ));
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, TUI_EXE_NAME] {
        if !session.dir.join(required).is_file() {
            let msg = i18n::t_fmt(
                "platform_setup.core.payload_missing",
                &[("required", required)],
            );
            log::fail(&msg);
            session.cleanup();
            return Err(msg);
        }
    }
    log::ok(i18n::t_fmt(
        "platform_setup.core.payload_extracted",
        &[("dir", &session.dir.display().to_string())],
    ));
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(i18n::t_fmt(
            "platform_setup.core.payload_read_failed",
            &[("message", &msg)],
        ));
        msg
    })?;
    log::info(i18n::t_fmt(
        "platform_setup.core.payload_bytes",
        &[("bytes", &zip.len().to_string())],
    ));
    std::fs::create_dir_all(dir).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_create_dir",
            &[
                ("dir", &dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    payload::extract(&zip, dir)
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_create_dir",
                &[
                    ("dir", &parent.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            log::fail(i18n::t_fmt(
                "platform_setup.core.cannot_copy",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &dst.display().to_string()),
                    ("message", &msg),
                ],
            ));
            return Err(msg);
        }
    }
    match std::fs::copy(src, dst) {
        Ok(bytes) => {
            log::ok(i18n::t_fmt(
                "platform_setup.core.copied",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &dst.display().to_string()),
                    ("bytes", &bytes.to_string()),
                ],
            ));
            Ok(())
        }
        Err(e) => {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_copy_to",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            log::fail(i18n::t_fmt(
                "platform_setup.core.copy_failed_log",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            ));
            Err(msg)
        }
    }
}

/// Runs a child process, streaming each stdout/stderr line to `on_line`.
/// Fails on spawn errors and non-zero exit codes.
pub fn run_process(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let program_text = program.display().to_string();
    let command = log::command_line(&program_text, args, cwd);
    on_line(i18n::t_fmt(
        "platform_setup.core.cmd_line",
        &[("command", &command)],
    ));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_start",
                &[
                    ("program", &program.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            on_line(i18n::t_fmt(
                "platform_setup.core.fail_line",
                &[("message", &msg)],
            ));
            return Err(msg);
        }
    };
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(out, tx, "stdout")));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(err, tx, "stderr")));
    }
    drop(tx);
    for line in rx {
        on_line(line);
    }
    for r in readers {
        let _ = r.join();
    }
    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_wait",
                &[
                    ("program", &program.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            on_line(i18n::t_fmt(
                "platform_setup.core.fail_line",
                &[("message", &msg)],
            ));
            return Err(msg);
        }
    };
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".into());
    if !status.success() {
        let sub = args.first().map(String::as_str).unwrap_or("");
        on_line(i18n::t_fmt(
            "platform_setup.core.exited_with_code_fail",
            &[("program", &program.display().to_string()), ("code", &code)],
        ));
        return Err(i18n::t_fmt(
            "platform_setup.core.process_failed",
            &[
                ("program", &program.display().to_string()),
                ("sub", sub),
                ("code", &code),
            ],
        ));
    }
    on_line(i18n::t_fmt(
        "platform_setup.core.exited_with_code_ok",
        &[("program", &program.display().to_string()), ("code", &code)],
    ));
    Ok(())
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>, stream: &'static str) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let formatted = if stream == "stderr" {
            i18n::t_fmt("platform_setup.core.out_stderr", &[("line", &line)])
        } else {
            i18n::t_fmt("platform_setup.core.out", &[("line", &line)])
        };
        let _ = tx.send(formatted);
    }
}

fn wait_for_service_stopped(on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(20);
    loop {
        match sys::query_service_status()? {
            None => {
                on_line(i18n::t_fmt(
                    "platform_setup.core.service_stopped_absent",
                    &[
                        ("service", plan::SERVICE_NAME),
                        ("seconds", &format!("{:.1}", start.elapsed().as_secs_f64())),
                    ],
                ));
                return Ok(());
            }
            Some(status) if status.state == plan::SERVICE_STATE_STOPPED => {
                on_line(i18n::t_fmt(
                    "platform_setup.core.service_stopped",
                    &[
                        ("service", plan::SERVICE_NAME),
                        ("seconds", &format!("{:.1}", start.elapsed().as_secs_f64())),
                    ],
                ));
                return Ok(());
            }
            Some(_) => {}
        }
        if Instant::now() >= deadline {
            let msg = i18n::t_fmt(
                "platform_setup.core.service_stop_timeout",
                &[("service", plan::SERVICE_NAME)],
            );
            on_line(i18n::t_fmt(
                "platform_setup.core.service_stop_timeout_line",
                &[
                    ("message", &msg),
                    ("seconds", &format!("{:.1}", start.elapsed().as_secs_f64())),
                ],
            ));
            return Err(msg);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Stops an existing installation's service (after verifying its binary is under
/// the install dir), rejects a foreign service, and closes a running desktop console.
/// Returns whether an existing installation is being upgraded.
fn prepare_existing_install(
    cfg: &InstallConfig,
    ops: &mut dyn Ops,
    on_line: &mut dyn FnMut(String),
) -> Result<Prepared, String> {
    let mut upgraded = false;
    let mut service_was_running = false;
    let service = sys::query_service_status()?;
    match plan::service_decision(service.as_ref(), &cfg.install_dir) {
        plan::ServiceDecision::Absent => {
            on_line(i18n::t_fmt(
                "platform_setup.core.service_decision_absent",
                &[("service", plan::SERVICE_NAME)],
            ));
        }
        plan::ServiceDecision::Foreign { bin_path } => {
            on_line(i18n::t_fmt(
                "platform_setup.core.service_decision_foreign",
                &[("service", plan::SERVICE_NAME), ("bin", &bin_path)],
            ));
            return Err(i18n::t_fmt(
                "platform_setup.core.service_foreign_error",
                &[
                    ("service", plan::SERVICE_NAME),
                    ("dir", &cfg.install_dir.display().to_string()),
                    ("bin", &bin_path),
                ],
            ));
        }
        plan::ServiceDecision::AlreadyStopped => {
            upgraded = true;
            let bin = service.as_ref().map_or("", |s| s.bin_path.as_str());
            on_line(i18n::t_fmt(
                "platform_setup.core.service_decision_already_stopped",
                &[("service", plan::SERVICE_NAME), ("bin", bin)],
            ));
            on_line(i18n::t_fmt(
                "platform_setup.core.existing_service_already_stopped",
                &[("service", plan::SERVICE_NAME)],
            ));
        }
        plan::ServiceDecision::WaitStop => {
            upgraded = true;
            service_was_running = true;
            let bin = service.as_ref().map_or("", |s| s.bin_path.as_str());
            on_line(i18n::t_fmt(
                "platform_setup.core.service_decision_stop_pending",
                &[("service", plan::SERVICE_NAME), ("bin", bin)],
            ));
            on_line(i18n::t_fmt(
                "platform_setup.core.waiting_service_stop",
                &[("service", plan::SERVICE_NAME)],
            ));
            wait_for_service_stopped(on_line)?;
            on_line(i18n::t_fmt(
                "platform_setup.core.existing_service_stopped",
                &[("service", plan::SERVICE_NAME)],
            ));
        }
        plan::ServiceDecision::Stop => {
            upgraded = true;
            service_was_running = true;
            let bin = service.as_ref().map_or("", |s| s.bin_path.as_str());
            on_line(i18n::t_fmt(
                "platform_setup.core.service_decision_stop",
                &[("service", plan::SERVICE_NAME), ("bin", bin)],
            ));
            on_line(i18n::t_fmt(
                "platform_setup.core.stopping_service",
                &[("service", plan::SERVICE_NAME)],
            ));
            sys::stop_service()?;
            wait_for_service_stopped(on_line)?;
            on_line(i18n::t_fmt(
                "platform_setup.core.existing_service_stopped",
                &[("service", plan::SERVICE_NAME)],
            ));
        }
    }
    if !upgraded
        && (cfg.install_dir.join(CONTROLD_EXE_NAME).is_file()
            || cfg.install_dir.join(DESKTOP_EXE_NAME).is_file())
    {
        on_line(i18n::t_fmt(
            "platform_setup.core.existing_install_files",
            &[("dir", &cfg.install_dir.display().to_string())],
        ));
        upgraded = true;
    }
    if sys::terminate_desktop()? {
        on_line(i18n::t("platform_setup.core.terminated_desktop").to_string());
        upgrade::wait_for_desktop_exit(ops, on_line)?;
    } else {
        on_line(i18n::t("platform_setup.core.no_running_desktop").to_string());
    }
    Ok(Prepared {
        upgraded,
        service_was_running,
    })
}

struct Prepared {
    upgraded: bool,
    service_was_running: bool,
}

struct CopyStats {
    copied: usize,
    skipped: usize,
}

fn copy_legacy_contents(
    src: &Path,
    dst: &Path,
    dst_root: &Path,
    on_line: &mut dyn FnMut(String),
) -> CopyStats {
    let mut stats = CopyStats {
        copied: 0,
        skipped: 0,
    };
    let entries = match std::fs::read_dir(src) {
        Ok(entries) => entries,
        Err(e) => {
            on_line(i18n::t_fmt(
                "platform_setup.core.legacy_skipped_dir",
                &[
                    ("path", &src.display().to_string()),
                    ("error", &e.to_string()),
                ],
            ));
            stats.skipped += 1;
            return stats;
        }
    };
    if let Err(e) = std::fs::create_dir_all(dst) {
        on_line(i18n::t_fmt(
            "platform_setup.core.legacy_skipped_target",
            &[
                ("path", &dst.display().to_string()),
                ("error", &e.to_string()),
            ],
        ));
        stats.skipped += 1;
        return stats;
    }
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                on_line(i18n::t_fmt(
                    "platform_setup.core.legacy_skipped_entry",
                    &[
                        ("path", &src.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                ));
                stats.skipped += 1;
                continue;
            }
        };
        let from = entry.path();
        if same_path(&from, dst_root) || is_under(&from, dst_root) {
            // In the default layout the new data dir lives inside the legacy root:
            // never copy the destination into itself.
            continue;
        }
        let to = dst.join(entry.file_name());
        let file_type = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) => {
                on_line(i18n::t_fmt(
                    "platform_setup.core.legacy_skipped_entry_simple",
                    &[
                        ("path", &from.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                ));
                stats.skipped += 1;
                continue;
            }
        };
        if file_type.is_dir() {
            let sub = copy_legacy_contents(&from, &to, dst_root, on_line);
            stats.copied += sub.copied;
            stats.skipped += sub.skipped;
        } else if file_type.is_file() {
            match std::fs::copy(&from, &to) {
                Ok(bytes) => {
                    on_line(i18n::t_fmt(
                        "platform_setup.core.legacy_migrated_file",
                        &[
                            ("from", &from.display().to_string()),
                            ("to", &to.display().to_string()),
                            ("bytes", &bytes.to_string()),
                        ],
                    ));
                    stats.copied += 1;
                }
                Err(e) => {
                    on_line(i18n::t_fmt(
                        "platform_setup.core.legacy_skipped_file",
                        &[
                            ("path", &from.display().to_string()),
                            ("error", &e.to_string()),
                        ],
                    ));
                    stats.skipped += 1;
                }
            }
        } else {
            on_line(i18n::t_fmt(
                "platform_setup.core.legacy_skipped_non_regular",
                &[("path", &from.display().to_string())],
            ));
            stats.skipped += 1;
        }
    }
    stats
}

/// Copies legacy default data into the new data dir when the new one has no database.
/// Copy failures are warned and skipped; returns true when a migration was attempted.
fn migrate_legacy_data(data_dir: &Path, on_line: &mut dyn FnMut(String)) -> bool {
    let legacy_dir = PathBuf::from(plan::LEGACY_DATA_DIR);
    let new_has_db = data_dir.join(plan::DB_FILE_NAME).is_file();
    let legacy_has_db = legacy_dir.join(plan::DB_FILE_NAME).is_file();
    let Some(source) =
        plan::legacy_data_migration_source(data_dir, new_has_db, &legacy_dir, legacy_has_db)
    else {
        on_line(i18n::t_fmt(
            "platform_setup.core.legacy_not_needed",
            &[
                ("new_db", if new_has_db { "true" } else { "false" }),
                ("legacy_db", if legacy_has_db { "true" } else { "false" }),
            ],
        ));
        return false;
    };
    on_line(i18n::t_fmt(
        "platform_setup.core.legacy_migrating",
        &[
            ("source", &source.display().to_string()),
            ("target", &data_dir.display().to_string()),
        ],
    ));
    let stats = copy_legacy_contents(&source, data_dir, data_dir, on_line);
    if stats.skipped > 0 {
        on_line(i18n::t_fmt(
            "platform_setup.core.legacy_migration_summary",
            &[
                ("copied", &stats.copied.to_string()),
                ("skipped", &stats.skipped.to_string()),
            ],
        ));
    } else {
        on_line(i18n::t_fmt(
            "platform_setup.core.legacy_migration_copied",
            &[("count", &stats.copied.to_string())],
        ));
    }
    true
}

/// Payload files to copy into the install tree, in replace order, and how many
/// agent factory binaries the payload provides.
fn payload_items(
    payload_dir: &Path,
    install_dir: &Path,
    agent_bin_dir: &Path,
) -> (Vec<Item>, usize) {
    let mut items = vec![
        Item {
            src: payload_dir.join(CONTROLD_EXE_NAME),
            dst: install_dir.join(CONTROLD_EXE_NAME),
        },
        Item {
            src: payload_dir.join(DESKTOP_EXE_NAME),
            dst: install_dir.join(DESKTOP_EXE_NAME),
        },
        Item {
            src: payload_dir.join(TUI_EXE_NAME),
            dst: install_dir.join(TUI_EXE_NAME),
        },
    ];
    let payload_agent_dir = payload_dir.join(AGENT_BIN_DIR);
    let mut agent_bins = 0;
    for name in ["agent-bin.exe", "sqlaudit-agent-setup.exe", "agent-bin"] {
        let src = payload_agent_dir.join(name);
        if src.is_file() {
            items.push(Item {
                src,
                dst: agent_bin_dir.join(name),
            });
            agent_bins += 1;
        }
    }
    (items, agent_bins)
}

/// Marks a `.lnk` as "run as administrator" (`SLDF_RUNAS_USER`, byte 0x15 bit 0x20).
fn mark_run_as_admin(lnk: &Path) -> Result<(), String> {
    let mut bytes = std::fs::read(lnk).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_read_path",
            &[
                ("path", &lnk.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let flags = bytes.get_mut(0x15).ok_or_else(|| {
        i18n::t_fmt(
            "platform_setup.core.not_shortcut",
            &[("path", &lnk.display().to_string())],
        )
    })?;
    *flags |= 0x20;
    std::fs::write(lnk, bytes).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_write_path",
            &[
                ("path", &lnk.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })
}

/// Start Menu entry of the terminal panel, opening elevated. A failure is reported and
/// never fails the installation.
fn add_tui_shortcut(
    appdata: &Path,
    tui_exe: &Path,
    create: impl FnOnce(&Path, &Path) -> Result<(), String>,
    on_line: &mut dyn FnMut(String),
) {
    let lnk = plan::tui_shortcut_path_in(appdata);
    match create(&lnk, tui_exe).and_then(|()| mark_run_as_admin(&lnk)) {
        Ok(()) => on_line(i18n::t_fmt(
            "platform_setup.core.start_menu_shortcut_created",
            &[("path", &lnk.display().to_string())],
        )),
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.tui_shortcut_failed",
            &[("error", &e)],
        )),
    }
}

/// The folder of the platform's commands on the machine PATH, shared with the agent's
/// `sqlaudit-agent` (same place as `agent-bin` uses). Under Program Files, so only
/// administrators can write it.
fn command_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("SQL Audit Platform").join("bin"))
}

/// Puts `sqlaudit-tui` in the shared command folder and on PATH. A failure is reported
/// and never fails the installation.
fn add_tui_command(
    bin_dir: &Path,
    tui_exe: &Path,
    add_path: impl FnOnce(&str) -> Result<(), String>,
    on_line: &mut dyn FnMut(String),
) {
    let result = std::fs::create_dir_all(bin_dir)
        .and_then(|()| std::fs::copy(tui_exe, bin_dir.join(TUI_EXE_NAME)))
        .map_err(|e| e.to_string())
        .and_then(|_| add_path(&bin_dir.to_string_lossy()));
    match result {
        Ok(()) => on_line(i18n::t("platform_setup.core.tui_command_available").to_string()),
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.tui_command_failed",
            &[("error", &e)],
        )),
    }
}

/// Removes it; the folder and the PATH entry go only when nothing else (the agent's
/// command) is left in the folder.
fn remove_tui_command(
    bin_dir: &Path,
    remove_path: impl FnOnce(&str) -> Result<(), String>,
    on_line: &mut dyn FnMut(String),
) {
    if let Err(e) = remove_file_if_exists(&bin_dir.join(TUI_EXE_NAME)) {
        on_line(i18n::t_fmt(
            "platform_setup.core.warn_message",
            &[("message", &e)],
        ));
        return;
    }
    let used = std::fs::read_dir(bin_dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| !e.file_name().to_string_lossy().starts_with('.'))
    });
    if used {
        on_line(i18n::t("platform_setup.core.command_folder_used").to_string());
        return;
    }
    match remove_path(&bin_dir.to_string_lossy()) {
        Ok(()) => {
            let _ = std::fs::remove_dir(bin_dir);
        }
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.path_entry_not_removed",
            &[("error", &e)],
        )),
    }
}

/// Copies payload files, runs controld install-service, then provisions the token,
/// shortcut, uninstaller copy and Add/Remove Programs entry.
pub fn install(
    session: &Session,
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<InstallOutcome, String> {
    cfg.validate()?;
    log::info(i18n::t("platform_setup.core.starting_install"));
    on_line(i18n::t_fmt(
        "platform_setup.core.installing_to",
        &[("dir", &cfg.install_dir.display().to_string())],
    ));
    let mut ops = RealOps;
    let prepared = prepare_existing_install(cfg, &mut ops, on_line)?;
    let mut upgraded = prepared.upgraded;
    if migrate_legacy_data(&cfg.data_dir, on_line) {
        upgraded = true;
    }
    if upgraded {
        on_line(i18n::t_fmt(
            "platform_setup.core.upgrading_existing",
            &[("dir", &cfg.install_dir.display().to_string())],
        ));
    }
    std::fs::create_dir_all(&cfg.install_dir).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_create_dir",
            &[
                ("dir", &cfg.install_dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let agent_bin_dir = cfg.agent_bin_dir();
    std::fs::create_dir_all(&agent_bin_dir).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_create_dir",
            &[
                ("dir", &agent_bin_dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let (items, agent_bins) = payload_items(&session.dir, &cfg.install_dir, &agent_bin_dir);
    upgrade::replace_all(&mut ops, &items, prepared.service_was_running, on_line)?;
    on_line(i18n::t_fmt(
        "platform_setup.core.copied_platform_files",
        &[("dir", &cfg.install_dir.display().to_string())],
    ));
    if agent_bins == 0 {
        on_line(i18n::t_fmt(
            "platform_setup.core.no_agent_factory",
            &[("dir", &agent_bin_dir.display().to_string())],
        ));
    } else {
        on_line(i18n::t_fmt(
            "platform_setup.core.copied_agent_factory",
            &[("dir", &agent_bin_dir.display().to_string())],
        ));
    }

    let args = plan::install_service_args(cfg);
    run_process(&cfg.controld_exe(), &args, Some(&cfg.install_dir), on_line)?;
    on_line(i18n::t("platform_setup.core.service_installed").to_string());

    let appdata = sys::appdata_dir()?;
    let token_dir = plan::user_token_dir_in(&appdata);
    std::fs::create_dir_all(&token_dir).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_create_dir",
            &[
                ("dir", &token_dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    let src_token = cfg.data_dir.join(ADMIN_TOKEN_NAME);
    if !src_token.is_file() {
        let msg = i18n::t_fmt(
            "platform_setup.core.admin_token_missing",
            &[("path", &src_token.display().to_string())],
        );
        log::fail(&msg);
        return Err(msg);
    }
    let token_path = plan::user_token_path_in(&appdata);
    log::info(i18n::t_fmt(
        "platform_setup.core.copying_token",
        &[
            ("src", &src_token.display().to_string()),
            ("dst", &token_path.display().to_string()),
        ],
    ));
    let token_bytes = std::fs::read(&src_token).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_read_token",
            &[
                ("path", &src_token.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    if token_path.exists() {
        std::fs::remove_file(&token_path).map_err(|e| {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_replace_token",
                &[
                    ("path", &token_path.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            log::fail(&msg);
            msg
        })?;
    }
    // Write a fresh file so it inherits the destination directory's ACL before icacls
    // restricts it to the current user, Administrators and SYSTEM.
    std::fs::write(&token_path, &token_bytes).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_copy_token",
            &[
                ("src", &src_token.display().to_string()),
                ("dst", &token_path.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    sys::restrict_token_acl(&token_path)?;
    on_line(i18n::t_fmt(
        "platform_setup.core.token_copied",
        &[("path", &token_path.display().to_string())],
    ));

    let api_base_path = plan::user_api_base_path_in(&appdata);
    let api_base_url = plan::console_url(&cfg.http_addr);
    write_api_base_file(&api_base_path, &api_base_url)?;
    on_line(i18n::t_fmt(
        "platform_setup.core.api_base_written",
        &[
            ("url", &api_base_url),
            ("path", &api_base_path.display().to_string()),
        ],
    ));

    let lnk = plan::start_menu_shortcut_path_in(&appdata);
    sys::create_shortcut(&lnk, &cfg.desktop_exe())?;
    on_line(i18n::t_fmt(
        "platform_setup.core.start_menu_shortcut_created",
        &[("path", &lnk.display().to_string())],
    ));
    add_tui_shortcut(
        &appdata,
        &cfg.install_dir.join(TUI_EXE_NAME),
        sys::create_shortcut,
        on_line,
    );
    if let Some(bin) = command_dir().filter(|_| !no_elevate()) {
        add_tui_command(
            &bin,
            &cfg.install_dir.join(TUI_EXE_NAME),
            sys::add_to_machine_path,
            on_line,
        );
    }

    let current = std::env::current_exe().map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_locate_setup",
            &[("error", &e.to_string())],
        )
    })?;
    let dest_setup = cfg.install_dir.join(INSTALLER_EXE_NAME);
    if !same_path(&current, &dest_setup) {
        copy_file(&current, &dest_setup)?;
    } else {
        log::info(i18n::t_fmt(
            "platform_setup.core.setup_already_at",
            &[("path", &dest_setup.display().to_string())],
        ));
    }
    on_line(i18n::t_fmt(
        "platform_setup.core.setup_available_uninstall",
        &[("path", &dest_setup.display().to_string())],
    ));

    if no_elevate() {
        on_line(i18n::t("platform_setup.core.arp_skipped").to_string());
    } else {
        on_line(i18n::t_fmt(
            "platform_setup.core.writing_arp",
            &[("key", plan::REG_SUBKEY)],
        ));
        sys::register_uninstall_entry(&cfg.install_dir)?;
        on_line(i18n::t_fmt(
            "platform_setup.core.registered_arp",
            &[("key", plan::REG_SUBKEY)],
        ));
    }

    Ok(InstallOutcome {
        console_url: plan::console_url(&cfg.http_addr),
        token_path,
        install_dir: cfg.install_dir.clone(),
        data_dir: cfg.data_dir.clone(),
        upgraded,
    })
}

fn write_api_base_file(path: &Path, url: &str) -> Result<(), String> {
    std::fs::write(path, plan::api_base_file_contents(url)).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_write_api_base",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })
}

fn remove_api_base_file(path: &Path, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    if remove_file_if_exists(path)? {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_api_base",
            &[("path", &path.display().to_string())],
        ));
    }
    Ok(())
}

fn remove_file_if_exists(path: &Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(i18n::t_fmt(
            "platform_setup.core.cannot_remove",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        )),
    }
}

fn ensure_safe_remove(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.parent().is_none() {
        return Err(i18n::t_fmt(
            "platform_setup.core.unsafe_remove",
            &[("path", &path.display().to_string())],
        ));
    }
    Ok(())
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        if ca == cb {
            return true;
        }
    }
    normalize_path(a) == normalize_path(b)
}

fn is_under(path: &Path, dir: &Path) -> bool {
    let p = normalize_path(path);
    let d = normalize_path(dir);
    if d.is_empty() {
        return false;
    }
    p == d || p.starts_with(&format!("{d}\\"))
}

#[cfg(windows)]
fn spawn_self_delete(
    exe: &Path,
    dir: &Path,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let cmd = plan::self_delete_command(exe, dir);
    on_line(i18n::t_fmt(
        "platform_setup.core.self_delete_cmd",
        &[("cmd", &cmd)],
    ));
    on_line(i18n::t("platform_setup.core.self_delete_info").to_string());
    match Command::new("cmd.exe")
        .arg("/C")
        .raw_arg(cmd)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(_) => {
            on_line(i18n::t("platform_setup.core.self_delete_started").to_string());
            Ok(())
        }
        Err(e) => {
            let msg = i18n::t_fmt(
                "platform_setup.core.cannot_schedule_removal",
                &[
                    ("path", &exe.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            on_line(i18n::t_fmt(
                "platform_setup.core.fail_line",
                &[("message", &msg)],
            ));
            Err(msg)
        }
    }
}

#[cfg(not(windows))]
fn spawn_self_delete(
    _exe: &Path,
    _dir: &Path,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    on_line(i18n::t("platform_setup.core.self_delete_not_needed").to_string());
    Ok(())
}

fn remove_install_dir(install_dir: &Path, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    if !install_dir.exists() {
        on_line(i18n::t_fmt(
            "platform_setup.core.install_dir_already_removed",
            &[("dir", &install_dir.display().to_string())],
        ));
        return Ok(());
    }
    ensure_safe_remove(install_dir)?;
    let current = std::env::current_exe().map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_locate_setup",
            &[("error", &e.to_string())],
        )
    })?;
    if is_under(&current, install_dir) {
        if let Ok(entries) = std::fs::read_dir(install_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if same_path(&path, &current) {
                    continue;
                }
                let result = if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                if let Err(e) = result {
                    let msg = i18n::t_fmt(
                        "platform_setup.core.cannot_remove",
                        &[
                            ("path", &path.display().to_string()),
                            ("error", &e.to_string()),
                        ],
                    );
                    on_line(i18n::t_fmt(
                        "platform_setup.core.fail_line",
                        &[("message", &msg)],
                    ));
                    return Err(msg);
                }
                on_line(i18n::t_fmt(
                    "platform_setup.core.removed_path",
                    &[("path", &path.display().to_string())],
                ));
            }
        }
        spawn_self_delete(&current, install_dir, on_line)?;
        on_line(i18n::t_fmt(
            "platform_setup.core.scheduled_install_dir_removal",
            &[("dir", &install_dir.display().to_string())],
        ));
    } else {
        std::fs::remove_dir_all(install_dir).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_remove_install_dir",
                &[
                    ("dir", &install_dir.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_install_dir",
            &[("dir", &install_dir.display().to_string())],
        ));
    }
    Ok(())
}

/// Removes the service, shortcut, token, Add/Remove entry, optionally data, and install dir.
pub fn uninstall(cfg: &UninstallConfig, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    cfg.validate()?;
    log::info(i18n::t("platform_setup.core.starting_uninstall"));
    if sys::terminate_desktop()? {
        on_line(i18n::t("platform_setup.core.terminated_desktop").to_string());
    } else {
        on_line(i18n::t("platform_setup.core.no_running_desktop").to_string());
    }
    let controld = cfg.install_dir.join(CONTROLD_EXE_NAME);
    if controld.is_file() {
        let args = plan::uninstall_service_args(&cfg.data_dir, cfg.keep_data);
        run_process(&controld, &args, None, on_line)?;
        on_line(i18n::t("platform_setup.core.service_removed").to_string());
    } else {
        on_line(i18n::t_fmt(
            "platform_setup.core.service_not_found",
            &[("path", &controld.display().to_string())],
        ));
    }

    let appdata = sys::appdata_dir()?;
    let lnk = plan::start_menu_shortcut_path_in(&appdata);
    if remove_file_if_exists(&lnk)? {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_start_menu_shortcut",
            &[("path", &lnk.display().to_string())],
        ));
    }
    let tui_lnk = plan::tui_shortcut_path_in(&appdata);
    match remove_file_if_exists(&tui_lnk) {
        Ok(true) => on_line(i18n::t_fmt(
            "platform_setup.core.removed_start_menu_shortcut",
            &[("path", &tui_lnk.display().to_string())],
        )),
        Ok(false) => {}
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.warn_message",
            &[("message", &e)],
        )),
    }
    if let Some(bin) = command_dir().filter(|_| !no_elevate()) {
        remove_tui_command(&bin, sys::remove_from_machine_path, on_line);
    }
    let token = plan::user_token_path_in(&appdata);
    if remove_file_if_exists(&token)? {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_admin_token",
            &[("path", &token.display().to_string())],
        ));
    }
    let api_base = plan::user_api_base_path_in(&appdata);
    remove_api_base_file(&api_base, on_line)?;
    let token_dir = plan::user_token_dir_in(&appdata);
    if token_dir.is_dir() && std::fs::remove_dir(&token_dir).is_ok() {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_empty_token_dir",
            &[("path", &token_dir.display().to_string())],
        ));
    }

    if no_elevate() {
        on_line(i18n::t("platform_setup.core.arp_skipped").to_string());
    } else {
        on_line(i18n::t_fmt(
            "platform_setup.core.removing_arp",
            &[("key", plan::REG_SUBKEY)],
        ));
        sys::unregister_uninstall_entry()?;
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_arp",
            &[("key", plan::REG_SUBKEY)],
        ));
    }

    if cfg.keep_data {
        on_line(i18n::t_fmt(
            "platform_setup.core.kept_data_dir",
            &[("dir", &cfg.data_dir.display().to_string())],
        ));
    } else {
        ensure_safe_remove(&cfg.data_dir)?;
        if cfg.data_dir.exists() {
            std::fs::remove_dir_all(&cfg.data_dir).map_err(|e| {
                i18n::t_fmt(
                    "platform_setup.core.cannot_remove_data_dir",
                    &[
                        ("dir", &cfg.data_dir.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                )
            })?;
            on_line(i18n::t_fmt(
                "platform_setup.core.removed_data_dir",
                &[("dir", &cfg.data_dir.display().to_string())],
            ));
        } else {
            on_line(i18n::t_fmt(
                "platform_setup.core.data_dir_already_removed",
                &[("dir", &cfg.data_dir.display().to_string())],
            ));
        }
    }

    remove_install_dir(&cfg.install_dir, on_line)?;
    Ok(())
}

/// Starts the installed desktop console.
pub fn launch_console(install_dir: &Path) -> Result<(), String> {
    let exe = install_dir.join(DESKTOP_EXE_NAME);
    sys::launch_desktop(&exe, install_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-platform-setup-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn api_base_file_is_written_trimmed_and_overwritten() {
        let root = temp_root("api-base-write");
        let path = plan::user_api_base_path_in(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_api_base_file(&path, "  http://127.0.0.1:8080  ").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "http://127.0.0.1:8080\n"
        );
        write_api_base_file(&path, "http://127.0.0.1:9090").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "http://127.0.0.1:9090\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn api_base_write_failure_is_reported_with_path() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = temp_root("api-base-write-fail");
        let path = plan::user_api_base_path_in(&root);
        std::fs::create_dir_all(&path).unwrap();
        let err = write_api_base_file(&path, "http://127.0.0.1:8080").unwrap_err();
        assert!(err.contains("api-base.txt"), "{err}");
        assert!(err.contains(&path.display().to_string()), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn api_base_file_is_removed_when_present_and_missing_is_safe() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let root = temp_root("api-base-remove");
        let path = plan::user_api_base_path_in(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut lines = Vec::new();
        remove_api_base_file(&path, &mut |l| lines.push(l)).unwrap();
        assert!(lines.is_empty());
        std::fs::write(&path, "http://127.0.0.1:8080\n").unwrap();
        remove_api_base_file(&path, &mut |l| lines.push(l)).unwrap();
        assert!(!path.exists());
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("[OK] archivo de base de API eliminado"),
            "{lines:?}"
        );
        assert!(lines[0].contains(&path.display().to_string()), "{lines:?}");
        assert!(std::fs::remove_dir(path.parent().unwrap()).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tui_shortcut_is_an_elevated_start_menu_entry() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let root = temp_root("tui-lnk");
        let exe = root.join("sqlaudit-tui.exe");
        let lines = std::cell::RefCell::new(Vec::new());
        let mut on_line = |l: String| lines.borrow_mut().push(l);
        add_tui_shortcut(
            &root,
            &exe,
            |lnk, target| {
                assert_eq!(target, exe);
                std::fs::create_dir_all(lnk.parent().unwrap()).unwrap();
                std::fs::write(lnk, [0u8; 0x4c]).map_err(|e| e.to_string())
            },
            &mut on_line,
        );
        let lnk = plan::tui_shortcut_path_in(&root);
        assert_eq!(
            lnk.file_name().unwrap().to_str(),
            Some("SQL Audit - Consola TUI.lnk")
        );
        let bytes = std::fs::read(&lnk).unwrap();
        assert_eq!(bytes[0x15], 0x20, "run as administrator");
        assert_eq!(bytes.iter().filter(|b| **b != 0).count(), 1);
        assert!(lines.borrow()[0].starts_with("[OK]"), "{lines:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_tui_shortcut_failure_is_only_reported() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let root = temp_root("tui-lnk-fail");
        let mut lines = Vec::new();
        add_tui_shortcut(
            &root,
            &root.join("sqlaudit-tui.exe"),
            |_, _| Err("denied".to_string()),
            &mut |l| lines.push(l),
        );
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("[WARN]") && lines[0].contains("denied"),
            "{lines:?}"
        );
        assert!(!plan::tui_shortcut_path_in(&root).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tui_command_shares_the_folder_and_path_entry_with_the_agent() {
        for agent_installed in [false, true] {
            let root = temp_root("tui-cmd");
            let bin = root.join("bin");
            let source = root.join("sqlaudit-tui.exe");
            std::fs::write(&source, "tui").unwrap();
            let paths = std::cell::RefCell::new(Vec::new());
            let mut lines = Vec::new();
            add_tui_command(
                &bin,
                &source,
                |d| {
                    paths.borrow_mut().push(format!("add {d}"));
                    Ok(())
                },
                &mut |l| lines.push(l),
            );
            assert_eq!(std::fs::read(bin.join("sqlaudit-tui.exe")).unwrap(), b"tui");
            if agent_installed {
                std::fs::write(bin.join("sqlaudit-agent.exe"), "agent").unwrap();
            }
            remove_tui_command(
                &bin,
                |d| {
                    paths.borrow_mut().push(format!("remove {d}"));
                    Ok(())
                },
                &mut |l| lines.push(l),
            );
            assert!(!bin.join("sqlaudit-tui.exe").exists());
            assert_eq!(bin.is_dir(), agent_installed);
            let mut want = vec![format!("add {}", bin.display())];
            if !agent_installed {
                want.push(format!("remove {}", bin.display()));
            }
            assert_eq!(*paths.borrow(), want);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn payload_items_copies_tui_next_to_desktop() {
        let root = temp_root("payload-items");
        let payload = root.join("payload");
        let install = root.join("install");
        let agent_bin = root.join("data").join(AGENT_BIN_DIR);
        std::fs::create_dir_all(payload.join(AGENT_BIN_DIR)).unwrap();
        std::fs::create_dir_all(&install).unwrap();
        for name in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, "sqlaudit-tui.exe"] {
            std::fs::write(payload.join(name), name.as_bytes()).unwrap();
        }
        std::fs::write(payload.join(AGENT_BIN_DIR).join("agent-bin.exe"), b"agent").unwrap();
        let (items, agent_bins) = payload_items(&payload, &install, &agent_bin);
        let _ = std::fs::remove_dir_all(&root);
        let dsts: Vec<PathBuf> = items.iter().map(|i| i.dst.clone()).collect();
        assert_eq!(
            dsts,
            vec![
                install.join(CONTROLD_EXE_NAME),
                install.join(DESKTOP_EXE_NAME),
                install.join("sqlaudit-tui.exe"),
                agent_bin.join("agent-bin.exe"),
            ]
        );
        assert_eq!(agent_bins, 1);
    }

    #[test]
    fn legacy_copy_is_recursive_and_skips_nested_destination() {
        let root = temp_root("legacy");
        let legacy = root.join("SQL Audit Platform");
        let new_data = legacy.join("platform");
        std::fs::create_dir_all(legacy.join("certs")).unwrap();
        std::fs::create_dir_all(&new_data).unwrap();
        std::fs::write(legacy.join("sqlaudit.db"), b"db").unwrap();
        std::fs::write(legacy.join("certs").join("ca.crt"), b"ca").unwrap();
        std::fs::write(new_data.join("existing.txt"), b"existing").unwrap();
        let mut lines = Vec::new();
        let stats =
            copy_legacy_contents(&legacy, &new_data, &new_data, &mut |line| lines.push(line));
        let db = std::fs::read(new_data.join("sqlaudit.db")).ok();
        let ca = std::fs::read(new_data.join("certs").join("ca.crt")).ok();
        let nested = new_data.join("platform").exists();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(stats.copied, 2);
        assert_eq!(stats.skipped, 0);
        assert_eq!(db.as_deref(), Some(&b"db"[..]));
        assert_eq!(ca.as_deref(), Some(&b"ca"[..]));
        assert!(!nested, "must not copy the destination into itself");
        assert!(lines.iter().all(|l| !l.starts_with("[WARN]")), "{lines:?}");
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.starts_with("[OK] migrated legacy data file"))
                .count(),
            2,
            "{lines:?}"
        );
    }
}
