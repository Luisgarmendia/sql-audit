//! `agent-bin service --config <path>`: the entry point the service manager starts.
//!
//! On Windows it speaks the Service Control Manager protocol (dispatcher, Stop and
//! Shutdown handling, Running/Stopped reporting) and logs to
//! `<install-dir>\logs\agent.log`. Elsewhere it runs in the foreground (systemd).

use anyhow::Result;
use std::process::ExitCode;

#[cfg(not(windows))]
pub fn run(args: Vec<String>) -> Result<ExitCode> {
    crate::run_foreground(args)
}

#[cfg(windows)]
pub fn run(args: Vec<String>) -> Result<ExitCode> {
    windows::run(args)
}

/// Log file of a service started with `args`: `logs\agent.log` next to the config file
/// given by `--config`, else next to the executable.
#[cfg_attr(not(windows), allow(dead_code))]
fn log_path(args: &[String], exe_dir: &std::path::Path) -> std::path::PathBuf {
    let dir = args
        .windows(2)
        .find(|w| w[0] == "--config")
        .and_then(|w| std::path::Path::new(&w[1]).parent())
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(exe_dir);
    dir.join("logs").join("agent.log")
}

/// Shared startup validation for the service path: the data directory must not be
/// writable by another principal. A failure is also written to the service log
/// because tracing is initialized later on that path.
#[cfg_attr(not(windows), allow(dead_code))]
fn validate_service_startup(data_dir: &std::path::Path, log_path: &std::path::Path) -> Result<()> {
    let result = crate::validate_data_dir(data_dir);
    if let Err(error) = &result {
        let line = format!("ERROR agent data directory validation failed: {error:#}\n");
        let logged = crate::logfile::SizeCappedLog::open(log_path, crate::logfile::MAX_LOG_BYTES)
            .and_then(|mut log| {
                use std::io::Write;
                log.write_all(line.as_bytes())?;
                log.flush()
            });
        match logged {
            Ok(()) => {}
            Err(write_error) => {
                eprintln!("{line}warning: could not write the service log: {write_error}");
            }
        }
        eprintln!("{}", line.trim_end());
    }
    result
}

#[cfg(windows)]
mod windows {
    use super::{log_path, validate_service_startup};
    use crate::config;
    use crate::logfile::{SizeCappedLog, MAX_LOG_BYTES};
    use crate::plan::SERVICE_PREFIX;
    use crate::runner;
    use anyhow::{Context, Result};
    use std::ffi::OsString;
    use std::process::ExitCode;
    use std::sync::OnceLock;
    use std::time::Duration;
    use tokio::sync::watch;
    use tracing_subscriber::EnvFilter;
    use windows_service::service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    /// `ERROR_FAILED_SERVICE_CONTROLLER_CONNECT`: not started by the SCM.
    const NOT_STARTED_BY_SCM: i32 = 1063;
    const STOP_WAIT_HINT: Duration = Duration::from_secs(30);

    // The SCM ignores the name of an own-process service, and the real one is per
    // instance (`SqlAuditAgent$<suffix>`), so the shared prefix stands in for it.
    static ARGS: OnceLock<Vec<String>> = OnceLock::new();

    define_windows_service!(ffi_service_main, service_main);

    pub fn run(args: Vec<String>) -> Result<ExitCode> {
        let _ = ARGS.set(args);
        match service_dispatcher::start(SERVICE_PREFIX, ffi_service_main) {
            Ok(()) => Ok(ExitCode::SUCCESS),
            Err(windows_service::Error::Winapi(e))
                if e.raw_os_error() == Some(NOT_STARTED_BY_SCM) =>
            {
                anyhow::bail!(
                    "`service` is the Windows Service Control Manager entry point and cannot \
                     run from a console; run agent-bin without a subcommand to run in the \
                     foreground, or use `agent-bin install`"
                )
            }
            Err(e) => Err(e).context("starting the service dispatcher"),
        }
    }

    fn service_main(scm_args: Vec<OsString>) {
        // The first argument of ServiceMain is the name of the started service.
        let name = scm_args.into_iter().next().unwrap_or_default();
        // Nothing to report to: the process exit code is the only channel left.
        if run_service(name).is_err() {
            std::process::exit(1);
        }
    }

    fn status(state: ServiceState, exit: ServiceExitCode) -> ServiceStatus {
        let running = state == ServiceState::Running;
        ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: exit,
            checkpoint: 0,
            wait_hint: match state {
                ServiceState::StartPending | ServiceState::StopPending => STOP_WAIT_HINT,
                _ => Duration::default(),
            },
            process_id: None,
        }
    }

    fn run_service(name: OsString) -> Result<()> {
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let handle = service_control_handler::register(SERVICE_PREFIX, move |event| match event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = stop_tx.send(true);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        })
        .context("registering the service control handler")?;
        handle
            .set_service_status(status(
                ServiceState::StartPending,
                ServiceExitCode::Win32(0),
            ))
            .context("reporting StartPending")?;

        let outcome = serve(&handle, &mut stop_rx, name);

        let exit = match &outcome {
            Ok(()) => ServiceExitCode::Win32(0),
            Err(e) => {
                tracing::error!(error = %format!("{e:#}"), "agent stopped with an error");
                ServiceExitCode::ServiceSpecific(1)
            }
        };
        let _ = handle.set_service_status(status(ServiceState::Stopped, exit));
        outcome
    }

    fn serve(
        handle: &service_control_handler::ServiceStatusHandle,
        stop_rx: &mut watch::Receiver<bool>,
        name: OsString,
    ) -> Result<()> {
        let args = ARGS.get().cloned().unwrap_or_default();
        let exe_dir = std::env::current_exe()
            .context("locating the executable")?
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let log_path = log_path(&args, &exe_dir);
        let data_dir =
            crate::config::early_data_dir(&args, |key| std::env::var(key).ok(), Some(&exe_dir));
        validate_service_startup(&data_dir, &log_path)?;
        let _lock = crate::platform::acquire_instance_lock(&data_dir)?;
        // Running is reported first: the SCM names this process as the service's
        // only from then on, and the guard needs that to read its own settings.
        // It comes before the early startup rollback, which runs before logging.
        handle
            .set_service_status(status(ServiceState::Running, ServiceExitCode::Win32(0)))
            .context("reporting Running")?;
        let guard = crate::platform::service_guard(name);
        let mut startup = runner::startup(&data_dir, &guard);
        if let Some(exit) = startup.take_exit() {
            // Tracing is initialized below: write the verified rollback notice to
            // the same service log before exiting.
            let written = SizeCappedLog::open(&log_path, MAX_LOG_BYTES)
                .and_then(|mut log| startup.write_early_notice(&mut log));
            if let Err(error) = written {
                eprintln!("warning: could not write the startup rollback notice: {error}");
            }
            return exit;
        }

        let log = SizeCappedLog::open(&log_path, MAX_LOG_BYTES).context("opening the log file")?;
        let logs = log_path
            .parent()
            .and_then(|dir| agent_core::LogBuffer::open(dir.join(crate::LOG_BUFFER_FILE)).ok());
        use tracing_subscriber::prelude::*;
        let fmt_layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(crate::RedactingMakeWriter::new(log.into_writer()))
            .with_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
            );
        {
            let registry = tracing_subscriber::registry().with(fmt_layer);
            match &logs {
                Some(logs) => registry
                    .with(crate::capture::LogCapture::new(logs.clone()))
                    .init(),
                None => registry.init(),
            }
        }
        startup.log_notice();

        // An agent updated from a version without the `sqlaudit-agent` command gains it
        // here (this runs as SYSTEM). Off the startup path: it never blocks or fails it.
        std::thread::spawn(|| {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            for warning in crate::command::install_system(&exe) {
                tracing::warn!("{warning}");
            }
            if let Some(warning) = crate::platform::harden_install(&exe) {
                tracing::warn!("{warning}");
            }
        });

        let invocation = config::load(args, |k| std::env::var(k).ok(), Some(&exe_dir))
            .context("invalid configuration")?;
        for w in &invocation.warnings {
            tracing::warn!("{w}");
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .context("starting the async runtime")?;
        let handle = *handle;
        let stopped = async move {
            stop_rx
                .wait_for(|stop| *stop)
                .await
                .context("waiting for the Stop request")?;
            tracing::info!("service stop requested");
            handle
                .set_service_status(status(ServiceState::StopPending, ServiceExitCode::Win32(0)))
                .context("reporting StopPending")?;
            Ok(())
        };
        runtime.block_on(runner::run(
            invocation.config,
            logs,
            stopped,
            guard,
            startup.applier(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn log_goes_next_to_the_config_file() {
        let args = ["--config", "/opt/a/agent.conf"].map(String::from);
        assert_eq!(
            log_path(&args, Path::new("/exe")),
            Path::new("/opt/a").join("logs").join("agent.log")
        );
    }

    #[test]
    fn log_falls_back_to_the_exe_dir_without_a_config_flag() {
        assert_eq!(
            log_path(&[], Path::new("/exe")),
            Path::new("/exe").join("logs").join("agent.log")
        );
    }

    #[test]
    fn service_log_writer_redacts_secrets_before_writing_agent_log() {
        use std::io::Write;
        use tracing_subscriber::fmt::MakeWriter;

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("logs").join("agent.log");
        let log =
            crate::logfile::SizeCappedLog::open(&path, crate::logfile::MAX_LOG_BYTES).unwrap();
        let make = crate::RedactingMakeWriter::new(log.into_writer());
        let mut writer = make.make_writer();
        writer
            .write_all(b"warn login SQL_PASSWORD = \"hunter2\" password: hunter2 failed\n")
            .unwrap();
        drop(writer);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("hunter2"), "raw secret written: {text:?}");
        assert!(text.contains("***"), "no redaction marker: {text:?}");
    }

    #[test]
    fn service_startup_validates_the_data_directory_and_logs_refusal() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        std::fs::create_dir(&data).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o777)).unwrap();
        }
        #[cfg(windows)]
        {
            let status = std::process::Command::new("icacls.exe")
                .arg(&data)
                .args(["/grant", "*S-1-1-0:(OI)(CI)F"])
                .status()
                .unwrap();
            assert!(status.success(), "grant Everyone write on {:?}", data);
        }
        let log = root.path().join("logs").join("agent.log");

        let error = super::validate_service_startup(&data, &log).unwrap_err();

        let text = format!("{error:#}");
        assert!(text.contains(&data.display().to_string()), "{text}");
        assert!(text.contains("writable"), "{text}");
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(logged.contains("ERROR"), "{logged}");
        assert!(logged.contains(&data.display().to_string()), "{logged}");
        assert!(logged.contains("writable"), "{logged}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
}
