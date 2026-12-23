//! Linux (systemd) side of install/uninstall/status.

use crate::command;
use crate::install::run_checked;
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

/// Starts an installed unit.
pub fn start_service(naming: &Naming) -> Result<()> {
    systemctl(&["start", naming.unit.as_str()]).map(|_| ())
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
    let start = Instant::now();
    loop {
        if service_state(naming)?.running {
            return Ok(());
        }
        if start.elapsed() > WAIT {
            bail!(
                "the service did not become active; see `journalctl -u {}`",
                naming.unit
            );
        }
        std::thread::sleep(Duration::from_millis(500));
    }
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
