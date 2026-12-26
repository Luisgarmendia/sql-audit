use super::*;
use std::cell::RefCell;
use std::time::Duration;

struct Fake {
    settings: RefCell<FailureSettings>,
    can_write: bool,
    unreadable: bool,
}

fn fake(non_crash_flag: bool, actions: &[FailureAction]) -> Fake {
    Fake {
        settings: RefCell::new(FailureSettings {
            non_crash_flag,
            actions: actions.to_vec(),
            start_disabled: false,
            longest_restart_delay: Duration::from_secs(5),
        }),
        can_write: true,
        unreadable: false,
    }
}

impl OwnService for Fake {
    fn settings(&self) -> anyhow::Result<FailureSettings> {
        anyhow::ensure!(!self.unreadable, "access denied");
        Ok(self.settings.borrow().clone())
    }
    fn enable_non_crash_flag(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.can_write, "access denied");
        self.settings.borrow_mut().non_crash_flag = true;
        Ok(())
    }
    fn set_restart_actions(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.can_write, "access denied");
        self.settings.borrow_mut().actions = vec![FailureAction::Restart; 3];
        Ok(())
    }
}

use FailureAction::{Nothing, Other, Restart};

const NOT_CONFIGURED: Result<(), RestartBlocker> = Err(RestartBlocker::RecoveryNotConfigured);

#[test]
fn windows_restarts_only_with_the_flag_and_restart_as_every_action() {
    assert_eq!(check_windows(&fake(true, &[Restart; 3])), Ok(()));
    assert_eq!(check_windows(&fake(true, &[Restart])), Ok(()));
    for (flag, actions) in [
        (false, &[Restart, Restart, Restart][..]),
        (true, &[]),
        // Exhausted recovery: the third failure within the reset period does nothing.
        (true, &[Restart, Restart, Nothing]),
        (true, &[Nothing, Restart, Restart]),
        (true, &[Restart, Other]),
    ] {
        assert_eq!(
            check_windows(&fake(flag, actions)),
            NOT_CONFIGURED,
            "{actions:?}"
        );
    }
    let mut unreadable = fake(true, &[Restart]);
    unreadable.unreadable = true;
    assert_eq!(
        check_windows(&unreadable),
        Err(RestartBlocker::RecoveryUnverified)
    );
}

#[test]
fn repair_adds_only_what_is_missing_and_keeps_an_administrators_actions() {
    // What the older install script left: actions without the flag.
    let svc = fake(false, &[Restart; 3]);
    assert_eq!(repair_windows(&svc).len(), 1);
    assert_eq!(check_windows(&svc), Ok(()));

    let svc = fake(false, &[]);
    assert_eq!(repair_windows(&svc).len(), 2);
    assert_eq!(check_windows(&svc), Ok(()));

    let svc = fake(true, &[Restart, Restart, Nothing]);
    assert!(repair_windows(&svc).is_empty());
    assert_eq!(check_windows(&svc), NOT_CONFIGURED);

    let mut svc = fake(false, &[Restart]);
    svc.can_write = false;
    assert!(repair_windows(&svc).is_empty());
    assert_eq!(check_windows(&svc), NOT_CONFIGURED);
}

#[test]
fn systemd_restarts_only_its_own_unit_with_restart_always_or_on_failure() {
    let show = |restart: &str, pid: u32| format!("MainPID={pid}\nRestart={restart}\n");
    for restart in ["always", "on-failure"] {
        assert_eq!(check_systemd(&show(restart, 42), 42), Ok(()), "{restart}");
    }
    for restart in ["no", "on-success", "on-abnormal", "on-abort", "on-watchdog"] {
        assert_eq!(
            check_systemd(&show(restart, 42), 42),
            NOT_CONFIGURED,
            "{restart}"
        );
    }
    assert_eq!(
        check_systemd(&show("always", 7), 42),
        Err(RestartBlocker::NotAService)
    );
    assert_eq!(
        check_systemd("", 42),
        Err(RestartBlocker::RecoveryUnverified)
    );

    assert_eq!(
        own_unit("0::/system.slice/sqlaudit-agent-a.service\n"),
        Some("sqlaudit-agent-a.service")
    );
    assert_eq!(
        own_unit("12:pids:/x\n1:name=systemd:/system.slice/b.service\n"),
        Some("b.service")
    );
    assert_eq!(own_unit("0::/user.slice/session-1.scope\n"), None);
}

#[test]
fn repair_respects_a_deliberately_empty_action_list() {
    // The operator emptied the actions: the non-crash flag stays true, so this
    // is not an older install with nothing configured.
    let svc = fake(true, &[]);
    assert!(repair_windows(&svc).is_empty());
    let after = svc.settings.borrow();
    assert!(after.non_crash_flag);
    assert!(
        after.actions.is_empty(),
        "deliberate empty actions were replaced"
    );
    drop(after);
    assert_eq!(check_windows(&svc), NOT_CONFIGURED);

    // Never configured (older install): empty actions and no flag: repair sets both.
    let svc = fake(false, &[]);
    assert_eq!(
        repair_windows(&svc),
        ["restart actions", "non-crash failure flag"]
    );
    assert_eq!(check_windows(&svc), Ok(()));
}

#[test]
fn repair_never_changes_an_administrators_choice_nor_arms_it() {
    for actions in [
        &[Other, Other, Other][..],
        &[Nothing, Nothing, Nothing],
        &[Restart, Restart, Nothing],
        &[Restart, Other],
    ] {
        let svc = fake(false, actions);
        assert!(repair_windows(&svc).is_empty(), "{actions:?}");
        let after = svc.settings.borrow();
        assert!(!after.non_crash_flag, "{actions:?}");
        assert_eq!(after.actions, actions);
    }
}

#[test]
fn windows_that_would_not_or_not_soon_start_it_is_not_verified() {
    let svc = fake(true, &[Restart]);
    svc.settings.borrow_mut().start_disabled = true;
    assert_eq!(check_windows(&svc), NOT_CONFIGURED);
    for (delay, want) in [(300, Ok(())), (301, NOT_CONFIGURED)] {
        let svc = fake(true, &[Restart]);
        svc.settings.borrow_mut().longest_restart_delay = Duration::from_secs(delay);
        assert_eq!(check_windows(&svc), want, "{delay}");
    }
}

#[test]
fn systemd_excluding_the_agents_exit_status_is_not_verified() {
    let show = |prevent: &str, success: &str| {
        format!(
            "MainPID=42\nRestart=on-failure\nRestartPreventExitStatus={prevent}\nSuccessExitStatus={success}\n"
        )
    };
    assert_eq!(check_systemd(&show("", ""), 42), Ok(()));
    assert_eq!(check_systemd(&show("2 10 SIGKILL", "143"), 42), Ok(()));
    for (prevent, success) in [("1", ""), ("2 FAILURE", ""), ("", "1"), ("", "SIGTERM 1")] {
        assert_eq!(
            check_systemd(&show(prevent, success), 42),
            NOT_CONFIGURED,
            "{prevent:?} {success:?}"
        );
    }
}
