//! Unattended install/uninstall: log to %TEMP%\sqlaudit-platform-setup.log.

use sql_audit_desktop::i18n;

use crate::args::Args;
use crate::core;
use crate::log;
use crate::plan::{InstallConfig, UninstallConfig};

pub fn log_error(message: &str) {
    log::fail(message);
}

fn fail(message: &str) {
    log::fail(message);
    eprintln!(
        "{}",
        i18n::t_fmt(
            "platform_setup.quiet.prefixed_error",
            &[("message", message)]
        )
    );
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
    log::info(i18n::t_fmt(
        "platform_setup.quiet.removing_temp_payload",
        &[("dir", &session.dir.display().to_string())],
    ));
    session.cleanup();
    match result {
        Ok(info) => {
            log::ok(i18n::t_fmt(
                "platform_setup.quiet.console_url",
                &[("url", &info.console_url)],
            ));
            log::ok(i18n::t_fmt(
                "platform_setup.quiet.admin_token",
                &[("path", &info.token_path.display().to_string())],
            ));
            if cfg.launch {
                match core::launch_console(&cfg.install_dir) {
                    Ok(()) => log::ok(i18n::t_fmt(
                        "platform_setup.quiet.launched",
                        &[("path", &cfg.desktop_exe().display().to_string())],
                    )),
                    Err(e) => log::warn(i18n::t_fmt(
                        "platform_setup.quiet.launch_failed",
                        &[("error", &e)],
                    )),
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
    log::info(i18n::t("platform_setup.quiet.mode_install"));
    core::log_install_config(&cfg);
    let code = run_install_inner(&cfg);
    if code == 0 {
        log::ok(i18n::t("platform_setup.quiet.result_success"));
    } else {
        log::fail(i18n::t("platform_setup.quiet.result_failed"));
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
    log::info(i18n::t("platform_setup.quiet.mode_uninstall"));
    core::log_uninstall_config(&cfg);
    let code = run_uninstall_inner(&cfg);
    if code == 0 {
        log::ok(i18n::t("platform_setup.quiet.result_success"));
    } else {
        log::fail(i18n::t("platform_setup.quiet.result_failed"));
    }
    code
}
