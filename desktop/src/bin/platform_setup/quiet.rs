//! Unattended install/uninstall: log to %TEMP%\sqlaudit-platform-setup.log.

use std::io::Write;
use std::path::PathBuf;

use crate::args::Args;
use crate::core;
use crate::plan::{InstallConfig, UninstallConfig};

fn log_path() -> PathBuf {
    #[cfg(windows)]
    if let Some(temp) = std::env::var_os("TEMP").filter(|v| !v.is_empty()) {
        return PathBuf::from(temp).join("sqlaudit-platform-setup.log");
    }
    std::env::temp_dir().join("sqlaudit-platform-setup.log")
}

fn append(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let stamp = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{stamp} {line}");
    }
}

pub fn log_error(message: &str) {
    append(&format!("[FAIL] {message}"));
}

fn fail(message: &str) {
    log_error(message);
    eprintln!("sqlaudit-platform-setup: {message}");
}

fn run_install_inner(args: &Args) -> i32 {
    let cfg = InstallConfig::from_args(args);
    if let Err(e) = cfg.validate() {
        fail(&e);
        return 2;
    }
    let session = match core::prepare() {
        Ok(s) => s,
        Err(e) => {
            fail(&e);
            return 1;
        }
    };
    let mut sink = |line: String| append(&line);
    let result = core::install(&session, &cfg, &mut sink);
    session.cleanup();
    match result {
        Ok(info) => {
            append(&format!("[OK] console URL: {}", info.console_url));
            append(&format!("[OK] admin token: {}", info.token_path.display()));
            if cfg.launch {
                match core::launch_console(&cfg.install_dir) {
                    Ok(()) => append(&format!("[OK] launched {}", cfg.desktop_exe().display())),
                    Err(e) => append(&format!("[WARN] could not launch console: {e}")),
                }
            }
            0
        }
        Err(e) => {
            fail(&e);
            1
        }
    }
}

/// Returns the process exit code (0 = installed and running).
pub fn run_install(args: &Args) -> i32 {
    append("--- sqlaudit-platform-setup /quiet ---");
    let code = run_install_inner(args);
    append(if code == 0 {
        "result: success"
    } else {
        "result: failed"
    });
    code
}

fn run_uninstall_inner(args: &Args) -> i32 {
    let cfg = UninstallConfig::from_args(args);
    if let Err(e) = cfg.validate() {
        fail(&e);
        return 2;
    }
    let mut sink = |line: String| append(&line);
    match core::uninstall(&cfg, &mut sink) {
        Ok(()) => 0,
        Err(e) => {
            fail(&e);
            1
        }
    }
}

/// Returns the process exit code (0 = uninstalled).
pub fn run_uninstall(args: &Args) -> i32 {
    append("--- sqlaudit-platform-setup /uninstall /quiet ---");
    let code = run_uninstall_inner(args);
    append(if code == 0 {
        "result: success"
    } else {
        "result: failed"
    });
    code
}
