//! Agent self-update client (S22-S24): ask controld what it serves and stage a
//! verified copy of a strictly newer binary.
//!
//! Staging is download-and-verify only. The info response must carry a valid
//! Ed25519 publisher signature from the pinned release key over version, size
//! and sha256 before any download starts. The streamed bytes go to a partial
//! file under the agent data directory, must match the exact size and sha256 of
//! the signed descriptor, and the staged bytes are re-verified before the
//! binary is executed for `--version`. The running executable, the configuration
//! and the disk buffer are never touched; applying a staged binary is a separate
//! step (see the `apply` module).

use crate::apply::{
    check_binary_version, is_rejected, record_rejected, record_staged, RealFs, RealVersionProbe,
    VersionFault, VersionProbe,
};
use crate::client::{open_channel, TlsConfig};
use crate::pb::audit_service_client::AuditServiceClient;
use crate::pb::{
    DownloadAgentUpdateRequest, DownloadAgentUpdateResponse, GetAgentUpdateInfoRequest,
    GetAgentUpdateInfoResponse,
};
use base64::Engine as _;
use chrono::DateTime;
use ring::digest::{Context, SHA256};
use ring::signature;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use tonic::metadata::MetadataValue;
use tonic::{Request, Streaming};

/// Cadence of the update check: once on startup, then at most once per hour.
pub const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Longest wait for the next streamed chunk before the download is abandoned.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Largest advertised update size accepted (256 MiB).
const MAX_UPDATE_SIZE: u64 = 256 * 1024 * 1024;

/// File under the staging directory holding the accepted next signing key.
const NEXT_KEY_FILE: &str = "next-key.json";

/// Pinned release Ed25519 public key (raw 32 bytes; same key as
/// control-plane/internal/update/update.go ReleasePublicKeyPEM).
const RELEASE_UPDATE_PUBLIC_KEY: [u8; 32] = [
    0x71, 0x26, 0xc9, 0xa8, 0x77, 0xf6, 0x5a, 0x2e, 0xae, 0xb5, 0x49, 0x60, 0x21, 0x08, 0xc7, 0xfd,
    0x3b, 0xc6, 0xa6, 0x78, 0xca, 0x53, 0x3a, 0x73, 0x05, 0x59, 0x22, 0xaa, 0x7b, 0x27, 0xb0, 0x58,
];

/// Identifier of the pinned release signing key.
const RELEASE_UPDATE_KEY_ID: &str = "sqlaudit-update-23ef580e";

fn canonical_update_payload(version: &str, size: u64, sha256: &str) -> String {
    format!("{version}\n{size}\n{sha256}")
}

fn signature_invalid(reason: impl Into<String>) -> UpdateError {
    UpdateError::SignatureInvalid {
        reason: reason.into(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredNextKey {
    key_id: String,
    public_key: String,
}

#[derive(Debug, Clone)]
struct TrustedNextKey {
    key_id: String,
    public_key: [u8; 32],
}

fn next_key_path(staging_dir: &Path) -> PathBuf {
    staging_dir.join(NEXT_KEY_FILE)
}

fn decode_next_key_public(public_key: &str) -> Option<[u8; 32]> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(public_key.trim())
        .ok()?;
    raw.try_into().ok()
}

fn parse_next_key(next: &crate::pb::NextKey) -> Option<TrustedNextKey> {
    let key_id = next.key_id.trim();
    if key_id.is_empty() {
        return None;
    }
    let public_key = decode_next_key_public(&next.public_key)?;
    Some(TrustedNextKey {
        key_id: key_id.to_string(),
        public_key,
    })
}

fn load_persisted_next_key(staging_dir: &Path) -> Option<TrustedNextKey> {
    let raw = std::fs::read(next_key_path(staging_dir)).ok()?;
    let stored: StoredNextKey = serde_json::from_slice(&raw).ok()?;
    let key_id = stored.key_id.trim();
    if key_id.is_empty() {
        return None;
    }
    Some(TrustedNextKey {
        key_id: key_id.to_string(),
        public_key: decode_next_key_public(&stored.public_key)?,
    })
}

fn persist_next_key(staging_dir: &Path, key: &TrustedNextKey) -> io::Result<()> {
    std::fs::create_dir_all(staging_dir)?;
    let stored = StoredNextKey {
        key_id: key.key_id.clone(),
        public_key: base64::engine::general_purpose::STANDARD.encode(key.public_key),
    };
    let raw = serde_json::to_vec(&stored).map_err(io::Error::other)?;
    let path = next_key_path(staging_dir);
    crate::safefs::write_atomic_with(&path, |file| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        use std::io::Write as _;
        file.write_all(&raw)
    })
}

#[allow(clippy::too_many_arguments)]
fn verify_signature_with_keys(
    version: &str,
    size: u64,
    sha256: &str,
    key_id: &str,
    signature: &[u8],
    pinned_key: &[u8; 32],
    pinned_key_id: &str,
    next_key: Option<&TrustedNextKey>,
) -> Result<(), UpdateError> {
    if key_id.trim().is_empty() || signature.is_empty() {
        return Err(signature_invalid("missing signature or key_id"));
    }
    let payload = canonical_update_payload(version, size, sha256);
    let mut matched = false;
    let mut last_error = None;
    if key_id == pinned_key_id {
        matched = true;
        match signature::UnparsedPublicKey::new(&signature::ED25519, pinned_key)
            .verify(payload.as_bytes(), signature)
        {
            Ok(()) => return Ok(()),
            Err(_) => last_error = Some("signature does not match version, size and sha256"),
        }
    }
    if let Some(next) = next_key {
        if key_id == next.key_id {
            matched = true;
            if signature::UnparsedPublicKey::new(&signature::ED25519, &next.public_key)
                .verify(payload.as_bytes(), signature)
                .is_ok()
            {
                return Ok(());
            }
            if last_error.is_none() {
                last_error = Some("signature does not match version, size and sha256");
            }
        }
    }
    if matched {
        return Err(signature_invalid(
            last_error.unwrap_or("signature does not match version, size and sha256"),
        ));
    }
    Err(signature_invalid(format!(
        "unknown key_id {key_id:?}, want {pinned_key_id:?}"
    )))
}

fn verify_update_descriptor(
    info: &GetAgentUpdateInfoResponse,
    public_key: &[u8; 32],
    expected_key_id: &str,
    next_key: Option<&TrustedNextKey>,
) -> Result<(), UpdateError> {
    verify_signature_with_keys(
        &info.version,
        info.size,
        &info.sha256,
        &info.key_id,
        &info.signature,
        public_key,
        expected_key_id,
        next_key,
    )
}

fn validate_expires(expires: &str, now_unix: i64) -> Result<(), UpdateError> {
    let trimmed = expires.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let expiry =
        DateTime::parse_from_rfc3339(trimmed).map_err(|error| UpdateError::InvalidExpires {
            value: trimmed.to_string(),
            reason: error.to_string(),
        })?;
    if now_unix >= expiry.timestamp() {
        return Err(UpdateError::Expired {
            expires: trimmed.to_string(),
        });
    }
    Ok(())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Directory of staged agent updates under the agent data directory.
pub fn staging_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("agent-update")
}

/// Name of the verified binary once staging succeeds.
pub(crate) fn staged_file_name() -> &'static str {
    if cfg!(windows) {
        "agent-bin.exe.staged"
    } else {
        "agent-bin.staged"
    }
}

/// Marks a downloaded binary executable (owner, group, others: rwxr-xr-x). No-op on Windows.
fn make_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// A verified agent binary ready to be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpdate {
    /// Full path of the staged file.
    pub path: PathBuf,
    /// Version the control plane reported for these bytes.
    pub version: String,
    /// Lowercase hex sha256 of the staged bytes.
    pub sha256: String,
    /// Length of the staged bytes.
    pub size: u64,
}

/// Update check and staging failures. Every one leaves the running installation
/// and the disk buffer untouched.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// Could not reach controld or load the TLS material.
    #[error(transparent)]
    Client(#[from] crate::ClientError),
    /// controld answered with an error status.
    #[error("update rpc failed: {0}")]
    Rpc(Box<tonic::Status>),
    /// Writing or renaming the staged file failed.
    #[error("staging {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: io::Error,
    },
    /// The stream ended before the announced size.
    #[error("update stream ended after {actual} of {expected} bytes")]
    Truncated { expected: u64, actual: u64 },
    /// The stream sent more bytes than the announced size.
    #[error("update size mismatch: info says {expected}, downloaded {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    /// No chunk arrived for too long; the stream is treated as failed.
    #[error("update stream stalled for {0:?} without data")]
    StreamTimeout(Duration),
    /// The streamed bytes do not hash to the announced digest.
    #[error("update sha256 mismatch: info says {expected}, downloaded {actual}")]
    ShaMismatch { expected: String, actual: String },
    /// The downloaded binary reports another version than the announced one (S42).
    #[error("update binary reports version {reported}, announced {announced}")]
    VersionMismatch { announced: String, reported: String },
    /// The downloaded binary did not answer `--version` (S42).
    #[error("update binary version (announced {announced}) could not be read: {reason}")]
    VersionUnavailable { announced: String, reason: String },
    /// The advertised download exceeds the fixed size cap.
    #[error("update size {size} exceeds maximum {max}")]
    SizeTooLarge { size: u64, max: u64 },
    /// The update descriptor or staged bytes do not carry a valid release
    /// signature from the pinned publisher key.
    #[error("update descriptor signature is invalid: {reason}")]
    SignatureInvalid { reason: String },
    /// The signed manifest expiry is in the past.
    #[error("update descriptor expired at {expires}")]
    Expired { expires: String },
    /// The signed manifest expiry could not be parsed as RFC3339.
    #[error("update descriptor has invalid expires {value:?}: {reason}")]
    InvalidExpires { value: String, reason: String },
    /// The descriptor next_key is malformed.
    #[error("update descriptor next_key is invalid: {reason}")]
    NextKeyInvalid { reason: String },
}

impl From<tonic::Status> for UpdateError {
    fn from(status: tonic::Status) -> Self {
        Self::Rpc(Box::new(status))
    }
}

/// Checks controld for an agent update and stages it when it is strictly newer.
///
/// One call is one check: it connects over the existing mTLS settings, asks
/// `GetAgentUpdateInfo` and only calls `DownloadAgentUpdate` when the served
/// version is strictly newer than [`Self::current_version`]. The returned update
/// is a complete file whose size and sha256 matched the info response.
#[derive(Clone)]
pub struct AgentUpdater {
    endpoint: String,
    tls: TlsConfig,
    current_version: String,
    staging_dir: PathBuf,
    interval: Duration,
    publisher_key: [u8; 32],
    publisher_key_id: String,
    probe: Arc<dyn VersionProbe>,
}

impl AgentUpdater {
    /// Builds an updater checking every [`UPDATE_CHECK_INTERVAL`].
    pub fn new(
        endpoint: impl Into<String>,
        tls: TlsConfig,
        current_version: impl Into<String>,
        staging_dir: PathBuf,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            tls,
            current_version: current_version.into(),
            staging_dir,
            interval: UPDATE_CHECK_INTERVAL,
            publisher_key: RELEASE_UPDATE_PUBLIC_KEY,
            publisher_key_id: RELEASE_UPDATE_KEY_ID.to_string(),
            probe: Arc::new(RealVersionProbe),
        }
    }

    /// Replaces the pinned publisher verification key (tests). Production uses
    /// the embedded release Ed25519 key.
    #[must_use]
    pub fn with_publisher_key(mut self, public_key: [u8; 32], key_id: impl Into<String>) -> Self {
        self.publisher_key = public_key;
        self.publisher_key_id = key_id.into();
        self
    }

    /// Replaces the probe that runs `--version` on the download (tests).
    #[must_use]
    pub fn with_version_probe(mut self, probe: Arc<dyn VersionProbe>) -> Self {
        self.probe = probe;
        self
    }

    /// Overrides the check cadence (short-lived probes and tests).
    #[must_use]
    pub fn with_check_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// Runs until `shutdown` turns true (or its sender is dropped): checks now,
    /// then waits one interval after every attempt, successful or not. A newly
    /// named operator target wakes the wait and stages it immediately, so an
    /// apply request never waits for the next hourly check.
    pub async fn run(
        &self,
        mut shutdown: watch::Receiver<bool>,
        mut targets: watch::Receiver<Option<String>>,
    ) {
        loop {
            if *shutdown.borrow() {
                return;
            }
            match self.check_and_stage().await {
                Ok(Some(staged)) => tracing::info!(
                    version = %staged.version,
                    size = staged.size,
                    path = %staged.path.display(),
                    "agent update staged; it will be applied by the operator trigger"
                ),
                Ok(None) => {}
                Err(error) => tracing::warn!(
                    error = %error,
                    "agent update check failed; will retry later"
                ),
            }
            if !self.wait_for_next_check(&mut shutdown, &mut targets).await {
                return;
            }
        }
    }

    /// Waits for the check interval, a newly named target, or shutdown.
    /// Returns false when the agent is shutting down.
    async fn wait_for_next_check(
        &self,
        shutdown: &mut watch::Receiver<bool>,
        targets: &mut watch::Receiver<Option<String>>,
    ) -> bool {
        let sleep = tokio::time::sleep(self.interval);
        tokio::pin!(sleep);
        let mut targets_open = true;
        loop {
            if targets_open {
                tokio::select! {
                    () = &mut sleep => return true,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return false;
                        }
                    }
                    changed = targets.changed() => {
                        if changed.is_err() {
                            // No more target updates; keep the interval only.
                            targets_open = false;
                        } else if targets.borrow().is_some() {
                            tracing::info!(
                                target = targets.borrow().as_deref().unwrap_or_default(),
                                "agent update target named; checking now"
                            );
                            return true;
                        }
                    }
                }
            } else {
                tokio::select! {
                    () = &mut sleep => return true,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return false;
                        }
                    }
                }
            }
        }
    }

    /// One check. Returns the staged update when a download happened, `None`
    /// when nothing newer is served.
    pub async fn check_and_stage(&self) -> Result<Option<StagedUpdate>, UpdateError> {
        let channel = open_channel(&self.endpoint, &self.tls).await?;
        let mut client = AuditServiceClient::new(channel);
        let info = client
            .get_agent_update_info(with_platform(GetAgentUpdateInfoRequest {}))
            .await?
            .into_inner();
        if !info.available || !strictly_newer(&info.version, &self.current_version) {
            tracing::debug!(
                served = %info.version,
                current = %self.current_version,
                available = info.available,
                "agent update check: nothing to stage"
            );
            return Ok(None);
        }
        let trusted_next_key = load_persisted_next_key(&self.staging_dir);
        verify_update_descriptor(
            &info,
            &self.publisher_key,
            &self.publisher_key_id,
            trusted_next_key.as_ref(),
        )?;
        if let Err(error) = validate_expires(&info.expires, now_unix()) {
            tracing::warn!(
                expires = %info.expires,
                %error,
                "agent update descriptor unavailable; not offering the update"
            );
            return Err(error);
        }
        if let Some(next) = info.next_key.as_ref() {
            let parsed = parse_next_key(next).ok_or_else(|| UpdateError::NextKeyInvalid {
                reason: "key_id or base64 32-byte public_key is invalid".to_string(),
            })?;
            persist_next_key(&self.staging_dir, &parsed).map_err(|source| UpdateError::Io {
                path: next_key_path(&self.staging_dir).display().to_string(),
                source,
            })?;
        }
        if info.size > MAX_UPDATE_SIZE {
            return Err(UpdateError::SizeTooLarge {
                size: info.size,
                max: MAX_UPDATE_SIZE,
            });
        }
        if is_rejected(&RealFs, &self.staging_dir, &info.version) {
            tracing::info!(
                version = %info.version,
                "agent update check: served version was rolled back earlier; not staging it"
            );
            return Ok(None);
        }
        let stream = client
            .download_agent_update(with_platform(DownloadAgentUpdateRequest {}))
            .await?
            .into_inner();
        self.stage(&info, stream, trusted_next_key.as_ref())
            .await
            .map(Some)
    }

    async fn stage(
        &self,
        info: &GetAgentUpdateInfoResponse,
        mut stream: Streaming<DownloadAgentUpdateResponse>,
        next_key: Option<&TrustedNextKey>,
    ) -> Result<StagedUpdate, UpdateError> {
        tokio::fs::create_dir_all(&self.staging_dir)
            .await
            .map_err(|source| UpdateError::Io {
                path: self.staging_dir.display().to_string(),
                source,
            })?;
        let staged = self.staging_dir.join(staged_file_name());
        let target = staged.clone();
        let (partial, file) =
            tokio::task::spawn_blocking(move || crate::safefs::create_temp_sibling(&target))
                .await
                .map_err(|error| UpdateError::Io {
                    path: staged.display().to_string(),
                    source: io::Error::other(error),
                })?
                .map_err(|source| UpdateError::Io {
                    path: staged.display().to_string(),
                    source,
                })?;
        let result = self
            .write_verified(
                info,
                &mut stream,
                &partial,
                &staged,
                tokio::fs::File::from_std(file),
                next_key,
            )
            .await;
        if result.is_err() {
            remove_partial(&partial).await;
        }
        result
    }

    async fn write_verified(
        &self,
        info: &GetAgentUpdateInfoResponse,
        stream: &mut Streaming<DownloadAgentUpdateResponse>,
        partial: &Path,
        staged: &Path,
        mut file: tokio::fs::File,
        next_key: Option<&TrustedNextKey>,
    ) -> Result<StagedUpdate, UpdateError> {
        let io_error = |path: &Path, source: io::Error| UpdateError::Io {
            path: path.display().to_string(),
            source,
        };
        let mut hasher = Context::new(&SHA256);
        let mut written: u64 = 0;
        loop {
            let next = tokio::time::timeout(STREAM_IDLE_TIMEOUT, stream.message()).await;
            let chunk = match next {
                Ok(Ok(Some(chunk))) => chunk,
                Ok(Ok(None)) => break,
                Ok(Err(status)) => return Err(UpdateError::Rpc(Box::new(status))),
                Err(_) => return Err(UpdateError::StreamTimeout(STREAM_IDLE_TIMEOUT)),
            };
            let data = chunk.data;
            written = written
                .checked_add(data.len() as u64)
                .ok_or(UpdateError::SizeMismatch {
                    expected: info.size,
                    actual: u64::MAX,
                })?;
            if written > info.size {
                return Err(UpdateError::SizeMismatch {
                    expected: info.size,
                    actual: written,
                });
            }
            hasher.update(&data);
            file.write_all(&data)
                .await
                .map_err(|source| io_error(partial, source))?;
        }
        file.sync_all()
            .await
            .map_err(|source| io_error(partial, source))?;
        drop(file);
        if written != info.size {
            return Err(UpdateError::Truncated {
                expected: info.size,
                actual: written,
            });
        }
        let actual = to_hex(hasher.finish().as_ref());
        if actual != info.sha256 {
            return Err(UpdateError::ShaMismatch {
                expected: info.sha256.clone(),
                actual,
            });
        }
        tokio::fs::rename(partial, staged)
            .await
            .map_err(|source| io_error(staged, source))?;
        let mut staged_file = match tokio::fs::File::open(staged).await {
            Ok(file) => file,
            Err(source) => {
                let _ = tokio::fs::remove_file(staged).await;
                return Err(io_error(staged, source));
            }
        };
        let mut staged_size: u64 = 0;
        let mut staged_hasher = Context::new(&SHA256);
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = match staged_file.read(&mut buffer).await {
                Ok(0) => break,
                Ok(read) => read,
                Err(source) => {
                    let _ = tokio::fs::remove_file(staged).await;
                    return Err(io_error(staged, source));
                }
            };
            staged_size = staged_size.saturating_add(read as u64);
            staged_hasher.update(&buffer[..read]);
        }
        drop(staged_file);
        let staged_sha = to_hex(staged_hasher.finish().as_ref());
        if staged_size != info.size {
            let _ = tokio::fs::remove_file(staged).await;
            return Err(UpdateError::SizeMismatch {
                expected: info.size,
                actual: staged_size,
            });
        }
        if staged_sha != info.sha256 {
            let _ = tokio::fs::remove_file(staged).await;
            return Err(UpdateError::ShaMismatch {
                expected: info.sha256.clone(),
                actual: staged_sha,
            });
        }
        if let Err(error) = verify_signature_with_keys(
            &info.version,
            staged_size,
            &staged_sha,
            &info.key_id,
            &info.signature,
            &self.publisher_key,
            &self.publisher_key_id,
            next_key,
        ) {
            let _ = tokio::fs::remove_file(staged).await;
            return Err(error);
        }
        // Created 0644 by the download; the probe and, after the swap, the service run it.
        make_executable(staged).map_err(|source| io_error(staged, source))?;
        self.verify_version(staged, &info.version).await?;
        let update = StagedUpdate {
            path: staged.to_path_buf(),
            version: info.version.clone(),
            sha256: actual,
            size: written,
        };
        // The metadata lets the apply step re-verify the file; without it the
        // staged file is useless, so a failure removes it too.
        if let Err(source) = record_staged(&RealFs, &self.staging_dir, &update) {
            let _ = tokio::fs::remove_file(staged).await;
            return Err(io_error(&self.staging_dir, source));
        }
        Ok(update)
    }

    /// Runs the downloaded binary with `--version` (S42). A mismatch or probe
    /// failure removes the file, rejects the announced version and errors.
    async fn verify_version(&self, staged: &Path, announced: &str) -> Result<(), UpdateError> {
        let probe = self.probe.clone();
        let path = staged.to_path_buf();
        let wanted = announced.to_string();
        let checked =
            tokio::task::spawn_blocking(move || check_binary_version(&*probe, &path, &wanted))
                .await
                .unwrap_or_else(|error| {
                    Err(VersionFault::Unavailable {
                        reason: error.to_string(),
                    })
                });
        let Err(fault) = checked else {
            return Ok(());
        };
        let _ = tokio::fs::remove_file(staged).await;
        if let Err(error) = record_rejected(&RealFs, &self.staging_dir, announced) {
            tracing::warn!(%error, "could not record the rejected version");
        }
        let error = match fault {
            VersionFault::Mismatch { reported } => UpdateError::VersionMismatch {
                announced: announced.to_string(),
                reported,
            },
            VersionFault::Unavailable { reason } => UpdateError::VersionUnavailable {
                announced: announced.to_string(),
                reason,
            },
        };
        tracing::error!(%error, "downloaded agent update rejected and removed");
        Err(error)
    }
}

/// The agent's own platform in Go `GOOS`/`GOARCH` spelling, the names the
/// control plane's per-platform agent-binary-dir layout uses.
fn platform() -> (&'static str, &'static str) {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    (os, arch)
}

/// Wraps an update RPC request with `x-agent-os` and `x-agent-arch` so controld
/// serves the binary for this agent's platform. A control plane that predates
/// the headers ignores them and serves its single binary as before.
fn with_platform<T>(message: T) -> Request<T> {
    let mut request = Request::new(message);
    let (os, arch) = platform();
    if let (Ok(os), Ok(arch)) = (MetadataValue::try_from(os), MetadataValue::try_from(arch)) {
        request.metadata_mut().insert("x-agent-os", os);
        request.metadata_mut().insert("x-agent-arch", arch);
    }
    request
}

async fn remove_partial(path: &Path) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            path = %path.display(),
            %error,
            "could not remove partial agent update"
        ),
    }
}

/// Reports whether `latest` is strictly newer than `current` under the same
/// semantic-version rules as the control plane's `version.StrictlyNewer`:
/// a leading `v` is accepted, build metadata is ignored, prereleases sort below
/// their release, and `dev`, empty or unparsable versions are never newer.
pub fn strictly_newer(latest: &str, current: &str) -> bool {
    let (Some(latest), Some(current)) = (parse_semver(latest), parse_semver(current)) else {
        return false;
    };
    latest.compare(&current) == std::cmp::Ordering::Greater
}

#[derive(Debug, PartialEq, Eq)]
struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

impl Semver {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

fn parse_semver(version: &str) -> Option<Semver> {
    let mut version = version.trim();
    if version.len() > 1 && version.starts_with('v') {
        version = &version[1..];
    }
    if version.is_empty() {
        return None;
    }
    if let Some(i) = version.find('+') {
        if !valid_identifiers(&version[i + 1..], false) {
            return None;
        }
        version = &version[..i];
    }
    let mut prerelease = Vec::new();
    if let Some(i) = version.find('-') {
        let pre = &version[i + 1..];
        if !valid_identifiers(pre, true) {
            return None;
        }
        prerelease = pre.split('.').map(str::to_string).collect();
        version = &version[..i];
    }
    let mut parts = version.split('.');
    let major = parse_number(parts.next()?)?;
    let minor = parse_number(parts.next()?)?;
    let patch = parse_number(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(Semver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty() || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Validates a dot-separated prerelease or build string. Prerelease numeric
/// identifiers must not have leading zeroes.
fn valid_identifiers(text: &str, reject_leading_zeroes: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !(reject_leading_zeroes
                && identifier.len() > 1
                && identifier.starts_with('0')
                && identifier.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn compare_prerelease(a: &[String], b: &[String]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (ai, bi) in a.iter().zip(b) {
        let a_num = is_numeric(ai);
        let b_num = is_numeric(bi);
        let order = match (a_num, b_num) {
            (true, true) => compare_numeric(ai, bi),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => ai.cmp(bi),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

fn is_numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn compare_numeric(a: &str, b: &str) -> std::cmp::Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// Apply attempts allowed for one named target before it is abandoned.
pub const APPLY_MAX_ATTEMPTS: u32 = 8;
/// First retry delay after a refused apply request; doubles per attempt.
pub const APPLY_RETRY_INITIAL: Duration = Duration::from_secs(30);
/// Retry delay cap.
pub const APPLY_RETRY_MAX: Duration = Duration::from_secs(5 * 60);

/// Bounded retry state for the operator's apply request when the named
/// version is not staged yet. Pure: callers pass monotonic time.
#[derive(Debug, Default)]
pub struct ApplyRequest {
    target: Option<String>,
    attempts: u32,
    next_at: Duration,
    abandoned: bool,
    /// A staged match re-arms the budget once, not on every heartbeat.
    credited_staged: Option<String>,
}

/// What the heartbeat observer should do for the named version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyStep {
    /// Try to apply now.
    Attempt,
    /// Keep the request and try again after `retry_in`.
    Wait { retry_in: Duration },
    /// The bounded attempts are exhausted for this target.
    GaveUp,
}

/// Result of a failed apply attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Another attempt is scheduled after `retry_in`.
    Retry { attempts: u32, retry_in: Duration },
    /// No more attempts for this target.
    GaveUp { attempts: u32 },
}

impl ApplyRequest {
    pub fn new() -> Self {
        Self::default()
    }

    /// The heartbeat named `version`; `staged` is the version on disk, if any.
    pub fn named(&mut self, version: &str, now: Duration, staged: Option<&str>) -> ApplyStep {
        if self.target.as_deref() != Some(version) {
            self.target = Some(version.to_string());
            self.attempts = 0;
            self.next_at = now;
            self.abandoned = false;
            self.credited_staged = None;
        }
        if staged == Some(version) && self.credited_staged.as_deref() != Some(version) {
            self.credited_staged = Some(version.to_string());
            self.attempts = 0;
            self.next_at = now;
            self.abandoned = false;
        }
        if self.abandoned {
            return ApplyStep::GaveUp;
        }
        if now >= self.next_at {
            ApplyStep::Attempt
        } else {
            ApplyStep::Wait {
                retry_in: self.next_at - now,
            }
        }
    }

    /// The last attempt failed; schedules the next one or gives up.
    pub fn failed(&mut self, now: Duration) -> ApplyOutcome {
        self.attempts = self.attempts.saturating_add(1);
        if self.attempts >= APPLY_MAX_ATTEMPTS {
            self.abandoned = true;
            return ApplyOutcome::GaveUp {
                attempts: self.attempts,
            };
        }
        let retry_in = retry_delay(self.attempts);
        self.next_at = now + retry_in;
        ApplyOutcome::Retry {
            attempts: self.attempts,
            retry_in,
        }
    }

    /// The apply was accepted; forgets the request.
    pub fn succeeded(&mut self) {
        self.target = None;
        self.attempts = 0;
        self.next_at = Duration::ZERO;
        self.abandoned = false;
        self.credited_staged = None;
    }
}

/// Exponential backoff after `attempts` failed applies, capped.
fn retry_delay(attempts: u32) -> Duration {
    let factor = 1u32 << attempts.saturating_sub(1).min(8);
    (APPLY_RETRY_INITIAL * factor).min(APPLY_RETRY_MAX)
}

/// Lowercase hex encoding of `bytes`, the form `GetAgentUpdateInfo` reports `sha256` in.
fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{strictly_newer, ApplyOutcome, ApplyRequest, ApplyStep, APPLY_MAX_ATTEMPTS};
    use std::time::Duration;

    /// A downloaded binary is created 0644: without the exec bit the `--version` probe
    /// fails and, under systemd, the swapped binary would never start (L3b).
    #[cfg(unix)]
    #[test]
    fn a_staged_binary_becomes_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent-bin.staged");
        std::fs::write(&file, b"bin").unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o644
        );
        super::make_executable(&file).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    #[test]
    fn an_apply_request_before_staging_waits_then_rearms_when_staged() {
        let mut request = ApplyRequest::new();
        let start = Duration::ZERO;
        assert_eq!(request.named("0.2.0", start, None), ApplyStep::Attempt);
        assert_eq!(
            request.failed(start),
            ApplyOutcome::Retry {
                attempts: 1,
                retry_in: Duration::from_secs(30)
            }
        );
        assert_eq!(
            request.named("0.2.0", Duration::from_secs(10), None),
            ApplyStep::Wait {
                retry_in: Duration::from_secs(20)
            }
        );
        // The updater staged the exact target: retry now, before the backoff.
        assert_eq!(
            request.named("0.2.0", Duration::from_secs(10), Some("0.2.0")),
            ApplyStep::Attempt
        );
    }

    #[test]
    fn a_newer_target_supersedes_and_resets_the_retry_budget() {
        let mut request = ApplyRequest::new();
        let start = Duration::ZERO;
        assert_eq!(request.named("0.2.0", start, None), ApplyStep::Attempt);
        request.failed(start);
        assert_eq!(
            request.named("0.3.0", start + Duration::from_secs(1), None),
            ApplyStep::Attempt
        );
    }

    #[test]
    fn retries_are_bounded_and_staging_rearms_only_once() {
        let mut request = ApplyRequest::new();
        let mut now = Duration::ZERO;
        assert_eq!(request.named("0.2.0", now, None), ApplyStep::Attempt);
        let mut last_retry = 0;
        loop {
            match request.failed(now) {
                ApplyOutcome::Retry { attempts, retry_in } => {
                    last_retry = attempts;
                    now += retry_in;
                    assert_eq!(request.named("0.2.0", now, None), ApplyStep::Attempt);
                }
                ApplyOutcome::GaveUp { attempts } => {
                    assert_eq!(attempts, APPLY_MAX_ATTEMPTS);
                    break;
                }
            }
        }
        assert_eq!(last_retry, APPLY_MAX_ATTEMPTS - 1);
        // A target that was abandoned stays abandoned without new staging.
        assert_eq!(request.named("0.2.0", now, None), ApplyStep::GaveUp);
        // Staging the exact target re-arms it exactly once.
        assert_eq!(
            request.named("0.2.0", now, Some("0.2.0")),
            ApplyStep::Attempt
        );
        assert_eq!(
            request.named("0.2.0", now, Some("0.2.0")),
            ApplyStep::Attempt
        );
    }

    #[test]
    fn staging_another_version_does_not_rearm() {
        let mut request = ApplyRequest::new();
        assert_eq!(
            request.named("0.2.0", Duration::ZERO, None),
            ApplyStep::Attempt
        );
        request.failed(Duration::ZERO);
        assert!(matches!(
            request.named("0.2.0", Duration::from_secs(1), Some("0.1.9")),
            ApplyStep::Wait { .. }
        ));
    }

    #[test]
    fn strictly_newer_matches_the_control_plane_rules() {
        let cases = [
            ("0.1.6", "0.1.6", false),
            ("0.1.5", "0.1.6", false),
            ("0.1.7", "0.1.6", true),
            ("0.2.0", "0.1.9", true),
            ("1.0.0", "0.99.99", true),
            ("v0.1.7", "0.1.6", true),
            ("0.1.7", "v0.1.6", true),
            ("v0.1.7", "v0.1.6", true),
            ("V0.1.7", "0.1.6", false),
            (" v0.1.7 ", " 0.1.6 ", true),
            ("0.10.0", "0.9.0", true),
            ("1.0.0-rc.1", "1.0.0", false),
            ("1.0.0", "1.0.0-rc.1", true),
            ("1.0.0-rc.2", "1.0.0-rc.10", false),
            ("1.0.0-1", "1.0.0-alpha", false),
            ("1.0.0+build.2", "1.0.0+build.1", false),
            ("dev", "0.1.6", false),
            ("0.1.6", "dev", false),
            ("dev", "dev", false),
            ("", "0.1.6", false),
            ("0.1.6", "", false),
            ("latest", "0.1.6", false),
            ("0.1.6", "next", false),
            ("1.2", "1.0.0", false),
            ("1.2.3.4", "1.0.0", false),
            ("01.2.3", "1.0.0", false),
            ("1.0.0-", "1.0.0", false),
        ];
        for (latest, current, want) in cases {
            assert_eq!(
                strictly_newer(latest, current),
                want,
                "strictly_newer({latest:?}, {current:?})"
            );
        }
    }
}
