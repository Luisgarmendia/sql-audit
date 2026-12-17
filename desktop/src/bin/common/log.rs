//! Shared installer logging: every run appends to `%TEMP%\sqlaudit-*-setup.log`.
//! Lines are flushed immediately so a crash or kill still leaves a trace.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

struct State {
    temp_path: PathBuf,
    durable_path: Option<PathBuf>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

pub fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Selects the log file path: `%TEMP%` when set and non-empty, else the fallback.
#[allow(dead_code)]
pub fn select_log_path(temp_dir: Option<&Path>, fallback_dir: &Path, log_name: &str) -> PathBuf {
    match temp_dir.filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.join(log_name),
        None => fallback_dir.join(log_name),
    }
}

pub fn temp_log_path(log_name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let temp = std::env::var_os("TEMP")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        select_log_path(temp.as_deref(), &std::env::temp_dir(), log_name)
    }
    #[cfg(not(windows))]
    {
        std::env::temp_dir().join(log_name)
    }
}

/// Keys whose values are known not to be secret (options of both setups and the
/// `agent.conf` / platform override keys they accept). Every other `KEY=value`
/// is treated as a secret, whatever its name.
const NON_SECRET_KEYS: [&str; 20] = [
    "HTTP_ADDR",
    "GRPC_ADDR",
    "INSTALL_DIR",
    "DATA_DIR",
    "ADVERTISE_ADDR",
    "LAUNCH",
    "SQL_HOST",
    "SQL_PORT",
    "SQL_AUTH",
    "SQL_USER",
    "SQL_TRUST_CERT",
    "AUDIT_PATH",
    "CATEGORIES",
    "START_FROM",
    "POLL_SECONDS",
    "INSTANCE_ID",
    "CONTROLD_ADDR",
    "INSTALLDIR",
    "DATADIR",
    "EXTRACT",
];

/// True when `key` (an override key or `/option` name) may be logged with its value.
pub fn is_non_secret_key(key: &str) -> bool {
    let norm = key
        .trim()
        .trim_start_matches(['/', '-'])
        .to_ascii_uppercase();
    NON_SECRET_KEYS.contains(&norm.as_str())
}

/// Replaces the value of every `KEY=value` argument whose key is not allowlisted.
pub fn redact_arg(arg: &str) -> String {
    match arg.split_once('=') {
        Some((key, _)) if !is_non_secret_key(key) => format!("{key}=<redacted>"),
        _ => arg.to_string(),
    }
}

/// Describes an argument in an error message without its value: the text before
/// the first `=` (truncated), or `<redacted>` when there is no `=` (the whole
/// argument could then be a bare secret).
pub fn arg_label(arg: &str) -> String {
    match arg.split_once('=') {
        Some((key, _)) => key.chars().take(32).collect(),
        None => "<redacted>".to_string(),
    }
}

pub fn redact_args(args: &[String]) -> Vec<String> {
    args.iter().map(|arg| redact_arg(arg)).collect()
}

fn flatten(message: &str) -> String {
    message.replace("\r\n", " ; ").replace(['\r', '\n'], " ; ")
}

/// Formats one log line: `YYYY-MM-DD HH:MM:SS [PREFIX] message`.
pub fn format_line(timestamp: &str, prefix: &str, message: &str) -> String {
    format!(
        "{timestamp} [{}] {}",
        prefix.to_ascii_uppercase(),
        flatten(message)
    )
}

fn quote_arg(arg: &str) -> String {
    if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

/// Formats a full command line for `[CMD]` logging.
pub fn format_command(program: &str, args: &[String], cwd: Option<&Path>) -> String {
    let mut line = quote_arg(program);
    for arg in args {
        line.push(' ');
        line.push_str(&quote_arg(arg));
    }
    if let Some(dir) = cwd {
        line.push_str(&format!(" (cwd: {})", dir.display()));
    }
    flatten(&line)
}

pub fn command_line(program: &str, args: &[String], cwd: Option<&Path>) -> String {
    format_command(program, args, cwd)
}

/// Formats the append-only run header.
#[allow(clippy::too_many_arguments)]
pub fn format_header(
    timestamp: &str,
    version: &str,
    exe: &str,
    args: &[String],
    os_arch: &str,
    user: &str,
    elevated: bool,
    title: &str,
) -> Vec<String> {
    let args = redact_args(args).join(" ");
    vec![
        format_line(timestamp, "INFO", &format!("===== {title} =====")),
        format_line(timestamp, "INFO", &format!("version: {version}")),
        format_line(timestamp, "INFO", &format!("exe: {exe}")),
        format_line(timestamp, "INFO", &format!("args: {args}")),
        format_line(timestamp, "INFO", &format!("os: {os_arch}")),
        format_line(timestamp, "INFO", &format!("user: {user}")),
        format_line(
            timestamp,
            "INFO",
            &format!("elevated: {}", if elevated { "yes" } else { "no" }),
        ),
    ]
}

fn write_line(line: &str) {
    let Some(state) = STATE.get() else {
        return;
    };
    let path = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.temp_path.clone()
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
    }
}

fn emit(prefix: &str, message: &str) {
    let stamp = timestamp();
    write_line(&format_line(&stamp, prefix, message));
}

/// Appends a line that already starts with its `[OK]`/`[FAIL]`/`[INFO]`/`[WARN]` prefix.
pub fn append_raw(line: &str) {
    let stamp = timestamp();
    write_line(&format!("{stamp} {line}"));
}

pub fn info(message: impl AsRef<str>) {
    emit("INFO", message.as_ref());
}

pub fn ok(message: impl AsRef<str>) {
    emit("OK", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    emit("WARN", message.as_ref());
}

pub fn fail(message: impl AsRef<str>) {
    emit("FAIL", message.as_ref());
}

#[allow(dead_code)]
pub fn command(program: &str, args: &[String], cwd: Option<&Path>) {
    emit("CMD", &format_command(program, args, cwd));
}

#[allow(dead_code)]
pub fn out(line: &str) {
    emit("OUT", line);
}

#[allow(dead_code)]
pub fn out_stderr(line: &str) {
    emit("OUT", &format!("stderr: {line}"));
}

#[cfg(windows)]
fn current_user() -> String {
    let user = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let domain = std::env::var("USERDOMAIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match (domain, user) {
        (Some(domain), Some(user)) => format!("{domain}\\{user}"),
        (None, Some(user)) => user,
        _ => "<unknown>".to_string(),
    }
}

#[cfg(not(windows))]
fn current_user() -> String {
    std::env::var("USER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "<unknown>".to_string())
}

#[cfg(windows)]
fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: plain Win32 calls on locally owned buffers and handles.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
fn is_elevated() -> bool {
    false
}

/// Initializes the run log, appending the run header. Safe to call once per process.
pub fn init(log_name: &str, title: &str) {
    let temp_path = temp_log_path(log_name);
    let state = STATE.get_or_init(|| {
        Mutex::new(State {
            temp_path,
            durable_path: None,
        })
    });
    let temp_path = state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .temp_path
        .clone();
    if let Err(e) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&temp_path)
    {
        let _ = e;
        return;
    }
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "<unknown>".to_string());
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let os_arch = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    let user = current_user();
    let elevated = is_elevated();
    let stamp = timestamp();
    let version = env!("CARGO_PKG_VERSION");
    for line in format_header(
        &stamp, version, &exe, &argv, &os_arch, &user, elevated, title,
    ) {
        write_line(&line);
    }
}

/// Copies the temp log to a durable location. Never fails the install: errors are logged.
pub fn persist_to(durable: &Path) {
    if durable.as_os_str().is_empty() {
        return;
    }
    let Some(state) = STATE.get() else {
        return;
    };
    let temp_path = {
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        guard.temp_path.clone()
    };
    info(format!("copying log to {}", durable.display()));
    if let Some(parent) = durable.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            warn(format!(
                "could not create log directory {}: {e}",
                parent.display()
            ));
            return;
        }
    }
    match std::fs::copy(&temp_path, durable) {
        Ok(bytes) => {
            {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.durable_path = Some(durable.to_path_buf());
            }
            ok(format!(
                "log copied to {} ({bytes} bytes)",
                durable.display()
            ));
        }
        Err(e) => warn(format!("could not copy log to {}: {e}", durable.display())),
    }
}

/// Returns the durable log path when the copy exists, otherwise the temp log path.
pub fn display_log_path() -> PathBuf {
    let Some(state) = STATE.get() else {
        return PathBuf::new();
    };
    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(durable) = &guard.durable_path {
        if durable.is_file() {
            return durable.clone();
        }
    }
    guard.temp_path.clone()
}

/// Opens the current log file in Notepad (no console window).
pub fn open_log() -> Result<(), String> {
    let path = display_log_path();
    if path.as_os_str().is_empty() {
        return Err("log file is not available".to_string());
    }
    info(format!("opening log {}", path.display()));
    let result = spawn_notepad(&path);
    if let Err(e) = &result {
        fail(format!("cannot open log {}: {e}", path.display()));
    }
    result
}

#[cfg(windows)]
fn spawn_notepad(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("notepad.exe")
        .arg(path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot start notepad.exe: {e}"))
}

#[cfg(not(windows))]
fn spawn_notepad(_path: &Path) -> Result<(), String> {
    Err("opening the log is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlisted_keys_are_redacted_and_listed_keys_are_not() {
        assert_eq!(redact_arg("SQL_PWD=x"), "SQL_PWD=<redacted>");
        assert_eq!(redact_arg("sql_pwd=x"), "sql_pwd=<redacted>");
        assert_eq!(
            redact_arg("SQL-PASSWORD=Hunter2!"),
            "SQL-PASSWORD=<redacted>"
        );
        assert_eq!(
            redact_arg("SQL PASSWORD=Hunter2!"),
            "SQL PASSWORD=<redacted>"
        );
        assert_eq!(redact_arg("SQL_HOST=db1"), "SQL_HOST=db1");
        assert_eq!(redact_arg("sql_host=db1"), "sql_host=db1");
        assert_eq!(redact_arg("/installdir=C:\\A"), "/installdir=C:\\A");
        assert_eq!(redact_arg("/quiet"), "/quiet");
    }

    #[test]
    fn arg_label_never_carries_the_value() {
        assert_eq!(arg_label("SQL-PASSWORD=Hunter2!"), "SQL-PASSWORD");
        assert_eq!(arg_label("SQL PASSWORD=Hunter2!"), "SQL PASSWORD");
        assert_eq!(arg_label("Hunter2!"), "<redacted>");
        assert_eq!(arg_label(&format!("{}=x", "K".repeat(100))).len(), 32);
        assert_eq!(arg_label(&"K".repeat(100)), "<redacted>");
    }

    #[test]
    fn redacts_secret_override_values() {
        let args: Vec<String> = [
            "/quiet",
            "SQL_PASSWORD=top-secret",
            "sql_password=lower-secret",
            "PASSWORD=another",
            "SQL_HOST=db1",
            "SQL_USER=sa",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let redacted = redact_args(&args);
        assert_eq!(redacted[0], "/quiet");
        assert_eq!(redacted[1], "SQL_PASSWORD=<redacted>");
        assert_eq!(redacted[2], "sql_password=<redacted>");
        assert_eq!(redacted[3], "PASSWORD=<redacted>");
        assert_eq!(redacted[4], "SQL_HOST=db1");
        assert_eq!(redacted[5], "SQL_USER=sa");
        let joined = redacted.join(" ");
        for secret in ["top-secret", "lower-secret", "another"] {
            assert!(!joined.contains(secret), "{joined}");
        }
    }

    #[test]
    fn redacts_any_secret_looking_key() {
        for key in ["DB_PASSWORD", "/sql_passwd", "API_TOKEN", "CLIENT_SECRET"] {
            assert_eq!(
                redact_arg(&format!("{key}=p\"w")),
                format!("{key}=<redacted>")
            );
        }
        assert_eq!(redact_arg("DATA_DIR=C:\\token"), "DATA_DIR=C:\\token");
    }

    #[test]
    fn header_includes_context_and_redacts_secrets() {
        let stamp = "2026-01-02 03:04:05";
        let args = vec![
            "/quiet".to_string(),
            "SQL_PASSWORD=secret".to_string(),
            "SQL_HOST=db1".to_string(),
        ];
        let lines = format_header(
            stamp,
            "0.1.0",
            r"C:\Setup\sqlaudit-agent-setup.exe",
            &args,
            "windows x86_64",
            r"PC\user",
            true,
            "SQL Audit Platform Agent Setup",
        );
        let text = lines.join("\n");
        assert!(text.contains(stamp), "{text}");
        assert!(text.contains("[INFO]"), "{text}");
        assert!(text.contains("version: 0.1.0"), "{text}");
        assert!(
            text.contains(r"exe: C:\Setup\sqlaudit-agent-setup.exe"),
            "{text}"
        );
        assert!(
            text.contains("args: /quiet SQL_PASSWORD=<redacted> SQL_HOST=db1"),
            "{text}"
        );
        assert!(text.contains("os: windows x86_64"), "{text}");
        assert!(text.contains(r"user: PC\user"), "{text}");
        assert!(text.contains("elevated: yes"), "{text}");
        assert!(!text.contains("secret"), "{text}");

        let lines = format_header(
            stamp,
            "0.1.0",
            "exe",
            &[],
            "linux x86_64",
            "user",
            false,
            "Title",
        );
        assert!(lines.join("\n").contains("elevated: no"));
    }

    #[test]
    fn line_formatting_has_prefix_and_stays_single_line() {
        assert_eq!(
            format_line("2026-01-02 03:04:05", "ok", "installed"),
            "2026-01-02 03:04:05 [OK] installed"
        );
        assert_eq!(
            format_line("2026-01-02 03:04:05", "info", "a\nb\r\nc"),
            "2026-01-02 03:04:05 [INFO] a ; b ; c"
        );
        let cmd = format_command(
            "powershell.exe",
            &[
                "-NoProfile".to_string(),
                "two words".to_string(),
                "line1\nline2".to_string(),
            ],
            Some(Path::new(r"C:\Program Files\SQL Audit Platform")),
        );
        assert!(
            cmd.starts_with("powershell.exe -NoProfile \"two words\""),
            "{cmd}"
        );
        assert!(cmd.contains("(cwd: C:\\Program Files\\SQL Audit Platform)"));
        assert!(!cmd.contains('\n'));
    }

    #[test]
    fn log_path_selection_prefers_temp_then_fallback() {
        let temp = Path::new(r"C:\Temp");
        let fallback = Path::new(r"C:\Fallback");
        assert_eq!(
            select_log_path(Some(temp), fallback, "sqlaudit-platform-setup.log"),
            PathBuf::from(r"C:\Temp\sqlaudit-platform-setup.log")
        );
        assert_eq!(
            select_log_path(None, fallback, "sqlaudit-agent-setup.log"),
            PathBuf::from(r"C:\Fallback\sqlaudit-agent-setup.log")
        );
        assert_eq!(
            select_log_path(Some(Path::new("")), fallback, "x.log"),
            PathBuf::from(r"C:\Fallback\x.log")
        );
    }
}
