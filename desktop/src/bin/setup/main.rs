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

use sql_audit_desktop::i18n::{self, Lang};

/// Sets the process locale without touching the desktop `lang.txt` file.
fn apply_language(lang: Lang) {
    let args = vec![
        "sqlaudit-agent-setup".to_string(),
        "--lang".to_string(),
        lang.as_str().to_string(),
    ];
    i18n::init(&args);
}

/// Resolves the startup locale from the raw argv and `SQLAUDIT_LANG`.
fn set_startup_language(argv: &[String]) {
    let env_lang = std::env::var("SQLAUDIT_LANG").ok();
    let flag = args::language_flag(argv);
    apply_language(args::resolve_language(flag.as_deref(), env_lang.as_deref()));
}

fn main() {
    let raw_argv: Vec<String> = std::env::args().skip(1).collect();
    set_startup_language(&raw_argv);
    log::init("sqlaudit-agent-setup.log", i18n::t("setup.log.title"));
    // A parent killed during the UAC wait leaves its handoff file behind.
    handoff::sweep_stale(&std::env::temp_dir(), std::time::Duration::from_secs(600));
    let argv = match handoff::resolve(raw_argv.clone()) {
        Ok(a) => a,
        Err(e) => {
            let message = i18n::t_fmt("setup.main.elevation_handoff_failed", &[("error", &e)]);
            log::fail(&message);
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if argv != raw_argv {
        set_startup_language(&argv);
        log::info(i18n::t_fmt(
            "setup.main.args_logged",
            &[("args", &log::redact_args(&argv).join(" "))],
        ));
    }
    let args = match args::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            if args::wants_quiet(&argv) {
                // Unattended: never open a window.
                eprintln!(
                    "{}",
                    i18n::t_fmt("setup.main.prefixed_error", &[("error", &e)])
                );
                quiet::log_error(&e);
                std::process::exit(2);
            }
            log::fail(i18n::t_fmt("setup.main.invalid_args_log", &[("error", &e)]));
            ui::run(Err(e), core::DEFAULT_INSTALL_ROOT.into());
            return;
        }
    };
    if args.help {
        println!("{}", args::usage());
        return;
    }
    if let Some(dir) = &args.extract {
        log::info(i18n::t_fmt(
            "setup.main.extracting_payload",
            &[("dir", &dir.display().to_string())],
        ));
        match core::extract_to(dir) {
            Ok(()) => {
                log::ok(i18n::t_fmt(
                    "setup.main.payload_extracted",
                    &[("dir", &dir.display().to_string())],
                ));
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!(
                    "{}",
                    i18n::t_fmt("setup.main.prefixed_error", &[("error", &e)])
                );
                quiet::log_error(&e);
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = elevate::relaunch_if_needed(&argv) {
        log::info(i18n::t_fmt(
            "setup.main.elevated_relaunch_exited",
            &[("code", &code.to_string())],
        ));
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

#[cfg(test)]
pub(crate) fn test_locale_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
pub(crate) struct TestLocale {
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
pub(crate) fn test_locale(lang: Lang) -> TestLocale {
    let guard = test_locale_lock();
    apply_language(lang);
    TestLocale { _guard: guard }
}

#[cfg(test)]
impl Drop for TestLocale {
    fn drop(&mut self) {
        apply_language(Lang::Es);
    }
}
