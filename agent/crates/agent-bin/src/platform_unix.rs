//! Linux (systemd) side of install/uninstall/status.

use crate::install::run_checked;
use crate::plan::{self, Naming};
use anyhow::{bail, Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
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

/// Fails with a clear message unless running as root.
pub fn require_privileges() -> Result<()> {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    if !plan::is_root_status(&status) {
        bail!("this command requires root privileges: re-run it with sudo");
    }
    Ok(())
}

/// Install directory is private to root.
pub fn restrict_dir(dir: &Path) -> Result<()> {
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("restricting access to {}", dir.display()))
}

/// Copied files: the executable runs, everything else (config, keys) is root-only.
pub fn harden_file(path: &Path, executable: bool) -> Result<()> {
    let mode = if executable { 0o700 } else { 0o600 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting permissions of {}", path.display()))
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

/// Writes the unit, enables and (re)starts it. Fails unless the service becomes active.
pub fn register_and_start(naming: &Naming, dir: &Path) -> Result<()> {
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
