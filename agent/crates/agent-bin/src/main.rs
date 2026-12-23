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
mod install;
mod instance_suffix;
mod logfile;
mod path_entry;
mod peek;
mod plan;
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
use std::process::ExitCode;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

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
    agent-bin console [--config <file>]
                                      full-screen management console (keyboard only)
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

fn main() -> Result<ExitCode> {
    // Keeps the version mark `install` looks for in installed binaries.
    std::hint::black_box(&command::VERSION_TAG);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if std::env::current_exe().is_ok_and(|exe| command::is_launcher(&exe)) {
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
        Some("console") => console::run(&args[1..]),
        Some("command") => command::run(&args[1..]),
        Some("config") => confedit::run(&args[1..]),
        Some(sub @ ("check" | "discover")) => run_foreground(flag_form(sub, &args[1..])),
        Some("service") => service::run(args[1..].to_vec()),
        Some("install") => install::install(&args[1..]),
        Some("uninstall") => install::uninstall(&args[1..]),
        Some("status") => install::status(&args[1..]),
        _ => run_foreground(args),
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

/// Runs the agent (or `--check`) in the foreground until ctrl-c.
pub fn run_foreground(args: Vec<String>) -> Result<ExitCode> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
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
    runtime.block_on(runner::run(
        invocation.config,
        logs,
        ctrl_c,
        under_systemd(),
    ))?;
    Ok(ExitCode::SUCCESS)
}

/// Whether systemd started this process as a service and so restarts it. The
/// parent check excludes a run by hand from a shell that inherited the variable.
/// (The Windows service does not pass through here.)
fn under_systemd() -> bool {
    #[cfg(unix)]
    {
        systemd_service(
            std::env::var_os("INVOCATION_ID").is_some(),
            std::os::unix::process::parent_id(),
        )
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
fn systemd_service(invocation_id: bool, parent_pid: u32) -> bool {
    invocation_id && parent_pid == 1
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
        LogStream::Stderr => init_with(std::io::stderr, filter, capture),
        LogStream::Stdout => init_with(std::io::stdout, filter, capture),
    }
}

fn init_with<W>(writer: W, filter: EnvFilter, capture: Option<capture::LogCapture>)
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    use tracing_subscriber::prelude::*;
    let fmt_layer = tracing_subscriber::fmt::layer()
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
    #[test]
    fn only_a_process_systemd_started_counts_as_a_service() {
        assert!(super::systemd_service(true, 1));
        assert!(!super::systemd_service(true, 4321));
        assert!(!super::systemd_service(false, 1));
    }

    use super::{flag_form, log_stream, LogStream};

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
    fn discovery_logs_go_to_stderr_so_stdout_stays_json() {
        assert_eq!(log_stream(true), LogStream::Stderr);
        assert_eq!(log_stream(false), LogStream::Stdout);
    }
}
