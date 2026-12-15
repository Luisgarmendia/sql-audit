//! Unattended install: overrides, check, install, log to %TEMP%\sqlaudit-agent-setup.log.

use std::io::Write;
use std::path::PathBuf;

use crate::args::Args;
use crate::core;

fn log_path() -> PathBuf {
    std::env::temp_dir().join("sqlaudit-agent-setup.log")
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

/// Returns the process exit code (0 = installed and running).
pub fn run(args: &Args) -> i32 {
    append("--- sqlaudit-agent-setup /quiet ---");
    let session = match core::prepare() {
        Ok(s) => s,
        Err(e) => {
            log_error(&e);
            return 1;
        }
    };
    let ok = pipeline(&session, args);
    session.cleanup();
    append(if ok {
        "result: success"
    } else {
        "result: failed"
    });
    if ok {
        0
    } else {
        1
    }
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
        append(&format!("override {key}"));
    }
    if let Err(e) = session.save_conf(&conf) {
        log_error(&e);
        return false;
    }
    let agent = session.agent_path();
    append("check");
    if !core::run_agent(&agent, &core::check_args(session), |l| append(&l)) {
        append("[FAIL] pre-install check failed");
        return false;
    }
    append("install");
    if !core::run_agent(
        &agent,
        &core::install_args(session, args.install_dir.as_deref()),
        |l| append(&l),
    ) {
        append("[FAIL] install failed");
        return false;
    }
    true
}
