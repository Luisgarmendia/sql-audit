//! SQL Audit Platform Agent installer: a wizard (GPUI) or `/quiet` unattended mode.
//! The agent payload is appended to this executable by the control plane factory.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod args;
mod conf;
mod core;
mod discovery;
mod elevate;
#[path = "../common/handoff.rs"]
mod handoff;
#[path = "../../../../agent/crates/agent-bin/src/instance_suffix.rs"]
mod instance_suffix;
#[path = "../common/log.rs"]
mod log;
mod payload;
mod quiet;
#[path = "../../titlebar.rs"]
mod titlebar;
mod ui;

fn main() {
    let raw_argv: Vec<String> = std::env::args().skip(1).collect();
    log::init("sqlaudit-agent-setup.log", "SQL Audit Platform Agent Setup");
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
                eprintln!("sqlaudit-agent-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(2);
            }
            log::fail(format!("invalid arguments: {e}"));
            ui::run(Err(e), core::DEFAULT_INSTALL_ROOT.into());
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
                eprintln!("sqlaudit-agent-setup: {e}");
                quiet::log_error(&e);
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = elevate::relaunch_if_needed(&argv) {
        log::info(format!("elevated relaunch exited with code {code}"));
        std::process::exit(code);
    }
    if args.quiet {
        std::process::exit(quiet::run(&args));
    }
    let prepared = core::prepare();
    // The per-instance directory depends on the INSTANCE_ID of the payload agent.conf.
    let instance_id = prepared
        .as_ref()
        .ok()
        .and_then(|s| s.load_conf().ok())
        .and_then(|c| core::instance_id_of(&c));
    let install_dir = core::install_dir_from_args(&args, instance_id.as_deref());
    if let Err(e) = &prepared {
        log::fail(e);
        core::persist_agent_log(&install_dir);
    }
    ui::run(prepared, install_dir);
}
