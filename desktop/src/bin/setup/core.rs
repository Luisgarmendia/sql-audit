//! UI-independent pipeline: extract, edit conf, run the agent CLI.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

use crate::conf::Conf;
use crate::payload;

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
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Extracts the payload appended to this executable into a fresh temp dir.
pub fn prepare() -> Result<Session, String> {
    let zip = payload::read_own_payload().map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("sqlaudit-setup-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create temp dir: {e}"))?;
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in ["agent.conf", AGENT_BIN] {
        if !session.dir.join(required).is_file() {
            session.cleanup();
            return Err(format!("payload is missing {required}"));
        }
    }
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    payload::extract(&zip, dir)
}

/// Runs the agent, forwarding each stdout/stderr line. Returns true on exit code 0.
pub fn run_agent(agent: &Path, args: &[String], mut on_line: impl FnMut(String)) -> bool {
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
            on_line(format!("[FAIL] cannot start {}: {e}", agent.display()));
            return false;
        }
    };
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(out, tx)));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || pump(err, tx)));
    }
    drop(tx);
    for line in rx {
        on_line(line);
    }
    for r in readers {
        let _ = r.join();
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let _ = tx.send(line);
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
