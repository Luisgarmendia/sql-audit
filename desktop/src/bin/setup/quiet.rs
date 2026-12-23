//! Unattended install: overrides, check, install, log to %TEMP%\sqlaudit-agent-setup.log.

use crate::args::Args;
use crate::core;
use crate::log;

pub fn log_error(message: &str) {
    log::fail(message);
}

/// Returns the process exit code (0 = installed and running).
pub fn run(args: &Args) -> i32 {
    log::info("mode: /quiet install");
    let (ok, install_dir) = match core::prepare() {
        Ok(session) => {
            let ok = pipeline(&session, args);
            let install_dir =
                core::install_dir_from_args(args, instance_id(&session, args).as_deref());
            session.cleanup();
            (ok, install_dir)
        }
        Err(e) => {
            log_error(&e);
            (false, core::install_dir_from_args(args, None))
        }
    };
    if ok {
        log::ok("result: success");
    } else {
        log::fail("result: failed");
    }
    core::persist_agent_log(&install_dir);
    if ok {
        0
    } else {
        1
    }
}

/// INSTANCE_ID the installed agent.conf ends up with (payload plus `KEY=VALUE` overrides).
fn instance_id(session: &core::Session, args: &Args) -> Option<String> {
    let mut conf = session.load_conf().ok()?;
    for (key, value) in &args.overrides {
        conf.set(key, value);
    }
    core::instance_id_of(&conf)
}

fn pipeline(session: &core::Session, args: &Args) -> bool {
    let mut conf = match session.load_conf() {
        Ok(c) => c,
        Err(e) => {
            log_error(&e);
            return false;
        }
    };
    for (key, value) in &args.overrides {
        conf.set(key, value);
        // Values are never logged: they may be secrets.
        log::info(format!("override {key}"));
    }
    log::info(format!(
        "saving agent.conf at {}",
        session.conf_path().display()
    ));
    if let Err(e) = session.save_conf(&conf) {
        log_error(&e);
        return false;
    }
    core::log_config(&conf);
    let agent = session.agent_path();
    log::info("running pre-install check");
    if !core::run_agent(&agent, &core::check_args(session), |l| log::append_raw(&l)) {
        log::fail("pre-install check failed");
        return false;
    }
    log::info("running install");
    if !core::run_agent(
        &agent,
        &core::install_args(session, args.install_dir.as_deref()),
        |l| log::append_raw(&l),
    ) {
        log::fail("install failed");
        return false;
    }
    true
}
