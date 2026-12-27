//! SQL Audit agent entrypoint: wiring, config and lifecycle only (ADR A1).
//!
//! Runs the pipeline `Source -> DiskBuffer -> Reporter`, where the source is the
//! mock (default) or the SQL Server audit source (`--source sqlserver`); `--check`
//! diagnoses the setup and exits; `--peek <n>` prints the next `n` SQL events read-only. Subcommands: `service` (service-manager entry
//! point), `install`, `uninstall`, `status`.

mod capture;
mod check;
mod command;
mod confedit;
mod config;
mod console;
mod discover;
mod i18n;
mod install;
mod instance_suffix;
mod logfile;
mod path_entry;
mod peek;
mod plan;
mod recovery;
mod runner;
mod safefs;
mod secret;
mod service;
mod winacl;

#[cfg(unix)]
#[path = "platform_unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "platform_windows.rs"]
mod platform;

use agent_core::LogBuffer;
use anyhow::{Context, Result};
use std::io::{self, Write};
use std::process::ExitCode;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

/// `tracing_subscriber` writer factory whose writers redact secret values before
/// forwarding each formatted line.
pub(crate) struct RedactingMakeWriter<W>(W);

impl<W> RedactingMakeWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self(inner)
    }
}

struct RedactingWriter<W: Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: Write> RedactingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            pending: Vec::new(),
        }
    }

    fn write_complete_lines(&mut self) -> io::Result<()> {
        loop {
            let Some(end) = self.pending.iter().position(|&byte| byte == b'\n') else {
                return Ok(());
            };
            let redacted = agent_core::redact(&String::from_utf8_lossy(&self.pending[..=end]));
            self.inner.write_all(redacted.as_bytes())?;
            self.pending.drain(..=end);
        }
    }

    fn flush_pending(&mut self) {
        if !self.pending.is_empty() {
            let redacted = agent_core::redact(&String::from_utf8_lossy(&self.pending));
            let _ = self.inner.write_all(redacted.as_bytes());
            self.pending.clear();
        }
        let _ = self.inner.flush();
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        self.write_complete_lines()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.write_complete_lines()?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        self.flush_pending();
    }
}

impl<'a, W: MakeWriter<'a>> MakeWriter<'a> for RedactingMakeWriter<W> {
    type Writer = RedactingWriter<W::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter::new(self.0.make_writer())
    }
}

const HELP: &str = "\
SQL Audit agent

USAGE:
    agent-bin [FLAGS]                 run in the foreground (until ctrl-c)
    agent-bin service|install|uninstall|status ...
    agent-bin install --config <file> [--install-dir <dir>] [--skip-check]
                                      one service per instance: SqlAuditAgent$<suffix>
    agent-bin install --answers <file> [--install-dir <dir>] [--skip-check]
                                      unattended install: the answers file is an agent.conf
                                      (a plain SQL_PASSWORD is stored encrypted)
    agent-bin console [--config <file>] [--lang es|en]
                                      full-screen management console (keyboard only);
                                      --lang selects the language (also SQLAUDIT_LANG)
    agent-bin check|discover [FLAGS]  same as --check / --discover-audits
    agent-bin config show [--config <file>]
                                      print agent.conf with the password masked
    agent-bin config set KEY=VALUE [--config <file>]
                                      validate and set one value (needs admin/root)
    agent-bin config set-password [--config <file>]
                                      read the SQL password from the terminal (no echo) or
                                      stdin and store it encrypted (needs admin/root)
    agent-bin uninstall|status [--instance <id>] [--quiet] [--keep-data]
                                      default: the instance of this install directory
    agent-bin command install|cleanup
                                      create the sqlaudit-agent command, or remove it when
                                      no agent is installed (needs admin/root)

INSTALLED COMMAND (administrator terminal on Windows, sudo on Linux):
    sqlaudit-agent [--instance <id>] <any of the above>
                                      manages the installed agent; --instance is required
                                      when the host has several (Linux: not the agent's
                                      foreground run, which the service does)

FLAGS:
    --lang es|en   language for operator and service messages; precedence: --lang >
                   SQLAUDIT_LANG > agent.conf LANGUAGE > es; an invalid value is ignored
                   (also accepted as --lang=es|en)
    --check        diagnose the setup (SQL Server, audit path, controld) and exit
    --discover-audits
                   print the SQL Server audits as JSON (audit_name, path, enabled,
                   file_audit) for the installer and exit; read-only, needs the SQL
                   connection settings but no AUDIT_PATH
    --peek <n>     connect to SQL Server, show the current cursor (or what START_FROM
                   would initialise) and print the next <n> mapped events. Read-only:
                   the cursor is neither advanced nor saved and controld is not contacted
    --sql-host accepts HOST or HOST\\INSTANCE (named instance: --sql-port is then required)
    --config <file>, --source <mock|sqlserver>, --sql-host, --sql-port, --sql-auth,
    --sql-user, --sql-conn, --sql-trust-cert, --audit-path, --audit-exclude, --poll-seconds,
    --start-from <now|beginning>, --categories, --controld-addr, --instance-id,
    --buffer-path, --buffer-max-bytes, --tls-cert, --tls-key, --tls-ca, --tls-domain
                   settings; precedence: flags > SQLAUDIT_<KEY> env > agent.conf
    --version      print the agent version and exit
    -h, --help     show this help
";

/// Command line with the global `--lang` option removed before dispatch.
#[derive(Debug, Default, PartialEq, Eq)]
struct CommandLine {
    lang: Option<String>,
    args: Vec<String>,
}

/// Removes `--lang <value>` and `--lang=<value>`; a missing or invalid value never fails
/// startup, it is ignored and falls through during resolution.
fn split_lang_flag(args: &[String]) -> CommandLine {
    let mut parsed = CommandLine::default();
    let mut it = args.iter().peekable();
    while let Some(arg) = it.next() {
        if arg == "--lang" {
            if it.peek().is_some_and(|value| !value.starts_with("--")) {
                parsed.lang = it.next().cloned();
            }
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            parsed.lang = Some(value.to_string());
        } else {
            parsed.args.push(arg.clone());
        }
    }
    parsed
}

/// Last value of `flag` in `args` (both `--flag value` and `--flag=value`).
fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut found = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == flag {
            if let Some(value) = it.next() {
                found = Some(value.clone());
            }
        } else if let Some(value) = arg
            .strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
        {
            found = Some(value.to_string());
        }
    }
    found
}

/// Config file that may hold the saved language: `--config`/`--answers`, else
/// `SQLAUDIT_CONFIG`, else for commands that load a config the adjacent `agent.conf`.
fn config_path_for_language(
    args: &[String],
    exe_dir: Option<&std::path::Path>,
    load_config: bool,
) -> Option<std::path::PathBuf> {
    let explicit = ["--config", "--answers"]
        .into_iter()
        .find_map(|flag| flag_value(args, flag))
        .or_else(|| std::env::var("SQLAUDIT_CONFIG").ok())
        .filter(|path| !path.trim().is_empty());
    if let Some(path) = explicit {
        return Some(std::path::PathBuf::from(path));
    }
    if !load_config {
        return None;
    }
    let path = exe_dir?.join(config::DEFAULT_CONFIG_FILE);
    path.is_file().then_some(path)
}

/// Language resolution for the main command line: flag > env > loaded config > `es`.
fn resolve_command_language(
    flag: Option<&str>,
    env: Option<&str>,
    config_path: Option<&std::path::Path>,
) -> i18n::Lang {
    let config = config_path.and_then(config::read_language);
    i18n::resolve(flag, env, config.as_deref())
}

fn apply_language(flag: Option<&str>, args: &[String], load_config: bool) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    let env = std::env::var("SQLAUDIT_LANG").ok();
    let config = config_path_for_language(args, exe_dir.as_deref(), load_config);
    i18n::set(resolve_command_language(
        flag,
        env.as_deref(),
        config.as_deref(),
    ));
}

fn main() -> Result<ExitCode> {
    // Keeps the version mark `install` looks for in installed binaries.
    std::hint::black_box(&command::VERSION_TAG);
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let command_line = split_lang_flag(&raw_args);
    let args = command_line.args;
    let lang = command_line.lang.as_deref();
    if std::env::current_exe().is_ok_and(|exe| command::is_launcher(&exe)) {
        apply_language(lang, &args, true);
        // The launcher may run the console in-process or delegate to the instance's agent:
        // carry an explicit flag into the child through the env var it already understands.
        if let Some(parsed) = lang.and_then(i18n::Lang::parse) {
            std::env::set_var("SQLAUDIT_LANG", parsed.code());
        }
        return command::launch(&args);
    }
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some("--version") => {
            println!("{}", agent_core::VERSION);
            Ok(ExitCode::SUCCESS)
        }
        Some("console") => {
            // The console keeps its own `--lang` parser and config lookup; forward the
            // global flag so it resolves the same way.
            let mut console_args = args[1..].to_vec();
            if let Some(value) = lang {
                console_args.extend(["--lang".to_string(), value.to_string()]);
            }
            console::run(&console_args)
        }
        Some("command") => {
            apply_language(lang, &args, false);
            command::run(&args[1..])
        }
        Some("config") => {
            apply_language(lang, &args, true);
            confedit::run(&args[1..])
        }
        Some(sub @ ("check" | "discover")) => {
            apply_language(lang, &args, true);
            run_foreground(flag_form(sub, &args[1..]))
        }
        Some("service") => {
            apply_language(lang, &args, true);
            service::run(args[1..].to_vec())
        }
        Some("install") => {
            apply_language(lang, &args, true);
            install::install(&args[1..])
        }
        Some("uninstall") => {
            apply_language(lang, &args, true);
            install::uninstall(&args[1..])
        }
        Some("status") => {
            apply_language(lang, &args, true);
            install::status(&args[1..])
        }
        _ => {
            apply_language(lang, &args, true);
            run_foreground(args)
        }
    }
}

/// `check` and `discover` are the subcommand spellings of `--check` and `--discover-audits`.
fn flag_form(sub: &str, rest: &[String]) -> Vec<String> {
    let flag = if sub == "check" {
        "--check"
    } else {
        "--discover-audits"
    };
    std::iter::once(flag.to_string())
        .chain(rest.iter().cloned())
        .collect()
}

/// True for the agent pipeline (foreground or service); one-shot management
/// commands stay outside the single-instance lock and startup rollback.
fn is_pipeline_run(args: &[String]) -> bool {
    !args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--check" | "--discover-audits" | "--peek"))
}

/// Fails startup when the data directory is writable by another principal.
pub(crate) fn validate_data_dir(data_dir: &std::path::Path) -> Result<()> {
    agent_core::safefs::validate_private_dir(data_dir).with_context(|| {
        format!(
            "agent data directory {} is not private to this account",
            data_dir.display()
        )
    })?;
    #[cfg(windows)]
    if data_dir.exists() {
        let findings = crate::winacl::findings(data_dir, None)
            .context("checking the agent data directory permissions")?;
        // The current user owns its temporary/data folders with inherited group
        // entries; only broad built-in principals other than the account itself
        // make the folder writable by another user here.
        const BROAD: [&str; 5] = [
            "S-1-1-0",
            "S-1-5-11",
            "S-1-5-32-545",
            "S-1-5-32-546",
            "S-1-5-7",
        ];
        let bad: Vec<_> = findings
            .into_iter()
            .filter(|f| BROAD.contains(&f.sid.as_str()))
            .collect();
        if !bad.is_empty() {
            anyhow::bail!(
                "agent data directory {} is writable by another principal: {}",
                data_dir.display(),
                crate::winacl::explain(&bad)
            );
        }
    }
    Ok(())
}

/// Runs the agent (or `--check`) in the foreground until ctrl-c.
pub fn run_foreground(args: Vec<String>) -> Result<ExitCode> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let pipeline = is_pipeline_run(&args);
    let data_dir = config::early_data_dir(&args, |key| std::env::var(key).ok(), exe_dir.as_deref());
    let _lock = if pipeline {
        validate_data_dir(&data_dir)?;
        Some(platform::acquire_instance_lock(&data_dir)?)
    } else {
        None
    };
    let guard = platform::foreground_guard();
    let mut startup = pipeline.then(|| runner::startup(&data_dir, &guard));
    if let Some(startup) = startup.as_mut() {
        if let Some(exit) = startup.take_exit() {
            // Tracing is initialized after the early rollback: emit its notice to
            // stderr, which the foreground and journal capture.
            let written = {
                let mut stderr = std::io::stderr().lock();
                startup.write_early_notice(&mut stderr)
            };
            if let Err(error) = written {
                eprintln!("warning: could not write the startup rollback notice: {error}");
            }
            return exit.map(|()| ExitCode::SUCCESS);
        }
    }
    let invocation = config::load(args, |k| std::env::var(k).ok(), exe_dir.as_deref())
        .context("invalid configuration")?;
    // The ring/spool only serves a running agent; one-shot commands stay plain.
    let logs = if !invocation.discover_audits && !invocation.check && invocation.peek.is_none() {
        open_log_buffer(&invocation.config)
    } else {
        None
    };
    init_tracing(
        invocation.discover_audits,
        logs.as_ref()
            .map(|logs| capture::LogCapture::new(logs.clone())),
    );
    if let Some(startup) = startup.as_ref() {
        startup.log_notice();
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")?;
    if invocation.discover_audits {
        runtime.block_on(discover::run(&invocation.config))?;
        return Ok(ExitCode::SUCCESS);
    }
    if invocation.check {
        let ok = runtime.block_on(check::run(
            &invocation.config,
            invocation.config_file.as_deref(),
            &invocation.warnings,
        ));
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if let Some(n) = invocation.peek {
        runtime.block_on(peek::run(&invocation.config, n))?;
        return Ok(ExitCode::SUCCESS);
    }
    for w in &invocation.warnings {
        tracing::warn!("{w}");
    }
    let ctrl_c = async { tokio::signal::ctrl_c().await.context("waiting for ctrl-c") };
    let applier = startup.and_then(runner::Startup::applier);
    runtime.block_on(runner::run(invocation.config, logs, ctrl_c, guard, applier))?;
    Ok(ExitCode::SUCCESS)
}

/// Opens the agent-log buffer beside the audit buffer; a failure only disables
/// log shipping, never the agent.
pub fn open_log_buffer(cfg: &config::Config) -> Option<LogBuffer> {
    let dir = cfg
        .buffer_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map_or_else(
            || std::path::PathBuf::from("."),
            std::path::Path::to_path_buf,
        );
    match LogBuffer::open(dir.join(LOG_BUFFER_FILE)) {
        Ok(buffer) => Some(buffer),
        Err(error) => {
            eprintln!("warning: agent log buffer unavailable: {error}");
            None
        }
    }
}

/// File name of the on-disk log spool inside the agent data directory.
pub const LOG_BUFFER_FILE: &str = "agent-logs.dat";

/// Where foreground logs go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogStream {
    Stdout,
    Stderr,
}

/// Discovery prints a JSON document on stdout for the installer, so its diagnostics
/// go to stderr; every other foreground command keeps logging to stdout.
fn log_stream(discover_audits: bool) -> LogStream {
    if discover_audits {
        LogStream::Stderr
    } else {
        LogStream::Stdout
    }
}

/// Initializes foreground logging on the stream chosen by [`log_stream`],
/// optionally capturing every line into the agent-log buffer.
fn init_tracing(discover_audits: bool, capture: Option<capture::LogCapture>) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match log_stream(discover_audits) {
        LogStream::Stderr => init_with(RedactingMakeWriter::new(std::io::stderr), filter, capture),
        LogStream::Stdout => init_with(RedactingMakeWriter::new(std::io::stdout), filter, capture),
    }
}

fn init_with<W>(writer: W, filter: EnvFilter, capture: Option<capture::LogCapture>)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    use tracing_subscriber::prelude::*;
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter);
    let registry = tracing_subscriber::registry().with(fmt_layer);
    match capture {
        Some(capture) => registry.with(capture).init(),
        None => registry.init(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        config_path_for_language, flag_form, is_pipeline_run, log_stream, resolve_command_language,
        split_lang_flag, LogStream,
    };
    use crate::i18n::Lang;
    use std::path::Path;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn check_and_discover_subcommands_map_to_their_flags() {
        let rest = ["--config".to_string(), "a.conf".to_string()];
        assert_eq!(flag_form("check", &rest), ["--check", "--config", "a.conf"]);
        assert_eq!(
            flag_form("discover", &rest),
            ["--discover-audits", "--config", "a.conf"]
        );
    }

    #[test]
    fn only_the_pipeline_takes_the_instance_lock_and_early_rollback() {
        assert!(is_pipeline_run(&s(&[])));
        assert!(is_pipeline_run(&s(&["--config", "a.conf"])));
        for management in [
            s(&["--check"]),
            s(&["--discover-audits"]),
            s(&["--peek", "3"]),
        ] {
            assert!(!is_pipeline_run(&management), "{management:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn startup_refuses_a_data_directory_writable_by_another_principal() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        std::fs::create_dir(&data).unwrap();
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o777)).unwrap();
        let error = super::validate_data_dir(&data).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&data.display().to_string()), "{text}");
        assert!(text.contains("writable"), "{text}");
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(super::validate_data_dir(&data).is_ok());
    }

    #[test]
    fn discovery_logs_go_to_stderr_so_stdout_stays_json() {
        assert_eq!(log_stream(true), LogStream::Stderr);
        assert_eq!(log_stream(false), LogStream::Stdout);
    }

    #[test]
    fn tracing_writer_redacts_secrets_in_formatted_output() {
        use super::RedactingMakeWriter;
        use std::io::{self, Write};
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::prelude::*;

        #[derive(Clone)]
        struct SharedWriter(Arc<Mutex<Vec<u8>>>);
        impl Write for SharedWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        struct Shared(Arc<Mutex<Vec<u8>>>);
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Shared {
            type Writer = SharedWriter;
            fn make_writer(&'a self) -> Self::Writer {
                SharedWriter(self.0.clone())
            }
        }

        let out = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(RedactingMakeWriter::new(Shared(out.clone())))
                .with_filter(tracing_subscriber::EnvFilter::new("info")),
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                sql_password = "hunter2",
                "login SQL_PASSWORD = \"hunter2\" password: hunter2 failed"
            );
        });
        let text = String::from_utf8(out.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("hunter2"), "raw secret written: {text:?}");
        assert!(text.contains("***"), "no redaction marker: {text:?}");
    }

    #[test]
    fn global_lang_flag_is_removed_and_missing_or_invalid_values_are_ignored() {
        let parsed = split_lang_flag(&s(&["--lang", "en", "status", "--instance", "a"]));
        assert_eq!(parsed.lang.as_deref(), Some("en"));
        assert_eq!(parsed.args, s(&["status", "--instance", "a"]));
        let parsed = split_lang_flag(&s(&["install", "--lang=es", "--config", "x"]));
        assert_eq!(parsed.lang.as_deref(), Some("es"));
        assert_eq!(parsed.args, s(&["install", "--config", "x"]));
        let parsed = split_lang_flag(&s(&["config", "show", "--lang", "fr"]));
        assert_eq!(parsed.lang.as_deref(), Some("fr"));
        assert_eq!(parsed.args, s(&["config", "show"]));
        let parsed = split_lang_flag(&s(&["status", "--lang"]));
        assert_eq!(parsed.lang, None);
        assert_eq!(parsed.args, s(&["status"]));
        let parsed = split_lang_flag(&s(&["--lang", "--config", "x"]));
        assert_eq!(parsed.lang, None);
        assert_eq!(parsed.args, s(&["--config", "x"]));
        let parsed = split_lang_flag(&s(&["--lang=en", "--lang", "es"]));
        assert_eq!(parsed.lang.as_deref(), Some("es"));
    }

    #[test]
    fn operator_language_prefers_flag_then_env_then_config_and_ignores_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.conf");
        std::fs::write(&path, "INSTANCE_ID=prod-1\nLANGUAGE=en\n").unwrap();
        assert_eq!(resolve_command_language(None, None, Some(&path)), Lang::En);
        assert_eq!(
            resolve_command_language(Some("es"), None, Some(&path)),
            Lang::Es
        );
        assert_eq!(
            resolve_command_language(None, Some("es"), Some(&path)),
            Lang::Es
        );
        assert_eq!(
            resolve_command_language(Some("fr"), Some("es"), Some(&path)),
            Lang::Es
        );
        assert_eq!(
            resolve_command_language(None, Some("fr"), Some(&path)),
            Lang::En
        );
        assert_eq!(
            resolve_command_language(None, None, Some(Path::new("/missing/agent.conf"))),
            Lang::Es
        );
        assert_eq!(resolve_command_language(None, None, None), Lang::Es);
        assert_eq!(
            config_path_for_language(&s(&["install", "--answers", "a.conf"]), None, true),
            Some(Path::new("a.conf").to_path_buf())
        );
        assert_eq!(
            config_path_for_language(&s(&["--config=x.conf", "status"]), None, true),
            Some(Path::new("x.conf").to_path_buf())
        );
    }
}
