//! Linux (systemd) side of install/uninstall/status.

use crate::install::run_checked;
use crate::plan;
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

fn unit_path() -> PathBuf {
    Path::new(UNIT_DIR).join(plan::UNIT_NAME)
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
pub fn remove_existing_service() -> Result<bool> {
    if !unit_path().exists() {
        return Ok(false);
    }
    // A unit that is not running or not enabled is not an error here.
    let _ = systemctl(&["stop", plan::UNIT_NAME]);
    let _ = systemctl(&["disable", plan::UNIT_NAME]);
    Ok(true)
}

/// Writes the unit, enables and (re)starts it. Fails unless the service becomes active.
pub fn register_and_start(dir: &Path) -> Result<()> {
    let unit = unit_path();
    fs::write(&unit, plan::systemd_unit(&dir.to_string_lossy()))
        .with_context(|| format!("writing {}", unit.display()))?;
    fs::set_permissions(&unit, fs::Permissions::from_mode(0o644))
        .with_context(|| format!("setting permissions of {}", unit.display()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", plan::UNIT_NAME])?;
    systemctl(&["restart", plan::UNIT_NAME])?;
    let start = Instant::now();
    loop {
        if service_state()?.running {
            return Ok(());
        }
        if start.elapsed() > WAIT {
            bail!(
                "the service did not become active; see `journalctl -u {}`",
                plan::UNIT_NAME
            );
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Removes the unit file (absent is fine).
pub fn unregister() -> Result<()> {
    match fs::remove_file(unit_path()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).context("removing the systemd unit"),
    }
    systemctl(&["daemon-reload"])?;
    Ok(())
}

/// Install directory recorded in the unit, if any.
pub fn registered_install_dir() -> Option<PathBuf> {
    plan::unit_install_dir(&fs::read_to_string(unit_path()).ok()?)
}

pub fn service_state() -> Result<ServiceInfo> {
    if !unit_path().exists() {
        return Ok(ServiceInfo {
            installed: false,
            running: false,
            text: "not installed".to_string(),
        });
    }
    let out = Command::new("systemctl")
        .args(["is-active", plan::UNIT_NAME])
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
pub fn recent_log(_dir: &Path) -> Option<String> {
    let out = Command::new("journalctl")
        .args([
            "-u",
            plan::UNIT_NAME,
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
pub fn existing_binary_path() -> Result<Option<String>> {
    let unit = match fs::read_to_string(unit_path()) {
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
