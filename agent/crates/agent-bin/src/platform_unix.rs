//! Linux (systemd) side of install/uninstall/status.

use crate::command;
use crate::install::{run_checked, wait_until_stable, StabilityFailure, StartTiming, STABLE_HOLD};
use crate::plan::{self, Naming};
use crate::recovery;
use agent_core::pb::RestartBlocker;
use agent_core::RestartGuard;
use anyhow::{bail, Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

const UNIT_DIR: &str = "/etc/systemd/system";
const WAIT: Duration = Duration::from_secs(15);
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

fn unit_path(naming: &Naming) -> PathBuf {
    Path::new(UNIT_DIR).join(&naming.unit)
}

fn systemctl(args: &[&str]) -> Result<String> {
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    run_checked("systemctl", &args)
}

/// Asks systemd about the unit this process belongs to, on every call: its
/// `Restart` setting as loaded, and that this process is its main one.
pub fn foreground_guard() -> RestartGuard {
    Arc::new(|| {
        let cgroup = fs::read_to_string("/proc/self/cgroup")
            .map_err(|_| RestartBlocker::RecoveryUnverified)?;
        let unit = recovery::own_unit(&cgroup).ok_or(RestartBlocker::NotAService)?;
        let mut args = vec!["show", unit];
        args.extend(recovery::SYSTEMD_PROPERTIES);
        let shown = systemctl(&args).map_err(|_| RestartBlocker::RecoveryUnverified)?;
        recovery::check_systemd(&shown, std::process::id())
    })
}

/// Linux single-instance lock for the agent pipeline: one abstract Unix socket
/// per canonical data directory. The kernel releases it on process exit/crash.
#[cfg(target_os = "linux")]
mod instance_lock {
    use std::io;
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};
    use std::path::{Component, Path, PathBuf};

    const PREFIX: &str = "sqlaudit-agent-";
    const MAX_ABSTRACT_NAME: usize = 107;

    pub(super) struct InstanceLock {
        _listener: UnixListener,
    }

    pub(super) enum LockError {
        InUse,
        Io(io::Error),
    }

    /// Stable lock name: FNV-1a 128 of the canonical data directory.
    pub(super) fn lock_name(data_dir: &Path) -> String {
        let canonical = canonical_dir(data_dir);
        let name = format!(
            "{PREFIX}{:032x}",
            fnv1a128(canonical.as_os_str().as_encoded_bytes())
        );
        debug_assert!(name.len() <= MAX_ABSTRACT_NAME);
        name
    }

    pub(super) fn acquire(data_dir: &Path) -> Result<InstanceLock, LockError> {
        let name = lock_name(data_dir);
        let address = SocketAddr::from_abstract_name(name.as_bytes()).map_err(LockError::Io)?;
        match UnixListener::bind_addr(&address) {
            Ok(listener) => Ok(InstanceLock {
                _listener: listener,
            }),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => Err(LockError::InUse),
            Err(error) => Err(LockError::Io(error)),
        }
    }

    fn canonical_dir(path: &Path) -> PathBuf {
        let absolute = if path.is_absolute() {
            normalize(path)
        } else {
            std::env::current_dir()
                .map_or_else(|_| normalize(path), |cwd| normalize(&cwd.join(path)))
        };
        if let Ok(canonical) = std::fs::canonicalize(&absolute) {
            return canonical;
        }
        // Resolve symlinks in the nearest existing ancestor, then append the rest.
        let mut tail = Vec::new();
        let mut probe = absolute.as_path();
        loop {
            if let Ok(mut base) = std::fs::canonicalize(probe) {
                for part in tail.into_iter().rev() {
                    base.push(part);
                }
                return base;
            }
            let Some(name) = probe.file_name() else {
                return absolute;
            };
            tail.push(name.to_os_string());
            match probe.parent() {
                Some(parent) => probe = parent,
                None => return absolute,
            }
        }
    }

    fn normalize(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }

    fn fnv1a128(bytes: &[u8]) -> u128 {
        const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
        const PRIME: u128 = 0x0000000001000000000000000000013b;
        let mut hash = OFFSET;
        for &byte in bytes {
            hash ^= u128::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
        hash
    }
}

/// Held for the whole agent pipeline run (foreground or service). On Linux it
/// prevents a second agent against the same data directory before any buffer or
/// state is opened; other platforms keep their existing single-service check.
#[cfg(target_os = "linux")]
pub struct InstanceLock {
    _inner: instance_lock::InstanceLock,
}

#[cfg(not(target_os = "linux"))]
pub struct InstanceLock;

#[cfg(target_os = "linux")]
pub fn acquire_instance_lock(data_dir: &Path) -> Result<InstanceLock> {
    let dir = data_dir.display().to_string();
    match instance_lock::acquire(data_dir) {
        Ok(inner) => Ok(InstanceLock { _inner: inner }),
        Err(instance_lock::LockError::InUse) => bail!(
            "{}",
            crate::i18n::t_fmt("error.instance_running", &[("dir", &dir)])
        ),
        Err(instance_lock::LockError::Io(error)) => {
            let message = crate::i18n::t_fmt("error.lock_failed", &[("error", &error.to_string())]);
            Err(anyhow::Error::new(error).context(message))
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn acquire_instance_lock(_data_dir: &Path) -> Result<InstanceLock> {
    Ok(InstanceLock)
}

/// Fails with a clear message unless running as root.
pub fn require_privileges() -> Result<()> {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    if !plan::is_root_status(&status) {
        bail!("this command requires root privileges: re-run it with sudo");
    }
    Ok(())
}

/// Install directory: private to the service account (it is handed over by
/// [`own_install_dir`]) and its group, closed to everyone else.
pub fn restrict_dir(dir: &Path) -> Result<()> {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o750))
        .with_context(|| format!("restricting access to {}", dir.display()))
}

/// Copied files: the executable stays root-owned and runs as the service account;
/// everything else (config, keys) is readable by its owner only.
pub fn harden_file(path: &Path, executable: bool) -> Result<()> {
    let mode = if executable { 0o755 } else { 0o600 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting permissions of {}", path.display()))
}

/// Linux folders are judged by their owner when read (`safefs`); there is no ACL to report.
pub fn location_findings(_dir: &Path, _exe: Option<&Path>) -> Result<Vec<crate::winacl::Finding>> {
    Ok(Vec::new())
}

/// Stops and disables the unit when it exists. Returns whether one was present.
pub fn remove_existing_service(naming: &Naming) -> Result<bool> {
    if !unit_path(naming).exists() {
        return Ok(false);
    }
    // A unit that is not running or not enabled is not an error here.
    let _ = systemctl(&["stop", naming.unit.as_str()]);
    let _ = systemctl(&["disable", naming.unit.as_str()]);
    Ok(true)
}

/// Stops the unit (it stays installed) when it exists. Returns whether one was found.
pub fn stop_service(naming: &Naming) -> Result<bool> {
    if !unit_path(naming).exists() {
        return Ok(false);
    }
    systemctl(&["stop", naming.unit.as_str()])?;
    Ok(true)
}

/// Maps the shared sustained-running check to the systemd active state.
fn check_active(
    unit: &str,
    timing: StartTiming,
    active: impl FnMut() -> Result<bool>,
    now: impl FnMut() -> Duration,
    sleep: impl FnMut(Duration),
) -> Result<()> {
    let hint = format!("; see `journalctl -u {unit}`");
    match wait_until_stable(timing, active, now, sleep) {
        Ok(()) => Ok(()),
        Err(StabilityFailure::Timeout) => bail!("the service did not become active{hint}"),
        Err(StabilityFailure::Stopped) => bail!(
            "the service did not stay active for {} seconds after starting{hint}",
            STABLE_HOLD.as_secs()
        ),
        Err(StabilityFailure::Probe(error)) => Err(error),
    }
}

/// Waits for the unit to become active and stay active for [`STABLE_HOLD`].
fn wait_until_active(naming: &Naming) -> Result<()> {
    let start = Instant::now();
    check_active(
        &naming.unit,
        START_TIMING,
        || service_state(naming).map(|state| state.running),
        || start.elapsed(),
        std::thread::sleep,
    )
}

/// Starts an installed unit and requires it to stay active for the hold window.
pub fn start_service(naming: &Naming) -> Result<()> {
    systemctl(&["start", naming.unit.as_str()])?;
    wait_until_active(naming)
}

/// Creates the `sqlaudit` group and user when missing (same account as the factory script).
fn ensure_service_account(dir: &Path) -> Result<()> {
    let exists = |program: &str, arg: &str| {
        Command::new(program)
            .args([arg, plan::SERVICE_USER])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let commands = plan::account_commands(
        &dir.to_string_lossy(),
        exists("getent", "group"),
        exists("id", "-u"),
    );
    for mut cmd in commands {
        let program = cmd.remove(0);
        run_checked(&program, &cmd)?;
    }
    Ok(())
}

/// Hands the install directory to the service account (see [`plan::ownership_commands`]).
/// Idempotent, so a root-run install is migrated in place; it must run before the restart.
fn own_install_dir(dir: &Path) -> Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        entries.push(
            entry
                .with_context(|| format!("reading {}", dir.display()))?
                .file_name()
                .to_string_lossy()
                .into_owned(),
        );
    }
    for mut cmd in plan::ownership_commands(dir, &entries) {
        let program = cmd.remove(0);
        run_checked(&program, &cmd)?;
    }
    Ok(())
}

/// Creates the service account, hands it the install directory, writes the unit, enables
/// and (re)starts it. Fails unless the service becomes active.
pub fn register_and_start(naming: &Naming, dir: &Path) -> Result<()> {
    ensure_service_account(dir)?;
    own_install_dir(dir)?;
    let unit = unit_path(naming);
    fs::write(&unit, plan::systemd_unit(naming, &dir.to_string_lossy()))
        .with_context(|| format!("writing {}", unit.display()))?;
    fs::set_permissions(&unit, fs::Permissions::from_mode(0o644))
        .with_context(|| format!("setting permissions of {}", unit.display()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", naming.unit.as_str()])?;
    systemctl(&["restart", naming.unit.as_str()])?;
    wait_until_active(naming)
}

/// Removes the unit file (absent is fine).
pub fn unregister(naming: &Naming) -> Result<()> {
    match fs::remove_file(unit_path(naming)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).context("removing the systemd unit"),
    }
    systemctl(&["daemon-reload"])?;
    Ok(())
}

/// Install directory recorded in the unit, if any.
pub fn registered_install_dir(naming: &Naming) -> Option<PathBuf> {
    plan::unit_install_dir(&fs::read_to_string(unit_path(naming)).ok()?)
}

pub fn service_state(naming: &Naming) -> Result<ServiceInfo> {
    if !unit_path(naming).exists() {
        return Ok(ServiceInfo {
            installed: false,
            running: false,
            text: "not installed".to_string(),
        });
    }
    let out = Command::new("systemctl")
        .args(["is-active", naming.unit.as_str()])
        .output()
        .context("running systemctl")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(ServiceInfo {
        installed: true,
        running: text == "active",
        text,
    })
}

/// Text to search for the last heartbeat: the recent journal of the unit.
pub fn recent_log(naming: &Naming, _dir: &Path) -> Option<String> {
    let out = Command::new("journalctl")
        .args([
            "-u",
            naming.unit.as_str(),
            "-n",
            "300",
            "--no-pager",
            "-o",
            "cat",
        ])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Never needed on unix: a running executable can be unlinked.
pub fn delete_running_exe(_exe: &Path, _dir: &Path) -> Result<()> {
    Ok(())
}

/// Name and command line of every installed agent unit.
pub fn agent_services() -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(UNIT_DIR).context("listing the systemd units")? {
        let name = entry.context("listing the systemd units")?.file_name();
        let name = name.to_string_lossy().into_owned();
        if !command::is_agent_service(&name) {
            continue;
        }
        let unit = fs::read_to_string(Path::new(UNIT_DIR).join(&name))
            .with_context(|| format!("reading the unit {name}"))?;
        if let Some(exec) = unit.lines().find_map(|l| l.strip_prefix("ExecStart=")) {
            out.push((name, exec.to_string()));
        }
    }
    Ok(out)
}

/// `/usr/bin`: root-only, and in `sudo`'s `secure_path` on every distribution
/// (`/usr/local/bin` is not on RHEL).
pub fn command_layout() -> Result<command::Layout> {
    Ok(command::Layout {
        exe: Path::new("/usr/bin").join(command::NAME),
        own_dir: None,
        shortcut: None,
    })
}

/// Linux needs no PATH entry or shortcut: the layout never asks for them.
pub struct CommandHost;

impl command::Host for CommandHost {
    fn add_to_path(&self, _dir: &str) -> Result<()> {
        Ok(())
    }
    fn remove_from_path(&self, _dir: &str) -> Result<()> {
        Ok(())
    }
    fn create_shortcut(&self, _lnk: &Path, _command: &Path) -> Result<()> {
        Ok(())
    }
    fn delete_running(&self, exe: &Path, dir: &Path) -> Result<()> {
        delete_running_exe(exe, dir)
    }
}

/// `ExecStart` command line of the installed unit, if the unit exists.
pub fn existing_binary_path(naming: &Naming) -> Result<Option<String>> {
    let unit = match fs::read_to_string(unit_path(naming)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("reading the systemd unit"),
    };
    let exec = unit
        .lines()
        .find_map(|l| l.strip_prefix("ExecStart="))
        .unwrap_or_default();
    Ok(Some(exec.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{check_active, StartTiming, STABLE_HOLD};
    use std::cell::Cell;
    use std::time::Duration;

    #[test]
    fn active_check_requires_the_unit_to_stay_active_for_the_hold_window() {
        let timing = StartTiming {
            timeout: Duration::from_secs(15),
            poll: Duration::from_millis(500),
            hold: STABLE_HOLD,
        };
        let now = Cell::new(Duration::ZERO);
        let calls = Cell::new(0);
        let outcome = check_active(
            "sqlaudit-agent-a.service",
            timing,
            || {
                calls.set(calls.get() + 1);
                Ok(true)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(now.get(), STABLE_HOLD);
        assert_eq!(calls.get(), 1 + 8);

        let now = Cell::new(Duration::ZERO);
        let calls = Cell::new(0);
        let outcome = check_active(
            "sqlaudit-agent-a.service",
            timing,
            || {
                let n = calls.get();
                calls.set(n + 1);
                Ok(n < 2)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        let error = outcome.expect_err("stops during hold").to_string();
        assert!(
            error.contains("did not stay active for 4 seconds after starting"),
            "{error}"
        );
        assert!(
            error.contains("journalctl -u sqlaudit-agent-a.service"),
            "{error}"
        );
    }

    #[test]
    fn active_check_times_out_when_the_unit_never_becomes_active() {
        let timing = StartTiming {
            timeout: Duration::from_secs(1),
            poll: Duration::from_millis(250),
            hold: STABLE_HOLD,
        };
        let now = Cell::new(Duration::ZERO);
        let outcome = check_active(
            "sqlaudit-agent-a.service",
            timing,
            || Ok(false),
            || now.get(),
            |step| now.set(now.get() + step),
        );
        let error = outcome.expect_err("never active").to_string();
        assert!(
            error.contains("did not become active; see `journalctl -u sqlaudit-agent-a.service`"),
            "{error}"
        );
        assert_eq!(now.get(), timing.timeout);
    }

    #[cfg(target_os = "linux")]
    mod linux_lock {
        use super::super::{acquire_instance_lock, instance_lock};
        use crate::i18n::{self, Lang};
        use std::path::Path;

        #[test]
        fn lock_name_is_stable_and_distinguishes_data_directories() {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a");
            let b = dir.path().join("b");
            std::fs::create_dir_all(&a).unwrap();
            std::fs::create_dir_all(&b).unwrap();

            let name_a = instance_lock::lock_name(&a);
            assert_eq!(name_a, instance_lock::lock_name(&a.join(".")));
            assert_eq!(
                instance_lock::lock_name(&a.join("missing")),
                instance_lock::lock_name(&a.join("x").join("..").join("missing"))
            );
            assert_ne!(name_a, instance_lock::lock_name(&b));
            assert!(name_a.starts_with("sqlaudit-agent-"), "{name_a}");
            assert!(name_a.len() <= 107, "{name_a}");
            assert!(!name_a.contains('\0'));
            assert_eq!(name_a, instance_lock::lock_name(Path::new(&a)));
        }

        #[test]
        fn lock_conflicts_until_released_and_reports_localized_errors() {
            let dir = tempfile::tempdir().unwrap();
            let first = acquire_instance_lock(dir.path()).expect("first lock");
            assert!(matches!(
                instance_lock::acquire(dir.path()),
                Err(instance_lock::LockError::InUse)
            ));
            let es = {
                let _lang = i18n::use_lang(Lang::Es);
                acquire_instance_lock(dir.path())
                    .err()
                    .expect("conflict")
                    .to_string()
            };
            assert!(es.contains("Ya hay un agente en ejecución"), "{es}");
            let en = {
                let _lang = i18n::use_lang(Lang::En);
                acquire_instance_lock(dir.path())
                    .err()
                    .expect("conflict")
                    .to_string()
            };
            assert!(en.contains("An agent is already running"), "{en}");
            drop(first);
            let second = acquire_instance_lock(dir.path()).expect("released lock");
            drop(second);
        }
    }
}
