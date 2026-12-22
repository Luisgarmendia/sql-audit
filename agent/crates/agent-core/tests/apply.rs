//! Apply, confirmation and rollback of a staged agent update (S26-S31), driven
//! through injectable file operations and clock in a temp directory. Nothing here
//! touches a service or a real executable.

use agent_core::{
    is_rejected, record_staged, staged_file_path, Applier, ApplyError, Clock, FileOps, RealFs,
    StagedUpdate, StartupAction, VersionProbe, CONFIRMATION_TIMEOUT, MAX_ATTEMPTS,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OLD: &[u8] = b"old binary";
const NEW: &[u8] = b"new binary";

/// Real file operations that fail chosen calls: the n-th rename or copy
/// (1-based), every write, or the removal of `pending.json`.
#[derive(Default)]
struct FlakyFs {
    inner: RealFs,
    renames: AtomicUsize,
    copies: AtomicUsize,
    fail_renames: Mutex<Vec<usize>>,
    fail_copies: Mutex<Vec<usize>>,
    fail_write: AtomicBool,
    fail_remove_pending: AtomicBool,
}

impl FlakyFs {
    fn fail_renames(&self, calls: &[usize]) {
        *self.fail_renames.lock().unwrap() = calls.to_vec();
    }
    fn fail_copies(&self, calls: &[usize]) {
        *self.fail_copies.lock().unwrap() = calls.to_vec();
    }
}

impl FileOps for FlakyFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.renames.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_renames.lock().unwrap().contains(&n) {
            return Err(io::Error::other("injected rename failure"));
        }
        self.inner.rename(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if self.fail_remove_pending.load(Ordering::SeqCst) && path.ends_with("pending.json") {
            return Err(io::Error::other("injected remove failure"));
        }
        self.inner.remove_file(path)
    }
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.copies.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_copies.lock().unwrap().contains(&n) {
            return Err(io::Error::other("injected copy failure"));
        }
        self.inner.copy(from, to)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        if self.fail_write.load(Ordering::SeqCst) {
            return Err(io::Error::other("injected write failure"));
        }
        self.inner.write(path, data)
    }
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }
    fn digest(&self, path: &Path) -> io::Result<(u64, String)> {
        self.inner.digest(path)
    }
}

/// Reports a settable version for any binary, never executing one.
struct FakeProbe {
    answer: Mutex<Result<String, io::ErrorKind>>,
    calls: AtomicUsize,
}

impl FakeProbe {
    fn reporting(version: &str) -> Arc<Self> {
        Arc::new(Self {
            answer: Mutex::new(Ok(version.into())),
            calls: AtomicUsize::new(0),
        })
    }
}

impl VersionProbe for FakeProbe {
    fn version(&self, _path: &Path) -> io::Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.answer
            .lock()
            .unwrap()
            .clone()
            .map_err(|kind| io::Error::new(kind, "injected probe failure"))
    }
}

#[derive(Clone, Default)]
struct FakeClock(Arc<AtomicU64>);

impl FakeClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_secs(), Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        Duration::from_secs(self.0.load(Ordering::SeqCst))
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    exe: PathBuf,
    dir: PathBuf,
    fs: Arc<FlakyFs>,
    clock: FakeClock,
    probe: Arc<FakeProbe>,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("agent-bin.exe");
        let dir = tmp.path().join("agent-update");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&exe, OLD).unwrap();
        Self {
            _tmp: tmp,
            exe,
            dir,
            fs: Arc::new(FlakyFs::default()),
            clock: FakeClock::default(),
            probe: FakeProbe::reporting("0.2.0"),
        }
    }

    fn applier(&self, running: &str) -> Applier<Arc<FlakyFs>, FakeClock> {
        Applier::new(
            self.exe.clone(),
            self.dir.clone(),
            running,
            self.fs.clone(),
            self.clock.clone(),
        )
        .with_version_probe(self.probe.clone())
    }

    fn stage(&self, version: &str, bytes: &[u8]) {
        let path = staged_file_path(&self.dir);
        std::fs::write(&path, bytes).unwrap();
        let (size, sha256) = RealFs.digest(&path).unwrap();
        record_staged(
            &RealFs,
            &self.dir,
            &StagedUpdate {
                path,
                version: version.into(),
                sha256,
                size,
            },
        )
        .unwrap();
    }

    fn sibling(&self, suffix: &str) -> PathBuf {
        let mut name = self.exe.clone().into_os_string();
        name.push(suffix);
        PathBuf::from(name)
    }

    fn exe_bytes(&self) -> Vec<u8> {
        std::fs::read(&self.exe).unwrap()
    }

    fn pending(&self) -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(self.dir.join("pending.json")).ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    fn write_pending(&self, from: &str, to: &str, attempts: u64) {
        std::fs::write(
            self.dir.join("pending.json"),
            format!(r#"{{"from":"{from}","to":"{to}","attempts":{attempts}}}"#),
        )
        .unwrap();
    }

    /// Simulates a completed apply: new binary in place, previous kept.
    fn swapped(&self, from: &str, to: &str, attempts: u64) {
        std::fs::write(self.sibling(".previous"), OLD).unwrap();
        std::fs::write(&self.exe, NEW).unwrap();
        self.write_pending(from, to, attempts);
    }
}

#[test]
fn applies_a_matching_version() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.applier("0.1.0").apply("0.2.0").unwrap();

    assert_eq!(env.exe_bytes(), NEW);
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), OLD);
    assert!(!staged_file_path(&env.dir).exists());
    assert_eq!(
        env.pending().unwrap(),
        serde_json::json!({"from":"0.1.0","to":"0.2.0","attempts":0})
    );
}

#[test]
fn ignores_a_version_that_is_not_the_staged_one() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    let err = env.applier("0.1.0").apply("0.3.0").unwrap_err();

    assert!(matches!(err, ApplyError::NotApplicable(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(staged_file_path(&env.dir).exists());
    assert!(env.pending().is_none());
    assert!(!env.sibling(".previous").exists());
}

#[test]
fn an_apply_request_before_staging_becomes_applicable_after_it() {
    let env = Env::new();
    let applier = env.applier("0.1.0");
    assert!(matches!(
        applier.check_apply("0.2.0"),
        Err(ApplyError::NotApplicable(_))
    ));
    assert_eq!(applier.staged_version(), None);

    env.stage("0.2.0", NEW);

    assert_eq!(applier.staged_version().as_deref(), Some("0.2.0"));
    applier.check_apply("0.2.0").unwrap();
}

#[test]
fn a_refused_apply_request_does_not_disturb_rollback() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.2.0");
    applier.on_start();

    assert!(matches!(
        applier.check_apply("0.3.0"),
        Err(ApplyError::NotApplicable(_))
    ));
    applier.rollback().unwrap();

    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
}

#[test]
fn nothing_staged_applies_nothing() {
    let env = Env::new();
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();
    assert!(matches!(err, ApplyError::NotApplicable(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
}

#[test]
fn failed_reverification_applies_nothing() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    // Same size, different bytes: only the sha256 differs.
    std::fs::write(staged_file_path(&env.dir), b"NEW binary").unwrap();
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();
    assert!(matches!(err, ApplyError::NotApplicable(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());

    // A truncated staged file fails on size.
    std::fs::write(staged_file_path(&env.dir), b"short").unwrap();
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();
    assert!(matches!(err, ApplyError::NotApplicable(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(!env.sibling(".previous").exists());
}

// Rename order of an apply: 1 previous.tmp -> previous, 2 exe -> replaced,
// 3 staged -> exe, 4.. restore. Copy order: 1 exe -> previous.tmp, 2.. restore.

#[test]
fn failed_move_of_the_staged_file_restores_the_original() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_renames(&[3]);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
    assert_eq!(std::fs::read(staged_file_path(&env.dir)).unwrap(), NEW);
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), OLD);
}

#[test]
fn failed_pending_write_touches_nothing_even_if_renames_would_fail() {
    // P1: tracking is written before the swap, so a failed write leaves the old
    // binary in place and never runs the new one untracked.
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_write.store(true, Ordering::SeqCst);
    env.fs.fail_renames(&[3, 4]);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
    assert_eq!(std::fs::read(staged_file_path(&env.dir)).unwrap(), NEW);
}

#[test]
fn failed_move_and_failed_rename_back_restore_by_copy() {
    // P2: staged -> exe and replaced -> exe both fail; the copy fallback restores.
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_renames(&[3, 4]);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
}

#[test]
fn restore_falls_back_to_previous_when_the_replaced_copy_fails_too() {
    // P3: rename back and copy from the replaced file fail; .previous restores.
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_renames(&[3, 4]);
    env.fs.fail_copies(&[2]);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
}

#[test]
fn when_every_restore_fails_the_error_names_the_file_state_and_tracking_stays() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_renames(&[3, 4]);
    env.fs.fail_copies(&[2, 3]);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    let message = err.to_string();
    assert!(matches!(err, ApplyError::Swap(_)), "{message}");
    assert!(message.contains("could not be restored"), "{message}");
    assert!(message.contains(".previous"), "{message}");
    assert!(env.pending().is_some(), "tracking must stay");
}

#[test]
fn a_failed_swap_never_loses_the_previous_rollback_target() {
    // P4: an older .previous exists and the swap fails before and after it is
    // replaced; a valid .previous remains each time.
    let env = Env::new();
    env.stage("0.2.0", NEW);
    std::fs::write(env.sibling(".previous"), b"ancient").unwrap();

    env.fs.fail_copies(&[1]);
    assert!(env.applier("0.1.0").apply("0.2.0").is_err());
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), b"ancient");
    assert_eq!(env.exe_bytes(), OLD);

    let env2 = Env::new();
    env2.stage("0.2.0", NEW);
    std::fs::write(env2.sibling(".previous"), b"ancient").unwrap();
    env2.fs.fail_renames(&[2]);
    assert!(env2.applier("0.1.0").apply("0.2.0").is_err());
    assert_eq!(std::fs::read(env2.sibling(".previous")).unwrap(), OLD);
    assert_eq!(env2.exe_bytes(), OLD);
}

#[test]
fn a_swap_that_failed_is_not_retried_in_the_same_process() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_renames(&[3]);
    let applier = env.applier("0.1.0");
    assert!(matches!(applier.apply("0.2.0"), Err(ApplyError::Swap(_))));
    assert!(matches!(
        applier.check_apply("0.2.0"),
        Err(ApplyError::NotApplicable(_))
    ));
}

#[test]
fn startup_increments_attempts_and_the_first_heartbeat_confirms() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.2.0");

    assert_eq!(applier.on_start(), StartupAction::Pending { attempts: 1 });
    assert_eq!(env.pending().unwrap()["attempts"], 1);

    applier.confirm();
    assert!(env.pending().is_none());
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), OLD);
    assert_eq!(env.exe_bytes(), NEW);
    // Confirming again is harmless.
    applier.confirm();
}

#[test]
fn startup_without_pending_or_for_another_version_does_nothing() {
    let env = Env::new();
    assert_eq!(env.applier("0.2.0").on_start(), StartupAction::None);

    env.write_pending("0.2.0", "0.3.0", 0);
    assert_eq!(env.applier("0.1.0").on_start(), StartupAction::None);
    assert_eq!(env.pending().unwrap()["attempts"], 0);
    assert!(!is_rejected(&RealFs, &env.dir, "0.3.0"));
}

#[test]
fn startup_that_runs_the_old_version_rejects_the_pending_target() {
    // S43: the swap put back a binary of the old version.
    let env = Env::new();
    env.write_pending("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.1.0");

    assert_eq!(applier.on_start(), StartupAction::None);

    assert!(env.pending().is_none());
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
    assert!(!applier.is_unconfirmed());
    // It never loops: a second start finds nothing, and the version stays rejected.
    assert_eq!(env.applier("0.1.0").on_start(), StartupAction::None);
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
}

#[test]
fn a_newer_version_still_applies_after_another_was_rejected() {
    let env = Env::new();
    env.write_pending("0.1.0", "0.2.0", 0);
    env.applier("0.1.0").on_start();
    env.probe
        .answer
        .lock()
        .unwrap()
        .clone_from(&Ok("0.3.0".into()));
    env.stage("0.3.0", NEW);

    env.applier("0.1.0").apply("0.3.0").unwrap();

    assert_eq!(env.exe_bytes(), NEW);
    assert_eq!(env.pending().unwrap()["to"], "0.3.0");
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
    assert!(!is_rejected(&RealFs, &env.dir, "0.3.0"));
}

#[test]
fn a_staged_binary_of_another_version_is_rejected_and_removed_at_apply() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    *env.probe.answer.lock().unwrap() = Ok("0.1.0".into());

    let error = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    let ApplyError::NotApplicable(reason) = &error else {
        panic!("unexpected error: {error}");
    };
    assert!(
        reason.contains("0.1.0") && reason.contains("0.2.0"),
        "{reason}"
    );
    assert_eq!(env.exe_bytes(), OLD);
    assert!(!staged_file_path(&env.dir).exists());
    assert!(!env.dir.join("staged.json").exists());
    assert!(env.pending().is_none());
    assert!(!env.sibling(".previous").exists());
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
}

#[test]
fn a_failing_or_timed_out_probe_at_apply_applies_nothing_and_rejects() {
    for kind in [io::ErrorKind::TimedOut, io::ErrorKind::NotFound] {
        let env = Env::new();
        env.stage("0.2.0", NEW);
        *env.probe.answer.lock().unwrap() = Err(kind);

        let error = env.applier("0.1.0").check_apply("0.2.0").unwrap_err();

        let ApplyError::NotApplicable(reason) = &error else {
            panic!("unexpected error: {error}");
        };
        assert!(
            reason.contains("0.2.0") && reason.contains("injected probe failure"),
            "{reason}"
        );
        assert_eq!(env.exe_bytes(), OLD);
        assert!(!staged_file_path(&env.dir).exists());
        assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
    }
}

#[test]
fn a_matching_version_proceeds_to_apply() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.applier("0.1.0").check_apply("0.2.0").unwrap();
    assert!(staged_file_path(&env.dir).exists());
    assert!(!is_rejected(&RealFs, &env.dir, "0.2.0"));
    assert_eq!(env.probe.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn attempts_beyond_the_limit_roll_back() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    let applier = env.applier("0.2.0");

    assert_eq!(
        applier.on_start(),
        StartupAction::Rollback {
            attempts: MAX_ATTEMPTS + 1
        }
    );
    applier.rollback().unwrap();

    assert_eq!(env.exe_bytes(), OLD);
    assert_eq!(std::fs::read(env.sibling(".failed")).unwrap(), NEW);
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), OLD);
    assert!(env.pending().is_none());
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
}

// Rollback rename order: 1 exe -> failed, 2 restore.tmp -> exe, 3.. fallbacks.
// Copy order: 1 previous -> restore.tmp, 2.. fallbacks.

#[test]
fn rollback_falls_back_to_a_copy_when_the_final_rename_fails() {
    // B2: the restored binary could not be renamed into place.
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    env.fs.fail_renames(&[2]);
    let applier = env.applier("0.2.0");
    applier.on_start();
    applier.rollback().unwrap();

    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
}

#[test]
fn rollback_that_cannot_restore_previous_puts_the_failed_binary_back() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    env.fs.fail_renames(&[2]);
    env.fs.fail_copies(&[2]);
    let applier = env.applier("0.2.0");
    applier.on_start();
    let err = applier.rollback().unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    // A runnable agent-bin.exe remains: the version that was running.
    assert_eq!(env.exe_bytes(), NEW);
    assert!(env.pending().is_some());
}

#[test]
fn rollback_copy_of_previous_failure_moves_previous_into_place() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    env.fs.fail_copies(&[1]);
    let applier = env.applier("0.2.0");
    applier.on_start();
    applier.rollback().unwrap();

    assert_eq!(env.exe_bytes(), OLD);
    assert!(!env.sibling(".previous").exists(), ".previous was moved");
    assert_eq!(std::fs::read(env.sibling(".failed")).unwrap(), NEW);
    assert!(env.pending().is_none());
}

#[test]
fn rollback_all_restores_fail_reports_absent_exe() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    // Renames: 1 exe -> failed, 2 restore.tmp -> exe, 3 failed -> exe.
    // Copies: 1 previous -> restore.tmp, 2 previous -> exe, 3 failed -> exe.
    env.fs.fail_renames(&[2, 3]);
    env.fs.fail_copies(&[2, 3]);
    let applier = env.applier("0.2.0");
    applier.on_start();
    let err = applier.rollback().unwrap_err();

    let message = err.to_string();
    assert!(matches!(err, ApplyError::Swap(_)), "{message}");
    assert!(message.contains("could not be restored"), "{message}");
    assert!(message.contains("file state"), "{message}");
    assert!(
        message.contains("exe") && message.contains("missing"),
        "{message}"
    );
    assert!(!env.exe.exists());
    assert_eq!(std::fs::read(env.sibling(".failed")).unwrap(), NEW);
    assert_eq!(std::fs::read(env.sibling(".previous")).unwrap(), OLD);
    assert!(env.pending().is_some(), "pending.json is kept on failure");
}

#[test]
fn the_last_allowed_attempt_does_not_roll_back() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS - 1);
    assert_eq!(
        env.applier("0.2.0").on_start(),
        StartupAction::Pending {
            attempts: MAX_ATTEMPTS
        }
    );
}

#[test]
fn an_unconfirmed_update_times_out_after_ten_minutes() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.2.0");
    applier.on_start();

    assert!(!applier.timed_out());
    env.clock
        .advance(CONFIRMATION_TIMEOUT - Duration::from_secs(1));
    assert!(!applier.timed_out());
    env.clock.advance(Duration::from_secs(1));
    assert!(applier.timed_out());

    applier.rollback().unwrap();
    assert_eq!(env.exe_bytes(), OLD);
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
    assert!(env.pending().is_none());
}

#[test]
fn a_confirmed_update_never_times_out() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.2.0");
    applier.on_start();
    applier.confirm();
    env.clock.advance(CONFIRMATION_TIMEOUT * 2);
    assert!(!applier.timed_out());
}

#[test]
fn a_rejected_version_is_not_applied_but_a_newer_one_is() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", MAX_ATTEMPTS);
    let applier = env.applier("0.2.0");
    applier.on_start();
    applier.rollback().unwrap();

    // The rejected version is staged again (e.g. by an older check) but refused.
    env.stage("0.2.0", NEW);
    let restarted = env.applier("0.1.0");
    assert!(matches!(
        restarted.apply("0.2.0"),
        Err(ApplyError::NotApplicable(_))
    ));
    assert_eq!(env.exe_bytes(), OLD);

    *env.probe.answer.lock().unwrap() = Ok("0.3.0".into());
    env.stage("0.3.0", b"newer binary");
    restarted.apply("0.3.0").unwrap();
    assert_eq!(env.exe_bytes(), b"newer binary");
    // The earlier rejection is kept.
    assert!(is_rejected(&RealFs, &env.dir, "0.2.0"));
    assert!(!is_rejected(&RealFs, &env.dir, "0.3.0"));
}

#[test]
fn a_failed_pending_removal_does_not_arm_the_timeout_and_is_retried() {
    let env = Env::new();
    env.swapped("0.1.0", "0.2.0", 0);
    let applier = env.applier("0.2.0");
    applier.on_start();

    env.fs.fail_remove_pending.store(true, Ordering::SeqCst);
    applier.confirm();
    env.clock.advance(CONFIRMATION_TIMEOUT * 2);
    assert!(
        !applier.timed_out(),
        "a confirmed update must not roll back"
    );
    assert!(env.pending().is_some());

    env.fs.fail_remove_pending.store(false, Ordering::SeqCst);
    applier.confirm();
    assert!(env.pending().is_none());
}

/// Serves canned bytes for every read and nothing else.
struct ReadOnlyFs(Vec<u8>);

impl FileOps for ReadOnlyFs {
    fn rename(&self, _: &Path, _: &Path) -> io::Result<()> {
        unimplemented!()
    }
    fn remove_file(&self, _: &Path) -> io::Result<()> {
        unimplemented!()
    }
    fn copy(&self, _: &Path, _: &Path) -> io::Result<()> {
        unimplemented!()
    }
    fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
        Ok(self.0.clone())
    }
    fn write(&self, _: &Path, _: &[u8]) -> io::Result<()> {
        unimplemented!()
    }
    fn exists(&self, _: &Path) -> bool {
        unimplemented!()
    }
    fn digest(&self, _: &Path) -> io::Result<(u64, String)> {
        unimplemented!()
    }
}

#[test]
fn is_rejected_reads_through_the_injected_file_ops() {
    let fs = ReadOnlyFs(br#"{"versions":["0.2.0"]}"#.to_vec());
    let dir = Path::new("/does/not/exist");
    assert!(is_rejected(&fs, dir, "0.2.0"));
    assert!(!is_rejected(&fs, dir, "0.3.0"));
}
