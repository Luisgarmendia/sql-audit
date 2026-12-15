//! SQL Audit Platform Agent installer: a wizard (GPUI) or `/quiet` unattended mode.
//! The agent payload is appended to this executable by the control plane factory.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod conf;
mod core;
mod elevate;
mod payload;
mod quiet;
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
                eprintln!("sqlaudit-agent-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(2);
            }
            ui::run(Err(e));
            return;
        }
    };
    if let Some(dir) = &args.extract {
        match core::extract_to(dir) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("sqlaudit-agent-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = elevate::relaunch_if_needed(&argv) {
        std::process::exit(code);
    }
    if args.quiet {
        std::process::exit(quiet::run(&args));
    }
    ui::run(core::prepare());
}
