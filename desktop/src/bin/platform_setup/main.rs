//! SQL Audit Platform host installer: a wizard (GPUI) or `/quiet` unattended mode.
//! The platform payload is appended to this executable by the packaging script.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod core;
mod elevate;
mod payload;
mod plan;
mod quiet;
mod sys;
#[path = "../../titlebar.rs"]
mod titlebar;
mod ui;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match args::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            if args::wants_quiet(&argv) {
                // Unattended: never open a window.
                eprintln!("sqlaudit-platform-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(2);
            }
            ui::run_install(args::Args::default(), Err(e));
            return;
        }
    };
    if let Some(dir) = &args.extract {
        match core::extract_to(dir) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("sqlaudit-platform-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = elevate::relaunch_if_needed(&argv) {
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
    ui::run_install(args, prepared);
}
