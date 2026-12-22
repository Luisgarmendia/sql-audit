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
use std::sync::{Arc, Mutex};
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
    /// Copies `from` to `to`, replacing `to`, durably.
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()>;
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
    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        (**self).copy(from, to)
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

    fn copy(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::copy(from, to)?;
        std::fs::OpenOptions::new().write(true).open(to)?.sync_all()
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

/// Longest wait for a binary to answer `--version`.
pub const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Asks a binary which version it is (S42). Injectable so tests never execute a
/// real executable.
pub trait VersionProbe: Send + Sync {
    /// The version `path` reports for `--version`, trimmed. An error covers a
    /// failed start, a non-zero exit and a timeout.
    fn version(&self, path: &Path) -> io::Result<String>;
}

/// Runs the binary with `--version`, bounded by [`VERSION_PROBE_TIMEOUT`].
#[derive(Debug, Clone, Copy, Default)]
pub struct RealVersionProbe;

impl VersionProbe for RealVersionProbe {
    fn version(&self, path: &Path) -> io::Result<String> {
        let mut child = std::process::Command::new(path)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(stdout) = stdout {
                let _ = stdout.take(4096).read_to_string(&mut text);
            }
            text
        });
        let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("--version did not answer within {VERSION_PROBE_TIMEOUT:?}"),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let text = reader.join().unwrap_or_default();
        if !status.success() {
            return Err(io::Error::other(format!("--version exited with {status}")));
        }
        Ok(text.trim().to_string())
    }
}

/// Why a binary is not the announced version.
pub(crate) enum VersionFault {
    Mismatch { reported: String },
    Unavailable { reason: String },
}

/// Succeeds only when `path` reports exactly `announced`.
pub(crate) fn check_binary_version(
    probe: &dyn VersionProbe,
    path: &Path,
    announced: &str,
) -> Result<(), VersionFault> {
    match probe.version(path) {
        Ok(reported) if reported == announced => Ok(()),
        Ok(reported) => Err(VersionFault::Mismatch { reported }),
        Err(error) => Err(VersionFault::Unavailable {
            reason: error.to_string(),
        }),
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
pub fn is_rejected(fs: &dyn FileOps, dir: &Path, version: &str) -> bool {
    read_rejected(fs, dir).versions.iter().any(|v| v == version)
}

/// Records `version` in `rejected.json` (once).
pub fn record_rejected(fs: &dyn FileOps, dir: &Path, version: &str) -> io::Result<()> {
    let mut rejected = read_rejected(fs, dir);
    if !rejected.versions.iter().any(|v| v == version) {
        rejected.versions.push(version.to_string());
    }
    fs.write(&dir.join(REJECTED), &to_json(&rejected)?)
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
    probe: Arc<dyn VersionProbe>,
    started: Duration,
    unconfirmed: AtomicBool,
    /// Set once confirmed; `pending.json` is removed on the next heartbeat that
    /// can, so a failed removal never re-arms the rollback timeout.
    pending_to_remove: AtomicBool,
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
            probe: Arc::new(RealVersionProbe),
            started,
            unconfirmed: AtomicBool::new(false),
            pending_to_remove: AtomicBool::new(false),
            failed_swaps: Mutex::new(Vec::new()),
        }
    }

    /// Replaces the probe that runs `--version` (tests).
    #[must_use]
    pub fn with_version_probe(mut self, probe: Arc<dyn VersionProbe>) -> Self {
        self.probe = probe;
        self
    }

    fn previous(&self) -> PathBuf {
        with_suffix(&self.exe, ".previous")
    }

    fn failed(&self) -> PathBuf {
        with_suffix(&self.exe, ".failed")
    }

    /// The old executable while an apply is in flight.
    fn replaced(&self) -> PathBuf {
        with_suffix(&self.exe, ".replaced")
    }

    /// Temp names of the copies made before a swap or rollback.
    fn leftovers(&self) -> [PathBuf; 3] {
        [
            self.replaced(),
            with_suffix(&self.exe, ".previous.tmp"),
            with_suffix(&self.exe, ".restore.tmp"),
        ]
    }

    /// One line per file with its presence, for the log and error messages.
    fn file_state(&self) -> String {
        [
            ("exe", self.exe.clone()),
            ("replaced", self.replaced()),
            ("previous", self.previous()),
            ("failed", self.failed()),
            ("staged", staged_file_path(&self.dir)),
        ]
        .iter()
        .map(|(name, path)| {
            let state = if self.fs.exists(path) {
                "present"
            } else {
                "missing"
            };
            format!("{name} {} {state}", path.display())
        })
        .collect::<Vec<_>>()
        .join(", ")
    }

    /// Tries each restore step in order, regardless of earlier failures, until
    /// one puts a runnable binary at `exe`. `Ok` names the step that worked;
    /// `Err` carries every failure and the remaining file state.
    fn restore_exe(&self, steps: &[(&str, &dyn Fn() -> io::Result<()>)]) -> Result<String, String> {
        let mut failures = Vec::new();
        for (name, step) in steps {
            match step() {
                Ok(()) => return Ok((*name).to_string()),
                Err(error) => failures.push(format!("{name}: {error}")),
            }
        }
        let message = format!(
            "{} could not be restored ({}); file state: {}",
            self.exe.display(),
            failures.join("; "),
            self.file_state()
        );
        tracing::error!("{message}");
        Err(message)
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
        // Copies left by an earlier swap are no longer needed.
        for path in self.leftovers() {
            let _ = self.remove_if_present(&path);
        }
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
        if pending.from == self.running_version && pending.to != self.running_version {
            // The swap put back a binary of the old version (S43): never loop on it.
            tracing::error!(
                from = %pending.from,
                to = %pending.to,
                running = %self.running_version,
                "pending update targets another version than the running binary; rejecting it"
            );
            if let Err(error) = record_rejected(&self.fs, &self.dir, &pending.to) {
                tracing::warn!(%error, "could not record the rejected version");
            }
            if let Err(error) = self.remove_if_present(&path) {
                tracing::warn!(path = %path.display(), %error, "could not remove pending.json");
            }
            return StartupAction::None;
        }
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

    /// Confirms the running update on a successful heartbeat (sticky for this
    /// process) and removes `pending.json`, retrying on later heartbeats if the
    /// removal fails. `.previous` is kept.
    pub fn confirm(&self) {
        if self.unconfirmed.swap(false, Ordering::SeqCst) {
            self.pending_to_remove.store(true, Ordering::SeqCst);
        }
        if !self.pending_to_remove.load(Ordering::SeqCst) {
            return;
        }
        match self.remove_if_present(&self.dir.join(PENDING)) {
            Ok(()) => {
                self.pending_to_remove.store(false, Ordering::SeqCst);
                tracing::info!(
                    version = %self.running_version,
                    "agent update confirmed by a successful heartbeat"
                );
            }
            Err(error) => tracing::warn!(%error, "could not remove pending.json; will retry"),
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

    /// Version recorded for the staged file, if any. An apply request for this
    /// version is retried as soon as it appears, without waiting for the backoff.
    pub fn staged_version(&self) -> Option<String> {
        let bytes = self.fs.read(&self.dir.join(STAGED_META)).ok()?;
        serde_json::from_slice::<StagedMeta>(&bytes)
            .ok()
            .map(|meta| meta.version)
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
        if is_rejected(&self.fs, &self.dir, named) {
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
        if let Err(fault) = check_binary_version(&*self.probe, &staged, named) {
            let detail = match &fault {
                VersionFault::Mismatch { reported } => {
                    format!("the staged binary reports version {reported}, announced {named}")
                }
                VersionFault::Unavailable { reason } => format!(
                    "the staged binary's version (announced {named}) could not be read: {reason}"
                ),
            };
            tracing::error!(announced = %named, "{detail}; rejecting it");
            if let Err(error) = record_rejected(&self.fs, &self.dir, named) {
                tracing::warn!(%error, "could not record the rejected version");
            }
            let _ = self.remove_if_present(&staged);
            let _ = self.remove_if_present(&self.dir.join(STAGED_META));
            return refuse(detail);
        }
        Ok(())
    }

    fn swap_failed(&self, named: &str, message: String) -> ApplyError {
        if let Ok(mut failed) = self.failed_swaps.lock() {
            failed.push(named.to_string());
        }
        ApplyError::Swap(message)
    }

    /// Swaps the staged binary in (S26). On `Ok` the caller must exit non-zero so
    /// service recovery restarts the new binary.
    ///
    /// Order: (1) a verified copy of the running exe becomes `.previous` through
    /// a temp name, so a valid rollback target exists before and after; (2)
    /// `pending.json` is written, so a new binary is never untracked; (3) the exe
    /// is renamed to `.replaced` and the staged file renamed into place, the only
    /// window without an `agent-bin.exe`. A failed step restores the original
    /// (rename back, copy from `.replaced`, copy from `.previous`, each tried
    /// even if the earlier ones failed) and removes `pending.json` only after the
    /// original is back (S27).
    pub fn apply(&self, named: &str) -> Result<(), ApplyError> {
        self.check_apply(named)?;
        let staged = staged_file_path(&self.dir);
        let previous = self.previous();
        let [replaced, previous_tmp, _] = self.leftovers();
        let pending_path = self.dir.join(PENDING);
        let fail = |what: &str, error: &dyn std::fmt::Display| {
            self.swap_failed(named, format!("applying {named}: {what}: {error}"))
        };

        let prepared = (|| -> io::Result<()> {
            self.fs.copy(&self.exe, &previous_tmp)?;
            if self.fs.digest(&self.exe)? != self.fs.digest(&previous_tmp)? {
                return Err(io::Error::other("the copy does not match the executable"));
            }
            self.fs.rename(&previous_tmp, &previous)
        })();
        if let Err(error) = prepared {
            let _ = self.remove_if_present(&previous_tmp);
            return Err(fail("preparing .previous", &error));
        }

        let pending = Pending {
            from: self.running_version.clone(),
            to: named.to_string(),
            attempts: 0,
        };
        if let Err(error) = to_json(&pending).and_then(|json| self.fs.write(&pending_path, &json)) {
            let _ = self.remove_if_present(&pending_path);
            return Err(fail("writing pending.json", &error));
        }

        if let Err(error) = self.fs.rename(&self.exe, &replaced) {
            // The executable was not moved: nothing to restore.
            let _ = self.remove_if_present(&pending_path);
            return Err(fail("renaming the executable to .replaced", &error));
        }
        if let Err(error) = self.fs.rename(&staged, &self.exe) {
            let restored = self.restore_exe(&[
                ("rename .replaced back", &|| {
                    self.fs.rename(&replaced, &self.exe)
                }),
                ("copy .replaced", &|| self.fs.copy(&replaced, &self.exe)),
                ("copy .previous", &|| self.fs.copy(&previous, &self.exe)),
            ]);
            return match restored {
                Ok(step) => {
                    tracing::warn!(%step, "swap failed; original executable restored");
                    let _ = self.remove_if_present(&pending_path);
                    Err(fail("moving the staged file into place", &error))
                }
                // Tracking stays: the file state is unknown.
                Err(state) => Err(fail(
                    "moving the staged file into place",
                    &format!("{error}; {state}"),
                )),
            };
        }
        let _ = self.remove_if_present(&self.dir.join(STAGED_META));
        // The old image is locked while it runs on Windows; startup removes it.
        let _ = self.remove_if_present(&replaced);
        Ok(())
    }

    /// Rolls the running (new) binary back to `.previous` (S29) and records its
    /// version as rejected. The caller must exit non-zero afterwards.
    ///
    /// The restored binary is first copied to a temp name, so the window without
    /// an `agent-bin.exe` is one same-directory rename pair; every fallback is
    /// tried if the second rename fails, ending with the failed binary itself
    /// so a runnable exe remains. `.previous` is kept.
    pub fn rollback(&self) -> Result<(), ApplyError> {
        let swap_error = |what: &str, e: &dyn std::fmt::Display| {
            ApplyError::Swap(format!("rollback: {what}: {e}"))
        };
        let previous = self.previous();
        let failed = self.failed();
        let restore_tmp = with_suffix(&self.exe, ".restore.tmp");
        if !self.fs.exists(&previous) {
            return Err(ApplyError::Swap(format!(
                "rollback: {} is missing",
                previous.display()
            )));
        }
        record_rejected(&self.fs, &self.dir, &self.running_version)
            .map_err(|e| swap_error("recording rejected.json", &e))?;

        // Prefer a copy; if it cannot be made, move `.previous` itself.
        let source = match self.fs.copy(&previous, &restore_tmp) {
            Ok(()) => restore_tmp.clone(),
            Err(error) => {
                tracing::warn!(%error, "could not stage a copy of .previous; moving it instead");
                let _ = self.remove_if_present(&restore_tmp);
                previous.clone()
            }
        };
        if let Err(error) = self.fs.rename(&self.exe, &failed) {
            let _ = self.remove_if_present(&restore_tmp);
            return Err(swap_error("renaming the executable to .failed", &error));
        }
        if let Err(error) = self.fs.rename(&source, &self.exe) {
            let restored = self.restore_exe(&[
                ("copy .previous", &|| self.fs.copy(&previous, &self.exe)),
                ("rename .failed back", &|| {
                    self.fs.rename(&failed, &self.exe)
                }),
                ("copy .failed", &|| self.fs.copy(&failed, &self.exe)),
            ]);
            let _ = self.remove_if_present(&restore_tmp);
            return match restored {
                Ok(step) if step == "copy .previous" => self.finish_rollback(),
                Ok(step) => Err(swap_error(
                    "restoring .previous",
                    &format!("{error}; kept the failed binary instead ({step})"),
                )),
                Err(state) => Err(swap_error(
                    "restoring .previous",
                    &format!("{error}; {state}"),
                )),
            };
        }
        self.finish_rollback()
    }

    fn finish_rollback(&self) -> Result<(), ApplyError> {
        self.unconfirmed.store(false, Ordering::SeqCst);
        if let Err(error) = self.remove_if_present(&self.dir.join(PENDING)) {
            tracing::warn!(%error, "could not remove pending.json after rollback");
        }
        Ok(())
    }
}
