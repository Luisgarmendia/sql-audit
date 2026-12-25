//! UI-independent pipeline: extract, edit conf, run the agent CLI.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

use sql_audit_desktop::i18n;

use crate::args::Args;
use crate::conf::Conf;
use crate::discovery::AgentOutput;
use crate::instance_suffix;
use crate::log;
use crate::payload;

/// Common root of the per-instance install directories (`<root>\<suffix>`); the agent
/// (`agent-bin install`) uses the same layout when no directory is given.
#[cfg(windows)]
pub const DEFAULT_INSTALL_ROOT: &str = r"C:\Program Files\SQL Audit Platform\agent";
#[cfg(not(windows))]
pub const DEFAULT_INSTALL_ROOT: &str = "/opt/sql-audit-platform/agent";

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
            .map_err(|e| i18n::t_fmt("setup.core.cannot_read_conf", &[("error", &e.to_string())]))
    }

    pub fn save_conf(&self, conf: &Conf) -> Result<(), String> {
        std::fs::write(self.conf_path(), conf.to_text())
            .map_err(|e| i18n::t_fmt("setup.core.cannot_write_conf", &[("error", &e.to_string())]))
    }

    /// Best effort: removes the extracted payload (it contains the client key).
    pub fn cleanup(&self) {
        log::info(i18n::t_fmt(
            "setup.core.removing_temp_payload",
            &[("dir", &self.dir.display().to_string())],
        ));
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Install directory: `/installdir` when given, else the one of `instance_id` under the
/// common root, so installing another instance never reuses (or replaces) this one.
pub fn install_dir_from_args(args: &Args, instance_id: Option<&str>) -> PathBuf {
    if let Some(dir) = &args.install_dir {
        return dir.clone();
    }
    match instance_id.and_then(instance_suffix::service_suffix) {
        Some(suffix) => Path::new(DEFAULT_INSTALL_ROOT).join(suffix),
        None => PathBuf::from(DEFAULT_INSTALL_ROOT),
    }
}

/// Windows service name shown to the user (`SqlAuditAgent$<suffix>`).
pub fn service_label(instance_id: Option<&str>) -> String {
    instance_id
        .and_then(instance_suffix::windows_service_name)
        .unwrap_or_else(|| format!("{}<instance>", instance_suffix::SERVICE_PREFIX))
}

/// `INSTANCE_ID` of the (edited) agent.conf.
pub fn instance_id_of(conf: &Conf) -> Option<String> {
    conf.get("INSTANCE_ID").filter(|id| !id.trim().is_empty())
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
                i18n::t("setup.core.secret_empty")
            } else {
                i18n::t("setup.core.secret_redacted")
            }
        } else {
            value.as_str()
        };
        log::info(i18n::t_fmt(
            "setup.core.config_line",
            &[("key", &key), ("value", shown)],
        ));
    }
}

/// Extracts the payload appended to this executable into a fresh temp dir.
pub fn prepare() -> Result<Session, String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(i18n::t_fmt(
            "setup.core.payload_read_failed",
            &[("message", &msg)],
        ));
        msg
    })?;
    log::info(i18n::t_fmt(
        "setup.core.payload_bytes",
        &[("bytes", &zip.len().to_string())],
    ));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("sqlaudit-setup-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| {
        let msg = i18n::t_fmt(
            "setup.core.cannot_create_temp_dir",
            &[("error", &e.to_string())],
        );
        log::fail(&msg);
        msg
    })?;
    log::info(i18n::t_fmt(
        "setup.core.extracting_payload",
        &[("dir", &dir.display().to_string())],
    ));
    let session = Session { dir };
    if let Err(e) = payload::extract(&zip, &session.dir) {
        session.cleanup();
        return Err(e);
    }
    for required in ["agent.conf", AGENT_BIN] {
        if !session.dir.join(required).is_file() {
            let msg = i18n::t_fmt("setup.core.payload_missing", &[("required", required)]);
            log::fail(&msg);
            session.cleanup();
            return Err(msg);
        }
    }
    log::ok(i18n::t_fmt(
        "setup.core.payload_extracted",
        &[("dir", &session.dir.display().to_string())],
    ));
    Ok(session)
}

/// Extracts to an explicit directory (troubleshooting).
pub fn extract_to(dir: &Path) -> Result<(), String> {
    let zip = payload::read_own_payload().map_err(|e| {
        let msg = e.to_string();
        log::fail(i18n::t_fmt(
            "setup.core.payload_read_failed",
            &[("message", &msg)],
        ));
        msg
    })?;
    log::info(i18n::t_fmt(
        "setup.core.payload_bytes",
        &[("bytes", &zip.len().to_string())],
    ));
    std::fs::create_dir_all(dir).map_err(|e| {
        let msg = i18n::t_fmt(
            "setup.core.cannot_create_dir",
            &[
                ("dir", &dir.display().to_string()),
                ("error", &e.to_string()),
            ],
        );
        log::fail(&msg);
        msg
    })?;
    payload::extract(&zip, dir)
}

/// Runs the agent, forwarding each stdout/stderr line. Returns true on exit code 0.
pub fn run_agent(agent: &Path, args: &[String], mut on_line: impl FnMut(String)) -> bool {
    let program_text = agent.display().to_string();
    let command = log::command_line(&program_text, args, None);
    on_line(i18n::t_fmt("setup.core.cmd_line", &[("command", &command)]));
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
            let msg = i18n::t_fmt(
                "setup.core.cannot_start_agent",
                &[
                    ("agent", &agent.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            on_line(i18n::t_fmt("setup.core.fail_line", &[("message", &msg)]));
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
            let msg = i18n::t_fmt(
                "setup.core.cannot_wait_agent",
                &[
                    ("agent", &agent.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            on_line(i18n::t_fmt("setup.core.fail_line", &[("message", &msg)]));
            return false;
        }
    };
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".to_string());
    if status.success() {
        on_line(i18n::t_fmt(
            "setup.core.agent_exited_ok",
            &[("agent", &agent.display().to_string()), ("code", &code)],
        ));
        true
    } else {
        on_line(i18n::t_fmt(
            "setup.core.agent_exited_fail",
            &[("agent", &agent.display().to_string()), ("code", &code)],
        ));
        false
    }
}

/// Runs the agent and captures stdout, stderr and the exit status (used by the
/// audit discovery step, which needs the JSON on stdout).
pub fn run_agent_capture(agent: &Path, args: &[String]) -> AgentOutput {
    let program_text = agent.display().to_string();
    let command = log::command_line(&program_text, args, None);
    log::info(i18n::t_fmt("setup.core.cmd_line", &[("command", &command)]));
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
            stderr: i18n::t_fmt(
                "setup.core.exec_failed",
                &[
                    ("agent", &agent.display().to_string()),
                    ("error", &e.to_string()),
                ],
            ),
        },
    }
}

fn pump(reader: impl std::io::Read, tx: mpsc::Sender<String>, stream: &'static str) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let formatted = if stream == "stderr" {
            i18n::t_fmt("setup.core.out_stderr", &[("line", &line)])
        } else {
            i18n::t_fmt("setup.core.out", &[("line", &line)])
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args_with_dir(dir: Option<&str>) -> Args {
        let mut argv = vec!["/quiet".to_string()];
        if let Some(d) = dir {
            argv.push(format!("/installdir={d}"));
        }
        crate::args::parse(&argv).unwrap()
    }

    #[test]
    fn default_install_dir_is_per_instance_under_the_common_root() {
        let a = install_dir_from_args(&args_with_dir(None), Some("sql-01"));
        let b = install_dir_from_args(&args_with_dir(None), Some("sql-02"));
        assert_eq!(a, Path::new(DEFAULT_INSTALL_ROOT).join("sql-01"));
        assert_ne!(a, b);
        // Unsafe characters never reach the path.
        let odd = install_dir_from_args(&args_with_dir(None), Some("Sql.01\\x"));
        assert!(odd.starts_with(DEFAULT_INSTALL_ROOT));
        let leaf = odd.file_name().unwrap().to_string_lossy().into_owned();
        assert!(leaf
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_'));
    }

    #[test]
    fn an_explicit_install_dir_wins_and_no_instance_falls_back_to_the_root() {
        let args = args_with_dir(Some("D:/custom"));
        assert_eq!(
            install_dir_from_args(&args, Some("sql-01")),
            PathBuf::from("D:/custom")
        );
        assert_eq!(
            install_dir_from_args(&args_with_dir(None), None),
            PathBuf::from(DEFAULT_INSTALL_ROOT)
        );
        assert_eq!(
            install_dir_from_args(&args_with_dir(None), Some("")),
            PathBuf::from(DEFAULT_INSTALL_ROOT)
        );
    }

    #[test]
    fn service_label_names_the_per_instance_service() {
        assert_eq!(service_label(Some("sql-01")), "SqlAuditAgent$sql-01");
        assert_eq!(service_label(None), "SqlAuditAgent$<instance>");
    }

    #[test]
    fn install_args_pass_the_directory_only_when_given() {
        let session = Session {
            dir: PathBuf::from("/tmp/x"),
        };
        let a = install_args(&session, None);
        assert_eq!(a[0], "install");
        assert!(!a.contains(&"--install-dir".to_string()));
        let b = install_args(&session, Some(Path::new("/opt/a/sql-01")));
        assert_eq!(b[b.len() - 2..], ["--install-dir", "/opt/a/sql-01"]);
    }

    #[test]
    fn agent_exec_failure_message_switches_language() {
        use sql_audit_desktop::i18n::Lang;

        let missing = Path::new("sqlaudit-agent-binary-that-does-not-exist");
        {
            let _locale = crate::test_locale(Lang::Es);
            let out = run_agent_capture(missing, &[]);
            assert!(
                out.stderr.starts_with("no se pudo ejecutar"),
                "{}",
                out.stderr
            );
        }
        {
            let _locale = crate::test_locale(Lang::En);
            let out = run_agent_capture(missing, &[]);
            assert!(out.stderr.starts_with("could not run"), "{}", out.stderr);
            assert!(!out.stderr.contains("no se pudo"));
        }
    }
}
