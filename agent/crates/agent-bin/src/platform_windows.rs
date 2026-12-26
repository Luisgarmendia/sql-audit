//! Windows side of install/uninstall/status: SCM, Add/Remove Programs, ACLs.

use crate::command;
use crate::install::{run_checked, wait_until_stable, StabilityFailure, StartTiming, STABLE_HOLD};
use crate::plan::{self, Naming, RegValue};
use crate::recovery::{self, FailureAction, FailureSettings, OwnService};
use crate::winacl;
use agent_core::pb::RestartBlocker;
use agent_core::RestartGuard;
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceStartType, ServiceState,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};
use winreg::RegKey;

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;
const ERROR_SERVICE_NOT_ACTIVE: i32 = 1062;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(500);
const START_TIMING: StartTiming = StartTiming {
    timeout: WAIT,
    poll: POLL,
    hold: STABLE_HOLD,
};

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
    let runs = plan::restrict_commands(&dir.to_string_lossy());
    let last = runs.len() - 1;
    for (i, args) in runs.iter().enumerate() {
        let run = run_checked("icacls.exe", args)
            .with_context(|| format!("restricting access to {}", dir.display()));
        match run {
            // Taking ownership and resetting harden where possible; only the grant is
            // required, so an existing agent can always be updated.
            Err(e) if i < last => eprintln!("warning: {e:#}"),
            other => {
                other?;
            }
        }
    }
    Ok(())
}

/// Files inherit the restricted directory ACL, except the host key of the encrypted SQL
/// password (S5): it gets its own explicit ACL, SYSTEM and Administrators only, no inheritance.
pub fn harden_file(path: &Path, _executable: bool) -> Result<()> {
    if let Err(e) = run_checked("icacls.exe", &plan::owner_args(&path.to_string_lossy())) {
        eprintln!("warning: {e:#}");
    }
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

/// Who besides administrators can change the agent in `dir`. Read-only.
pub fn location_findings(dir: &Path, exe: Option<&Path>) -> Result<Vec<winacl::Finding>> {
    winacl::findings(dir, exe)
}

/// After a self-update (the service runs as SYSTEM): hardens the agent folder where
/// possible and returns what is still unsafe. It never stops the agent.
pub fn harden_install(exe: &Path) -> Option<String> {
    let dir = exe.parent()?;
    let looked = location_findings(dir, Some(exe));
    if matches!(&looked, Ok(found) if found.is_empty()) || !dir.join(plan::CONF_NAME).is_file() {
        return winacl::location_warning(looked);
    }
    for result in [restrict_dir(dir), harden_file(exe, true)] {
        if let Err(e) = result {
            eprintln!("warning: {e:#}");
        }
    }
    winacl::location_warning(location_findings(dir, Some(exe)))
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

/// Starts a registered service, waits until it is Running and requires it to
/// stay Running for the sustained hold window.
pub fn start_service(naming: &Naming) -> Result<()> {
    let svc = open(naming, ServiceAccess::QUERY_STATUS | ServiceAccess::START)?
        .context("the service is not registered")?;
    svc.start::<&str>(&[]).context("starting the service")?;
    wait_until_running(&svc, None)
}

/// Maps the shared sustained-running check to the Windows service state.
fn check_running(
    timing: StartTiming,
    log: Option<&Path>,
    running: impl FnMut() -> Result<bool>,
    now: impl FnMut() -> Duration,
    sleep: impl FnMut(Duration),
) -> Result<()> {
    let hint = log.map_or_else(String::new, |path| format!("; see {}", path.display()));
    match wait_until_stable(timing, running, now, sleep) {
        Ok(()) => Ok(()),
        Err(StabilityFailure::Timeout) => bail!("the service did not reach Running{hint}"),
        Err(StabilityFailure::Stopped) => bail!(
            "the service did not stay Running for {} seconds after starting{hint}",
            STABLE_HOLD.as_secs()
        ),
        Err(StabilityFailure::Probe(error)) => Err(error),
    }
}

/// Waits for `svc` to reach Running and stay there for [`STABLE_HOLD`].
fn wait_until_running(svc: &Service, log: Option<&Path>) -> Result<()> {
    let start = Instant::now();
    check_running(
        START_TIMING,
        log,
        || {
            Ok(svc
                .query_status()
                .context("querying the service")?
                .current_state
                == ServiceState::Running)
        },
        || start.elapsed(),
        std::thread::sleep,
    )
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

/// Restart after every failure, the count reset daily.
fn restart_actions() -> ServiceFailureActions {
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: plan::RECOVERY_DELAY,
    };
    ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    }
}

/// The service this process runs as, by the name the SCM started it with. It is
/// only used when the SCM also says that this process is the one running it, so
/// no other service is ever read or changed.
struct RunningService(OsString);

impl RunningService {
    fn open(&self, access: ServiceAccess) -> Result<Service> {
        let service = manager(ServiceManagerAccess::CONNECT)?
            .open_service(&self.0, access | ServiceAccess::QUERY_STATUS)
            .context("opening the agent's own service")?;
        let process = service
            .query_status()
            .context("querying the service")?
            .process_id;
        if process != Some(std::process::id()) {
            bail!("the service is not run by this process");
        }
        Ok(service)
    }
}

impl OwnService for RunningService {
    fn settings(&self) -> Result<FailureSettings> {
        let service = self.open(ServiceAccess::QUERY_CONFIG)?;
        let actions = service
            .get_failure_actions()
            .context("reading the recovery actions")?
            .actions
            .unwrap_or_default();
        Ok(FailureSettings {
            start_disabled: service
                .query_config()
                .context("reading the start type")?
                .start_type
                == ServiceStartType::Disabled,
            longest_restart_delay: actions
                .iter()
                .filter(|action| matches!(action.action_type, ServiceActionType::Restart))
                .map(|action| action.delay)
                .max()
                .unwrap_or_default(),
            non_crash_flag: service
                .get_failure_actions_on_non_crash_failures()
                .context("reading the recovery flag")?,
            actions: actions
                .iter()
                .map(|action| match action.action_type {
                    ServiceActionType::Restart => FailureAction::Restart,
                    ServiceActionType::None => FailureAction::Nothing,
                    ServiceActionType::Reboot | ServiceActionType::RunCommand => {
                        FailureAction::Other
                    }
                })
                .collect(),
        })
    }

    fn enable_non_crash_flag(&self) -> Result<()> {
        self.open(ServiceAccess::CHANGE_CONFIG)?
            .set_failure_actions_on_non_crash_failures(true)
            .context("enabling recovery on non-zero exit codes")
    }

    fn set_restart_actions(&self) -> Result<()> {
        // Setting a restart action also needs the right to start the service.
        self.open(ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)?
            .update_failure_actions(restart_actions())
            .context("setting the recovery actions")
    }
}

/// A process run from a console has nothing that starts it again.
pub fn foreground_guard() -> RestartGuard {
    Arc::new(|| Err(RestartBlocker::NotAService))
}

/// Distinct instance processes are scoped by the Windows service manager; the
/// Linux abstract-socket lock has no Windows counterpart.
pub struct InstanceLock;

pub fn acquire_instance_lock(_data_dir: &Path) -> Result<InstanceLock> {
    Ok(InstanceLock)
}

/// Repairs the missing recovery settings of the running service `name` and
/// returns the check of them, which reads them again on every call.
pub fn service_guard(name: OsString) -> RestartGuard {
    let service = RunningService(name);
    recovery::repair_windows(&service);
    if let Err(blocker) = recovery::check_windows(&service) {
        tracing::warn!(
            blocker = ?blocker,
            "restart and self-update are off: the service manager is not verified to start the agent again"
        );
    }
    Arc::new(move || recovery::check_windows(&service))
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
    svc.update_failure_actions(restart_actions())
        .context("setting the recovery actions")?;
    svc.set_failure_actions_on_non_crash_failures(true)
        .context("enabling recovery on non-zero exit codes")?;

    register_uninstall_entry(naming, &dir_str)?;

    svc.start::<&str>(&[]).context("starting the service")?;
    wait_until_running(&svc, Some(&dir.join("logs").join("agent.log")))?;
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

/// Name and command line of every registered agent service.
pub fn agent_services() -> Result<Vec<(String, String)>> {
    let services = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services", KEY_READ)
        .context("listing the services")?;
    let mut out = Vec::new();
    for name in services.enum_keys() {
        let name = name.context("listing the services")?;
        if !command::is_agent_service(&name) {
            continue;
        }
        // A service without a command line is not one of ours to run.
        let image = services
            .open_subkey_with_flags(&name, KEY_READ)
            .and_then(|k| k.get_value::<String, _>("ImagePath"));
        if let Ok(image) = image {
            out.push((name, image));
        }
    }
    Ok(out)
}

fn env_dir(name: &str) -> Result<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .with_context(|| format!("the {name} environment variable is not set"))
}

/// `%ProgramFiles%\SQL Audit Platform\bin` (inherits the administrators-only write access
/// of Program Files) plus the all-users Start menu entry.
pub fn command_layout() -> Result<command::Layout> {
    let dir = env_dir("ProgramFiles")?
        .join("SQL Audit Platform")
        .join("bin");
    Ok(command::Layout {
        exe: dir.join(format!("{}.exe", command::NAME)),
        own_dir: Some(dir),
        shortcut: Some(
            env_dir("ProgramData")?
                .join(r"Microsoft\Windows\Start Menu\Programs")
                .join(command::SHORTCUT_FILE),
        ),
    })
}

fn powershell(script: &str) -> Result<()> {
    let exe = env_dir("SystemRoot")?.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let args = ["-NoProfile", "-NonInteractive", "-Command", script].map(String::from);
    run_checked(&exe.to_string_lossy(), &args).map(|_| ())
}

/// Rewrites the machine `Path` value with `edit` (same value type), then tells running
/// programs so new terminals see it.
fn edit_machine_path(edit: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Result<()> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            KEY_READ | KEY_WRITE,
        )
        .context("opening the machine environment")?;
    let mut value = key
        .get_raw_value("Path")
        .context("reading the machine Path")?;
    if !matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) {
        bail!("the machine Path is not a string value; it was not changed");
    }
    let Some(data) = edit(&value.bytes) else {
        return Ok(());
    };
    value.bytes = data.into();
    key.set_raw_value("Path", &value)
        .context("writing the machine Path")?;
    // Removing a variable that does not exist only broadcasts WM_SETTINGCHANGE, which
    // needs no unsafe code this way.
    if let Err(e) =
        powershell("[Environment]::SetEnvironmentVariable('SQLAUDIT_PATH_REFRESH',$null,'Machine')")
    {
        eprintln!("warning: sign out and in to see the new PATH: {e:#}");
    }
    Ok(())
}

/// The real machine changes behind the `sqlaudit-agent` command.
pub struct CommandHost;

impl command::Host for CommandHost {
    fn add_to_path(&self, dir: &str) -> Result<()> {
        crate::winacl::require_admin_only(Path::new(dir), None)?;
        edit_machine_path(|data| crate::path_entry::path_with(data, dir))
    }
    fn remove_from_path(&self, dir: &str) -> Result<()> {
        edit_machine_path(|data| crate::path_entry::path_without(data, dir))
    }
    fn create_shortcut(&self, lnk: &Path, target: &Path) -> Result<()> {
        let cmd = env_dir("SystemRoot")?.join(r"System32\cmd.exe");
        powershell(&command::shortcut_script(
            lnk,
            &cmd.to_string_lossy(),
            target,
        ))?;
        command::mark_run_as_admin(lnk)
    }
    fn delete_running(&self, exe: &Path, dir: &Path) -> Result<()> {
        delete_running_exe(exe, dir)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn local_timing() -> StartTiming {
        StartTiming {
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(500),
            hold: STABLE_HOLD,
        }
    }

    #[test]
    fn start_check_requires_running_to_hold_for_the_window() {
        let now = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let outcome = check_running(
            local_timing(),
            None,
            || {
                polls.set(polls.get() + 1);
                Ok(true)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(now.get(), STABLE_HOLD);
        assert_eq!(polls.get(), 1 + 8);
    }

    #[test]
    fn a_service_that_stops_during_the_hold_fails_with_its_log_hint() {
        let now = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let outcome = check_running(
            local_timing(),
            Some(Path::new(r"C:\agent\logs\agent.log")),
            || {
                let n = polls.get();
                polls.set(n + 1);
                Ok(n < 2)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        let error = outcome.expect_err("stopped during hold").to_string();
        assert!(
            error.contains("did not stay Running for 4 seconds after starting"),
            "{error}"
        );
        assert!(error.contains(r"C:\agent\logs\agent.log"), "{error}");
    }

    #[test]
    fn a_service_that_never_reaches_running_times_out() {
        let now = Cell::new(Duration::ZERO);
        let timing = StartTiming {
            timeout: Duration::from_secs(1),
            poll: Duration::from_millis(250),
            hold: STABLE_HOLD,
        };
        let outcome = check_running(
            timing,
            Some(Path::new(r"C:\agent\logs\agent.log")),
            || Ok(false),
            || now.get(),
            |step| now.set(now.get() + step),
        );
        let error = outcome.expect_err("never running").to_string();
        assert!(
            error.contains("did not reach Running; see C:\\agent\\logs\\agent.log"),
            "{error}"
        );
        assert_eq!(now.get(), timing.timeout);
    }

    #[test]
    fn a_state_query_error_is_propagated() {
        let outcome = check_running(
            local_timing(),
            None,
            || anyhow::bail!("querying the service"),
            || Duration::ZERO,
            |_| {},
        );
        assert_eq!(
            outcome.expect_err("probe error").to_string(),
            "querying the service"
        );
    }
}
