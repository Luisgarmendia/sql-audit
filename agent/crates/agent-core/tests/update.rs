//! Agent update client against an in-process mTLS control plane (S22-S24).

mod common;

use agent_core::pb::audit_service_server::{AuditService, AuditServiceServer};
use agent_core::pb::{
    AuditConfig, AuditEvent, BaselineBatch, BaselineSummary, DownloadAgentUpdateRequest,
    DownloadAgentUpdateResponse, FetchConfigRequest, GetAgentUpdateInfoRequest,
    GetAgentUpdateInfoResponse, HeartbeatRequest, HeartbeatResponse, InventoryBatch,
    RenewCertificateRequest, RenewCertificateResponse, ReportInventorySummary, ReportLogsBatch,
    ReportLogsSummary, ReportSummary,
};
use agent_core::{AgentUpdater, TlsConfig, UpdateError, VersionProbe};
use base64::Engine;
use common::Pki;
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tonic::{Request, Response, Status, Streaming};

/// The binary the test control plane serves: 0..=255 four times.
const BINARY_LEN: usize = 1024;
const BINARY_SHA256: &str = "785b0751fc2c53dc14a4ce3d800e69ef9ce1009eb327ccf458afe09c242c26c9";

fn binary() -> Vec<u8> {
    (0u8..=255).cycle().take(BINARY_LEN).collect()
}

#[derive(Clone)]
struct Served {
    info: GetAgentUpdateInfoResponse,
    binary: Vec<u8>,
    /// Bytes per streamed chunk.
    chunk: usize,
    /// Serve only this many bytes, ending the stream early.
    truncate: Option<usize>,
    info_error: Option<tonic::Code>,
}

const TEST_KEY_ID: &str = "test-update-key";
const TEST_KEY_SEED: [u8; 32] = [7u8; 32];
const OTHER_KEY_SEED: [u8; 32] = [9u8; 32];
const NEXT_KEY_ID: &str = "next-update-key";
const NEXT_KEY_SEED: [u8; 32] = [11u8; 32];
const FUTURE_EXPIRES: &str = "2099-01-01T00:00:00Z";
const PAST_EXPIRES: &str = "2000-01-01T00:00:00Z";

fn encode_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn next_key_pb(seed: &[u8; 32]) -> agent_core::pb::NextKey {
    agent_core::pb::NextKey {
        key_id: NEXT_KEY_ID.into(),
        public_key: encode_base64(&key_public(seed)),
    }
}

fn sign_descriptor(
    seed: &[u8; 32],
    _key_id: &str,
    version: &str,
    size: u64,
    sha256: &str,
) -> Vec<u8> {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).unwrap();
    let payload = format!("{version}\n{size}\n{sha256}");
    pair.sign(payload.as_bytes()).as_ref().to_vec()
}

fn key_public(seed: &[u8; 32]) -> [u8; 32] {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).unwrap();
    pair.public_key().as_ref().try_into().unwrap()
}

impl Served {
    fn new(version: &str) -> Self {
        let mut served = Self {
            info: GetAgentUpdateInfoResponse {
                available: true,
                version: version.into(),
                sha256: BINARY_SHA256.into(),
                size: BINARY_LEN as u64,
                signature: Vec::new(),
                key_id: String::new(),
                expires: FUTURE_EXPIRES.into(),
                next_key: None,
            },
            binary: binary(),
            chunk: 100,
            truncate: None,
            info_error: None,
        };
        served.resign();
        served
    }

    /// Re-signs the current descriptor fields with the test release key.
    fn resign(&mut self) {
        self.info.signature = sign_descriptor(
            &TEST_KEY_SEED,
            TEST_KEY_ID,
            &self.info.version,
            self.info.size,
            &self.info.sha256,
        );
        self.info.key_id = TEST_KEY_ID.into();
    }

    fn clear_signature(&mut self) {
        self.info.signature.clear();
        self.info.key_id.clear();
    }
}

struct State {
    served: Mutex<Served>,
    info_calls: AtomicUsize,
    download_calls: AtomicUsize,
    /// (x-agent-os, x-agent-arch) metadata of every update RPC, in call order.
    platforms: Mutex<Vec<(Option<String>, Option<String>)>>,
}

impl State {
    fn record_platform(&self, metadata: &tonic::metadata::MetadataMap) {
        let get = |key: &str| {
            metadata
                .get(key)
                .map(|value| value.to_str().unwrap().to_string())
        };
        self.platforms
            .lock()
            .unwrap()
            .push((get("x-agent-os"), get("x-agent-arch")));
    }
}

#[derive(Clone)]
struct Mock(Arc<State>);

#[tonic::async_trait]
impl AuditService for Mock {
    async fn report_events(
        &self,
        _: Request<Streaming<AuditEvent>>,
    ) -> Result<Response<ReportSummary>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn report_inventory(
        &self,
        _: Request<Streaming<InventoryBatch>>,
    ) -> Result<Response<ReportInventorySummary>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn report_baseline(
        &self,
        _: Request<Streaming<BaselineBatch>>,
    ) -> Result<Response<BaselineSummary>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn report_databases(
        &self,
        _request: Request<agent_core::pb::ReportDatabasesRequest>,
    ) -> Result<Response<agent_core::pb::ReportDatabasesResponse>, Status> {
        Ok(Response::new(Default::default()))
    }

    async fn report_logs(
        &self,
        _: Request<Streaming<ReportLogsBatch>>,
    ) -> Result<Response<ReportLogsSummary>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn fetch_config(
        &self,
        _: Request<FetchConfigRequest>,
    ) -> Result<Response<AuditConfig>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn heartbeat(
        &self,
        _: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatResponse>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn renew_certificate(
        &self,
        _: Request<RenewCertificateRequest>,
    ) -> Result<Response<RenewCertificateResponse>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn get_agent_update_info(
        &self,
        request: Request<GetAgentUpdateInfoRequest>,
    ) -> Result<Response<GetAgentUpdateInfoResponse>, Status> {
        self.0.info_calls.fetch_add(1, Ordering::SeqCst);
        self.0.record_platform(request.metadata());
        let served = self.0.served.lock().unwrap();
        if let Some(code) = served.info_error {
            return Err(Status::new(code, "served info failed"));
        }
        Ok(Response::new(served.info.clone()))
    }

    type DownloadAgentUpdateStream =
        tokio_stream::Iter<std::vec::IntoIter<Result<DownloadAgentUpdateResponse, Status>>>;

    // The mock stream yields tonic's Status as its error type; boxing it would not
    // match the generated trait signature.
    #[allow(clippy::result_large_err)]
    async fn download_agent_update(
        &self,
        request: Request<DownloadAgentUpdateRequest>,
    ) -> Result<Response<Self::DownloadAgentUpdateStream>, Status> {
        self.0.download_calls.fetch_add(1, Ordering::SeqCst);
        self.0.record_platform(request.metadata());
        let served = self.0.served.lock().unwrap();
        let limit = served
            .truncate
            .unwrap_or(served.binary.len())
            .min(served.binary.len());
        let chunks: Vec<_> = served.binary[..limit]
            .chunks(served.chunk)
            .map(|chunk| {
                Ok(DownloadAgentUpdateResponse {
                    data: chunk.to_vec(),
                })
            })
            .collect();
        Ok(Response::new(tokio_stream::iter(chunks)))
    }
}

async fn start_server(served: Served) -> (SocketAddr, Arc<State>, TlsConfig, tempfile::TempDir) {
    let pki = Pki::new();
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &pki, &pki);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(State {
        served: Mutex::new(served),
        info_calls: AtomicUsize::new(0),
        download_calls: AtomicUsize::new(0),
        platforms: Mutex::new(Vec::new()),
    });
    let svc = AuditServiceServer::new(Mock(state.clone()));
    let server_tls = pki.server_tls();
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .tls_config(server_tls)
            .unwrap()
            .add_service(svc)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    (addr, state, tls, dir)
}

/// Answers `--version` without running anything.
struct FakeProbe {
    answer: Result<String, io::ErrorKind>,
    calls: AtomicUsize,
}

impl FakeProbe {
    fn reporting(version: &str) -> Arc<Self> {
        Arc::new(Self {
            answer: Ok(version.into()),
            calls: AtomicUsize::new(0),
        })
    }
    fn failing(kind: io::ErrorKind) -> Arc<Self> {
        Arc::new(Self {
            answer: Err(kind),
            calls: AtomicUsize::new(0),
        })
    }
}

impl VersionProbe for FakeProbe {
    fn version(&self, _path: &Path) -> io::Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.answer
            .clone()
            .map_err(|kind| io::Error::new(kind, "injected probe failure"))
    }
}

fn make_updater(addr: SocketAddr, tls: TlsConfig, current: &str, staging: &Path) -> AgentUpdater {
    AgentUpdater::new(
        format!("https://{addr}"),
        tls,
        current,
        staging.to_path_buf(),
    )
    .with_publisher_key(key_public(&TEST_KEY_SEED), TEST_KEY_ID)
    .with_version_probe(FakeProbe::reporting("0.2.0"))
}

fn entries(dir: &Path) -> Vec<String> {
    if !dir.exists() {
        return Vec::new();
    }
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

async fn bounded<F: std::future::Future>(future: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(20), future)
        .await
        .expect("test timed out")
}

async fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition not reached in time"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn staging_does_not_follow_a_pre_created_partial_link() {
    bounded(async {
        let (addr, _state, tls, _keep) = start_server(Served::new("0.2.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let victim = staging.path().join("victim");
        std::fs::write(&victim, b"unchanged").unwrap();
        #[cfg(unix)]
        let partial_name = "agent-bin.download";
        #[cfg(windows)]
        let partial_name = "agent-bin.exe.download";
        #[cfg(unix)]
        std::os::unix::fs::symlink(&victim, staging.path().join(partial_name)).unwrap();
        #[cfg(windows)]
        std::fs::hard_link(&victim, staging.path().join(partial_name)).unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path());

        let staged = updater
            .check_and_stage()
            .await
            .unwrap()
            .expect("a newer update is served");

        assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
        assert_eq!(std::fs::read(&staged.path).unwrap(), binary());
    })
    .await;
}

#[tokio::test]
async fn stages_newer_binary_and_verifies_bytes_size_and_sha() {
    bounded(async {
        let (addr, state, tls, _keep) = start_server(Served::new("0.2.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path());

        let staged = updater
            .check_and_stage()
            .await
            .unwrap()
            .expect("a newer update is served");

        assert_eq!(staged.version, "0.2.0");
        assert_eq!(staged.size, BINARY_LEN as u64);
        assert_eq!(staged.sha256, BINARY_SHA256);
        assert_eq!(std::fs::read(&staged.path).unwrap(), binary());
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);
        // Only the staged file and its metadata remain: the partial download was
        // renamed.
        let mut expected = vec![
            staged
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            "staged.json".to_string(),
        ];
        expected.sort();
        assert_eq!(entries(staging.path()), expected);
        let meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(staging.path().join("staged.json")).unwrap())
                .unwrap();
        assert_eq!(
            meta,
            serde_json::json!({"version":"0.2.0","sha256":BINARY_SHA256,"size":BINARY_LEN})
        );
    })
    .await;
}

/// The agent names its own platform (Go GOOS/GOARCH spelling) on both update
/// RPCs so controld serves the matching binary.
#[tokio::test]
async fn update_rpcs_name_the_agents_own_os_and_arch() {
    bounded(async {
        let (addr, state, tls, _keep) = start_server(Served::new("0.2.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path());

        updater.check_and_stage().await.unwrap().expect("staged");

        let os = match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        };
        let arch = match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        };
        let expected = (Some(os.to_string()), Some(arch.to_string()));
        assert_eq!(
            *state.platforms.lock().unwrap(),
            vec![expected.clone(), expected],
            "info and download both carry the platform"
        );
    })
    .await;
}

#[tokio::test]
async fn sha_mismatch_removes_the_partial_and_stages_nothing() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.sha256 = "00".repeat(32);
        served.resign();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging_dir = tempfile::tempdir().unwrap();
        let staging = staging_dir.path().join("update");
        let updater = make_updater(addr, tls, "0.1.0", &staging);

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            matches!(error, UpdateError::ShaMismatch { ref expected, .. } if *expected == "00".repeat(32)),
            "unexpected error: {error}"
        );
        assert!(entries(&staging).is_empty(), "{:?}", entries(&staging));
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);
    })
    .await;
}

#[tokio::test]
async fn advertised_size_above_the_256_mib_cap_is_rejected_before_any_download() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.size = 256 * 1024 * 1024 + 1;
        served.resign();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging_root = tempfile::tempdir().unwrap();
        let staging = staging_root.path().join("update");
        let updater = make_updater(addr, tls, "0.1.0", &staging);

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            error.to_string().contains("exceeds"),
            "unexpected error: {error}"
        );
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
        assert!(!staging.exists(), "nothing should have been written");
    })
    .await;
}

#[tokio::test]
async fn truncated_stream_removes_the_partial_and_stages_nothing() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.truncate = Some(500);
        let (addr, _state, tls, _keep) = start_server(served).await;
        let staging_dir = tempfile::tempdir().unwrap();
        let staging = staging_dir.path().join("update");
        let updater = make_updater(addr, tls, "0.1.0", &staging);

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            matches!(
                error,
                UpdateError::Truncated {
                    expected: 1024,
                    actual: 500
                }
            ),
            "unexpected error: {error}"
        );
        assert!(entries(&staging).is_empty(), "{:?}", entries(&staging));
    })
    .await;
}

#[tokio::test]
async fn oversized_stream_removes_the_partial_and_stages_nothing() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.size = (BINARY_LEN - 10) as u64;
        served.resign();
        let (addr, _state, tls, _keep) = start_server(served).await;
        let staging_dir = tempfile::tempdir().unwrap();
        let staging = staging_dir.path().join("update");
        let updater = make_updater(addr, tls, "0.1.0", &staging);

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            matches!(
                error,
                UpdateError::SizeMismatch {
                    expected: 1014,
                    actual: 1024
                }
            ),
            "unexpected error: {error}"
        );
        assert!(entries(&staging).is_empty(), "{:?}", entries(&staging));
    })
    .await;
}

#[tokio::test]
async fn a_rejected_version_is_not_downloaded_but_a_newer_one_is() {
    bounded(async {
        let (addr, state, tls, _keep) = start_server(Served::new("0.2.0")).await;
        let staging = tempfile::tempdir().unwrap();
        std::fs::write(
            staging.path().join("rejected.json"),
            r#"{"versions":["0.2.0"]}"#,
        )
        .unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path())
            .with_version_probe(FakeProbe::reporting("0.3.0"));

        assert_eq!(updater.check_and_stage().await.unwrap(), None);
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);

        {
            let mut served = state.served.lock().unwrap();
            served.info.version = "0.3.0".into();
            served.resign();
        }
        let staged = updater.check_and_stage().await.unwrap().expect("staged");
        assert_eq!(staged.version, "0.3.0");
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);
    })
    .await;
}

#[tokio::test]
async fn equal_older_dev_or_unavailable_versions_are_not_downloaded() {
    bounded(async {
        let (addr, state, tls, _keep) = start_server(Served::new("0.1.0")).await;
        let staging_dir = tempfile::tempdir().unwrap();
        let staging = staging_dir.path().join("update");
        let cases = [
            ("0.1.0", "0.1.0"),
            ("0.0.9", "0.1.0"),
            ("dev", "0.1.0"),
            ("0.2.0", "dev"),
        ];
        for (served, current) in cases {
            {
                let mut state_served = state.served.lock().unwrap();
                state_served.info.version = served.into();
                state_served.info.available = true;
                state_served.resign();
            }
            let updater = make_updater(addr, tls.clone(), current, &staging);
            assert_eq!(
                updater.check_and_stage().await.unwrap(),
                None,
                "served {served}, current {current}"
            );
        }
        // A newer version with no binary available is not downloaded either.
        {
            let mut served = state.served.lock().unwrap();
            served.info.version = "9.9.9".into();
            served.info.available = false;
        }
        assert_eq!(
            make_updater(addr, tls, "0.1.0", &staging)
                .check_and_stage()
                .await
                .unwrap(),
            None
        );
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
        assert!(!staging.exists(), "nothing should have been written");
    })
    .await;
}

#[tokio::test]
async fn unreachable_server_is_logged_without_stopping_the_agent() {
    bounded(async {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let dir = tempfile::tempdir().unwrap();
        let pki = Pki::new();
        let tls = Pki::client_files(dir.path(), &pki, &pki);
        let updater = AgentUpdater::new(
            format!("https://{addr}"),
            tls,
            "0.1.0",
            dir.path().join("update"),
        )
        .with_check_interval(Duration::from_millis(10));
        let (tx, rx) = watch::channel(false);
        let (_target_tx, target_rx) = watch::channel(None);
        let task = tokio::spawn(async move { updater.run(rx, target_rx).await });

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !task.is_finished(),
            "the updater stopped after an unreachable server"
        );
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("updater did not stop")
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn checks_on_startup_then_waits_the_interval_and_retries_after_failures() {
    bounded(async {
        // A healthy server: one check on startup, then the long interval holds it.
        let (addr, state, tls, _keep) = start_server(Served::new("0.1.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls.clone(), "0.1.0", staging.path())
            .with_check_interval(Duration::from_secs(30));
        let (tx, rx) = watch::channel(false);
        let (_target_tx, target_rx) = watch::channel(None);
        let task = tokio::spawn(async move { updater.run(rx, target_rx).await });
        wait_until(|| state.info_calls.load(Ordering::SeqCst) >= 1).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.info_calls.load(Ordering::SeqCst), 1);
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("updater did not stop")
            .unwrap();

        // A failing server: the error does not stop the loop; it retries next interval.
        let (addr, state, tls, _keep) = start_server(Served {
            info_error: Some(tonic::Code::Unavailable),
            ..Served::new("0.2.0")
        })
        .await;
        let updater = make_updater(addr, tls, "0.1.0", staging.path())
            .with_check_interval(Duration::from_millis(10));
        let (tx, rx) = watch::channel(false);
        let (_target_tx, target_rx) = watch::channel(None);
        let task = tokio::spawn(async move { updater.run(rx, target_rx).await });
        wait_until(|| state.info_calls.load(Ordering::SeqCst) >= 3).await;
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("updater did not stop")
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_named_target_stages_immediately_instead_of_waiting_the_interval() {
    bounded(async {
        // Nothing newer at startup, so only a target-driven check can stage.
        let (addr, state, tls, _keep) = start_server(Served::new("0.1.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path())
            .with_check_interval(Duration::from_secs(3600));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (target_tx, target_rx) = watch::channel(None);
        let task = tokio::spawn(async move { updater.run(shutdown_rx, target_rx).await });
        wait_until(|| state.info_calls.load(Ordering::SeqCst) >= 1).await;

        // The operator names the version the server now serves.
        {
            let mut served = state.served.lock().unwrap();
            served.info.version = "0.2.0".into();
            served.resign();
        }
        target_tx.send(Some("0.2.0".into())).unwrap();

        wait_until(|| staging.path().join("staged.json").exists()).await;
        let meta: serde_json::Value =
            serde_json::from_slice(&std::fs::read(staging.path().join("staged.json")).unwrap())
                .unwrap();
        assert_eq!(meta["version"], "0.2.0");
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);

        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("updater did not stop")
            .unwrap();
    })
    .await;
}

fn rejected(dir: &Path) -> Vec<String> {
    let bytes = std::fs::read(dir.join("rejected.json")).expect("rejected.json written");
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_binary_of_another_version_is_not_staged_and_is_rejected() {
    bounded(async {
        // S42: the served file is announced as 0.2.0 but is the old 0.1.0 build.
        let (addr, state, tls, _keep) = start_server(Served::new("0.2.0")).await;
        let staging = tempfile::tempdir().unwrap();
        let probe = FakeProbe::reporting("0.1.0");
        let updater =
            make_updater(addr, tls, "0.1.0", staging.path()).with_version_probe(probe.clone());

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            matches!(error, UpdateError::VersionMismatch { ref announced, ref reported }
                if announced == "0.2.0" && reported == "0.1.0"),
            "unexpected error: {error}"
        );
        assert_eq!(
            error.to_string(),
            "update binary reports version 0.1.0, announced 0.2.0"
        );
        assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
        assert_eq!(entries(staging.path()), vec!["rejected.json".to_string()]);
        assert_eq!(rejected(staging.path()), vec!["0.2.0".to_string()]);

        // The rejected version is not downloaded again.
        assert_eq!(updater.check_and_stage().await.unwrap(), None);
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);
    })
    .await;
}

#[tokio::test]
async fn a_version_probe_failure_or_timeout_stages_nothing_and_rejects() {
    bounded(async {
        for kind in [io::ErrorKind::TimedOut, io::ErrorKind::NotFound] {
            let (addr, _state, tls, _keep) = start_server(Served::new("0.2.0")).await;
            let staging = tempfile::tempdir().unwrap();
            let updater = make_updater(addr, tls, "0.1.0", staging.path())
                .with_version_probe(FakeProbe::failing(kind));

            let error = updater.check_and_stage().await.unwrap_err();

            assert!(
                matches!(error, UpdateError::VersionUnavailable { ref announced, .. }
                    if announced == "0.2.0"),
                "unexpected error: {error}"
            );
            assert!(error.to_string().contains("announced 0.2.0"), "{error}");
            assert_eq!(entries(staging.path()), vec!["rejected.json".to_string()]);
            assert_eq!(rejected(staging.path()), vec!["0.2.0".to_string()]);
        }
    })
    .await;
}

#[tokio::test]
async fn unsigned_descriptor_is_refused_before_download_and_probe() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.clear_signature();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let probe = FakeProbe::reporting("0.2.0");
        let updater =
            make_updater(addr, tls, "0.1.0", staging.path()).with_version_probe(probe.clone());

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            matches!(error, UpdateError::SignatureInvalid { .. }),
            "unexpected error: {error}"
        );
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
        assert_eq!(probe.calls.load(Ordering::SeqCst), 0);
        assert!(
            entries(staging.path()).is_empty(),
            "{:?}",
            entries(staging.path())
        );
    })
    .await;
}

#[tokio::test]
async fn wrong_publisher_key_or_key_id_is_refused_before_download_and_probe() {
    bounded(async {
        for wrong_key in [true, false] {
            let mut served = Served::new("0.2.0");
            if !wrong_key {
                served.info.key_id = "another-key".into();
                served.info.signature = sign_descriptor(
                    &TEST_KEY_SEED,
                    "another-key",
                    &served.info.version,
                    served.info.size,
                    &served.info.sha256,
                );
            }
            let (addr, state, tls, _keep) = start_server(served).await;
            let staging = tempfile::tempdir().unwrap();
            let probe = FakeProbe::reporting("0.2.0");
            let mut updater =
                make_updater(addr, tls, "0.1.0", staging.path()).with_version_probe(probe.clone());
            if wrong_key {
                updater = updater.with_publisher_key(key_public(&OTHER_KEY_SEED), TEST_KEY_ID);
            }

            let error = updater.check_and_stage().await.unwrap_err();

            assert!(
                matches!(error, UpdateError::SignatureInvalid { .. }),
                "unexpected error: {error}"
            );
            assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
            assert_eq!(probe.calls.load(Ordering::SeqCst), 0);
            assert!(entries(staging.path()).is_empty());
        }
    })
    .await;
}

#[tokio::test]
async fn tampered_descriptor_fields_are_refused_before_download_and_probe() {
    bounded(async {
        let mut cases: Vec<(&str, Served)> = Vec::new();
        let mut version = Served::new("0.2.0");
        version.info.version = "0.2.1".into();
        cases.push(("version", version));
        let mut size = Served::new("0.2.0");
        size.info.size += 1;
        cases.push(("size", size));
        let mut sha = Served::new("0.2.0");
        sha.info.sha256 = "ff".repeat(32);
        cases.push(("sha256", sha));
        for (field, served) in cases {
            let (addr, state, tls, _keep) = start_server(served).await;
            let staging = tempfile::tempdir().unwrap();
            let probe = FakeProbe::reporting("0.2.0");
            let updater =
                make_updater(addr, tls, "0.1.0", staging.path()).with_version_probe(probe.clone());

            let error = updater.check_and_stage().await.unwrap_err();

            assert!(
                matches!(error, UpdateError::SignatureInvalid { .. }),
                "tampered {field}: unexpected error: {error}"
            );
            assert_eq!(
                state.download_calls.load(Ordering::SeqCst),
                0,
                "tampered {field}"
            );
            assert_eq!(probe.calls.load(Ordering::SeqCst), 0, "tampered {field}");
            assert!(entries(staging.path()).is_empty(), "tampered {field}");
        }
    })
    .await;
}

#[tokio::test]
async fn expired_descriptor_is_refused_before_download_and_probe() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.expires = PAST_EXPIRES.into();
        served.info.next_key = Some(next_key_pb(&NEXT_KEY_SEED));
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let probe = FakeProbe::reporting("0.2.0");
        let updater =
            make_updater(addr, tls, "0.1.0", staging.path()).with_version_probe(probe.clone());

        let error = updater.check_and_stage().await.unwrap_err();

        assert!(
            error.to_string().contains("expired"),
            "unexpected error: {error}"
        );
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
        assert_eq!(probe.calls.load(Ordering::SeqCst), 0);
        assert!(
            entries(staging.path()).is_empty(),
            "expired manifest wrote state: {:?}",
            entries(staging.path())
        );
    })
    .await;
}

#[tokio::test]
async fn expired_descriptor_does_not_block_the_updater_loop() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.expires = PAST_EXPIRES.into();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path())
            .with_check_interval(Duration::from_millis(10));
        let (tx, rx) = watch::channel(false);
        let (_target_tx, target_rx) = watch::channel(None);
        let task = tokio::spawn(async move { updater.run(rx, target_rx).await });
        wait_until(|| state.info_calls.load(Ordering::SeqCst) >= 2).await;
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("updater did not stop")
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn valid_future_expires_is_accepted() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.expires = "2098-06-07T08:09:10Z".into();
        served.resign();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls, "0.1.0", staging.path());

        let staged = updater
            .check_and_stage()
            .await
            .unwrap()
            .expect("valid expires accepted");
        assert_eq!(staged.version, "0.2.0");
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 1);
    })
    .await;
}

#[tokio::test]
async fn next_key_is_persisted_0600_only_after_a_valid_signature_and_accepts_rotated_updates() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.next_key = Some(next_key_pb(&NEXT_KEY_SEED));
        served.resign();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls.clone(), "0.1.0", staging.path());

        let staged = updater
            .check_and_stage()
            .await
            .unwrap()
            .expect("first update");
        assert_eq!(staged.version, "0.2.0");

        let trust_path = staging.path().join("next-key.json");
        let stored = std::fs::read(&trust_path).expect("next-key.json persisted");
        let stored: serde_json::Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(stored["key_id"], NEXT_KEY_ID);
        assert_eq!(
            stored["public_key"],
            encode_base64(&key_public(&NEXT_KEY_SEED))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&trust_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        {
            let mut served = state.served.lock().unwrap();
            served.info.version = "0.3.0".into();
            served.info.key_id = NEXT_KEY_ID.into();
            served.info.signature = sign_descriptor(
                &NEXT_KEY_SEED,
                NEXT_KEY_ID,
                "0.3.0",
                served.info.size,
                &served.info.sha256,
            );
            served.info.next_key = None;
        }
        let rotated = make_updater(addr, tls, "0.2.0", staging.path())
            .with_version_probe(FakeProbe::reporting("0.3.0"));
        let staged = rotated
            .check_and_stage()
            .await
            .unwrap()
            .expect("manifest signed by persisted next key accepted");
        assert_eq!(staged.version, "0.3.0");
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 2);
    })
    .await;
}

#[tokio::test]
async fn next_key_on_a_tampered_manifest_is_ignored() {
    bounded(async {
        let mut served = Served::new("0.2.0");
        served.info.next_key = Some(next_key_pb(&NEXT_KEY_SEED));
        served.info.version = "0.2.1".into();
        let (addr, state, tls, _keep) = start_server(served).await;
        let staging = tempfile::tempdir().unwrap();
        let updater = make_updater(addr, tls.clone(), "0.1.0", staging.path());

        let error = updater.check_and_stage().await.unwrap_err();
        assert!(
            matches!(error, UpdateError::SignatureInvalid { .. }),
            "unexpected error: {error}"
        );
        assert!(!staging.path().join("next-key.json").exists());

        // The next key was not persisted, so a manifest signed by it is still refused.
        {
            let mut served = state.served.lock().unwrap();
            served.info.version = "0.3.0".into();
            served.info.key_id = NEXT_KEY_ID.into();
            served.info.signature = sign_descriptor(
                &NEXT_KEY_SEED,
                NEXT_KEY_ID,
                "0.3.0",
                served.info.size,
                &served.info.sha256,
            );
            served.info.next_key = None;
        }
        let error = updater.check_and_stage().await.unwrap_err();
        assert!(
            matches!(error, UpdateError::SignatureInvalid { .. }),
            "unexpected error: {error}"
        );
        assert_eq!(state.download_calls.load(Ordering::SeqCst), 0);
        assert!(!staging.path().join("next-key.json").exists());
    })
    .await;
}
