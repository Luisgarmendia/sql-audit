//! SQL Audit agent entrypoint: wiring, config and lifecycle only (ADR A1).
//!
//! Runs the pipeline `Source -> DiskBuffer -> Reporter`, where the source is the
//! mock (default) or the SQL Server audit source (`--source sqlserver`); `--check`
//! diagnoses the setup and exits. Subcommands: `service` (service-manager entry
//! point), `install`, `uninstall`, `status`.

mod check;
mod config;
mod install;
mod logfile;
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

fn main() -> Result<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("service") => service::run(args[1..].to_vec()),
        Some("install") => install::install(&args[1..]),
        Some("uninstall") => install::uninstall(&args[1..]),
        Some("status") => install::status(&args[1..]),
        _ => run_foreground(args),
    }
}

/// Runs the agent (or `--check`) in the foreground until ctrl-c.
pub fn run_foreground(args: Vec<String>) -> Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let invocation = config::load(args, |k| std::env::var(k).ok(), exe_dir.as_deref())
        .context("invalid configuration")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")?;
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
    for w in &invocation.warnings {
        tracing::warn!("{w}");
    }
    runtime.block_on(runner::run(invocation.config, async {
        tokio::signal::ctrl_c().await.context("waiting for ctrl-c")
    }))?;
    Ok(ExitCode::SUCCESS)
}
