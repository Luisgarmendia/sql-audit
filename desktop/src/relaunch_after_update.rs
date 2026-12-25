//! Reopens the Windows desktop console after a host update that the console
//! itself requested.
//!
//! The `/quiet` installer closes `sql-audit-desktop.exe` and never relaunches
//! it. Before the desktop sends `POST /api/update/apply` it starts the installed
//! sibling `sqlaudit-tui.exe` with a private flag in the same interactive user
//! session. The helper waits for the old console to exit, observes the installer
//! (or an updated desktop executable), waits for the installer to finish and
//! opens the console once. All decision logic is pure and tested without
//! starting real processes.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::i18n;

/// Private flag that switches `sqlaudit-tui` into the hidden helper mode.
pub const RELAUNCH_FLAG: &str = "--relaunch-after-update";
/// Helper binary installed next to `sql-audit-desktop.exe`.
pub const HELPER_EXE_NAME: &str = "sqlaudit-tui.exe";
/// Image-name prefix of the host installer process (versioned or not).
pub const INSTALLER_IMAGE_PREFIX: &str = "sqlaudit-platform-setup";

/// Maximum time to wait for the old desktop process to exit.
pub const OLD_PID_WAIT_MS: u64 = 90_000;
/// Maximum time to wait for observed installer processes to finish.
pub const INSTALLER_WAIT_MS: u64 = 600_000;
/// Grace after the installer disappears (or the exe changes) before relaunch.
pub const SETTLE_MS: u64 = 500;
/// Polling interval of the helper loop.
pub const POLL_INTERVAL_MS: u64 = 500;
/// Hidden child process flag (`CREATE_NO_WINDOW`).
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Arguments of the hidden relaunch helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelaunchArgs {
    pub old_pid: u32,
    pub desktop_exe: PathBuf,
    pub started_unix_ms: u64,
}

impl RelaunchArgs {
    pub fn new(
        old_pid: u32,
        desktop_exe: impl Into<PathBuf>,
        started_unix_ms: u64,
    ) -> Result<Self, String> {
        let desktop_exe = desktop_exe.into();
        if old_pid == 0 {
            return Err(i18n::t("relaunch.old_pid_invalid").to_string());
        }
        if desktop_exe.as_os_str().is_empty() || desktop_exe.to_string_lossy().trim().is_empty() {
            return Err(i18n::t("relaunch.desktop_exe_missing").to_string());
        }
        if started_unix_ms == 0 {
            return Err(i18n::t("relaunch.started_timestamp_invalid").to_string());
        }
        Ok(Self {
            old_pid,
            desktop_exe,
            started_unix_ms,
        })
    }

    /// Command-line arguments (without argv[0]) passed to `sqlaudit-tui.exe`.
    pub fn to_args(&self) -> Vec<String> {
        vec![
            RELAUNCH_FLAG.to_string(),
            self.old_pid.to_string(),
            self.desktop_exe.display().to_string(),
            self.started_unix_ms.to_string(),
        ]
    }
}

/// Recognizes the private helper flag at `argv[1]`. Any other command line is
/// `Ok(None)` so normal TUI parsing stays untouched; a malformed helper command
/// line is an error.
pub fn parse_helper_args(args: &[String]) -> Result<Option<RelaunchArgs>, String> {
    let Some(flag) = args.get(1) else {
        return Ok(None);
    };
    if flag != RELAUNCH_FLAG {
        return Ok(None);
    }
    if args.len() != 5 {
        return Err(i18n::t_fmt(
            "relaunch.helper_args_usage",
            &[("flag", RELAUNCH_FLAG)],
        ));
    }
    let old_pid = args[2]
        .parse::<u32>()
        .map_err(|_| i18n::t_fmt("relaunch.invalid_pid", &[("value", &args[2])]))?;
    let started_unix_ms = args[4]
        .parse::<u64>()
        .map_err(|_| i18n::t_fmt("relaunch.invalid_timestamp", &[("value", &args[4])]))?;
    RelaunchArgs::new(old_pid, PathBuf::from(&args[3]), started_unix_ms).map(Some)
}

/// State of the pure relaunch decision policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    WaitingOldPid,
    WaitingInstaller,
    Settling,
}

/// One observation of the outside world taken at a polling tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Observation {
    pub old_pid_alive: bool,
    pub installer_running: bool,
    pub desktop_exe_updated: bool,
}

/// What the helper loop must do after evaluating one tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Wait,
    Exit,
    Relaunch,
}

/// Pure decision policy for the helper loop; time is elapsed milliseconds
/// since the helper started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    phase: Phase,
    installer_deadline_ms: u64,
    settle_deadline_ms: u64,
}

impl Policy {
    pub fn new() -> Self {
        Self {
            phase: Phase::WaitingOldPid,
            installer_deadline_ms: 0,
            settle_deadline_ms: 0,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn step(&mut self, elapsed_ms: u64, observation: Observation) -> Decision {
        match self.phase {
            Phase::WaitingOldPid => {
                if observation.old_pid_alive {
                    if elapsed_ms >= OLD_PID_WAIT_MS {
                        Decision::Exit
                    } else {
                        Decision::Wait
                    }
                } else if observation.installer_running {
                    self.phase = Phase::WaitingInstaller;
                    self.installer_deadline_ms = elapsed_ms.saturating_add(INSTALLER_WAIT_MS);
                    Decision::Wait
                } else if observation.desktop_exe_updated {
                    self.phase = Phase::Settling;
                    self.settle_deadline_ms = elapsed_ms.saturating_add(SETTLE_MS);
                    Decision::Wait
                } else {
                    Decision::Exit
                }
            }
            Phase::WaitingInstaller => {
                if !observation.installer_running || elapsed_ms >= self.installer_deadline_ms {
                    self.phase = Phase::Settling;
                    self.settle_deadline_ms = elapsed_ms.saturating_add(SETTLE_MS);
                }
                Decision::Wait
            }
            Phase::Settling => {
                if elapsed_ms >= self.settle_deadline_ms {
                    Decision::Relaunch
                } else {
                    Decision::Wait
                }
            }
        }
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether a desktop executable modification time (unix milliseconds) is at
/// or after the helper start timestamp.
pub fn mtime_at_or_after_start(modified_unix_ms: u64, started_unix_ms: u64) -> bool {
    modified_unix_ms >= started_unix_ms
}

/// True when `tasklist /FO CSV /NH` output contains a process whose image name
/// starts with `sqlaudit-platform-setup` (case-insensitive).
pub fn tasklist_has_installer_process(output: &str) -> bool {
    output.lines().any(|line| {
        let image = line
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        image
            .get(..INSTALLER_IMAGE_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(INSTALLER_IMAGE_PREFIX))
    })
}

/// True when `exe` has a modification time at or after `started_unix_ms`.
pub fn desktop_exe_updated(exe: &Path, started_unix_ms: u64) -> bool {
    let Ok(modified) = std::fs::metadata(exe).and_then(|meta| meta.modified()) else {
        return false;
    };
    let Ok(duration) = modified.duration_since(UNIX_EPOCH) else {
        return false;
    };
    let modified_ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    mtime_at_or_after_start(modified_ms, started_unix_ms)
}

/// Current wall-clock time in Unix milliseconds.
pub fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Whether `pid` is still running.
#[cfg(windows)]
pub fn old_process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: plain Win32 calls on a locally opened handle.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let wait = WaitForSingleObject(handle, 0);
        CloseHandle(handle);
        wait == WAIT_TIMEOUT
    }
}

/// Whether `pid` is still running.
#[cfg(not(windows))]
pub fn old_process_alive(_pid: u32) -> bool {
    false
}

/// Whether any installer process is currently running.
#[cfg(windows)]
pub fn installer_process_running() -> bool {
    use std::os::windows::process::CommandExt;
    let output = Command::new("tasklist.exe")
        .args(["/FO", "CSV", "/NH"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            tasklist_has_installer_process(&text)
        }
        _ => false,
    }
}

/// Whether any installer process is currently running.
#[cfg(not(windows))]
pub fn installer_process_running() -> bool {
    false
}

/// Builds the installed sibling helper path and helper arguments from the
/// current desktop executable path.
pub fn desktop_trigger(
    current_exe: &Path,
    old_pid: u32,
    started_unix_ms: u64,
) -> Result<(PathBuf, RelaunchArgs), String> {
    let parent = current_exe
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| {
            i18n::t_fmt(
                "relaunch.current_exe_no_folder",
                &[("path", &current_exe.display().to_string())],
            )
        })?;
    let helper = parent.join(HELPER_EXE_NAME);
    let args = RelaunchArgs::new(old_pid, current_exe.to_path_buf(), started_unix_ms)?;
    Ok((helper, args))
}

/// Builds the detached hidden helper command (null stdio, `CREATE_NO_WINDOW`
/// on Windows).
pub fn helper_command(helper: &Path, args: &RelaunchArgs) -> Command {
    let mut command = Command::new(helper);
    command
        .args(args.to_args())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Spawns the helper without waiting for it.
pub fn spawn_helper_process(helper: &Path, args: &RelaunchArgs) -> Result<(), String> {
    helper_command(helper, args)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            i18n::t_fmt(
                "relaunch.spawn_failed",
                &[
                    ("helper", &helper.display().to_string()),
                    ("error", &error.to_string()),
                ],
            )
        })
}

/// Computes the trigger and calls `spawn` once. Used by the desktop apply flow
/// and testable with a fake spawner.
pub fn trigger_relaunch_helper<F>(
    current_exe: Option<&Path>,
    old_pid: u32,
    started_unix_ms: u64,
    spawn: F,
) -> Result<(), String>
where
    F: FnOnce(&Path, &RelaunchArgs) -> Result<(), String>,
{
    let current_exe = current_exe
        .ok_or_else(|| i18n::t("relaunch.current_exe_unknown").to_string())?;
    let (helper, args) = desktop_trigger(current_exe, old_pid, started_unix_ms)?;
    spawn(&helper, &args)
}

/// Runs the hidden helper loop until the policy exits or relaunches.
pub fn run_helper(args: &RelaunchArgs) -> Result<(), String> {
    let start = Instant::now();
    let mut policy = Policy::new();
    loop {
        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let observation = observe(policy.phase(), args);
        match policy.step(elapsed_ms, observation) {
            Decision::Wait => std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS)),
            Decision::Exit => return Ok(()),
            Decision::Relaunch => return launch_desktop(&args.desktop_exe),
        }
    }
}

fn observe(phase: Phase, args: &RelaunchArgs) -> Observation {
    match phase {
        Phase::WaitingOldPid => {
            if old_process_alive(args.old_pid) {
                Observation {
                    old_pid_alive: true,
                    ..Observation::default()
                }
            } else {
                Observation {
                    old_pid_alive: false,
                    installer_running: installer_process_running(),
                    desktop_exe_updated: desktop_exe_updated(
                        &args.desktop_exe,
                        args.started_unix_ms,
                    ),
                }
            }
        }
        Phase::WaitingInstaller => Observation {
            installer_running: installer_process_running(),
            ..Observation::default()
        },
        Phase::Settling => Observation::default(),
    }
}

/// Launches the desktop executable as a normal visible GUI process, at most
/// once per call.
pub fn launch_desktop(exe: &Path) -> Result<(), String> {
    if !exe.is_file() {
        return Err(i18n::t_fmt(
            "relaunch.desktop_exe_not_found",
            &[("path", &exe.display().to_string())],
        ));
    }
    Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            i18n::t_fmt(
                "relaunch.open_failed",
                &[("path", &exe.display().to_string()), ("error", &error.to_string())],
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn builds_and_parses_helper_args_roundtrip() {
        let exe = PathBuf::from("install dir").join("sql-audit-desktop.exe");
        let args = RelaunchArgs::new(1234, &exe, 1_700_000_000_123).unwrap();
        let raw = args.to_args();
        assert_eq!(
            raw,
            vec![
                RELAUNCH_FLAG.to_string(),
                "1234".to_string(),
                exe.display().to_string(),
                "1700000000123".to_string(),
            ]
        );
        let mut argv = vec!["sqlaudit-tui.exe".to_string()];
        argv.extend(raw);
        let parsed = parse_helper_args(&argv).unwrap().unwrap();
        assert_eq!(parsed, args);
    }

    #[test]
    fn rejects_invalid_helper_args_and_ignores_normal_cli() {
        assert_eq!(
            parse_helper_args(&v(&["sqlaudit-tui.exe", "--help"])).unwrap(),
            None
        );
        assert_eq!(parse_helper_args(&v(&["sqlaudit-tui.exe"])).unwrap(), None);

        for argv in [
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG]),
            v(&[
                "sqlaudit-tui.exe",
                RELAUNCH_FLAG,
                "abc",
                "C:\\x.exe",
                "1000",
            ]),
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG, "-1", "C:\\x.exe", "1000"]),
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG, "0", "C:\\x.exe", "1000"]),
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG, "42", "   ", "1000"]),
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG, "42", "C:\\x.exe", "abc"]),
            v(&["sqlaudit-tui.exe", RELAUNCH_FLAG, "42", "C:\\x.exe", "0"]),
            v(&[
                "sqlaudit-tui.exe",
                RELAUNCH_FLAG,
                "42",
                "C:\\x.exe",
                "1000",
                "extra",
            ]),
        ] {
            assert!(parse_helper_args(&argv).is_err(), "{argv:?}");
        }
    }

    #[test]
    fn old_pid_alive_until_deadline_exits_without_relaunch() {
        let mut policy = Policy::new();
        let alive = Observation {
            old_pid_alive: true,
            ..Observation::default()
        };
        assert_eq!(policy.step(0, alive), Decision::Wait);
        assert_eq!(policy.step(89_999, alive), Decision::Wait);
        assert_eq!(policy.step(90_000, alive), Decision::Exit);
    }

    #[test]
    fn installer_seen_then_gone_relaunches_once_after_settle() {
        let mut policy = Policy::new();
        let seen = Observation {
            installer_running: true,
            ..Observation::default()
        };
        assert_eq!(policy.step(100, seen), Decision::Wait);
        assert_eq!(policy.phase(), Phase::WaitingInstaller);
        assert_eq!(policy.step(1100, seen), Decision::Wait);
        let gone = Observation::default();
        assert_eq!(policy.step(1500, gone), Decision::Wait);
        assert_eq!(policy.phase(), Phase::Settling);
        assert_eq!(policy.step(1999, gone), Decision::Wait);
        assert_eq!(policy.step(2000, gone), Decision::Relaunch);
    }

    #[test]
    fn installer_timeout_is_bounded_and_relaunches() {
        let mut policy = Policy::new();
        let seen = Observation {
            installer_running: true,
            ..Observation::default()
        };
        assert_eq!(policy.step(1000, seen), Decision::Wait);
        let deadline = 1000 + INSTALLER_WAIT_MS;
        assert_eq!(policy.step(deadline - 1, seen), Decision::Wait);
        assert_eq!(policy.step(deadline, seen), Decision::Wait);
        assert_eq!(policy.phase(), Phase::Settling);
        assert_eq!(policy.step(deadline + SETTLE_MS - 1, seen), Decision::Wait);
        assert_eq!(policy.step(deadline + SETTLE_MS, seen), Decision::Relaunch);
    }

    #[test]
    fn exe_modified_fallback_relaunches_after_settle() {
        let mut policy = Policy::new();
        let updated = Observation {
            desktop_exe_updated: true,
            ..Observation::default()
        };
        assert_eq!(policy.step(200, updated), Decision::Wait);
        assert_eq!(policy.phase(), Phase::Settling);
        assert_eq!(policy.step(699, updated), Decision::Wait);
        assert_eq!(policy.step(700, updated), Decision::Relaunch);
    }

    #[test]
    fn manual_close_without_installer_or_exe_change_exits_without_relaunch() {
        let mut policy = Policy::new();
        assert_eq!(policy.step(250, Observation::default()), Decision::Exit);
    }

    #[test]
    fn exe_mtime_comparison_uses_the_helper_start_timestamp() {
        assert!(!mtime_at_or_after_start(999, 1000));
        assert!(mtime_at_or_after_start(1000, 1000));
        assert!(mtime_at_or_after_start(1001, 1000));
    }

    #[test]
    fn tasklist_detects_installer_image_prefix_case_insensitively() {
        assert!(!tasklist_has_installer_process(
            "INFO: No tasks are running which match the specified criteria.\n"
        ));
        assert!(!tasklist_has_installer_process(
            "\"sql-audit-desktop.exe\",\"1234\",\"Console\",\"1\",\"1,000 K\"\n"
        ));
        assert!(tasklist_has_installer_process(
            "\"sqlaudit-platform-setup-0.1.54.exe\",\"4321\",\"Services\",\"0\",\"1,000 K\"\n"
        ));
        assert!(tasklist_has_installer_process(
            "\"SQLAUDIT-PLATFORM-SETUP.EXE\",\"4321\",\"Console\",\"1\",\"1,000 K\"\n"
        ));
    }

    #[test]
    fn desktop_trigger_uses_the_installed_sibling_tui_and_current_process_data() {
        let desktop = PathBuf::from("install dir").join("sql-audit-desktop.exe");
        let (helper, args) = desktop_trigger(&desktop, 4321, 1_700_000_000_000).unwrap();
        assert_eq!(helper, PathBuf::from("install dir").join(HELPER_EXE_NAME));
        assert_eq!(args.old_pid, 4321);
        assert_eq!(args.desktop_exe, desktop);
        assert_eq!(args.started_unix_ms, 1_700_000_000_000);

        let command = helper_command(&helper, &args);
        assert_eq!(command.get_program(), helper.as_os_str());
        let command_args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(command_args, args.to_args());
        assert_eq!(
            command_args,
            vec![
                RELAUNCH_FLAG.to_string(),
                "4321".to_string(),
                desktop.display().to_string(),
                "1700000000000".to_string(),
            ]
        );
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }

    #[test]
    fn trigger_spawns_once_and_propagates_spawn_failure() {
        let desktop = PathBuf::from("install dir").join("sql-audit-desktop.exe");
        let calls = std::cell::Cell::new(0);
        let captured = std::cell::RefCell::new(None);
        let result = trigger_relaunch_helper(Some(&desktop), 99, 5000, |helper, args| {
            calls.set(calls.get() + 1);
            *captured.borrow_mut() = Some((helper.to_path_buf(), args.clone()));
            Ok(())
        });
        assert_eq!(result, Ok(()));
        assert_eq!(calls.get(), 1);
        let (helper, args) = captured.borrow().clone().unwrap();
        assert_eq!(helper, PathBuf::from("install dir").join(HELPER_EXE_NAME));
        assert_eq!(args.old_pid, 99);
        assert_eq!(args.started_unix_ms, 5000);
        assert_eq!(args.desktop_exe, desktop);

        let failures = std::cell::Cell::new(0);
        let result = trigger_relaunch_helper(Some(&desktop), 99, 5000, |_, _| {
            failures.set(failures.get() + 1);
            Err("boom".to_string())
        });
        assert_eq!(result, Err("boom".to_string()));
        assert_eq!(failures.get(), 1);
    }

    #[test]
    fn trigger_rejects_invalid_input_without_calling_spawn() {
        let desktop = PathBuf::from("install dir").join("sql-audit-desktop.exe");
        let calls = std::cell::Cell::new(0);
        let mut spawn = |_helper: &Path, _args: &RelaunchArgs| {
            calls.set(calls.get() + 1);
            Ok(())
        };
        assert!(trigger_relaunch_helper(None, 1, 1, &mut spawn).is_err());
        assert!(trigger_relaunch_helper(Some(&desktop), 0, 1, &mut spawn).is_err());
        assert!(trigger_relaunch_helper(Some(&desktop), 1, 0, &mut spawn).is_err());
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn missing_helper_reports_a_spawn_error_instead_of_panicking() {
        let missing = std::env::temp_dir()
            .join(format!("sql-audit-missing-helper-{}", std::process::id()))
            .join(HELPER_EXE_NAME);
        let args = RelaunchArgs::new(1, PathBuf::from("desktop.exe"), 1).unwrap();
        assert!(spawn_helper_process(&missing, &args).is_err());
    }
}
