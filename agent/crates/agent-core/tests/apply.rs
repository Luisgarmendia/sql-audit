//! Apply, confirmation and rollback of a staged agent update (S26-S31), driven
//! through injectable file operations and clock in a temp directory. Nothing here
//! touches a service or a real executable.

use agent_core::{
    is_rejected, record_staged, staged_file_path, Applier, ApplyError, Clock, FileOps, RealFs,
    StagedUpdate, StartupAction, CONFIRMATION_TIMEOUT, MAX_ATTEMPTS,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const OLD: &[u8] = b"old binary";
const NEW: &[u8] = b"new binary";

/// Real file operations that fail the n-th rename (1-based) when asked.
#[derive(Default)]
struct FlakyFs {
    inner: RealFs,
    renames: AtomicUsize,
    fail_rename: AtomicUsize,
    fail_write: std::sync::atomic::AtomicBool,
}

impl FileOps for FlakyFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.renames.fetch_add(1, Ordering::SeqCst) + 1;
        if n == self.fail_rename.load(Ordering::SeqCst) {
            return Err(io::Error::other("injected rename failure"));
        }
        self.inner.rename(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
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

#[test]
fn failed_move_of_the_staged_file_restores_the_original() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    // rename 1: exe -> previous, rename 2: staged -> exe (fails).
    env.fs.fail_rename.store(2, Ordering::SeqCst);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
    assert!(staged_file_path(&env.dir).exists());
}

#[test]
fn failed_pending_write_restores_the_original() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_write.store(true, Ordering::SeqCst);
    let err = env.applier("0.1.0").apply("0.2.0").unwrap_err();

    assert!(matches!(err, ApplyError::Swap(_)), "{err}");
    assert_eq!(env.exe_bytes(), OLD);
    assert!(env.pending().is_none());
    assert_eq!(std::fs::read(staged_file_path(&env.dir)).unwrap(), NEW);
}

#[test]
fn a_swap_that_failed_is_not_retried_in_the_same_process() {
    let env = Env::new();
    env.stage("0.2.0", NEW);
    env.fs.fail_rename.store(2, Ordering::SeqCst);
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

    env.write_pending("0.1.0", "0.2.0", 0);
    assert_eq!(env.applier("0.1.0").on_start(), StartupAction::None);
    assert_eq!(env.pending().unwrap()["attempts"], 0);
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
    assert!(!env.sibling(".previous").exists());
    assert!(env.pending().is_none());
    assert!(is_rejected(&env.dir, "0.2.0"));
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
    assert!(is_rejected(&env.dir, "0.2.0"));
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

    env.stage("0.3.0", b"newer binary");
    restarted.apply("0.3.0").unwrap();
    assert_eq!(env.exe_bytes(), b"newer binary");
    // The earlier rejection is kept.
    assert!(is_rejected(&env.dir, "0.2.0"));
    assert!(!is_rejected(&env.dir, "0.3.0"));
}
