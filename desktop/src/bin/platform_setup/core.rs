//! UI-independent install/uninstall pipeline.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::payload;
use crate::plan::{
    self, InstallConfig, UninstallConfig, ADMIN_TOKEN_NAME, AGENT_BIN_DIR, CONTROLD_EXE_NAME,
    DESKTOP_EXE_NAME, INSTALLER_EXE_NAME,
};
use crate::sys;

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
pub fn prepare() -> Result<Session, String> {
    let zip = payload::read_own_payload().map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "sqlaudit-platform-setup-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in [CONTROLD_EXE_NAME, DESKTOP_EXE_NAME] {
        if !session.dir.join(required).is_file() {
            session.cleanup();
            return Err(format!("payload is missing {required}"));
        }
    }
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    payload::extract(&zip, dir)
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::copy(src, dst)
        .map_err(|e| format!("cannot copy {} to {}: {e}", src.display(), dst.display()))?;
    Ok(())
}

/// Runs a child process, streaming each stdout/stderr line to `on_line`.
/// Fails on spawn errors and non-zero exit codes.
pub fn run_process(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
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
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(out, tx)));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(err, tx)));
    }
    drop(tx);
    for line in rx {
        on_line(line);
    }
    for r in readers {
        let _ = r.join();
    }
    let status = child
        .wait()
        .map_err(|e| format!("cannot wait for {}: {e}", program.display()))?;
    if !status.success() {
        let sub = args.first().map(String::as_str).unwrap_or("");
        return Err(format!(
            "{} {sub} failed with exit code {}",
            program.display(),
            status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "?".into())
        ));
    }
    Ok(())
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let _ = tx.send(line);
    }
}

fn wait_for_service_stopped() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match sys::query_service_status()? {
            None => return Ok(()),
            Some(status) if status.state == plan::SERVICE_STATE_STOPPED => return Ok(()),
            Some(_) => {}
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the {} service did not stop within 20 seconds; stop it manually and run setup again",
                plan::SERVICE_NAME
            ));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Stops an existing installation's service (after verifying its binary is under
/// the install dir), rejects a foreign service, and closes a running desktop console.
/// Returns whether an existing installation is being upgraded.
fn prepare_existing_install(
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<bool, String> {
    let mut upgraded = false;
    let service = sys::query_service_status()?;
    match plan::service_decision(service.as_ref(), &cfg.install_dir) {
        plan::ServiceDecision::Absent => {}
        plan::ServiceDecision::Foreign { bin_path } => {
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
                "[OK] existing control plane service {} is already stopped",
                plan::SERVICE_NAME
            ));
        }
        plan::ServiceDecision::WaitStop => {
            upgraded = true;
            on_line(format!(
                "[OK] waiting for existing control plane service {} to stop",
                plan::SERVICE_NAME
            ));
            wait_for_service_stopped()?;
            on_line(format!(
                "[OK] existing control plane service {} stopped",
                plan::SERVICE_NAME
            ));
        }
        plan::ServiceDecision::Stop => {
            upgraded = true;
            on_line(format!(
                "[OK] stopping existing control plane service {}",
                plan::SERVICE_NAME
            ));
            sys::stop_service()?;
            wait_for_service_stopped()?;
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
        upgraded = true;
    }
    if sys::terminate_desktop()? {
        on_line("[OK] terminated running sql-audit-desktop.exe".to_string());
    }
    Ok(upgraded)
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
                Ok(_) => stats.copied += 1,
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

/// Copies payload files, runs controld install-service, then provisions the token,
/// shortcut, uninstaller copy and Add/Remove Programs entry.
pub fn install(
    session: &Session,
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<InstallOutcome, String> {
    cfg.validate()?;
    on_line(format!(
        "Installing SQL Audit Platform to {}",
        cfg.install_dir.display()
    ));
    let mut upgraded = prepare_existing_install(cfg, on_line)?;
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
    copy_file(
        &session.dir.join(CONTROLD_EXE_NAME),
        &cfg.install_dir.join(CONTROLD_EXE_NAME),
    )?;
    copy_file(
        &session.dir.join(DESKTOP_EXE_NAME),
        &cfg.install_dir.join(DESKTOP_EXE_NAME),
    )?;
    on_line(format!(
        "[OK] copied controld.exe and sql-audit-desktop.exe to {}",
        cfg.install_dir.display()
    ));

    let payload_agent_dir = session.dir.join(AGENT_BIN_DIR);
    let agent_bin_dir = cfg.agent_bin_dir();
    std::fs::create_dir_all(&agent_bin_dir)
        .map_err(|e| format!("cannot create {}: {e}", agent_bin_dir.display()))?;
    let mut copied_agent_bins = 0;
    for name in ["agent-bin.exe", "sqlaudit-agent-setup.exe"] {
        let src = payload_agent_dir.join(name);
        if src.is_file() {
            copy_file(&src, &agent_bin_dir.join(name))?;
            copied_agent_bins += 1;
        }
    }
    let linux_agent = payload_agent_dir.join("agent-bin");
    if linux_agent.is_file() {
        copy_file(&linux_agent, &agent_bin_dir.join("agent-bin"))?;
        copied_agent_bins += 1;
    }
    if copied_agent_bins == 0 {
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
    on_line(format!(
        "Running {} {}",
        cfg.controld_exe().display(),
        args.join(" ")
    ));
    run_process(&cfg.controld_exe(), &args, Some(&cfg.install_dir), on_line)?;
    on_line("[OK] control plane service installed and running".to_string());

    let appdata = sys::appdata_dir()?;
    let token_dir = plan::user_token_dir_in(&appdata);
    std::fs::create_dir_all(&token_dir)
        .map_err(|e| format!("cannot create {}: {e}", token_dir.display()))?;
    let src_token = cfg.data_dir.join(ADMIN_TOKEN_NAME);
    if !src_token.is_file() {
        return Err(format!("admin token not found at {}", src_token.display()));
    }
    let token_path = plan::user_token_path_in(&appdata);
    let token_bytes = std::fs::read(&src_token)
        .map_err(|e| format!("cannot read admin token {}: {e}", src_token.display()))?;
    if token_path.exists() {
        std::fs::remove_file(&token_path)
            .map_err(|e| format!("cannot replace admin token {}: {e}", token_path.display()))?;
    }
    // Write a fresh file so it inherits the destination directory's ACL before icacls
    // restricts it to the current user, Administrators and SYSTEM.
    std::fs::write(&token_path, &token_bytes).map_err(|e| {
        format!(
            "cannot copy admin token from {} to {}: {e}",
            src_token.display(),
            token_path.display()
        )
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

    let current =
        std::env::current_exe().map_err(|e| format!("cannot locate this setup executable: {e}"))?;
    let dest_setup = cfg.install_dir.join(INSTALLER_EXE_NAME);
    if !same_path(&current, &dest_setup) {
        copy_file(&current, &dest_setup)?;
    }
    on_line(format!(
        "[OK] copied setup to {} for uninstall",
        dest_setup.display()
    ));

    if no_elevate() {
        on_line("[OK] Add/Remove Programs entry skipped (SQLAUDIT_SETUP_NO_ELEVATE)".to_string());
    } else {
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
fn spawn_self_delete(exe: &Path, dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let cmd = plan::self_delete_command(exe, dir);
    Command::new("cmd.exe")
        .arg("/C")
        .raw_arg(cmd)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot schedule removal of {}: {e}", exe.display()))
}

#[cfg(not(windows))]
fn spawn_self_delete(_exe: &Path, _dir: &Path) -> Result<(), String> {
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
                    return Err(format!("cannot remove {}: {e}", path.display()));
                }
            }
        }
        spawn_self_delete(&current, install_dir)?;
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
    if sys::terminate_desktop()? {
        on_line("[OK] terminated running sql-audit-desktop.exe".to_string());
    }
    let controld = cfg.install_dir.join(CONTROLD_EXE_NAME);
    if controld.is_file() {
        let args = plan::uninstall_service_args(&cfg.data_dir, cfg.keep_data);
        on_line(format!("Running {} {}", controld.display(), args.join(" ")));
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
    fn legacy_copy_is_recursive_and_skips_nested_destination() {
        let root = temp_root("legacy");
        let legacy = root.join("SQL Audit Platform");
        let new_data = legacy.join("platform");
        std::fs::create_dir_all(legacy.join("certs")).unwrap();
        std::fs::create_dir_all(&new_data).unwrap();
        std::fs::write(legacy.join("sqlaudit.db"), b"db").unwrap();
        std::fs::write(legacy.join("certs").join("ca.crt"), b"ca").unwrap();
        std::fs::write(new_data.join("existing.txt"), b"existing").unwrap();
        let mut warnings = Vec::new();
        let stats = copy_legacy_contents(&legacy, &new_data, &new_data, &mut |line| {
            warnings.push(line)
        });
        let db = std::fs::read(new_data.join("sqlaudit.db")).ok();
        let ca = std::fs::read(new_data.join("certs").join("ca.crt")).ok();
        let nested = new_data.join("platform").exists();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(stats.copied, 2);
        assert_eq!(stats.skipped, 0);
        assert_eq!(db.as_deref(), Some(&b"db"[..]));
        assert_eq!(ca.as_deref(), Some(&b"ca"[..]));
        assert!(!nested, "must not copy the destination into itself");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
