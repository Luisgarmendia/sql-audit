//! UI-independent install/uninstall pipeline.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sql_audit_desktop::i18n;

use crate::iis;
use crate::log;
use crate::payload;
use crate::plan::{
    self, InstallConfig, InstallRole, PortalMode, UninstallConfig, ADMIN_TOKEN_NAME, AGENT_BIN_DIR,
    CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, INSTALLER_EXE_NAME, TUI_EXE_NAME,
};
use crate::sys;
use crate::upgrade::{self, Item, Ops, RealOps};

#[derive(Debug, Clone)]
pub struct Session {
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub role: InstallRole,
    pub console_url: String,
    pub token_path: Option<PathBuf>,
    pub client_config_path: Option<PathBuf>,
    pub server_url: Option<String>,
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
    log::info(i18n::t_fmt(
        "platform_setup.core.config_install_role",
        &[
            ("role", cfg.role.as_str()),
            ("server_url", &cfg.server_url),
            ("ca_cert", &cfg.ca_cert.display().to_string()),
            ("public_url", &cfg.public_url),
            ("tls_cert", &cfg.http_tls_cert.display().to_string()),
            ("tls_key", &cfg.http_tls_key.display().to_string()),
            ("http_hosts", &cfg.http_tls_hosts),
            ("client_ca", &cfg.client_ca_cert.display().to_string()),
            ("timezone", &cfg.platform_timezone),
        ],
    ));
    log::info(i18n::t_fmt(
        "platform_setup.core.config_install_portal",
        &[
            ("portal_mode", cfg.effective_portal_mode().as_str()),
            ("site_name", &cfg.iis_site_name),
            ("thumbprint", &cfg.iis_cert_thumbprint),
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
    log::info(i18n::t_fmt(
        "platform_setup.core.config_uninstall_role",
        &[("role", cfg.role.as_str())],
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
    log::ok(i18n::t_fmt(
        "platform_setup.core.payload_extracted",
        &[("dir", &session.dir.display().to_string())],
    ));
    Ok(session)
}

/// Checks that the payload contains the files the chosen role installs.
pub fn validate_payload_for_role(payload_dir: &Path, role: InstallRole) -> Result<(), String> {
    let required: &[&str] = match role {
        InstallRole::Full => &[CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, TUI_EXE_NAME],
        InstallRole::Server => &[CONTROLD_EXE_NAME],
        InstallRole::Client => &[DESKTOP_EXE_NAME, TUI_EXE_NAME],
    };
    for name in required {
        if !payload_dir.join(name).is_file() {
            let msg = i18n::t_fmt(
                "platform_setup.core.payload_missing",
                &[("required", name)],
            );
            log::fail(&msg);
            return Err(msg);
        }
    }
    Ok(())
}

fn install_markers_exist(install_dir: &Path) -> bool {
    plan::read_recorded_role(install_dir).is_some()
        || [
            CONTROLD_EXE_NAME,
            DESKTOP_EXE_NAME,
            TUI_EXE_NAME,
            plan::ROLE_FILE_NAME,
        ]
        .iter()
        .any(|name| install_dir.join(name).is_file())
}

/// Resolves the effective role (recorded role when no explicit role was given), rejects
/// unsupported role transitions on existing installations and validates the config.
pub fn resolve_install_config(cfg: &InstallConfig) -> Result<InstallConfig, String> {
    let recorded = plan::read_recorded_role(&cfg.install_dir);
    let existing = install_markers_exist(&cfg.install_dir);
    let requested = cfg.role_explicit.then_some(cfg.role);
    let role = plan::resolve_install_role(requested, recorded, existing)?;
    let mut resolved = cfg.clone();
    resolved.role = role;
    resolved.validate()?;
    Ok(resolved)
}

/// Records the installed role in `install-role.txt` inside the install directory.
pub fn write_recorded_role(
    install_dir: &Path,
    role: InstallRole,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let path = plan::install_role_path_in(install_dir);
    std::fs::write(&path, plan::role_file_contents(role)).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.role_write_failed",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    on_line(i18n::t_fmt(
        "platform_setup.core.role_recorded",
        &[("role", role.as_str()), ("path", &path.display().to_string())],
    ));
    Ok(())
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
    role: InstallRole,
) -> (Vec<Item>, usize) {
    let mut items = Vec::new();
    match role {
        InstallRole::Full => {
            items.push(Item {
                src: payload_dir.join(CONTROLD_EXE_NAME),
                dst: install_dir.join(CONTROLD_EXE_NAME),
            });
            items.push(Item {
                src: payload_dir.join(DESKTOP_EXE_NAME),
                dst: install_dir.join(DESKTOP_EXE_NAME),
            });
            items.push(Item {
                src: payload_dir.join(TUI_EXE_NAME),
                dst: install_dir.join(TUI_EXE_NAME),
            });
        }
        InstallRole::Server => {
            items.push(Item {
                src: payload_dir.join(CONTROLD_EXE_NAME),
                dst: install_dir.join(CONTROLD_EXE_NAME),
            });
        }
        InstallRole::Client => {
            items.push(Item {
                src: payload_dir.join(DESKTOP_EXE_NAME),
                dst: install_dir.join(DESKTOP_EXE_NAME),
            });
            items.push(Item {
                src: payload_dir.join(TUI_EXE_NAME),
                dst: install_dir.join(TUI_EXE_NAME),
            });
        }
    }
    let payload_agent_dir = payload_dir.join(AGENT_BIN_DIR);
    let mut agent_bins = 0;
    if role != InstallRole::Client {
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
    }
    (items, agent_bins)
}

/// File operations used while staging managed portal TLS files so rollback is testable.
trait TlsFileOps {
    fn create_dir_all(&mut self, path: &Path) -> std::io::Result<()>;
    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>>;
    fn write(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    fn remove_file(&mut self, path: &Path) -> std::io::Result<()>;
}

struct RealTlsFileOps;

impl TlsFileOps for RealTlsFileOps {
    fn create_dir_all(&mut self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path)
    }

    fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    fn remove_file(&mut self, path: &Path) -> std::io::Result<()> {
        std::fs::remove_file(path)
    }
}

fn read_managed_tls_backup(
    ops: &mut dyn TlsFileOps,
    path: &Path,
) -> Result<Option<Vec<u8>>, String> {
    match ops.read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(i18n::t_fmt(
            "platform_setup.core.cannot_read_path",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        )),
    }
}

fn restore_managed_tls_file(
    ops: &mut dyn TlsFileOps,
    path: &Path,
    previous: Option<&[u8]>,
) -> Result<(), String> {
    match previous {
        Some(bytes) => ops.write(path, bytes).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_write_path",
                &[
                    ("path", &path.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        }),
        None => match ops.remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(i18n::t_fmt(
                "platform_setup.core.cannot_remove",
                &[
                    ("path", &path.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )),
        },
    }
}

/// Validates and stages the portal TLS certificate chain (DER converted to PEM) and
/// private key at stable managed paths under the data directory, restricting the key ACL.
fn prepare_http_tls_config_with(
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
    ops: &mut dyn TlsFileOps,
    restrict_acl: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<InstallConfig, String> {
    if !cfg.http_tls_enabled() {
        return Ok(cfg.clone());
    }
    plan::validate_http_tls_pair(&cfg.http_tls_cert, &cfg.http_tls_key)?;
    let cert_dst = plan::portal_tls_cert_path_in(&cfg.data_dir);
    let key_dst = plan::portal_tls_key_path_in(&cfg.data_dir);
    let cert_from_managed = same_path(&cfg.http_tls_cert, &cert_dst);
    let key_from_managed = same_path(&cfg.http_tls_key, &key_dst);

    // Read and normalize both sources before changing managed files.
    let converted_cert = plan::convert_tls_cert_to_pem(&cfg.http_tls_cert)?;
    let cert_is_der = converted_cert.is_some();
    let cert_bytes = match converted_cert {
        Some(pem) => pem.into_bytes(),
        None => std::fs::read(&cfg.http_tls_cert).map_err(|_| {
            i18n::t_fmt(
                "platform_setup.validate.tls_cert_unreadable",
                &[("path", &cfg.http_tls_cert.display().to_string())],
            )
        })?,
    };
    let key_bytes = std::fs::read(&cfg.http_tls_key).map_err(|_| {
        i18n::t_fmt(
            "platform_setup.validate.tls_key_unreadable",
            &[("path", &cfg.http_tls_key.display().to_string())],
        )
    })?;

    let cert_needs_write = !cert_from_managed || cert_is_der;
    let key_needs_write = !key_from_managed;
    if cert_needs_write || key_needs_write {
        ops.create_dir_all(&cfg.data_dir).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_create_dir",
                &[
                    ("dir", &cfg.data_dir.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
    }
    let cert_backup = if cert_needs_write {
        read_managed_tls_backup(ops, &cert_dst)?
    } else {
        None
    };
    let key_backup = if key_needs_write {
        read_managed_tls_backup(ops, &key_dst)?
    } else {
        None
    };

    let mut cert_changed = false;
    let mut key_changed = false;
    let mut failure = None;
    if cert_needs_write {
        cert_changed = true;
        if let Err(e) = ops.write(&cert_dst, &cert_bytes) {
            failure = Some(i18n::t_fmt(
                "platform_setup.core.cannot_write_tls_cert",
                &[
                    ("path", &cert_dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            ));
        }
    }
    if failure.is_none() && key_needs_write {
        key_changed = true;
        if let Err(e) = ops.write(&key_dst, &key_bytes) {
            failure = Some(i18n::t_fmt(
                "platform_setup.core.cannot_write_tls_key",
                &[
                    ("path", &key_dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            ));
        }
    }
    if failure.is_none() {
        if let Err(e) = restrict_acl(&key_dst) {
            failure = Some(e);
        }
    }
    if let Some(err) = failure {
        let mut rollback_errors = Vec::new();
        if cert_changed {
            if let Err(e) = restore_managed_tls_file(ops, &cert_dst, cert_backup.as_deref()) {
                rollback_errors.push(e);
            }
        }
        if key_changed {
            if let Err(e) = restore_managed_tls_file(ops, &key_dst, key_backup.as_deref()) {
                rollback_errors.push(e);
            }
        }
        if !rollback_errors.is_empty() {
            on_line(i18n::t_fmt(
                "platform_setup.core.tls_rollback_failed",
                &[("error", &rollback_errors.join("; "))],
            ));
        }
        return Err(err);
    }

    if cert_is_der {
        on_line(i18n::t_fmt(
            "platform_setup.core.tls_cert_converted",
            &[
                ("src", &cfg.http_tls_cert.display().to_string()),
                ("dst", &cert_dst.display().to_string()),
            ],
        ));
    }
    on_line(i18n::t_fmt(
        "platform_setup.core.tls_managed",
        &[
            ("cert", &cert_dst.display().to_string()),
            ("key", &key_dst.display().to_string()),
        ],
    ));
    let mut out = cfg.clone();
    out.http_tls_cert = cert_dst;
    out.http_tls_key = key_dst;
    Ok(out)
}

fn prepare_http_tls_config(
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<InstallConfig, String> {
    let mut ops = RealTlsFileOps;
    prepare_http_tls_config_with(cfg, on_line, &mut ops, &mut |path| {
        sys::restrict_token_acl(path)
    })
}

/// Writes server.conf/server-ca.pem for the local desktop client (Client and Full roles).
fn write_client_connection_config(
    appdata: &Path,
    server_url: &str,
    ca_src: Option<&Path>,
    on_line: &mut dyn FnMut(String),
) -> Result<(PathBuf, Option<PathBuf>), String> {
    let token_dir = plan::user_token_dir_in(appdata);
    std::fs::create_dir_all(&token_dir).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.core.cannot_create_dir",
            &[
                ("dir", &token_dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    let ca_dst = plan::server_ca_path_in(appdata);
    let ca_written = if let Some(src) = ca_src {
        let bytes = std::fs::read(src).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_copy_client_ca",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &ca_dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        std::fs::write(&ca_dst, plan::ca_bytes_to_pem(&bytes)).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_copy_client_ca",
                &[
                    ("src", &src.display().to_string()),
                    ("dst", &ca_dst.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
        on_line(i18n::t_fmt(
            "platform_setup.core.client_ca_copied",
            &[
                ("src", &src.display().to_string()),
                ("dst", &ca_dst.display().to_string()),
            ],
        ));
        Some(ca_dst.clone())
    } else {
        if remove_file_if_exists(&ca_dst)? {
            on_line(i18n::t_fmt(
                "platform_setup.core.client_ca_removed",
                &[("path", &ca_dst.display().to_string())],
            ));
        }
        None
    };
    let conf_path = plan::server_conf_path_in(appdata);
    std::fs::write(
        &conf_path,
        plan::server_conf_contents(server_url, ca_written.is_some()),
    )
    .map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.core.cannot_write_client_config",
            &[
                ("path", &conf_path.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    on_line(i18n::t_fmt(
        "platform_setup.core.client_config_written",
        &[
            ("path", &conf_path.display().to_string()),
            ("url", &plan::normalize_server_url(server_url)),
        ],
    ));
    Ok((conf_path, ca_written))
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

fn prepare_existing_client_install(
    cfg: &InstallConfig,
    ops: &mut dyn Ops,
    on_line: &mut dyn FnMut(String),
) -> Result<Prepared, String> {
    let upgraded = plan::read_recorded_role(&cfg.install_dir).is_some()
        || cfg.install_dir.join(DESKTOP_EXE_NAME).is_file()
        || cfg.install_dir.join(TUI_EXE_NAME).is_file();
    if sys::terminate_desktop()? {
        on_line(i18n::t("platform_setup.core.terminated_desktop").to_string());
        upgrade::wait_for_desktop_exit(ops, on_line)?;
    } else {
        on_line(i18n::t("platform_setup.core.no_running_desktop").to_string());
    }
    Ok(Prepared {
        upgraded,
        service_was_running: false,
    })
}

fn copy_admin_token(
    appdata: &Path,
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<PathBuf, String> {
    let token_dir = plan::user_token_dir_in(appdata);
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
    let token_path = plan::user_token_path_in(appdata);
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
    Ok(token_path)
}

fn install_desktop_shortcuts(
    appdata: &Path,
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let lnk = plan::start_menu_shortcut_path_in(appdata);
    sys::create_shortcut(&lnk, &cfg.desktop_exe())?;
    on_line(i18n::t_fmt(
        "platform_setup.core.start_menu_shortcut_created",
        &[("path", &lnk.display().to_string())],
    ));
    add_tui_shortcut(
        appdata,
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
    Ok(())
}

fn configure_firewall(cfg: &InstallConfig, on_line: &mut dyn FnMut(String)) {
    if no_elevate() {
        return;
    }
    let Some(rule) = plan::portal_firewall_rule(cfg) else {
        return;
    };
    match sys::open_firewall_port(&rule) {
        Ok(true) => on_line(i18n::t_fmt(
            "platform_setup.core.firewall_added",
            &[("name", &rule.name), ("port", &rule.port.to_string())],
        )),
        Ok(false) => on_line(i18n::t("platform_setup.core.firewall_skipped_platform").to_string()),
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.firewall_failed",
            &[("port", &rule.port.to_string()), ("error", &e)],
        )),
    }
}

#[derive(Debug)]
struct LocalNoCertVerification(std::sync::Arc<ureq::rustls::crypto::CryptoProvider>);

impl ureq::rustls::client::danger::ServerCertVerifier for LocalNoCertVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &ureq::rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[ureq::rustls::pki_types::CertificateDer<'_>],
        _server_name: &ureq::rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: ureq::rustls::pki_types::UnixTime,
    ) -> Result<ureq::rustls::client::danger::ServerCertVerified, ureq::rustls::Error> {
        Ok(ureq::rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &ureq::rustls::pki_types::CertificateDer<'_>,
        dss: &ureq::rustls::DigitallySignedStruct,
    ) -> Result<ureq::rustls::client::danger::HandshakeSignatureValid, ureq::rustls::Error> {
        ureq::rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &ureq::rustls::pki_types::CertificateDer<'_>,
        dss: &ureq::rustls::DigitallySignedStruct,
    ) -> Result<ureq::rustls::client::danger::HandshakeSignatureValid, ureq::rustls::Error> {
        ureq::rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<ureq::rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[allow(deprecated)]
fn local_probe_agent() -> ureq::Agent {
    let provider = std::sync::Arc::new(ureq::rustls::crypto::ring::default_provider());
    let config = ureq::rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(LocalNoCertVerification(provider)))
        .with_no_client_auth();
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .tls_config(std::sync::Arc::new(config))
        .build()
}

fn send_timezone_update(base: &str, token: &str, timezone: &str) -> Result<(), String> {
    let url = format!("{}/api/settings/timezone", base.trim_end_matches('/'));
    let response = local_probe_agent()
        .request("PUT", &url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Accept-Language", i18n::current().as_str())
        .send_json(serde_json::json!({ "timezone": timezone }));
    match response {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            Err(format!("HTTP {code}: {}", text.trim()))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn apply_platform_timezone(cfg: &InstallConfig, on_line: &mut dyn FnMut(String)) {
    let timezone = cfg.platform_timezone.trim();
    if timezone.is_empty() {
        return;
    }
    let token_path = cfg.data_dir.join(ADMIN_TOKEN_NAME);
    let token = match std::fs::read_to_string(&token_path) {
        Ok(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => {
            on_line(i18n::t_fmt(
                "platform_setup.core.timezone_token_missing",
                &[("path", &token_path.display().to_string())],
            ));
            return;
        }
    };
    let base = plan::console_url_with_tls(&cfg.http_addr, cfg.http_tls_enabled());
    match send_timezone_update(&base, &token, timezone) {
        Ok(()) => on_line(i18n::t_fmt(
            "platform_setup.core.timezone_applied",
            &[("timezone", timezone)],
        )),
        Err(e) => on_line(i18n::t_fmt(
            "platform_setup.core.timezone_failed",
            &[("timezone", timezone), ("error", &e)],
        )),
    }
}

/// Copies payload files, runs controld install-service, then provisions the role-specific
/// files, uninstaller copy, role record and Add/Remove Programs entry.
pub fn install(
    session: &Session,
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<InstallOutcome, String> {
    let resolved = resolve_install_config(cfg)?;
    let cfg = &resolved;
    validate_payload_for_role(&session.dir, cfg.role)?;
    let portal_mode = cfg.effective_portal_mode();
    let prior_install_state = iis::read_install_state(&cfg.install_dir);
    // Full IIS preflight runs before stopping services, copying files or changing config.
    let iis_preflight = if cfg.role != InstallRole::Client && portal_mode == PortalMode::Iis {
        Some(iis::preflight_for_install(cfg, on_line)?)
    } else {
        None
    };
    log::info(i18n::t("platform_setup.core.starting_install"));
    on_line(i18n::t_fmt(
        "platform_setup.core.installing_to",
        &[("dir", &cfg.install_dir.display().to_string())],
    ));
    let mut ops = RealOps;
    let prepared = if cfg.role == InstallRole::Client {
        prepare_existing_client_install(cfg, &mut ops, on_line)?
    } else {
        prepare_existing_install(cfg, &mut ops, on_line)?
    };
    let mut upgraded = prepared.upgraded;
    if cfg.role != InstallRole::Client && migrate_legacy_data(&cfg.data_dir, on_line) {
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
    if cfg.role != InstallRole::Client {
        std::fs::create_dir_all(&agent_bin_dir).map_err(|e| {
            i18n::t_fmt(
                "platform_setup.core.cannot_create_dir",
                &[
                    ("dir", &agent_bin_dir.display().to_string()),
                    ("error", &e.to_string()),
                ],
            )
        })?;
    }
    let (items, agent_bins) = payload_items(&session.dir, &cfg.install_dir, &agent_bin_dir, cfg.role);
    upgrade::replace_all(&mut ops, &items, prepared.service_was_running, on_line)?;
    match cfg.role {
        InstallRole::Full => on_line(i18n::t_fmt(
            "platform_setup.core.copied_platform_files",
            &[("dir", &cfg.install_dir.display().to_string())],
        )),
        InstallRole::Server => on_line(i18n::t_fmt(
            "platform_setup.core.copied_server_files",
            &[("dir", &cfg.install_dir.display().to_string())],
        )),
        InstallRole::Client => on_line(i18n::t_fmt(
            "platform_setup.core.copied_client_files",
            &[("dir", &cfg.install_dir.display().to_string())],
        )),
    }
    if cfg.role != InstallRole::Client {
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
    }

    let mut iis_ownership = None;
    let service_cfg = if cfg.role != InstallRole::Client {
        let prepared_cfg = if portal_mode == PortalMode::Direct {
            prepare_http_tls_config(cfg, on_line)?
        } else {
            cfg.clone()
        };
        let args = plan::install_service_args(&prepared_cfg);
        run_process(
            &prepared_cfg.controld_exe(),
            &args,
            Some(&prepared_cfg.install_dir),
            on_line,
        )?;
        on_line(i18n::t("platform_setup.core.service_installed").to_string());
        if let Some(pre) = iis_preflight.as_ref() {
            let prior_iis = prior_install_state
                .as_ref()
                .and_then(|state| state.iis.as_ref());
            iis_ownership = Some(iis::provision_iis(&prepared_cfg, pre, prior_iis, on_line)?);
        }
        configure_firewall(&prepared_cfg, on_line);
        apply_platform_timezone(&prepared_cfg, on_line);
        Some(prepared_cfg)
    } else {
        None
    };
    let portal_url = service_cfg
        .as_ref()
        .map(InstallConfig::portal_url)
        .unwrap_or_default();

    let mut token_path = None;
    let mut client_config_path = None;
    let mut server_url_out = None;
    match cfg.role {
        InstallRole::Full => {
            let appdata = sys::appdata_dir()?;
            let token = copy_admin_token(&appdata, cfg, on_line)?;
            token_path = Some(token);
            let ca_src = (!cfg.client_ca_cert.as_os_str().to_string_lossy().trim().is_empty())
                .then_some(cfg.client_ca_cert.as_path());
            let (conf, _ca) =
                write_client_connection_config(&appdata, &portal_url, ca_src, on_line)?;
            client_config_path = Some(conf);
            let api_base_path = plan::user_api_base_path_in(&appdata);
            write_api_base_file(&api_base_path, &portal_url)?;
            on_line(i18n::t_fmt(
                "platform_setup.core.api_base_written",
                &[
                    ("url", &portal_url),
                    ("path", &api_base_path.display().to_string()),
                ],
            ));
            install_desktop_shortcuts(&appdata, cfg, on_line)?;
        }
        InstallRole::Server => {
            token_path = Some(cfg.data_dir.join(ADMIN_TOKEN_NAME));
        }
        InstallRole::Client => {
            let appdata = sys::appdata_dir()?;
            let normalized = plan::normalize_server_url(&cfg.server_url);
            let ca_src = (!cfg.ca_cert.as_os_str().to_string_lossy().trim().is_empty())
                .then_some(cfg.ca_cert.as_path());
            let (conf, _ca) =
                write_client_connection_config(&appdata, &normalized, ca_src, on_line)?;
            client_config_path = Some(conf);
            let api_base_path = plan::user_api_base_path_in(&appdata);
            write_api_base_file(&api_base_path, &normalized)?;
            on_line(i18n::t_fmt(
                "platform_setup.core.api_base_written",
                &[
                    ("url", &normalized),
                    ("path", &api_base_path.display().to_string()),
                ],
            ));
            install_desktop_shortcuts(&appdata, cfg, on_line)?;
            server_url_out = Some(normalized);
        }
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
    write_recorded_role(&cfg.install_dir, cfg.role, on_line)?;
    if cfg.role != InstallRole::Client {
        let state = iis::build_install_state(portal_mode, cfg, iis_ownership);
        iis::write_install_state(&cfg.install_dir, &state, on_line)?;
    }

    let console_url = match cfg.role {
        InstallRole::Client => server_url_out.clone().unwrap_or_default(),
        InstallRole::Full | InstallRole::Server => portal_url,
    };
    Ok(InstallOutcome {
        role: cfg.role,
        console_url,
        token_path,
        client_config_path,
        server_url: server_url_out,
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

fn remove_service_if_present(
    cfg: &UninstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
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
    Ok(())
}

fn remove_desktop_integration(
    appdata: &Path,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let lnk = plan::start_menu_shortcut_path_in(appdata);
    if remove_file_if_exists(&lnk)? {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_start_menu_shortcut",
            &[("path", &lnk.display().to_string())],
        ));
    }
    let tui_lnk = plan::tui_shortcut_path_in(appdata);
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
    Ok(())
}

fn remove_logged_file(
    path: &Path,
    key: &str,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    if remove_file_if_exists(path)? {
        on_line(i18n::t_fmt(key, &[("path", &path.display().to_string())]));
    }
    Ok(())
}

fn remove_token_dir_if_empty(appdata: &Path, on_line: &mut dyn FnMut(String)) {
    let token_dir = plan::user_token_dir_in(appdata);
    if token_dir.is_dir() && std::fs::remove_dir(&token_dir).is_ok() {
        on_line(i18n::t_fmt(
            "platform_setup.core.removed_empty_token_dir",
            &[("path", &token_dir.display().to_string())],
        ));
    }
}

/// Removes role-specific artifacts, the Add/Remove entry, optionally data, and install dir.
pub fn uninstall(cfg: &UninstallConfig, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    cfg.validate()?;
    log::info(i18n::t("platform_setup.core.starting_uninstall"));
    if sys::terminate_desktop()? {
        on_line(i18n::t("platform_setup.core.terminated_desktop").to_string());
    } else {
        on_line(i18n::t("platform_setup.core.no_running_desktop").to_string());
    }

    let scope = plan::uninstall_scope(cfg.role);
    let install_state = iis::read_install_state(&cfg.install_dir);
    if scope.service {
        remove_service_if_present(cfg, on_line)?;
        if let Some(state) = &install_state {
            iis::uninstall_iis(state, on_line)?;
        }
    }

    if !scope.appdata {
        on_line(i18n::t("platform_setup.core.server_leaves_appdata").to_string());
    } else {
        let appdata = sys::appdata_dir()?;
        if scope.desktop_shortcuts {
            remove_desktop_integration(&appdata, on_line)?;
        }
        if scope.admin_token {
            remove_logged_file(
                &plan::user_token_path_in(&appdata),
                "platform_setup.core.removed_admin_token",
                on_line,
            )?;
        }
        if scope.api_base {
            remove_api_base_file(&plan::user_api_base_path_in(&appdata), on_line)?;
        }
        if scope.client_config {
            remove_logged_file(
                &plan::server_conf_path_in(&appdata),
                "platform_setup.core.client_config_removed",
                on_line,
            )?;
        }
        if scope.client_ca {
            remove_logged_file(
                &plan::server_ca_path_in(&appdata),
                "platform_setup.core.client_ca_removed",
                on_line,
            )?;
        }
        remove_token_dir_if_empty(&appdata, on_line);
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

    if !scope.data_dir {
        on_line(i18n::t_fmt(
            "platform_setup.core.client_data_untouched",
            &[("dir", &cfg.data_dir.display().to_string())],
        ));
    } else if cfg.keep_data {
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
        let (items, agent_bins) = payload_items(&payload, &install, &agent_bin, InstallRole::Full);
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

    #[test]
    fn payload_items_per_role_only_copy_role_files() {
        let root = temp_root("payload-roles");
        let payload = root.join("payload");
        let install = root.join("install");
        let agent_bin = root.join("data").join(AGENT_BIN_DIR);
        std::fs::create_dir_all(payload.join(AGENT_BIN_DIR)).unwrap();
        for name in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, TUI_EXE_NAME] {
            std::fs::write(payload.join(name), name.as_bytes()).unwrap();
        }
        std::fs::write(payload.join(AGENT_BIN_DIR).join("agent-bin.exe"), b"agent").unwrap();
        let server = payload_items(&payload, &install, &agent_bin, InstallRole::Server);
        let server_dsts: Vec<PathBuf> = server.0.iter().map(|i| i.dst.clone()).collect();
        assert_eq!(
            server_dsts,
            vec![
                install.join(CONTROLD_EXE_NAME),
                agent_bin.join("agent-bin.exe")
            ]
        );
        assert_eq!(server.1, 1);
        let client = payload_items(&payload, &install, &agent_bin, InstallRole::Client);
        let client_dsts: Vec<PathBuf> = client.0.iter().map(|i| i.dst.clone()).collect();
        assert_eq!(
            client_dsts,
            vec![
                install.join(DESKTOP_EXE_NAME),
                install.join(TUI_EXE_NAME)
            ]
        );
        assert_eq!(client.1, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn payload_validation_requires_only_role_binaries() {
        let root = temp_root("payload-validate");
        for name in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, TUI_EXE_NAME] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        assert_eq!(validate_payload_for_role(&root, InstallRole::Full), Ok(()));
        std::fs::remove_file(root.join(CONTROLD_EXE_NAME)).unwrap();
        assert!(validate_payload_for_role(&root, InstallRole::Full).is_err());
        assert!(validate_payload_for_role(&root, InstallRole::Server).is_err());
        assert_eq!(validate_payload_for_role(&root, InstallRole::Client), Ok(()));
        std::fs::write(root.join(CONTROLD_EXE_NAME), b"x").unwrap();
        std::fs::remove_file(root.join(TUI_EXE_NAME)).unwrap();
        assert_eq!(validate_payload_for_role(&root, InstallRole::Server), Ok(()));
        assert!(validate_payload_for_role(&root, InstallRole::Client).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recorded_role_defaults_and_transitions_are_enforced() {
        let root = temp_root("recorded-role");
        let cfg = InstallConfig {
            install_dir: root.clone(),
            role: InstallRole::Client,
            role_explicit: false,
            server_url: "https://ctl.example:9443".into(),
            ..InstallConfig::default()
        };
        let resolved = resolve_install_config(&cfg).unwrap();
        assert_eq!(resolved.role, InstallRole::Full);
        let mut lines = Vec::new();
        write_recorded_role(&root, InstallRole::Client, &mut |l| lines.push(l)).unwrap();
        assert_eq!(plan::read_recorded_role(&root), Some(InstallRole::Client));
        let resolved = resolve_install_config(&cfg).unwrap();
        assert_eq!(resolved.role, InstallRole::Client);
        let explicit_server = InstallConfig {
            role: InstallRole::Server,
            role_explicit: true,
            ..cfg.clone()
        };
        let err = resolve_install_config(&explicit_server).unwrap_err();
        assert!(err.contains("client") && err.contains("server"), "{err}");
        let explicit_client = InstallConfig {
            role: InstallRole::Client,
            role_explicit: true,
            ..cfg.clone()
        };
        assert_eq!(
            resolve_install_config(&explicit_client).unwrap().role,
            InstallRole::Client
        );
        let legacy = temp_root("legacy-role");
        std::fs::write(legacy.join(DESKTOP_EXE_NAME), b"x").unwrap();
        let legacy_client = InstallConfig {
            install_dir: legacy.clone(),
            role: InstallRole::Client,
            role_explicit: true,
            server_url: "https://ctl.example:9443".into(),
            ..InstallConfig::default()
        };
        let err = resolve_install_config(&legacy_client).unwrap_err();
        assert!(err.contains("full"), "{err}");
        let legacy_default = InstallConfig {
            install_dir: legacy.clone(),
            ..InstallConfig::default()
        };
        assert_eq!(resolve_install_config(&legacy_default).unwrap().role, InstallRole::Full);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&legacy);
    }

    struct TestTlsOps {
        fail_write: Option<(PathBuf, Vec<u8>)>,
        writes: Vec<(PathBuf, Vec<u8>)>,
    }

    impl TestTlsOps {
        fn new() -> Self {
            Self {
                fail_write: None,
                writes: Vec::new(),
            }
        }

        fn failing_on(path: &Path, bytes: &[u8]) -> Self {
            Self {
                fail_write: Some((path.to_path_buf(), bytes.to_vec())),
                writes: Vec::new(),
            }
        }
    }

    impl TlsFileOps for TestTlsOps {
        fn create_dir_all(&mut self, path: &Path) -> std::io::Result<()> {
            std::fs::create_dir_all(path)
        }

        fn read(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
            std::fs::read(path)
        }

        fn write(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            if let Some((fail_path, fail_bytes)) = &self.fail_write {
                if fail_path == path && fail_bytes.as_slice() == bytes {
                    return Err(std::io::Error::other("simulated write failure"));
                }
            }
            self.writes.push((path.to_path_buf(), bytes.to_vec()));
            std::fs::write(path, bytes)
        }

        fn remove_file(&mut self, path: &Path) -> std::io::Result<()> {
            std::fs::remove_file(path)
        }
    }

    #[test]
    fn der_certificate_and_key_are_staged_in_managed_paths() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = temp_root("tls-convert");
        let cert = root.join("server.cer");
        let der = [0x30, 0x82, 0x01, 0x02, 0x03];
        std::fs::write(&cert, der).unwrap();
        let key = root.join("server.key");
        let key_pem = b"-----BEGIN PRIVATE KEY-----\nSECRETKEYDATA\n-----END PRIVATE KEY-----\n";
        std::fs::write(&key, key_pem).unwrap();
        let data_dir = root.join("data");
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert.clone(),
            http_tls_key: key.clone(),
            ..InstallConfig::default()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let mut ops = TestTlsOps::new();
        let mut acl_paths = Vec::new();
        let mut lines = Vec::new();
        let prepared = prepare_http_tls_config_with(
            &cfg,
            &mut |l| lines.push(l),
            &mut ops,
            &mut |path| {
                acl_paths.push(path.to_path_buf());
                Ok(())
            },
        )
        .unwrap();
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        assert_eq!(prepared.http_tls_cert, managed_cert);
        assert_eq!(prepared.http_tls_key, managed_key);
        assert_eq!(prepared.portal_url(), "https://portal.example");
        assert_eq!(
            std::fs::read_to_string(&managed_cert).unwrap(),
            plan::der_cert_to_pem(&der)
        );
        assert_eq!(std::fs::read(&managed_key).unwrap(), key_pem);
        assert_eq!(acl_paths, vec![managed_key.clone()]);
        let args = plan::install_service_args(&prepared);
        let pos = |flag: &str| args.iter().position(|a| a == flag).unwrap();
        assert_eq!(
            args[pos("--http-tls-cert") + 1],
            managed_cert.display().to_string()
        );
        assert_eq!(
            args[pos("--http-tls-key") + 1],
            managed_key.display().to_string()
        );
        let joined = lines.join("\n");
        assert!(joined.contains(&managed_cert.display().to_string()), "{joined}");
        assert!(joined.contains(&managed_key.display().to_string()), "{joined}");
        assert!(!joined.contains("SECRETKEYDATA"), "{joined}");
        assert!(!joined.contains("PRIVATE KEY"), "{joined}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pem_certificate_is_copied_and_already_managed_sources_are_kept() {
        let root = temp_root("tls-pem");
        let cert = root.join("server.pem");
        let cert_pem = b"-----BEGIN CERTIFICATE-----\nCHAIN1\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nCHAIN2\n-----END CERTIFICATE-----\n";
        let key_pem = b"-----BEGIN PRIVATE KEY-----\nPEMKEYDATA\n-----END PRIVATE KEY-----\n";
        let key = root.join("server.key");
        std::fs::write(&cert, cert_pem).unwrap();
        std::fs::write(&key, key_pem).unwrap();
        let data_dir = root.join("data");
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert.clone(),
            http_tls_key: key.clone(),
            ..InstallConfig::default()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let mut ops = TestTlsOps::new();
        let mut acl_paths = Vec::new();
        let mut lines = Vec::new();
        let prepared = prepare_http_tls_config_with(
            &cfg,
            &mut |l| lines.push(l),
            &mut ops,
            &mut |path| {
                acl_paths.push(path.to_path_buf());
                Ok(())
            },
        )
        .unwrap();
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        assert_eq!(prepared.http_tls_cert, managed_cert);
        assert_eq!(prepared.http_tls_key, managed_key);
        assert_eq!(std::fs::read(&managed_cert).unwrap(), cert_pem);
        assert_eq!(std::fs::read(&managed_key).unwrap(), key_pem);
        assert_eq!(ops.writes.len(), 2);
        assert_eq!(acl_paths, vec![managed_key.clone()]);
        assert!(lines
            .iter()
            .any(|l| l.contains(&managed_cert.display().to_string())));
        assert!(!lines.iter().any(|l| l.contains("PEMKEYDATA")));

        let cfg_managed = InstallConfig {
            http_tls_cert: managed_cert.clone(),
            http_tls_key: managed_key.clone(),
            ..cfg.clone()
        };
        let mut ops2 = TestTlsOps::new();
        let mut acl2 = Vec::new();
        let prepared2 = prepare_http_tls_config_with(
            &cfg_managed,
            &mut |_| {},
            &mut ops2,
            &mut |path| {
                acl2.push(path.to_path_buf());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(prepared2.http_tls_cert, managed_cert);
        assert_eq!(prepared2.http_tls_key, managed_key);
        assert!(ops2.writes.is_empty(), "{:?}", ops2.writes);
        assert_eq!(acl2, vec![managed_key.clone()]);
        assert_eq!(std::fs::read(&managed_cert).unwrap(), cert_pem);
        assert_eq!(std::fs::read(&managed_key).unwrap(), key_pem);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_tls_key_copy_restores_previous_managed_files() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = temp_root("tls-rollback");
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        let old_cert = b"-----BEGIN CERTIFICATE-----\nOLD\n-----END CERTIFICATE-----\n";
        let old_key = b"-----BEGIN PRIVATE KEY-----\nOLDKEY\n-----END PRIVATE KEY-----\n";
        std::fs::write(&managed_cert, old_cert).unwrap();
        std::fs::write(&managed_key, old_key).unwrap();
        let cert = root.join("new.crt");
        let key = root.join("new.key");
        let new_key = b"-----BEGIN PRIVATE KEY-----\nNEWKEYDATA\n-----END PRIVATE KEY-----\n";
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\nNEW\n-----END CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, new_key).unwrap();
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert,
            http_tls_key: key,
            ..InstallConfig::default()
        };
        let mut ops = TestTlsOps::failing_on(&managed_key, new_key);
        let mut acl_called = false;
        let err = prepare_http_tls_config_with(
            &cfg,
            &mut |_| {},
            &mut ops,
            &mut |_| {
                acl_called = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("managed TLS key"), "{err}");
        assert!(!err.contains("NEWKEYDATA"), "{err}");
        assert_eq!(std::fs::read(&managed_cert).unwrap(), old_cert);
        assert_eq!(std::fs::read(&managed_key).unwrap(), old_key);
        assert!(!acl_called);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_tls_key_copy_removes_new_certificate_when_no_previous_files() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = temp_root("tls-rollback-new");
        let data_dir = root.join("data");
        let cert = root.join("new.crt");
        let key = root.join("new.key");
        let new_key = b"-----BEGIN PRIVATE KEY-----\nNEWKEYDATA\n-----END PRIVATE KEY-----\n";
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\nNEW\n-----END CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, new_key).unwrap();
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert,
            http_tls_key: key,
            ..InstallConfig::default()
        };
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        let mut ops = TestTlsOps::failing_on(&managed_key, new_key);
        let err = prepare_http_tls_config_with(
            &cfg,
            &mut |_| {},
            &mut ops,
            &mut |_| Ok(()),
        )
        .unwrap_err();
        assert!(err.contains("managed TLS key"), "{err}");
        assert!(!managed_cert.exists());
        assert!(!managed_key.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_tls_key_fails_before_touching_managed_files() {
        let root = temp_root("tls-invalid");
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        let old_cert = b"-----BEGIN CERTIFICATE-----\nOLD\n-----END CERTIFICATE-----\n";
        let old_key = b"-----BEGIN PRIVATE KEY-----\nOLDKEY\n-----END PRIVATE KEY-----\n";
        std::fs::write(&managed_cert, old_cert).unwrap();
        std::fs::write(&managed_key, old_key).unwrap();
        let cert = root.join("new.crt");
        let key = root.join("bad.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\nNEW\n-----END CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"not a pem key").unwrap();
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert,
            http_tls_key: key,
            ..InstallConfig::default()
        };
        let mut ops = TestTlsOps::new();
        let mut acl_called = false;
        let err = prepare_http_tls_config_with(
            &cfg,
            &mut |_| {},
            &mut ops,
            &mut |_| {
                acl_called = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("PEM"), "{err}");
        assert!(ops.writes.is_empty(), "{:?}", ops.writes);
        assert!(!acl_called);
        assert_eq!(std::fs::read(&managed_cert).unwrap(), old_cert);
        assert_eq!(std::fs::read(&managed_key).unwrap(), old_key);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn acl_failure_restores_previous_managed_files() {
        let root = temp_root("tls-acl-rollback");
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let managed_cert = plan::portal_tls_cert_path_in(&data_dir);
        let managed_key = plan::portal_tls_key_path_in(&data_dir);
        let old_cert = b"-----BEGIN CERTIFICATE-----\nOLD\n-----END CERTIFICATE-----\n";
        let old_key = b"-----BEGIN PRIVATE KEY-----\nOLDKEY\n-----END PRIVATE KEY-----\n";
        std::fs::write(&managed_cert, old_cert).unwrap();
        std::fs::write(&managed_key, old_key).unwrap();
        let cert = root.join("new.crt");
        let key = root.join("new.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\nNEW\n-----END CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\nNEWKEY\n-----END PRIVATE KEY-----\n").unwrap();
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example".into(),
            http_tls_cert: cert,
            http_tls_key: key,
            ..InstallConfig::default()
        };
        let mut ops = TestTlsOps::new();
        let err = prepare_http_tls_config_with(
            &cfg,
            &mut |_| {},
            &mut ops,
            &mut |_| Err("simulated ACL failure".to_string()),
        )
        .unwrap_err();
        assert_eq!(err, "simulated ACL failure");
        assert_eq!(std::fs::read(&managed_cert).unwrap(), old_cert);
        assert_eq!(std::fs::read(&managed_key).unwrap(), old_key);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn client_config_writes_url_ca_and_removes_stale_ca() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = temp_root("client-config");
        let ca = root.join("ca.pem");
        std::fs::write(&ca, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        let mut lines = Vec::new();
        let (conf, written_ca) = write_client_connection_config(
            &root,
            "https://ctl.example:9443/",
            Some(&ca),
            &mut |l| lines.push(l),
        )
        .unwrap();
        assert_eq!(conf, plan::server_conf_path_in(&root));
        assert_eq!(
            std::fs::read_to_string(&conf).unwrap(),
            "url=https://ctl.example:9443\nca_cert=server-ca.pem\n"
        );
        let ca_path = plan::server_ca_path_in(&root);
        assert_eq!(written_ca, Some(ca_path.clone()));
        assert_eq!(std::fs::read(&ca_path).unwrap(), std::fs::read(&ca).unwrap());
        let (conf, written_ca) =
            write_client_connection_config(&root, "https://ctl.example:9443", None, &mut |l| {
                lines.push(l)
            })
            .unwrap();
        assert_eq!(written_ca, None);
        assert!(!ca_path.exists());
        assert_eq!(
            std::fs::read_to_string(&conf).unwrap(),
            "url=https://ctl.example:9443\n"
        );
        assert!(lines
            .iter()
            .any(|l| l.contains("removed server CA certificate")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn timezone_without_admin_token_reports_warning() {
        let root = temp_root("tz-no-token");
        let cfg = InstallConfig {
            data_dir: root.clone(),
            platform_timezone: "UTC".into(),
            ..InstallConfig::default()
        };
        let mut lines = Vec::new();
        apply_platform_timezone(&cfg, &mut |l| lines.push(l));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("admin.token") || lines[0].contains("token"), "{lines:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
