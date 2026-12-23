//! Whether the service manager would start the agent again if it exited, which
//! is what a restart order and a self-update rely on. The rules are here, pure;
//! the platform modules read the settings of the agent's own service.

use agent_core::pb::RestartBlocker;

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
    let restarts = !settings.actions.is_empty()
        && settings
            .actions
            .iter()
            .all(|action| *action == FailureAction::Restart);
    if settings.non_crash_flag && restarts {
        Ok(())
    } else {
        Err(RestartBlocker::RecoveryNotConfigured)
    }
}

/// Adds the recovery settings that are missing and returns what was changed.
/// Actions an administrator chose are kept.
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
    if settings
        .actions
        .iter()
        .all(|action| *action == FailureAction::Nothing)
    {
        apply("restart actions", service.set_restart_actions());
    }
    if !settings.non_crash_flag {
        apply("non-crash failure flag", service.enable_non_crash_flag());
    }
    changes
}

/// `show` is `systemctl show <unit> --property=MainPID --property=Restart`: the
/// unit as loaded. The agent exits with an error code.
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
    if main_pid != own_pid.to_string() {
        Err(RestartBlocker::NotAService)
    } else if matches!(restart, "always" | "on-failure") {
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
