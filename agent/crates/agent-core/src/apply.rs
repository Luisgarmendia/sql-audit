//! Applying a staged agent update with confirmation and rollback (S26-S30).
//!
//! The swap renames the running executable (allowed on Windows) and moves the
//! staged file into its place; the caller then exits non-zero so the configured
//! service recovery restarts the new binary. The service is never removed or
//! re-registered. State lives in the staging directory:
//!
//! - `staged.json`: version, size and sha256 of the staged file, written when
//!   staging succeeds so the file can be re-verified before it is applied;
//! - `pending.json`: `{"from","to","attempts"}` while a new binary is unconfirmed;
//! - `rejected.json`: versions that were rolled back and are never applied again.
//!
//! All file access goes through [`FileOps`] and all timing through [`Clock`] so
//! the logic runs against a temp directory in tests.

use crate::update::StagedUpdate;
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Startups of the new binary allowed before it is rolled back: the update is
/// rolled back when `attempts` exceeds this.
pub const MAX_ATTEMPTS: u64 = 3;

/// How long a new binary may run without a successful heartbeat before it is
/// rolled back.
pub const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(10 * 60);

const STAGED_META: &str = "staged.json";
const PENDING: &str = "pending.json";
const REJECTED: &str = "rejected.json";

/// File operations used by the apply logic.
pub trait FileOps: Send + Sync {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    /// Replaces `path` with `data`, durably.
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
    /// Size and lowercase hex sha256 of the file.
    fn digest(&self, path: &Path) -> io::Result<(u64, String)>;
}

impl<T: FileOps + ?Sized> FileOps for std::sync::Arc<T> {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        (**self).rename(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        (**self).remove_file(path)
    }
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        (**self).read(path)
    }
    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        (**self).write(path, data)
    }
    fn exists(&self, path: &Path) -> bool {
        (**self).exists(path)
    }
    fn digest(&self, path: &Path) -> io::Result<(u64, String)> {
        (**self).digest(path)
    }
}

/// The real filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFs;

impl FileOps for RealFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let tmp = with_suffix(path, ".tmp");
        let result = (|| {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(data)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn digest(&self, path: &Path) -> io::Result<(u64, String)> {
        let mut file = std::fs::File::open(path)?;
        let mut context = Context::new(&SHA256);
        let mut buf = vec![0u8; 64 * 1024];
        let mut size = 0u64;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            context.update(&buf[..n]);
            size += n as u64;
        }
        let mut hex = String::with_capacity(64);
        for byte in context.finish().as_ref() {
            let _ = write!(hex, "{byte:02x}");
        }
        Ok((size, hex))
    }
}

/// Monotonic time since an arbitrary origin.
pub trait Clock: Send + Sync {
    fn now(&self) -> Duration;
}

/// [`Clock`] over [`Instant`], counting from its creation.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock(Instant);

impl SystemClock {
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StagedMeta {
    version: String,
    sha256: String,
    size: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    from: String,
    to: String,
    attempts: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Rejected {
    versions: Vec<String>,
}

/// Why an apply or rollback did not happen.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// Nothing was changed: the named version is not applicable.
    #[error("update not applied: {0}")]
    NotApplicable(String),
    /// A swap step failed; the original executable was restored when possible.
    #[error("{0}")]
    Swap(String),
}

/// What startup found about an unconfirmed update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupAction {
    /// No unconfirmed update for the running version.
    None,
    /// The new binary is running unconfirmed; this is start number `attempts`.
    Pending { attempts: u64 },
    /// Too many starts without confirmation; roll back before connecting.
    Rollback { attempts: u64 },
}

/// Path of the verified staged binary under the staging directory.
pub fn staged_file_path(dir: &Path) -> PathBuf {
    dir.join(crate::update::staged_file_name())
}

/// Records the metadata needed to re-verify `staged` before it is applied.
pub fn record_staged(fs: &dyn FileOps, dir: &Path, staged: &StagedUpdate) -> io::Result<()> {
    let meta = StagedMeta {
        version: staged.version.clone(),
        sha256: staged.sha256.clone(),
        size: staged.size,
    };
    fs.write(&dir.join(STAGED_META), &to_json(&meta)?)
}

/// Reports whether `version` was rolled back and must never be staged or applied.
pub fn is_rejected(dir: &Path, version: &str) -> bool {
    read_rejected(&RealFs, dir)
        .versions
        .iter()
        .any(|v| v == version)
}

fn read_rejected(fs: &dyn FileOps, dir: &Path) -> Rejected {
    let path = dir.join(REJECTED);
    match fs.read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!(path = %path.display(), %error, "unreadable rejected.json");
            Rejected::default()
        }),
        Err(_) => Rejected::default(),
    }
}

fn to_json<T: Serialize>(value: &T) -> io::Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(io::Error::other)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Applies a staged update, tracks its confirmation and rolls it back.
pub struct Applier<F: FileOps, C: Clock> {
    exe: PathBuf,
    dir: PathBuf,
    running_version: String,
    fs: F,
    clock: C,
    started: Duration,
    unconfirmed: AtomicBool,
    failed_swaps: Mutex<Vec<String>>,
}

impl<F: FileOps, C: Clock> Applier<F, C> {
    /// `exe` is the running executable, `dir` the agent-update directory. The
    /// confirmation timeout counts from this call.
    pub fn new(exe: PathBuf, dir: PathBuf, running_version: &str, fs: F, clock: C) -> Self {
        let started = clock.now();
        Self {
            exe,
            dir,
            running_version: running_version.to_string(),
            fs,
            clock,
            started,
            unconfirmed: AtomicBool::new(false),
            failed_swaps: Mutex::new(Vec::new()),
        }
    }

    fn previous(&self) -> PathBuf {
        with_suffix(&self.exe, ".previous")
    }

    fn failed(&self) -> PathBuf {
        with_suffix(&self.exe, ".failed")
    }

    fn remove_if_present(&self, path: &Path) -> io::Result<()> {
        match self.fs.remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Startup check (S28): when `pending.json` targets the running version,
    /// increments `attempts` before connecting.
    pub fn on_start(&self) -> StartupAction {
        let path = self.dir.join(PENDING);
        let Ok(bytes) = self.fs.read(&path) else {
            return StartupAction::None;
        };
        let mut pending: Pending = match serde_json::from_slice(&bytes) {
            Ok(pending) => pending,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "unreadable pending.json; ignoring");
                return StartupAction::None;
            }
        };
        if pending.to != self.running_version {
            return StartupAction::None;
        }
        pending.attempts += 1;
        self.unconfirmed.store(true, Ordering::SeqCst);
        match to_json(&pending).and_then(|json| self.fs.write(&path, &json)) {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not record the start attempt");
            }
        }
        if pending.attempts > MAX_ATTEMPTS {
            StartupAction::Rollback {
                attempts: pending.attempts,
            }
        } else {
            StartupAction::Pending {
                attempts: pending.attempts,
            }
        }
    }

    /// Confirms the running update on a successful heartbeat: removes
    /// `pending.json` and keeps `.previous`. A no-op when nothing is unconfirmed.
    pub fn confirm(&self) {
        if !self.unconfirmed.swap(false, Ordering::SeqCst) {
            return;
        }
        match self.remove_if_present(&self.dir.join(PENDING)) {
            Ok(()) => tracing::info!(
                version = %self.running_version,
                "agent update confirmed by a successful heartbeat"
            ),
            Err(error) => {
                self.unconfirmed.store(true, Ordering::SeqCst);
                tracing::warn!(%error, "could not remove pending.json; will retry");
            }
        }
    }

    /// True while the running update has not been confirmed.
    pub fn is_unconfirmed(&self) -> bool {
        self.unconfirmed.load(Ordering::SeqCst)
    }

    /// True when the update is still unconfirmed [`CONFIRMATION_TIMEOUT`] after start.
    pub fn timed_out(&self) -> bool {
        self.is_unconfirmed()
            && self.clock.now().saturating_sub(self.started) >= CONFIRMATION_TIMEOUT
    }

    /// Re-verifies that `named` is the staged version and that the staged file
    /// still matches its recorded size and sha256 (S26, S30).
    pub fn check_apply(&self, named: &str) -> Result<(), ApplyError> {
        let refuse = |reason: String| Err(ApplyError::NotApplicable(reason));
        if self
            .failed_swaps
            .lock()
            .is_ok_and(|failed| failed.iter().any(|v| v == named))
        {
            return refuse(format!("the swap to {named} failed earlier in this run"));
        }
        if is_rejected(&self.dir, named) {
            return refuse(format!("version {named} was rolled back and is rejected"));
        }
        let meta: StagedMeta = match self.fs.read(&self.dir.join(STAGED_META)) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(meta) => meta,
                Err(error) => return refuse(format!("unreadable {STAGED_META}: {error}")),
            },
            Err(_) => return refuse("no staged update".to_string()),
        };
        if meta.version != named {
            return refuse(format!(
                "named version {named} is not the staged version {}",
                meta.version
            ));
        }
        let staged = staged_file_path(&self.dir);
        let (size, sha256) = match self.fs.digest(&staged) {
            Ok(digest) => digest,
            Err(error) => return refuse(format!("reading {}: {error}", staged.display())),
        };
        if size != meta.size || sha256 != meta.sha256 {
            return refuse(format!(
                "staged file does not match its recorded size/sha256 (size {size}, sha256 {sha256})"
            ));
        }
        Ok(())
    }

    /// Swaps the staged binary in (S26). On `Ok` the caller must exit non-zero so
    /// service recovery restarts the new binary. A failed step restores the
    /// original executable and removes `pending.json` (S27).
    pub fn apply(&self, named: &str) -> Result<(), ApplyError> {
        self.check_apply(named)?;
        let staged = staged_file_path(&self.dir);
        let previous = self.previous();
        let pending_path = self.dir.join(PENDING);
        let step = |what: &str, result: io::Result<()>| {
            result.map_err(|e| format!("applying {named}: {what}: {e}"))
        };

        let swap = (|| {
            step(
                "clearing the old .previous",
                self.remove_if_present(&previous),
            )
            .map_err(|message| (message, false))?;
            step(
                "renaming the executable to .previous",
                self.fs.rename(&self.exe, &previous),
            )
            .map_err(|message| (message, false))?;
            if let Err(message) = step(
                "moving the staged file into place",
                self.fs.rename(&staged, &self.exe),
            ) {
                return Err((message, false));
            }
            let pending = Pending {
                from: self.running_version.clone(),
                to: named.to_string(),
                attempts: 0,
            };
            step(
                "writing pending.json",
                to_json(&pending).and_then(|json| self.fs.write(&pending_path, &json)),
            )
            .map_err(|message| (message, true))
        })();
        // Err((message, staged_moved)): the executable was renamed away; put it back.
        let (message, staged_moved) = match swap {
            Ok(()) => {
                let _ = self.remove_if_present(&self.dir.join(STAGED_META));
                return Ok(());
            }
            Err(failure) => failure,
        };
        let _ = (|| -> io::Result<()> {
            if staged_moved {
                self.fs.rename(&self.exe, &staged)?;
            }
            if !self.fs.exists(&self.exe) && self.fs.exists(&previous) {
                self.fs.rename(&previous, &self.exe)?;
            }
            Ok(())
        })()
        .map_err(|error| tracing::error!(%error, "could not restore the original executable"));
        let _ = self.remove_if_present(&pending_path);
        if let Ok(mut failed) = self.failed_swaps.lock() {
            failed.push(named.to_string());
        }
        Err(ApplyError::Swap(message))
    }

    /// Rolls the running (new) binary back to `.previous` (S29) and records its
    /// version as rejected. The caller must exit non-zero afterwards.
    pub fn rollback(&self) -> Result<(), ApplyError> {
        let swap_error =
            |what: &str, e: io::Error| ApplyError::Swap(format!("rollback: {what}: {e}"));
        let previous = self.previous();
        let failed = self.failed();
        if !self.fs.exists(&previous) {
            return Err(ApplyError::Swap(format!(
                "rollback: {} is missing",
                previous.display()
            )));
        }
        let mut rejected = read_rejected(&self.fs, &self.dir);
        if !rejected.versions.contains(&self.running_version) {
            rejected.versions.push(self.running_version.clone());
        }
        to_json(&rejected)
            .and_then(|json| self.fs.write(&self.dir.join(REJECTED), &json))
            .map_err(|e| swap_error("recording rejected.json", e))?;
        self.remove_if_present(&failed)
            .map_err(|e| swap_error("clearing the old .failed", e))?;
        self.fs
            .rename(&self.exe, &failed)
            .map_err(|e| swap_error("renaming the executable to .failed", e))?;
        if let Err(e) = self.fs.rename(&previous, &self.exe) {
            let _ = self.fs.rename(&failed, &self.exe);
            return Err(swap_error("restoring .previous", e));
        }
        self.unconfirmed.store(false, Ordering::SeqCst);
        if let Err(error) = self.remove_if_present(&self.dir.join(PENDING)) {
            tracing::warn!(%error, "could not remove pending.json after rollback");
        }
        Ok(())
    }
}
