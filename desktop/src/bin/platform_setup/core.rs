//! UI-independent install/uninstall pipeline.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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
    log::info(format!(
        "config: HTTP_ADDR={} GRPC_ADDR={} INSTALL_DIR={} DATA_DIR={} ADVERTISE_ADDR={} LAUNCH={}",
        cfg.http_addr,
        cfg.grpc_addr,
        cfg.install_dir.display(),
        cfg.data_dir.display(),
        if cfg.advertise_addr.is_empty() {
            "<empty>"
        } else {
            cfg.advertise_addr.as_str()
        },
        if cfg.launch { "1" } else { "0" }
    ));
}

pub fn log_uninstall_config(cfg: &UninstallConfig) {
    log::info(format!(
        "config: INSTALL_DIR={} DATA_DIR={} KEEP_DATA={}",
        cfg.install_dir.display(),
        cfg.data_dir.display(),
        if cfg.keep_data { "1" } else { "0" }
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
        log::fail(format!("payload read failed: {msg}"));
        msg
    })?;
    log::info(format!("payload: {} bytes", zip.len()));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "sqlaudit-platform-setup-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| {
        let msg = format!("cannot create temp dir: {e}");
        log::fail(&msg);
        msg
    })?;
    log::info(format!("extracting payload to {}", dir.display()));
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME, TUI_EXE_NAME] {
        if !session.dir.join(required).is_file() {
            let msg = format!("payload is missing {required}");
            log::fail(&msg);
            session.cleanup();
            return Err(msg);
        }
    }
    log::ok(format!("payload extracted to {}", session.dir.display()));
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(format!("payload read failed: {msg}"));
        msg
    })?;
    log::info(format!("payload: {} bytes", zip.len()));
    std::fs::create_dir_all(dir).map_err(|e| {
        let msg = format!("cannot create {}: {e}", dir.display());
        log::fail(&msg);
        msg
    })?;
    payload::extract(&zip, dir)
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            let msg = format!("cannot create {}: {e}", parent.display());
            log::fail(format!(
                "cannot copy {} -> {}: {msg}",
                src.display(),
                dst.display()
            ));
            return Err(msg);
        }
    }
    match std::fs::copy(src, dst) {
        Ok(bytes) => {
            log::ok(format!(
                "copied {} -> {} ({bytes} bytes)",
                src.display(),
                dst.display()
            ));
            Ok(())
        }
        Err(e) => {
            let msg = format!("cannot copy {} to {}: {e}", src.display(), dst.display());
            log::fail(format!("{} -> {}: {e}", src.display(), dst.display()));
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
    on_line(format!(
        "[CMD] {}",
        log::command_line(&program_text, args, cwd)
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
            let msg = format!("cannot start {}: {e}", program.display());
            on_line(format!("[FAIL] {msg}"));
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
            let msg = format!("cannot wait for {}: {e}", program.display());
            on_line(format!("[FAIL] {msg}"));
            return Err(msg);
        }
    };
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".into());
    if !status.success() {
        let sub = args.first().map(String::as_str).unwrap_or("");
        on_line(format!(
            "[FAIL] {} exited with code {code}",
            program.display()
        ));
        return Err(format!(
            "{} {sub} failed with exit code {code}",
            program.display()
        ));
    }
    on_line(format!(
        "[OK] {} exited with code {code}",
        program.display()
    ));
    Ok(())
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>, stream: &'static str) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let formatted = if stream == "stderr" {
            format!("[OUT] stderr: {line}")
        } else {
            format!("[OUT] {line}")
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
                on_line(format!(
                    "[OK] service {} stopped after {:.1}s (service absent)",
                    plan::SERVICE_NAME,
                    start.elapsed().as_secs_f64()
                ));
                return Ok(());
            }
            Some(status) if status.state == plan::SERVICE_STATE_STOPPED => {
                on_line(format!(
                    "[OK] service {} stopped after {:.1}s",
                    plan::SERVICE_NAME,
                    start.elapsed().as_secs_f64()
                ));
                return Ok(());
            }
            Some(_) => {}
        }
        if Instant::now() >= deadline {
            let msg = format!(
                "the {} service did not stop within 20 seconds; stop it manually and run setup again",
                plan::SERVICE_NAME
            );
            on_line(format!(
                "[FAIL] {msg} (waited {:.1}s)",
                start.elapsed().as_secs_f64()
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
            on_line(format!(
                "[INFO] service decision: absent (no existing {} service)",
                plan::SERVICE_NAME
            ));
        }
        plan::ServiceDecision::Foreign { bin_path } => {
            on_line(format!(
                "[FAIL] service decision: foreign service {} binPath={bin_path}",
                plan::SERVICE_NAME
            ));
            return Err(format!(
                "service {} already exists but its binary is not under {} (binPath: {}); remove or rename the conflicting service first",
                plan::SERVICE_NAME,
                cfg.install_dir.display(),
                bin_path
            ));
        }
        plan::ServiceDecision::AlreadyStopped => {
            upgraded = true;
            on_line(format!(
                "[INFO] service decision: owned service {} is already stopped (binPath: {})",
                plan::SERVICE_NAME,
                service.as_ref().map(|s| s.bin_path.as_str()).unwrap_or("")
            ));
            on_line(format!(
                "[OK] existing control plane service {} is already stopped",
                plan::SERVICE_NAME
            ));
        }
        plan::ServiceDecision::WaitStop => {
            upgraded = true;
            service_was_running = true;
            on_line(format!(
                "[INFO] service decision: owned service {} stop pending (binPath: {})",
                plan::SERVICE_NAME,
                service.as_ref().map(|s| s.bin_path.as_str()).unwrap_or("")
            ));
            on_line(format!(
                "[OK] waiting for existing control plane service {} to stop",
                plan::SERVICE_NAME
            ));
            wait_for_service_stopped(on_line)?;
            on_line(format!(
                "[OK] existing control plane service {} stopped",
                plan::SERVICE_NAME
            ));
        }
        plan::ServiceDecision::Stop => {
            upgraded = true;
            service_was_running = true;
            on_line(format!(
                "[INFO] service decision: owned service {} running (binPath: {}); stopping",
                plan::SERVICE_NAME,
                service.as_ref().map(|s| s.bin_path.as_str()).unwrap_or("")
            ));
            on_line(format!(
                "[OK] stopping existing control plane service {}",
                plan::SERVICE_NAME
            ));
            sys::stop_service()?;
            wait_for_service_stopped(on_line)?;
            on_line(format!(
                "[OK] existing control plane service {} stopped",
                plan::SERVICE_NAME
            ));
        }
    }
    if !upgraded
        && (cfg.install_dir.join(CONTROLD_EXE_NAME).is_file()
            || cfg.install_dir.join(DESKTOP_EXE_NAME).is_file())
    {
        on_line(format!(
            "[INFO] existing installation files found in {}",
            cfg.install_dir.display()
        ));
        upgraded = true;
    }
    if sys::terminate_desktop()? {
        on_line("[OK] terminated running sql-audit-desktop.exe".to_string());
        upgrade::wait_for_desktop_exit(ops, on_line)?;
    } else {
        on_line("[INFO] no running sql-audit-desktop.exe process".to_string());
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
            on_line(format!(
                "[WARN] skipped legacy data directory {}: {e}",
                src.display()
            ));
            stats.skipped += 1;
            return stats;
        }
    };
    if let Err(e) = std::fs::create_dir_all(dst) {
        on_line(format!(
            "[WARN] skipped legacy data target {}: {e}",
            dst.display()
        ));
        stats.skipped += 1;
        return stats;
    }
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                on_line(format!(
                    "[WARN] skipped legacy data entry in {}: {e}",
                    src.display()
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
                on_line(format!(
                    "[WARN] skipped legacy data entry {}: {e}",
                    from.display()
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
                    on_line(format!(
                        "[OK] migrated legacy data file {} -> {} ({bytes} bytes)",
                        from.display(),
                        to.display()
                    ));
                    stats.copied += 1;
                }
                Err(e) => {
                    on_line(format!(
                        "[WARN] skipped legacy data file {}: {e}",
                        from.display()
                    ));
                    stats.skipped += 1;
                }
            }
        } else {
            on_line(format!(
                "[WARN] skipped legacy data entry {} (not a regular file)",
                from.display()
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
        on_line(format!(
            "[INFO] legacy data migration not needed (new_has_db={new_has_db}, legacy_has_db={legacy_has_db})"
        ));
        return false;
    };
    on_line(format!(
        "[OK] migrating legacy data from {} to {}",
        source.display(),
        data_dir.display()
    ));
    let stats = copy_legacy_contents(&source, data_dir, data_dir, on_line);
    if stats.skipped > 0 {
        on_line(format!(
            "[WARN] legacy data migration finished with {} copied, {} skipped",
            stats.copied, stats.skipped
        ));
    } else {
        on_line(format!(
            "[OK] legacy data migration copied {} file(s)",
            stats.copied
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
    let mut bytes =
        std::fs::read(lnk).map_err(|e| format!("cannot read {}: {e}", lnk.display()))?;
    let flags = bytes
        .get_mut(0x15)
        .ok_or_else(|| format!("{} is not a shortcut", lnk.display()))?;
    *flags |= 0x20;
    std::fs::write(lnk, bytes).map_err(|e| format!("cannot write {}: {e}", lnk.display()))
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
        Ok(()) => on_line(format!(
            "[OK] Start Menu shortcut created at {}",
            lnk.display()
        )),
        Err(e) => on_line(format!("[WARN] terminal panel shortcut not created: {e}")),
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
        Ok(()) => on_line("[OK] sqlaudit-tui is available from new terminals".to_string()),
        Err(e) => on_line(format!("[WARN] sqlaudit-tui command not added: {e}")),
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
        on_line(format!("[WARN] {e}"));
        return;
    }
    let used = std::fs::read_dir(bin_dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| !e.file_name().to_string_lossy().starts_with('.'))
    });
    if used {
        on_line("[INFO] the command folder is still used; PATH is unchanged".to_string());
        return;
    }
    match remove_path(&bin_dir.to_string_lossy()) {
        Ok(()) => {
            let _ = std::fs::remove_dir(bin_dir);
        }
        Err(e) => on_line(format!("[WARN] PATH entry not removed: {e}")),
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
    log::info("... starting platform install");
    on_line(format!(
        "[INFO] Installing SQL Audit Platform to {}",
        cfg.install_dir.display()
    ));
    let mut ops = RealOps;
    let prepared = prepare_existing_install(cfg, &mut ops, on_line)?;
    let mut upgraded = prepared.upgraded;
    if migrate_legacy_data(&cfg.data_dir, on_line) {
        upgraded = true;
    }
    if upgraded {
        on_line(format!(
            "[OK] upgrading existing installation in {}",
            cfg.install_dir.display()
        ));
    }
    std::fs::create_dir_all(&cfg.install_dir)
        .map_err(|e| format!("cannot create {}: {e}", cfg.install_dir.display()))?;
    let agent_bin_dir = cfg.agent_bin_dir();
    std::fs::create_dir_all(&agent_bin_dir)
        .map_err(|e| format!("cannot create {}: {e}", agent_bin_dir.display()))?;
    let (items, agent_bins) = payload_items(&session.dir, &cfg.install_dir, &agent_bin_dir);
    upgrade::replace_all(&mut ops, &items, prepared.service_was_running, on_line)?;
    on_line(format!(
        "[OK] copied controld.exe, sql-audit-desktop.exe and sqlaudit-tui.exe to {}",
        cfg.install_dir.display()
    ));
    if agent_bins == 0 {
        on_line(format!(
            "[WARN] payload has no agent factory binaries for {}",
            agent_bin_dir.display()
        ));
    } else {
        on_line(format!(
            "[OK] copied agent factory binaries to {}",
            agent_bin_dir.display()
        ));
    }

    let args = plan::install_service_args(cfg);
    run_process(&cfg.controld_exe(), &args, Some(&cfg.install_dir), on_line)?;
    on_line("[OK] control plane service installed and running".to_string());

    let appdata = sys::appdata_dir()?;
    let token_dir = plan::user_token_dir_in(&appdata);
    std::fs::create_dir_all(&token_dir).map_err(|e| {
        let msg = format!("cannot create {}: {e}", token_dir.display());
        log::fail(&msg);
        msg
    })?;
    let src_token = cfg.data_dir.join(ADMIN_TOKEN_NAME);
    if !src_token.is_file() {
        let msg = format!("admin token not found at {}", src_token.display());
        log::fail(&msg);
        return Err(msg);
    }
    let token_path = plan::user_token_path_in(&appdata);
    log::info(format!(
        "copying admin token {} -> {}",
        src_token.display(),
        token_path.display()
    ));
    let token_bytes = std::fs::read(&src_token).map_err(|e| {
        let msg = format!("cannot read admin token {}: {e}", src_token.display());
        log::fail(&msg);
        msg
    })?;
    if token_path.exists() {
        std::fs::remove_file(&token_path).map_err(|e| {
            let msg = format!("cannot replace admin token {}: {e}", token_path.display());
            log::fail(&msg);
            msg
        })?;
    }
    // Write a fresh file so it inherits the destination directory's ACL before icacls
    // restricts it to the current user, Administrators and SYSTEM.
    std::fs::write(&token_path, &token_bytes).map_err(|e| {
        let msg = format!(
            "cannot copy admin token from {} to {}: {e}",
            src_token.display(),
            token_path.display()
        );
        log::fail(&msg);
        msg
    })?;
    sys::restrict_token_acl(&token_path)?;
    on_line(format!(
        "[OK] admin token copied to {} (ACL: current user, Administrators, SYSTEM)",
        token_path.display()
    ));

    let lnk = plan::start_menu_shortcut_path_in(&appdata);
    sys::create_shortcut(&lnk, &cfg.desktop_exe())?;
    on_line(format!(
        "[OK] Start Menu shortcut created at {}",
        lnk.display()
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

    let current =
        std::env::current_exe().map_err(|e| format!("cannot locate this setup executable: {e}"))?;
    let dest_setup = cfg.install_dir.join(INSTALLER_EXE_NAME);
    if !same_path(&current, &dest_setup) {
        copy_file(&current, &dest_setup)?;
    } else {
        log::info(format!(
            "setup executable already at {}; skipping copy",
            dest_setup.display()
        ));
    }
    on_line(format!(
        "[OK] setup available at {} for uninstall",
        dest_setup.display()
    ));

    if no_elevate() {
        on_line("[OK] Add/Remove Programs entry skipped (SQLAUDIT_SETUP_NO_ELEVATE)".to_string());
    } else {
        on_line(format!(
            "[INFO] writing Add/Remove Programs entry HKLM\\{}",
            plan::REG_SUBKEY
        ));
        sys::register_uninstall_entry(&cfg.install_dir)?;
        on_line(format!(
            "[OK] registered Add/Remove Programs entry HKLM\\{}",
            plan::REG_SUBKEY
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

fn remove_file_if_exists(path: &Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
    }
}

fn ensure_safe_remove(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.parent().is_none() {
        return Err(format!(
            "refusing to remove unsafe directory: {}",
            path.display()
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
    on_line(format!("[CMD] cmd.exe /C {cmd}"));
    on_line(
        "[INFO] self-delete command runs detached after setup exits; its output and exit code are not captured"
            .to_string(),
    );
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
            on_line("[OK] self-delete command started (detached)".to_string());
            Ok(())
        }
        Err(e) => {
            let msg = format!("cannot schedule removal of {}: {e}", exe.display());
            on_line(format!("[FAIL] {msg}"));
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
    on_line("[INFO] self-delete is not needed on this platform".to_string());
    Ok(())
}

fn remove_install_dir(install_dir: &Path, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    if !install_dir.exists() {
        on_line(format!(
            "[OK] install directory already removed: {}",
            install_dir.display()
        ));
        return Ok(());
    }
    ensure_safe_remove(install_dir)?;
    let current =
        std::env::current_exe().map_err(|e| format!("cannot locate this setup executable: {e}"))?;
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
                    let msg = format!("cannot remove {}: {e}", path.display());
                    on_line(format!("[FAIL] {msg}"));
                    return Err(msg);
                }
                on_line(format!("[OK] removed {}", path.display()));
            }
        }
        spawn_self_delete(&current, install_dir, on_line)?;
        on_line(format!(
            "[OK] scheduled removal of install directory {}",
            install_dir.display()
        ));
    } else {
        std::fs::remove_dir_all(install_dir).map_err(|e| {
            format!(
                "cannot remove install directory {}: {e}",
                install_dir.display()
            )
        })?;
        on_line(format!(
            "[OK] removed install directory {}",
            install_dir.display()
        ));
    }
    Ok(())
}

/// Removes the service, shortcut, token, Add/Remove entry, optionally data, and install dir.
pub fn uninstall(cfg: &UninstallConfig, on_line: &mut dyn FnMut(String)) -> Result<(), String> {
    cfg.validate()?;
    log::info("... starting platform uninstall");
    if sys::terminate_desktop()? {
        on_line("[OK] terminated running sql-audit-desktop.exe".to_string());
    } else {
        on_line("[INFO] no running sql-audit-desktop.exe process".to_string());
    }
    let controld = cfg.install_dir.join(CONTROLD_EXE_NAME);
    if controld.is_file() {
        let args = plan::uninstall_service_args(&cfg.data_dir, cfg.keep_data);
        run_process(&controld, &args, None, on_line)?;
        on_line("[OK] control plane service removed".to_string());
    } else {
        on_line(format!(
            "[WARN] {} not found; skipping service removal",
            controld.display()
        ));
    }

    let appdata = sys::appdata_dir()?;
    let lnk = plan::start_menu_shortcut_path_in(&appdata);
    if remove_file_if_exists(&lnk)? {
        on_line(format!(
            "[OK] removed Start Menu shortcut {}",
            lnk.display()
        ));
    }
    let tui_lnk = plan::tui_shortcut_path_in(&appdata);
    match remove_file_if_exists(&tui_lnk) {
        Ok(true) => on_line(format!(
            "[OK] removed Start Menu shortcut {}",
            tui_lnk.display()
        )),
        Ok(false) => {}
        Err(e) => on_line(format!("[WARN] {e}")),
    }
    if let Some(bin) = command_dir().filter(|_| !no_elevate()) {
        remove_tui_command(&bin, sys::remove_from_machine_path, on_line);
    }
    let token = plan::user_token_path_in(&appdata);
    if remove_file_if_exists(&token)? {
        on_line(format!("[OK] removed admin token {}", token.display()));
    }
    let token_dir = plan::user_token_dir_in(&appdata);
    if token_dir.is_dir() && std::fs::remove_dir(&token_dir).is_ok() {
        on_line(format!(
            "[OK] removed empty token directory {}",
            token_dir.display()
        ));
    }

    if no_elevate() {
        on_line("[OK] Add/Remove Programs entry skipped (SQLAUDIT_SETUP_NO_ELEVATE)".to_string());
    } else {
        on_line(format!(
            "[INFO] removing Add/Remove Programs entry HKLM\\{}",
            plan::REG_SUBKEY
        ));
        sys::unregister_uninstall_entry()?;
        on_line(format!(
            "[OK] removed Add/Remove Programs entry HKLM\\{}",
            plan::REG_SUBKEY
        ));
    }

    if cfg.keep_data {
        on_line(format!(
            "[OK] kept data directory {}",
            cfg.data_dir.display()
        ));
    } else {
        ensure_safe_remove(&cfg.data_dir)?;
        if cfg.data_dir.exists() {
            std::fs::remove_dir_all(&cfg.data_dir).map_err(|e| {
                format!(
                    "cannot remove data directory {}: {e}",
                    cfg.data_dir.display()
                )
            })?;
            on_line(format!(
                "[OK] removed data directory {}",
                cfg.data_dir.display()
            ));
        } else {
            on_line(format!(
                "[OK] data directory already removed: {}",
                cfg.data_dir.display()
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
    fn tui_shortcut_is_an_elevated_start_menu_entry() {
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
