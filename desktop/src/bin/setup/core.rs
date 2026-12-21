//! UI-independent pipeline: extract, edit conf, run the agent CLI.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

use crate::args::Args;
use crate::conf::Conf;
use crate::discovery::AgentOutput;
use crate::log;
use crate::payload;

#[cfg(windows)]
pub const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\SQL Audit Platform\agent";
#[cfg(not(windows))]
pub const DEFAULT_INSTALL_DIR: &str = "/opt/sql-audit-platform/agent";

pub const AGENT_BIN: &str = if cfg!(windows) {
    "agent-bin.exe"
} else {
    "agent-bin"
};

pub struct Session {
    pub dir: PathBuf,
}

impl Session {
    pub fn conf_path(&self) -> PathBuf {
        self.dir.join("agent.conf")
    }

    pub fn agent_path(&self) -> PathBuf {
        self.dir.join(AGENT_BIN)
    }

    pub fn load_conf(&self) -> Result<Conf, String> {
        std::fs::read_to_string(self.conf_path())
            .map(|t| Conf::parse(&t))
            .map_err(|e| format!("cannot read agent.conf: {e}"))
    }

    pub fn save_conf(&self, conf: &Conf) -> Result<(), String> {
        std::fs::write(self.conf_path(), conf.to_text())
            .map_err(|e| format!("cannot write agent.conf: {e}"))
    }

    /// Best effort: removes the extracted payload (it contains the client key).
    pub fn cleanup(&self) {
        log::info(format!("removing temp payload dir {}", self.dir.display()));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn install_dir_from_args(args: &Args) -> PathBuf {
    args.install_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(DEFAULT_INSTALL_DIR))
}

/// Copies the run log to `<INSTALL_DIR>\logs\agent-setup.log` (never fails the install).
pub fn persist_agent_log(install_dir: &Path) {
    if install_dir.as_os_str().is_empty() {
        return;
    }
    log::persist_to(&install_dir.join("logs").join("agent-setup.log"));
}

/// Logs the effective agent configuration, never secret values.
pub fn log_config(conf: &Conf) {
    for key in conf.keys() {
        let value = conf.get(&key).unwrap_or_default();
        let upper = key.to_ascii_uppercase();
        let secret = !log::is_non_secret_key(&upper)
            || upper.contains("PASSWORD")
            || upper.contains("TOKEN")
            || upper.contains("SECRET");
        let shown = if secret {
            if value.is_empty() {
                "<empty>"
            } else {
                "<redacted>"
            }
        } else {
            value.as_str()
        };
        log::info(format!("config {key}={shown}"));
    }
}

/// Extracts the payload appended to this executable into a fresh temp dir.
pub fn prepare() -> Result<Session, String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(format!("payload read failed: {msg}"));
        msg
    })?;
    log::info(format!("payload: {} bytes", zip.len()));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("sqlaudit-setup-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| {
        let msg = format!("cannot create temp dir: {e}");
        log::fail(&msg);
        msg
    })?;
    log::info(format!("extracting payload to {}", dir.display()));
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in ["agent.conf", AGENT_BIN] {
        if !session.dir.join(required).is_file() {
            let msg = format!("payload is missing {required}");
            log::fail(&msg);
            session.cleanup();
            return Err(msg);
        }
    }
    log::ok(format!("payload extracted to {}", session.dir.display()));
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(format!("payload read failed: {msg}"));
        msg
    })?;
    log::info(format!("payload: {} bytes", zip.len()));
    std::fs::create_dir_all(dir).map_err(|e| {
        let msg = format!("cannot create {}: {e}", dir.display());
        log::fail(&msg);
        msg
    })?;
    payload::extract(&zip, dir)
}

/// Runs the agent, forwarding each stdout/stderr line. Returns true on exit code 0.
pub fn run_agent(agent: &Path, args: &[String], mut on_line: impl FnMut(String)) -> bool {
    let program_text = agent.display().to_string();
    on_line(format!(
        "[CMD] {}",
        log::command_line(&program_text, args, None)
    ));
    let mut cmd = Command::new(agent);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("cannot start {}: {e}", agent.display());
            on_line(format!("[FAIL] {msg}"));
            return false;
        }
    };
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(out, tx, "stdout")));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(err, tx, "stderr")));
    }
    drop(tx);
    for line in rx {
        on_line(line);
    }
    for r in readers {
        let _ = r.join();
    }
    let status = match child.wait() {
        Ok(s) => s,
        Err(e) => {
            let msg = format!("cannot wait for {}: {e}", agent.display());
            on_line(format!("[FAIL] {msg}"));
            return false;
        }
    };
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".to_string());
    if status.success() {
        on_line(format!("[OK] {} exited with code {code}", agent.display()));
        true
    } else {
        on_line(format!(
            "[FAIL] {} exited with code {code}",
            agent.display()
        ));
        false
    }
}

/// Runs the agent and captures stdout, stderr and the exit status (used by the
/// audit discovery step, which needs the JSON on stdout).
pub fn run_agent_capture(agent: &Path, args: &[String]) -> AgentOutput {
    let program_text = agent.display().to_string();
    log::info(format!(
        "[CMD] {}",
        log::command_line(&program_text, args, None)
    ));
    let mut cmd = Command::new(agent);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match cmd.output() {
        Ok(out) => AgentOutput {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Err(e) => AgentOutput {
            code: None,
            stdout: String::new(),
            stderr: format!("no se pudo ejecutar {}: {e}", agent.display()),
        },
    }
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>, stream: &'static str) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let formatted = if stream == "stderr" {
            format!("[OUT] stderr: {line}")
        } else {
            format!("[OUT] {line}")
        };
        let _ = tx.send(formatted);
    }
}

pub fn check_args(session: &Session) -> Vec<String> {
    vec![
        "--config".into(),
        session.conf_path().display().to_string(),
        "--check".into(),
    ]
}

pub fn install_args(session: &Session, install_dir: Option<&Path>) -> Vec<String> {
    let mut args = vec![
        "install".into(),
        "--config".into(),
        session.conf_path().display().to_string(),
    ];
    if let Some(dir) = install_dir {
        args.push("--install-dir".into());
        args.push(dir.display().to_string());
    }
    args
}
