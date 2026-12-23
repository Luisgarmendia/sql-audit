//! Editing `agent.conf` without losing its comments or order, and the `config` subcommand
//! (`show` with secrets masked, `set KEY=VALUE`, `set-password` read without echo). The
//! password is only ever written as `SQL_PASSWORD_ENC` (S5): it goes through the plain
//! `SQL_PASSWORD` form in memory and `secret::rewrite_conf_text` encrypts it before
//! anything reaches the disk.

use crate::config;
use crate::plan;
use crate::platform;
use crate::safefs;
use crate::secret;
use anyhow::{bail, Context, Result};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PLAIN_KEY: &str = "SQL_PASSWORD";
const MASK: &str = "********";

fn key_of(raw: &str) -> &str {
    secret::bare_key(raw)
}

fn is_secret_key(key: &str) -> bool {
    key == PLAIN_KEY || key == secret::ENC_KEY
}

/// `value` as the parser reads it back: quoted when a bare value would be cut or trimmed.
fn format_value(value: &str) -> String {
    let bare = value == value.trim()
        && !value.starts_with('"')
        && !value.contains(" #")
        && !value.contains("\t#");
    if bare {
        value.to_string()
    } else {
        format!("\"{value}\"")
    }
}

/// Sets `key` to `value`: the last existing `KEY=` line is replaced (earlier lines of the
/// key lose to it when parsing anyway), else a line is appended. Every other line, comment
/// and the line endings are kept.
pub fn set_key_text(text: &str, key: &str, value: &str) -> Result<String> {
    if value.contains(['\r', '\n']) {
        bail!("the value of {key} must not contain line breaks");
    }
    let new_line = format!("{key}={}", format_value(value));
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let Some(at) = lines.iter().rposition(|raw| key_of(raw) == key) else {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut out = text.to_string();
        if out.is_empty() || out.ends_with('\n') {
            out.push_str(&new_line);
            if !text.is_empty() {
                out.push_str(eol);
            }
        } else {
            out.push_str(eol);
            out.push_str(&new_line);
        }
        return Ok(out);
    };
    let mut out = String::with_capacity(text.len() + new_line.len());
    for (i, raw) in lines.iter().enumerate() {
        if i == at {
            let body = raw.trim_end_matches(['\r', '\n']);
            out.push_str(&new_line);
            out.push_str(&raw[body.len()..]);
        } else {
            out.push_str(raw);
        }
    }
    Ok(out)
}

/// Applies `edits` and an optional new SQL password to `text`; the password is encrypted
/// with the host key in `conf_dir` (a leftover plain password is converted too).
pub fn apply_edits(
    text: &str,
    edits: &[(String, String)],
    password: Option<&str>,
    conf_dir: &Path,
) -> Result<String> {
    let mut out = text.to_string();
    for (key, value) in edits {
        out = set_key_text(&out, key, value)?;
    }
    if let Some(password) = password {
        if password.is_empty() {
            bail!("the SQL password must not be empty");
        }
        out = set_key_text(&out, PLAIN_KEY, password)?;
    }
    secret::rewrite_conf_text(&out, conf_dir)
}

/// `text` with the value of every password line replaced by a mask.
pub fn mask_secrets(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        // Commented-out passwords (`# SQL_PASSWORD=...`) are masked too.
        let key = key_of(raw).trim_start_matches('#').trim();
        if is_secret_key(key) {
            let body = raw.trim_end_matches(['\r', '\n']);
            let lead = raw.strip_prefix('\u{feff}').map_or("", |_| "\u{feff}");
            let rest = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            let at = rest.find(key).unwrap_or(0);
            out.push_str(lead);
            out.push_str(&rest[..at]);
            out.push_str(&format!("{key}={MASK}"));
            out.push_str(&raw[body.len()..]);
        } else {
            out.push_str(raw);
        }
    }
    out
}

fn conf_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Reads the config file, applies the edits and password, validates every edited value
/// and writes the result; nothing is written when any step fails. Returns a warning when
/// the whole file is (still) inconsistent.
pub fn save_edits(
    path: &Path,
    edits: &[(String, String)],
    password: Option<&str>,
) -> Result<Option<String>> {
    for (key, value) in edits {
        if is_secret_key(key) {
            bail!("{key} cannot be set here: use `config set-password`");
        }
        if key == "INSTANCE_ID" {
            bail!("INSTANCE_ID cannot be changed: it names the service and keys the password");
        }
        config::validate_field(key, value).with_context(|| key.clone())?;
    }
    let text = safefs::read_plain_text(path)?;
    // The folder may be writable by the service account and this may run as root: the
    // host key is used (or created) in a private folder, never through its name there.
    let staging = safefs::PrivateDir::new()?;
    let key = conf_dir(path).join(agent_core::KEY_FILE_NAME);
    let private_key = staging.0.join(agent_core::KEY_FILE_NAME);
    let has_key = std::fs::symlink_metadata(&key).is_ok();
    if has_key {
        safefs::create_private(&private_key, &safefs::read_plain(&key)?)?;
    }
    let out = apply_edits(&text, edits, password, &staging.0)?;
    if !has_key && private_key.is_file() {
        safefs::create_private(&key, &safefs::read_plain(&private_key)?)?;
    }
    secret::write_conf_text(path, &out)?;
    Ok(config::validate_conf_text(&out, &staging.0)
        .err()
        .map(|e| format!("{e:#}")))
}

/// `config set KEY=VALUE` on the file.
pub fn set_value(path: &Path, key: &str, value: &str) -> Result<Option<String>> {
    save_edits(path, &[(key.to_string(), value.to_string())], None)
}

/// `config set-password` on the file.
pub fn set_password(path: &Path, password: &str) -> Result<Option<String>> {
    save_edits(path, &[], Some(password))
}

/// One line from `reader` without its line ending; an error at end of input.
pub fn read_line_from(reader: &mut impl BufRead) -> Result<String> {
    let mut line = String::new();
    if reader
        .read_line(&mut line)
        .context("reading the password")?
        == 0
    {
        bail!("no password received on stdin");
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// Leaves raw mode when dropped, also on panic or an early return.
struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Reads the password from the terminal without echo (raw mode), or one line from a pipe.
fn read_password() -> Result<String> {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        return read_line_from(&mut stdin.lock());
    }
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    eprint!("SQL password: ");
    let _ = std::io::stderr().flush();
    crossterm::terminal::enable_raw_mode().context("reading from the terminal")?;
    let _raw = RawMode;
    let mut password = String::new();
    let result = loop {
        match event::read() {
            Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Enter => break Ok(password),
                KeyCode::Esc => break Err(anyhow::anyhow!("cancelled")),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Err(anyhow::anyhow!("cancelled"))
                }
                KeyCode::Backspace => {
                    password.pop();
                }
                KeyCode::Char(c) => password.push(c),
                _ => {}
            },
            Ok(_) => {}
            Err(e) => break Err(anyhow::Error::from(e).context("reading the password")),
        }
    };
    drop(_raw);
    eprintln!();
    result
}

/// The `config` subcommands.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigCmd {
    Show,
    Set { key: String, value: String },
    SetPassword,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigArgs {
    pub cmd: ConfigCmd,
    pub config: Option<PathBuf>,
}

pub fn parse_config_args(args: &[String]) -> Result<ConfigArgs> {
    let (sub, rest) = args
        .split_first()
        .context("config needs a subcommand: show, set KEY=VALUE or set-password")?;
    let mut config = None;
    let mut positional = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        if a == "--config" {
            config = Some(PathBuf::from(
                it.next().context("missing value for --config")?,
            ));
        } else {
            positional.push(a.as_str());
        }
    }
    let cmd = match (sub.as_str(), positional.as_slice()) {
        ("show", []) => ConfigCmd::Show,
        ("set-password", []) => ConfigCmd::SetPassword,
        ("set", [pair]) => {
            let (key, value) = pair
                .split_once('=')
                .with_context(|| format!("expected KEY=VALUE, got {pair:?}"))?;
            ConfigCmd::Set {
                key: key.trim().to_string(),
                value: value.to_string(),
            }
        }
        ("show" | "set-password", [extra, ..]) | ("set", [_, extra, ..]) => {
            bail!("unexpected argument: {extra}")
        }
        ("set", []) => bail!("config set needs KEY=VALUE"),
        (other, _) => bail!("unknown config subcommand: {other}"),
    };
    Ok(ConfigArgs { cmd, config })
}

/// The config file: `explicit`, else `agent.conf` next to the executable.
pub fn conf_path(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(p);
    }
    let exe = std::env::current_exe().context("locating the running executable")?;
    Ok(exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join(plan::CONF_NAME))
}

/// `agent-bin config ...`.
pub fn run(args: &[String]) -> Result<ExitCode> {
    let args = parse_config_args(args)?;
    let path = conf_path(args.config)?;
    match args.cmd {
        ConfigCmd::Show => {
            let text = safefs::read_plain_text(&path)?;
            print!("{}", mask_secrets(&text));
        }
        ConfigCmd::Set { key, value } => {
            platform::require_privileges()?;
            report(set_value(&path, &key, &value)?);
            println!("{key} updated in {}", path.display());
        }
        ConfigCmd::SetPassword => {
            platform::require_privileges()?;
            let password = read_password()?;
            report(set_password(&path, &password)?);
            println!("SQL password stored encrypted in {}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn report(warning: Option<String>) {
    if let Some(w) = warning {
        eprintln!("warning: the configuration is not complete yet: {w}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::KEY_FILE_NAME;
    use std::path::PathBuf;

    const CONF: &str = "# agent\r\nINSTANCE_ID=prod-1\r\nSQL_USER=u\r\nPOLL_SECONDS=5 # fast\r\nAUDIT_PATH=/a/*.sqlaudit\r\n# tail";

    #[test]
    fn set_key_replaces_the_line_and_keeps_everything_else() {
        let out = set_key_text(CONF, "POLL_SECONDS", "9").unwrap();
        let src: Vec<&str> = CONF.split("\r\n").collect();
        let dst: Vec<&str> = out.split("\r\n").collect();
        assert_eq!(src.len(), dst.len());
        for (i, (a, b)) in src.iter().zip(&dst).enumerate() {
            if i == 3 {
                assert_eq!(*b, "POLL_SECONDS=9");
            } else {
                assert_eq!(a, b);
            }
        }
    }

    #[test]
    fn set_key_appends_a_missing_key_with_the_file_line_ending() {
        let out = set_key_text("A=1\r\nB=2", "SQL_HOST", "db").unwrap();
        assert_eq!(out, "A=1\r\nB=2\r\nSQL_HOST=db");
        let out = set_key_text("A=1\n", "SQL_HOST", "db").unwrap();
        assert_eq!(out, "A=1\nSQL_HOST=db\n");
    }

    #[test]
    fn set_key_quotes_values_the_parser_would_cut_and_round_trips() {
        for value in ["a # b", " spaced ", "\"q\"", "p w#d"] {
            let out = set_key_text("A=1\n", "SQL_USER", value).unwrap();
            let (values, _) = crate::config::parse_conf(&out).unwrap();
            assert_eq!(values["SQL_USER"], value, "{out}");
        }
    }

    #[test]
    fn set_key_rejects_line_breaks() {
        assert!(set_key_text("A=1\n", "SQL_USER", "x\ny").is_err());
        assert!(set_key_text("A=1\n", "SQL_USER", "x\ry").is_err());
    }

    #[test]
    fn apply_edits_with_a_password_stores_it_encrypted_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let edits = vec![("POLL_SECONDS".to_string(), "9".to_string())];
        let out = apply_edits(CONF, &edits, Some("p w#d"), dir.path()).unwrap();
        assert!(
            !out.contains("p w#d") && !out.contains("SQL_PASSWORD="),
            "{out}"
        );
        assert_eq!(out.matches("SQL_PASSWORD_ENC=v1:").count(), 1, "{out}");
        assert!(out.contains("# agent\r\nINSTANCE_ID=prod-1\r\nSQL_USER=u\r\nPOLL_SECONDS=9\r\n"));
        assert!(out.ends_with("# tail") || out.contains("# tail"));
        assert!(dir.path().join(KEY_FILE_NAME).is_file());
        let (values, _) = crate::config::parse_conf(&out).unwrap();
        assert_eq!(
            crate::secret::decrypt_password(dir.path(), "prod-1", &values["SQL_PASSWORD_ENC"])
                .unwrap(),
            "p w#d"
        );
    }

    #[test]
    fn apply_edits_without_password_creates_no_key() {
        let dir = tempfile::tempdir().unwrap();
        let out = apply_edits(CONF, &[], None, dir.path()).unwrap();
        assert_eq!(out, CONF);
        assert!(!dir.path().join(KEY_FILE_NAME).exists());
    }

    #[test]
    fn apply_edits_rejects_an_empty_password() {
        let dir = tempfile::tempdir().unwrap();
        assert!(apply_edits(CONF, &[], Some(""), dir.path()).is_err());
    }

    #[test]
    fn mask_secrets_hides_password_lines_only() {
        let text = "# c\nSQL_USER=u\nSQL_PASSWORD = \"hunter2\" # x\nSQL_PASSWORD_ENC=v1:AAAA\nPOLL_SECONDS=5\n";
        let out = mask_secrets(text);
        assert_eq!(
            out,
            "# c\nSQL_USER=u\nSQL_PASSWORD=********\nSQL_PASSWORD_ENC=********\nPOLL_SECONDS=5\n"
        );
    }

    fn conf_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.conf");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn set_value_writes_a_valid_value() {
        let (_dir, path) = conf_file("INSTANCE_ID=a\nPOLL_SECONDS=5\n");
        set_value(&path, "POLL_SECONDS", "9").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "INSTANCE_ID=a\nPOLL_SECONDS=9\n"
        );
    }

    #[test]
    fn set_value_rejects_bad_input_and_leaves_the_file_unchanged() {
        let original = "INSTANCE_ID=a\nPOLL_SECONDS=5\n";
        let (_dir, path) = conf_file(original);
        for (key, value) in [
            ("POLL_SECONDS", "0"),
            ("SQL_PORT", "70000"),
            ("CONTROLD_ADDR", "http://x"),
            ("NOPE", "1"),
            ("INSTANCE_ID", "other"),
            ("SQL_PASSWORD", "x"),
            ("SQL_PASSWORD_ENC", "x"),
        ] {
            assert!(set_value(&path, key, value).is_err(), "{key}={value}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
    }

    #[test]
    fn set_password_stores_only_the_encrypted_form() {
        let (dir, path) = conf_file("# keep\nINSTANCE_ID=a\nSQL_USER=u\n");
        set_password(&path, "hunter2").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("hunter2") && !text.contains("SQL_PASSWORD="),
            "{text}"
        );
        assert!(text.starts_with("# keep\nINSTANCE_ID=a\nSQL_USER=u\nSQL_PASSWORD_ENC=v1:"));
        assert!(dir.path().join(KEY_FILE_NAME).is_file());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn config_args_parse_each_subcommand() {
        let a =
            |v: &[&str]| parse_config_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["show"]).unwrap().cmd, ConfigCmd::Show);
        let set = a(&["set", "SQL_HOST=db=1", "--config", "x.conf"]).unwrap();
        assert_eq!(
            set.cmd,
            ConfigCmd::Set {
                key: "SQL_HOST".into(),
                value: "db=1".into()
            }
        );
        assert_eq!(set.config, Some(PathBuf::from("x.conf")));
        assert_eq!(a(&["set-password"]).unwrap().cmd, ConfigCmd::SetPassword);
        for bad in [
            &[][..],
            &["set"],
            &["set", "NOEQUALS"],
            &["show", "x"],
            &["zap"],
            &["show", "--config"],
        ] {
            assert!(a(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn password_is_read_as_one_line_without_the_line_ending() {
        assert_eq!(
            read_line_from(&mut "s3cret\r\nrest".as_bytes()).unwrap(),
            "s3cret"
        );
        assert_eq!(read_line_from(&mut "s3cret".as_bytes()).unwrap(), "s3cret");
        assert!(read_line_from(&mut "".as_bytes()).is_err());
    }
}

#[cfg(test)]
mod hardening_tests {
    use super::*;

    #[test]
    fn mask_secrets_handles_a_bom_and_commented_out_passwords() {
        let text = "\u{feff}SQL_PASSWORD=hunter2\n# SQL_PASSWORD=old1\n#SQL_PASSWORD_ENC=v1:AAAA\n  ## SQL_PASSWORD = old2 # x\n# SQL_USER=u\n";
        let out = mask_secrets(text);
        for leak in ["hunter2", "old1", "old2", "AAAA"] {
            assert!(!out.contains(leak), "{leak}: {out:?}");
        }
        assert!(out.contains("# SQL_USER=u\n"));
        assert_eq!(out.lines().count(), 5);
    }

    #[test]
    fn set_key_text_finds_a_key_on_the_bom_line() {
        let out = set_key_text("\u{feff}POLL_SECONDS=5\n", "POLL_SECONDS", "9").unwrap();
        assert_eq!(out.matches("POLL_SECONDS").count(), 1, "{out:?}");
    }
}
