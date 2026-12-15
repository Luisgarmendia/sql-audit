//! Unattended install/uninstall: log to %TEMP%\sqlaudit-platform-setup.log.

use crate::args::Args;
use crate::core;
use crate::log;
use crate::plan::{InstallConfig, UninstallConfig};

pub fn log_error(message: &str) {
    log::fail(message);
}

fn fail(message: &str) {
    log::fail(message);
    eprintln!("sqlaudit-platform-setup: {message}");
}

fn run_install_inner(cfg: &InstallConfig) -> i32 {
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
    let mut sink = |line: String| log::append_raw(&line);
    let result = core::install(&session, cfg, &mut sink);
    log::info(format!(
        "removing temp payload dir {}",
        session.dir.display()
    ));
    session.cleanup();
    match result {
        Ok(info) => {
            log::ok(format!("console URL: {}", info.console_url));
            log::ok(format!("admin token: {}", info.token_path.display()));
            if cfg.launch {
                match core::launch_console(&cfg.install_dir) {
                    Ok(()) => log::ok(format!("launched {}", cfg.desktop_exe().display())),
                    Err(e) => log::warn(format!("could not launch console: {e}")),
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
    let cfg = InstallConfig::from_args(args);
    log::info("mode: /quiet install");
    core::log_install_config(&cfg);
    let code = run_install_inner(&cfg);
    if code == 0 {
        log::ok("result: success");
    } else {
        log::fail("result: failed");
    }
    core::persist_platform_log(&cfg.data_dir);
    code
}

fn run_uninstall_inner(cfg: &UninstallConfig) -> i32 {
    if let Err(e) = cfg.validate() {
        fail(&e);
        return 2;
    }
    let mut sink = |line: String| log::append_raw(&line);
    match core::uninstall(cfg, &mut sink) {
        Ok(()) => 0,
        Err(e) => {
            fail(&e);
            1
        }
    }
}

/// Returns the process exit code (0 = uninstalled).
pub fn run_uninstall(args: &Args) -> i32 {
    let cfg = UninstallConfig::from_args(args);
    log::info("mode: /quiet /uninstall");
    core::log_uninstall_config(&cfg);
    let code = run_uninstall_inner(&cfg);
    if code == 0 {
        log::ok("result: success");
    } else {
        log::fail("result: failed");
    }
    code
}
