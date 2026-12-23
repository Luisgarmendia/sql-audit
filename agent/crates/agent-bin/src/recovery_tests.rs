use super::*;
use std::cell::RefCell;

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
