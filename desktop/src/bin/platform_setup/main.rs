//! SQL Audit Platform host installer: a wizard (GPUI) or `/quiet` unattended mode.
//! The platform payload is appended to this executable by the packaging script.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod core;
mod elevate;
#[path = "../common/handoff.rs"]
mod handoff;
#[path = "../common/log.rs"]
mod log;
#[cfg(windows)]
#[path = "../../../../agent/crates/agent-bin/src/path_entry.rs"]
mod path_entry;
mod payload;
mod plan;
mod quiet;
mod sys;
#[path = "../../titlebar.rs"]
mod titlebar;
mod ui;
mod upgrade;

fn main() {
    let raw_argv: Vec<String> = std::env::args().skip(1).collect();
    log::init("sqlaudit-platform-setup.log", "SQL Audit Platform Setup");
    // A parent killed during the UAC wait leaves its handoff file behind.
    handoff::sweep_stale(&std::env::temp_dir(), std::time::Duration::from_secs(600));
    let argv = match handoff::resolve(raw_argv.clone()) {
        Ok(a) => a,
        Err(e) => {
            log::fail(format!("elevation handoff failed: {e}"));
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if argv != raw_argv {
        log::info(format!("args: {}", log::redact_args(&argv).join(" ")));
    }
    let args = match args::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            if args::wants_quiet(&argv) {
                // Unattended: never open a window.
                eprintln!("sqlaudit-platform-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(2);
            }
            log::fail(format!("invalid arguments: {e}"));
            ui::run_install(args::Args::default(), Err(e));
            return;
        }
    };
    if let Some(dir) = &args.extract {
        log::info(format!("extracting payload to {}", dir.display()));
        match core::extract_to(dir) {
            Ok(()) => {
                log::ok(format!("payload extracted to {}", dir.display()));
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("sqlaudit-platform-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = elevate::relaunch_if_needed(&argv) {
        log::info(format!("elevated relaunch exited with code {code}"));
        std::process::exit(code);
    }
    if args.uninstall {
        if args.quiet {
            std::process::exit(quiet::run_uninstall(&args));
        }
        ui::run_uninstall(args);
        return;
    }
    if args.quiet {
        std::process::exit(quiet::run_install(&args));
    }
    let prepared = core::prepare();
    if let Err(e) = &prepared {
        log::fail(e);
        core::persist_platform_log(&plan::InstallConfig::from_args(&args).data_dir);
    }
    ui::run_install(args, prepared);
}
