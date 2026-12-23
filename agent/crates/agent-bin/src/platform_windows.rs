//! Windows side of install/uninstall/status: SCM, Add/Remove Programs, ACLs.

use crate::install::run_checked;
use crate::plan::{self, Naming, RegValue};
use anyhow::{bail, Context, Result};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceState,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(500);

/// Current state of the service, for `status` and the install summary.
pub struct ServiceInfo {
    pub installed: bool,
    pub running: bool,
    pub text: String,
}

fn os_code(e: &windows_service::Error) -> Option<i32> {
    match e {
        windows_service::Error::Winapi(io) => io.raw_os_error(),
        _ => None,
    }
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|e| {
        if os_code(&e) == Some(ERROR_ACCESS_DENIED) {
            anyhow::anyhow!(
                "access denied by the Service Control Manager: {}",
                admin_hint()
            )
        } else {
            anyhow::Error::new(e).context("connecting to the Service Control Manager")
        }
    })
}

fn admin_hint() -> &'static str {
    "run this command from an elevated prompt (Run as administrator)"
}

/// Fails with a clear message unless the process may create services.
pub fn require_privileges() -> Result<()> {
    manager(ServiceManagerAccess::CREATE_SERVICE)
        .map(|_| ())
        .map_err(|_| {
            anyhow::anyhow!(
                "this command requires administrator privileges: {}",
                admin_hint()
            )
        })
}

fn open(naming: &Naming, access: ServiceAccess) -> Result<Option<Service>> {
    let mgr = manager(ServiceManagerAccess::CONNECT)?;
    match mgr.open_service(&naming.service, access) {
        Ok(s) => Ok(Some(s)),
        Err(e) if os_code(&e) == Some(ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
        Err(e) => Err(e).context("opening the service"),
    }
}

fn wait_for(svc: &Service, want: ServiceState) -> Result<bool> {
    let start = Instant::now();
    loop {
        let state = svc
            .query_status()
            .context("querying the service")?
            .current_state;
        if state == want {
            return Ok(true);
        }
        if start.elapsed() > WAIT {
            return Ok(false);
        }
        std::thread::sleep(POLL);
    }
}

/// Restricts `dir` to SYSTEM and Administrators, inheritance removed.
pub fn restrict_dir(dir: &Path) -> Result<()> {
    run_checked("icacls.exe", &plan::icacls_args(&dir.to_string_lossy()))
        .with_context(|| format!("restricting access to {}", dir.display()))?;
    Ok(())
}

/// Files inherit the restricted directory ACL, except the host key of the encrypted SQL
/// password (S5): it gets its own explicit ACL, SYSTEM and Administrators only, no inheritance.
pub fn harden_file(path: &Path, _executable: bool) -> Result<()> {
    if path.file_name() != Some(agent_core::KEY_FILE_NAME.as_ref()) {
        return Ok(());
    }
    let args = [
        path.to_string_lossy().into_owned(),
        "/inheritance:r".to_string(),
        "/grant:r".to_string(),
        "*S-1-5-18:F".to_string(),
        "/grant:r".to_string(),
        "*S-1-5-32-544:F".to_string(),
    ];
    run_checked("icacls.exe", &args)
        .with_context(|| format!("restricting access to {}", path.display()))?;
    Ok(())
}

/// Stops `svc` when it is running and waits for it to be Stopped.
fn stop_and_wait(svc: &Service) -> Result<()> {
    let state = svc
        .query_status()
        .context("querying the service")?
        .current_state;
    if state != ServiceState::Stopped {
        if state != ServiceState::StopPending {
            match svc.stop() {
                Ok(_) => {}
                Err(e) if os_code(&e) == Some(ERROR_SERVICE_NOT_ACTIVE) => {}
                Err(e) => return Err(e).context("stopping the service"),
            }
        }
        if !wait_for(svc, ServiceState::Stopped)? {
            bail!("the service did not stop within {} seconds", WAIT.as_secs());
        }
    }
    Ok(())
}

/// Stops the service (it stays registered) when it exists. Returns whether one was found.
pub fn stop_service(naming: &Naming) -> Result<bool> {
    let Some(svc) = open(naming, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP)? else {
        return Ok(false);
    };
    stop_and_wait(&svc)?;
    Ok(true)
}

/// Starts a registered service and waits until it is Running.
pub fn start_service(naming: &Naming) -> Result<()> {
    let svc = open(naming, ServiceAccess::QUERY_STATUS | ServiceAccess::START)?
        .context("the service is not registered")?;
    svc.start::<&str>(&[]).context("starting the service")?;
    if !wait_for(&svc, ServiceState::Running)? {
        bail!("the service did not reach Running");
    }
    Ok(())
}

/// Stops and deletes the service when it exists. Returns whether one was removed.
pub fn remove_existing_service(naming: &Naming) -> Result<bool> {
    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE;
    let Some(svc) = open(naming, access)? else {
        return Ok(false);
    };
    stop_and_wait(&svc)?;
    svc.delete().context("deleting the service")?;
    drop(svc);
    let start = Instant::now();
    while open(naming, ServiceAccess::QUERY_STATUS)?.is_some() {
        if start.elapsed() > WAIT {
            bail!("the service is still marked for deletion; close tools that hold it open (services.msc) and retry");
        }
        std::thread::sleep(POLL);
    }
    Ok(true)
}

/// Creates the service, sets recovery, registers Add/Remove Programs and starts it.
/// Fails unless the service reaches Running.
pub fn register_and_start(naming: &Naming, dir: &Path) -> Result<()> {
    let dir_str = dir.to_string_lossy();
    run_checked("sc.exe", &plan::sc_create_args(naming, &dir_str))
        .context("creating the service")?;

    let access = ServiceAccess::QUERY_STATUS | ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
    let svc = open(naming, access)?.context("the service vanished right after being created")?;
    svc.set_description(plan::DESCRIPTION)
        .context("setting the service description")?;
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(60),
    };
    svc.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })
    .context("setting the recovery actions")?;
    svc.set_failure_actions_on_non_crash_failures(true)
        .context("enabling recovery on non-zero exit codes")?;

    register_uninstall_entry(naming, &dir_str)?;

    svc.start::<&str>(&[]).context("starting the service")?;
    if !wait_for(&svc, ServiceState::Running)? {
        bail!(
            "the service did not reach Running; see {}",
            dir.join("logs").join("agent.log").display()
        );
    }
    Ok(())
}

fn register_uninstall_entry(naming: &Naming, dir: &str) -> Result<()> {
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey_with_flags(naming.uninstall_key(), KEY_WRITE)
        .context("creating the Add/Remove Programs entry")?;
    for (name, value) in plan::uninstall_values(naming, dir, agent_core::VERSION) {
        match value {
            RegValue::Str(s) => key.set_value(name, &s),
            RegValue::Dword(d) => key.set_value(name, &d),
        }
        .with_context(|| format!("writing registry value {name}"))?;
    }
    Ok(())
}

/// Removes the Add/Remove Programs entry (absent is fine).
pub fn unregister(naming: &Naming) -> Result<()> {
    let root = RegKey::predef(HKEY_LOCAL_MACHINE);
    match root.delete_subkey_all(naming.uninstall_key()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).context("removing the Add/Remove Programs entry"),
    }
}

/// Install directory recorded by `install`, if any.
pub fn registered_install_dir(naming: &Naming) -> Option<PathBuf> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(naming.uninstall_key(), KEY_READ)
        .ok()?;
    let dir: String = key.get_value("InstallLocation").ok()?;
    Some(PathBuf::from(dir))
}

pub fn service_state(naming: &Naming) -> Result<ServiceInfo> {
    let Some(svc) = open(naming, ServiceAccess::QUERY_STATUS)? else {
        return Ok(ServiceInfo {
            installed: false,
            running: false,
            text: "not installed".to_string(),
        });
    };
    let state = svc
        .query_status()
        .context("querying the service")?
        .current_state;
    Ok(ServiceInfo {
        installed: true,
        running: state == ServiceState::Running,
        text: format!("{state:?}").to_lowercase(),
    })
}

/// Text to search for the last heartbeat: the tail of `<dir>\logs\agent.log`.
pub fn recent_log(_naming: &Naming, dir: &Path) -> Option<String> {
    let bytes = std::fs::read(dir.join("logs").join("agent.log")).ok()?;
    let tail = &bytes[bytes.len().saturating_sub(256 * 1024)..];
    Some(String::from_utf8_lossy(tail).into_owned())
}

/// A running exe cannot delete itself: a detached `cmd` waits a moment, then removes it
/// and the (then empty) directory.
pub fn delete_running_exe(exe: &Path, dir: &Path) -> Result<()> {
    Command::new("cmd.exe")
        .arg("/C")
        .raw_arg(plan::self_delete_command(
            &exe.to_string_lossy(),
            &dir.to_string_lossy(),
        ))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("scheduling removal of the running executable")?;
    Ok(())
}

/// Binary path (command line) the service is registered with, if the service exists.
pub fn existing_binary_path(naming: &Naming) -> Result<Option<String>> {
    let Some(svc) = open(naming, ServiceAccess::QUERY_CONFIG)? else {
        return Ok(None);
    };
    let config = svc
        .query_config()
        .context("reading the service configuration")?;
    Ok(Some(config.executable_path.to_string_lossy().into_owned()))
}
