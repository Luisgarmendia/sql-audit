//! SQL Audit agent entrypoint: wiring, config and lifecycle only (ADR A1).
//!
//! Runs the pipeline `Source -> DiskBuffer -> Reporter`, where the source is the
//! mock (default) or the SQL Server audit source (`--source sqlserver`); `--check`
//! diagnoses the setup and exits; `--peek <n>` prints the next `n` SQL events read-only. Subcommands: `service` (service-manager entry
//! point), `install`, `uninstall`, `status`.

mod check;
mod config;
mod discover;
mod install;
mod logfile;
mod peek;
mod plan;
mod runner;
mod service;

#[cfg(unix)]
#[path = "platform_unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "platform_windows.rs"]
mod platform;

use anyhow::{Context, Result};
use std::process::ExitCode;
use tracing_subscriber::EnvFilter;

const HELP: &str = "\
SQL Audit agent

USAGE:
    agent-bin [FLAGS]                 run in the foreground (until ctrl-c)
    agent-bin service|install|uninstall|status ...

FLAGS:
    --check        diagnose the setup (SQL Server, audit path, controld) and exit
    --discover-audits
                   print the SQL Server audits as JSON (audit_name, path, enabled,
                   file_audit) for the installer and exit; read-only, needs the SQL
                   connection settings but no AUDIT_PATH
    --peek <n>     connect to SQL Server, show the current cursor (or what START_FROM
                   would initialise) and print the next <n> mapped events. Read-only:
                   the cursor is neither advanced nor saved and controld is not contacted
    --config <file>, --source <mock|sqlserver>, --sql-host, --sql-port, --sql-auth,
    --sql-user, --sql-conn, --sql-trust-cert, --audit-path, --audit-exclude, --poll-seconds,
    --start-from <now|beginning>, --categories, --controld-addr, --instance-id,
    --buffer-path, --buffer-max-bytes, --tls-cert, --tls-key, --tls-ca, --tls-domain
                   settings; precedence: flags > SQLAUDIT_<KEY> env > agent.conf
    --version      print the agent version and exit
    -h, --help     show this help
";

fn main() -> Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        Some("--version") => {
            println!("{}", agent_core::VERSION);
            Ok(ExitCode::SUCCESS)
        }
        Some("service") => service::run(args[1..].to_vec()),
        Some("install") => install::install(&args[1..]),
        Some("uninstall") => install::uninstall(&args[1..]),
        Some("status") => install::status(&args[1..]),
        _ => run_foreground(args),
    }
}

/// Runs the agent (or `--check`) in the foreground until ctrl-c.
pub fn run_foreground(args: Vec<String>) -> Result<ExitCode> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let invocation = config::load(args, |k| std::env::var(k).ok(), exe_dir.as_deref())
        .context("invalid configuration")?;
    init_tracing(invocation.discover_audits);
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
    runtime.block_on(runner::run(invocation.config, async {
        tokio::signal::ctrl_c().await.context("waiting for ctrl-c")
    }))?;
    Ok(ExitCode::SUCCESS)
}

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

/// Initializes foreground logging on the stream chosen by [`log_stream`].
fn init_tracing(discover_audits: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match log_stream(discover_audits) {
        LogStream::Stderr => builder.with_writer(std::io::stderr).init(),
        LogStream::Stdout => builder.init(),
    }
}

#[cfg(test)]
mod tests {
    use super::{log_stream, LogStream};

    #[test]
    fn discovery_logs_go_to_stderr_so_stdout_stays_json() {
        assert_eq!(log_stream(true), LogStream::Stderr);
        assert_eq!(log_stream(false), LogStream::Stdout);
    }
}
