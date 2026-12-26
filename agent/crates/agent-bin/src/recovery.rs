//! Whether the service manager would start the agent again if it exited, which
//! is what a restart order and a self-update rely on. The rules are here, pure;
//! the platform modules read the settings of the agent's own service.

use agent_core::pb::RestartBlocker;
use std::time::Duration;

/// A service manager that waits longer than this is not a restart the operator
/// can count on.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_RESTART_DELAY: Duration = Duration::from_secs(5 * 60);

/// What the Windows service manager does after a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum FailureAction {
    Restart,
    Nothing,
    /// Reboot or run a command.
    Other,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct FailureSettings {
    /// Actions also apply when the service stops reporting an error code, which
    /// is how the agent exits (`sc failureflag`).
    pub non_crash_flag: bool,
    pub actions: Vec<FailureAction>,
    /// Start type Disabled: the service manager cannot start it.
    pub start_disabled: bool,
    pub longest_restart_delay: Duration,
}

/// The settings of the service this process runs as.
#[cfg_attr(not(windows), allow(dead_code))]
pub trait OwnService {
    fn settings(&self) -> anyhow::Result<FailureSettings>;
    fn enable_non_crash_flag(&self) -> anyhow::Result<()>;
    fn set_restart_actions(&self) -> anyhow::Result<()>;
}

/// Every action must be a restart: the last one repeats for later failures, and
/// how many failures the current reset period already counts is unknown.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn check_windows(service: &dyn OwnService) -> Result<(), RestartBlocker> {
    let settings = service.settings().map_err(|error| {
        tracing::debug!(error = %format!("{error:#}"), "cannot read the service recovery settings");
        RestartBlocker::RecoveryUnverified
    })?;
    if settings.non_crash_flag
        && !settings.actions.is_empty()
        && only_restarts(&settings.actions)
        && !settings.start_disabled
        && settings.longest_restart_delay <= MAX_RESTART_DELAY
    {
        Ok(())
    } else {
        Err(RestartBlocker::RecoveryNotConfigured)
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn only_restarts(actions: &[FailureAction]) -> bool {
    actions
        .iter()
        .all(|action| *action == FailureAction::Restart)
}

/// Adds the recovery settings that are missing and returns what was changed:
/// restart actions only for an older install that never configured any (empty
/// actions and no non-crash flag), and the non-crash flag only when every
/// action is a restart. Empty actions with the flag are a deliberate operator
/// choice and stay untouched; other choices are left alone too, and arming the
/// flag would run them on every ordered exit.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn repair_windows(service: &dyn OwnService) -> Vec<&'static str> {
    let Ok(settings) = service.settings() else {
        return Vec::new();
    };
    let mut changes = Vec::new();
    let mut apply = |change: &'static str, result: anyhow::Result<()>| match result {
        Ok(()) => {
            tracing::info!(change, "repaired the recovery of the agent service");
            changes.push(change);
        }
        Err(error) => tracing::warn!(
            change,
            error = %format!("{error:#}"),
            "cannot repair the recovery of the agent service"
        ),
    };
    if settings.actions.is_empty() {
        if settings.non_crash_flag {
            // Empty actions with the flag is a deliberate operator choice.
            return changes;
        }
        let created = service.set_restart_actions();
        let failed = created.is_err();
        apply("restart actions", created);
        if failed {
            return changes;
        }
    } else if !only_restarts(&settings.actions) {
        return changes;
    }
    if !settings.non_crash_flag {
        apply("non-crash failure flag", service.enable_non_crash_flag());
    }
    changes
}

/// The exit status of every ordered exit: `main` returns an error.
const EXIT_STATUS: [&str; 2] = ["1", "FAILURE"];

/// The properties `check_systemd` reads.
#[cfg_attr(not(unix), allow(dead_code))]
pub const SYSTEMD_PROPERTIES: [&str; 4] = [
    "--property=MainPID",
    "--property=Restart",
    "--property=RestartPreventExitStatus",
    "--property=SuccessExitStatus",
];

/// `show` is `systemctl show <unit>` with [`SYSTEMD_PROPERTIES`]: the unit as
/// loaded.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn check_systemd(show: &str, own_pid: u32) -> Result<(), RestartBlocker> {
    let property = |name: &str| {
        show.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(str::trim)
    };
    let (Some(main_pid), Some(restart)) = (property("MainPID"), property("Restart")) else {
        return Err(RestartBlocker::RecoveryUnverified);
    };
    // Either list naming our exit status changes what systemd does with it.
    let excluded = ["RestartPreventExitStatus", "SuccessExitStatus"]
        .iter()
        .filter_map(|name| property(name))
        .flat_map(str::split_whitespace)
        .any(|status| EXIT_STATUS.contains(&status));
    if main_pid != own_pid.to_string() {
        Err(RestartBlocker::NotAService)
    } else if matches!(restart, "always" | "on-failure") && !excluded {
        Ok(())
    } else {
        Err(RestartBlocker::RecoveryNotConfigured)
    }
}

/// The systemd service in a `/proc/<pid>/cgroup` text, if the process is in one.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn own_unit(cgroup: &str) -> Option<&str> {
    cgroup
        .lines()
        .filter(|line| line.starts_with("0::") || line.contains(":name=systemd:"))
        .filter_map(|line| line.rsplit('/').next())
        .find(|unit| unit.ends_with(".service"))
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
