mod common;

use agent_core::pb::audit_service_server::{AuditService, AuditServiceServer};
use agent_core::pb::{
    AuditConfig, AuditEvent, BaselineBatch, BaselineSummary, DownloadAgentUpdateRequest,
    DownloadAgentUpdateResponse, FetchConfigRequest, GetAgentUpdateInfoRequest,
    GetAgentUpdateInfoResponse, HeartbeatRequest, HeartbeatResponse, InventoryBatch,
    RenewCertificateRequest, RenewCertificateResponse, ReportInventorySummary, ReportLogsBatch,
    ReportLogsSummary, ReportSummary,
};
use agent_core::{
    generate_csr, parse_client_certificate, validate_renewal_response, AsyncBuffer, ClientConfig,
    DiskBuffer, MockSource, Reporter, Source, TlsConfig,
};
use common::Pki;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tonic::{Request, Response, Status, Streaming};
use x509_parser::certification_request::X509CertificationRequest;
use x509_parser::extensions::{GeneralName, ParsedExtension};
use x509_parser::pem::parse_x509_pem;
use x509_parser::prelude::FromDer;

const DAY: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Valid,
    Unimplemented,
    Unavailable,
    RateLimited,
    PermissionDenied,
    WrongIdentity,
    WrongKey,
    WrongNotAfter,
    ChainNotCa,
    ChainDifferentCa,
    LeafDifferentCa,
}

#[derive(Default)]
struct State {
    mode: Mutex<Option<Mode>>,
    renew_calls: AtomicUsize,
    csrs: Mutex<Vec<Vec<u8>>>,
    heartbeat_peer_certs: Mutex<Vec<Vec<u8>>>,
    received: Mutex<Vec<AuditEvent>>,
}

impl State {
    fn new(mode: Mode) -> Self {
        Self {
            mode: Mutex::new(Some(mode)),
            ..Self::default()
        }
    }
}

struct Mock {
    state: Arc<State>,
    ca: Pki,
    other_ca: Pki,
}

fn response(cert: String, chain: String, not_after_unix: i64) -> RenewCertificateResponse {
    RenewCertificateResponse {
        certificate_pem: cert.into_bytes(),
        chain_pem: chain.into_bytes(),
        not_after_unix,
    }
}

#[tonic::async_trait]
impl AuditService for Mock {
    async fn report_events(
        &self,
        request: Request<Streaming<AuditEvent>>,
    ) -> Result<Response<ReportSummary>, Status> {
        let mut stream = request.into_inner();
        let mut got = Vec::new();
        while let Some(ev) = stream.message().await? {
            got.push(ev);
        }
        let n = got.len() as u64;
        self.state.received.lock().unwrap().extend(got);
        Ok(Response::new(ReportSummary {
            accepted: n,
            rejected: 0,
        }))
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
        Ok(Response::new(AuditConfig {
            instance_id: "inst-1".into(),
            config_refresh_seconds: 3600,
            ..Default::default()
        }))
    }

    async fn heartbeat(
        &self,
        request: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatResponse>, Status> {
        if let Some(certs) = request.peer_certs() {
            if let Some(leaf) = certs.first() {
                self.state
                    .heartbeat_peer_certs
                    .lock()
                    .unwrap()
                    .push(leaf.as_ref().to_vec());
            }
        }
        let _ = request.into_inner();
        Ok(Response::new(HeartbeatResponse {
            config_changed: false,
            ..Default::default()
        }))
    }

    async fn renew_certificate(
        &self,
        request: Request<RenewCertificateRequest>,
    ) -> Result<Response<RenewCertificateResponse>, Status> {
        let req = request.into_inner();
        self.state.renew_calls.fetch_add(1, Ordering::SeqCst);
        self.state.csrs.lock().unwrap().push(req.csr_pem.clone());
        let mode = self.state.mode.lock().unwrap().unwrap_or(Mode::Valid);
        let csr = String::from_utf8(req.csr_pem)
            .map_err(|_| Status::invalid_argument("CSR is not UTF-8"))?;
        let target = unix_now() + 90 * DAY;
        let response = match mode {
            Mode::Unimplemented => return Err(Status::unimplemented("renewal not configured")),
            Mode::Unavailable => return Err(Status::unavailable("network reset")),
            Mode::RateLimited => return Err(Status::resource_exhausted("retry later")),
            Mode::PermissionDenied => return Err(Status::permission_denied("revoked")),
            Mode::Valid => {
                let (cert, chain) = self.ca.sign_csr(&csr, "inst-1", target);
                response(cert, chain, target)
            }
            Mode::ChainDifferentCa => {
                let (cert, _) = self.ca.sign_csr(&csr, "inst-1", target);
                response(cert, self.other_ca.ca_pem(), target)
            }
            Mode::LeafDifferentCa => {
                let (cert, _) = self.other_ca.sign_csr(&csr, "inst-1", target);
                response(cert, self.ca.ca_pem(), target)
            }
            Mode::ChainNotCa => {
                let (cert, _) = self.ca.sign_csr(&csr, "inst-1", target);
                let (leaf, _) = self.ca.issue_client("inst-1", Some(target));
                response(cert, leaf, target)
            }
            Mode::WrongIdentity => {
                let (cert, chain) = self.ca.sign_csr(&csr, "other", target);
                response(cert, chain, target)
            }
            Mode::WrongKey => {
                let (cert, chain) = self.ca.issue_client("inst-1", Some(target));
                response(cert, chain, target)
            }
            Mode::WrongNotAfter => {
                let (cert, chain) = self.ca.sign_csr(&csr, "inst-1", target);
                response(cert, chain, target + 1)
            }
        };
        Ok(Response::new(response))
    }

    async fn get_agent_update_info(
        &self,
        _: Request<GetAgentUpdateInfoRequest>,
    ) -> Result<Response<GetAgentUpdateInfoResponse>, Status> {
        Err(Status::unimplemented("not used"))
    }

    type DownloadAgentUpdateStream =
        tokio_stream::Iter<std::vec::IntoIter<Result<DownloadAgentUpdateResponse, Status>>>;

    async fn download_agent_update(
        &self,
        _: Request<DownloadAgentUpdateRequest>,
    ) -> Result<Response<Self::DownloadAgentUpdateStream>, Status> {
        Err(Status::unimplemented("not used"))
    }
}

struct ServerCtx {
    addr: SocketAddr,
    state: Arc<State>,
    tls: TlsConfig,
    dir: tempfile::TempDir,
}

async fn start_server(mode: Mode) -> ServerCtx {
    let ca = Pki::new();
    let other = Pki::new();
    let dir = tempfile::tempdir().unwrap();
    let tls =
        Pki::client_files_identity(dir.path(), &ca, &ca, "inst-1", Some(unix_now() + 10 * DAY));
    let state = Arc::new(State::new(mode));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_tls = ca.server_tls();
    let svc = AuditServiceServer::new(Mock {
        state: state.clone(),
        ca,
        other_ca: other,
    });
    tokio::spawn(async move {
        let _ = tonic::transport::Server::builder()
            .tls_config(server_tls)
            .unwrap()
            .add_service(svc)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await;
    });
    ServerCtx {
        addr,
        state,
        tls,
        dir,
    }
}

fn client_config(ctx: &ServerCtx) -> ClientConfig {
    ClientConfig {
        endpoint: format!("https://{}", ctx.addr),
        tls: ctx.tls.clone(),
        instance_id: "inst-1".into(),
        batch_size: 4,
        idle_poll: Duration::from_millis(10),
        heartbeat_interval: Duration::from_secs(30),
        backoff_initial: Duration::from_millis(10),
        backoff_max: Duration::from_millis(40),
    }
}

fn reporter(ctx: &ServerCtx) -> Reporter {
    let buffer =
        AsyncBuffer::new(DiskBuffer::open(ctx.dir.path().join("buffer.dat"), 1 << 20).unwrap());
    Reporter::new(client_config(ctx), buffer)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn read_triplet(tls: &TlsConfig) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    (
        std::fs::read(&tls.client_key).unwrap(),
        std::fs::read(&tls.client_cert).unwrap(),
        std::fs::read(&tls.ca_cert).unwrap(),
    )
}

fn cert_der(pem: &[u8]) -> Vec<u8> {
    parse_x509_pem(pem).unwrap().1.contents
}

fn cert_info(pem: &[u8]) -> (String, i64, Vec<u8>, Vec<String>) {
    let (_, block) = parse_x509_pem(pem).unwrap();
    let cert = block.parse_x509().unwrap();
    let cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|v| v.as_str().ok())
        .unwrap_or_default()
        .to_string();
    let not_after = cert.validity().not_after.timestamp();
    let spki = cert.public_key().raw.to_vec();
    let uris = cert
        .subject_alternative_name()
        .unwrap()
        .map(|san| {
            san.value
                .general_names
                .iter()
                .filter_map(|name| match name {
                    GeneralName::URI(uri) => Some(uri.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    (cn, not_after, spki, uris)
}

fn assert_no_temp_files(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains("tmp") && !name.starts_with(".client") && !name.starts_with(".ca."),
            "leftover staging file: {name}"
        );
    }
}

fn csr_common_name(csr_pem: &[u8]) -> String {
    let (_, pem) = parse_x509_pem(csr_pem).unwrap();
    let (_, csr) = X509CertificationRequest::from_der(&pem.contents).unwrap();
    let cn = csr
        .certification_request_info
        .subject
        .iter_common_name()
        .next()
        .and_then(|v| v.as_str().ok())
        .unwrap_or_default()
        .to_string();
    cn
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<String>>>);

struct FieldVisitor(Vec<String>);

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}={:?}", field.name(), value));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push(format!("{}={}", field.name(), value));
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = FieldVisitor(Vec::new());
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0.join(" "));
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

#[test]
fn csr_has_identity_p256_and_only_allowed_extensions() {
    let (new_key, csr_pem) = generate_csr("inst-1").unwrap();
    let key_pem = String::from_utf8(new_key.key_pem().to_vec()).unwrap();
    let key_pair = rcgen::KeyPair::from_pem(&key_pem).unwrap();
    assert_eq!(key_pair.algorithm(), &rcgen::PKCS_ECDSA_P256_SHA256);
    assert_eq!(key_pair.public_key_der(), new_key.public_key_der());

    let (_, block) = parse_x509_pem(&csr_pem).unwrap();
    assert_eq!(block.label, "CERTIFICATE REQUEST");
    let (_, csr) = X509CertificationRequest::from_der(&block.contents).unwrap();
    let cn = csr
        .certification_request_info
        .subject
        .iter_common_name()
        .next()
        .and_then(|v| v.as_str().ok())
        .unwrap();
    assert_eq!(cn, "inst-1");
    assert_eq!(
        csr.certification_request_info.subject_pki.raw,
        key_pair.public_key_der().as_slice(),
        "CSR must carry the fresh P-256 public key"
    );

    let extensions: Vec<&ParsedExtension<'_>> = csr.requested_extensions().unwrap().collect();
    assert_eq!(extensions.len(), 3, "unexpected extensions: {extensions:?}");
    let (mut saw_san, mut saw_ku, mut saw_eku) = (false, false, false);
    for ext in extensions {
        match ext {
            ParsedExtension::SubjectAlternativeName(san) => {
                assert!(!saw_san);
                saw_san = true;
                assert_eq!(san.general_names.len(), 1, "{san:?}");
                assert!(matches!(
                    san.general_names[0],
                    GeneralName::URI("sqlaudit://agent/inst-1")
                ));
            }
            ParsedExtension::KeyUsage(ku) => {
                assert!(!saw_ku);
                saw_ku = true;
                assert!(ku.digital_signature());
                assert_eq!(ku.flags, 1, "only digitalSignature is allowed");
            }
            ParsedExtension::ExtendedKeyUsage(eku) => {
                assert!(!saw_eku);
                saw_eku = true;
                assert!(eku.client_auth);
                assert!(!eku.server_auth);
                assert!(!eku.any);
                assert!(eku.other.is_empty());
            }
            other => panic!("unexpected CSR extension: {other:?}"),
        }
    }
    assert!(saw_san && saw_ku && saw_eku);
}

#[test]
fn client_certificate_parse_reads_identity_and_not_after() {
    let pki = Pki::new();
    let target = unix_now() + 10 * DAY;
    let (cert, _) = pki.issue_client("inst-1", Some(target));
    let parsed = parse_client_certificate(cert.as_bytes()).unwrap();
    assert_eq!(parsed.identity, "inst-1");
    assert_eq!(
        parsed.not_after,
        UNIX_EPOCH + Duration::from_secs(target as u64)
    );

    let (unrelated, _) = pki.issue(&["inst-1"], rcgen::ExtendedKeyUsagePurpose::ClientAuth);
    assert!(
        parse_client_certificate(unrelated.as_bytes()).is_err(),
        "certificate without identity URI MUST be rejected"
    );
}

#[test]
fn response_validation_rejects_wrong_identity_key_and_not_after() {
    let pki = Pki::new();
    let (new_key, csr_pem) = generate_csr("inst-1").unwrap();
    let csr = String::from_utf8(csr_pem).unwrap();
    let target = unix_now() + 90 * DAY;

    let (cert, chain) = pki.sign_csr(&csr, "inst-1", target);
    let good = response(cert.clone(), chain.clone(), target);
    assert!(validate_renewal_response("inst-1", &new_key, &good).is_ok());

    let (other_cert, other_chain) = pki.sign_csr(&csr, "other", target);
    assert!(
        validate_renewal_response(
            "inst-1",
            &new_key,
            &response(other_cert, other_chain, target)
        )
        .is_err(),
        "wrong identity must be rejected"
    );

    let (wrong_key_cert, wrong_key_chain) = pki.issue_client("inst-1", Some(target));
    assert!(
        validate_renewal_response(
            "inst-1",
            &new_key,
            &response(wrong_key_cert, wrong_key_chain, target)
        )
        .is_err(),
        "mismatched public key must be rejected"
    );

    assert!(
        validate_renewal_response("inst-1", &new_key, &response(cert, chain, target + 1)).is_err(),
        "not_after mismatch must be rejected"
    );
}

#[tokio::test]
async fn renewal_replaces_pair_atomically_and_next_connection_uses_new_pair() {
    let ctx = start_server(Mode::Valid).await;
    let rep = reporter(&ctx);
    let (old_key, old_cert, old_ca) = read_triplet(&ctx.tls);
    let old_der = cert_der(&old_cert);

    let mut client = rep.connect().await.unwrap();
    assert!(rep.renew_certificate_if_needed(&mut client).await);

    assert_eq!(ctx.state.renew_calls.load(Ordering::SeqCst), 1);
    let (new_key, new_cert, new_ca) = read_triplet(&ctx.tls);
    assert_ne!(new_key, old_key);
    assert_ne!(new_cert, old_cert);
    assert_eq!(new_ca, old_ca, "same CA chain must not rewrite ca.crt");

    {
        let csrs = ctx.state.csrs.lock().unwrap();
        assert_eq!(csrs.len(), 1);
        assert_eq!(csr_common_name(&csrs[0]), "inst-1");
    }

    let (cn, not_after, spki, uris) = cert_info(&new_cert);
    assert_eq!(cn, "inst-1");
    assert_eq!(uris, vec!["sqlaudit://agent/inst-1".to_string()]);
    assert!(not_after > unix_now() + 80 * DAY, "not_after = {not_after}");
    let key_pair = rcgen::KeyPair::from_pem(std::str::from_utf8(&new_key).unwrap()).unwrap();
    assert_eq!(key_pair.public_key_der(), spki);
    assert_eq!(key_pair.algorithm(), &rcgen::PKCS_ECDSA_P256_SHA256);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&ctx.tls.client_key)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "new private key must be 0600");
    }

    // The next connection must load the replaced pair from disk.
    let _client = rep.connect().await.unwrap();
    let peers = ctx.state.heartbeat_peer_certs.lock().unwrap();
    assert!(peers.len() >= 2, "expected two connections");
    assert_eq!(peers[0], old_der);
    assert_eq!(peers.last().unwrap(), &cert_der(&new_cert));
    assert_no_temp_files(ctx.dir.path());
}

#[tokio::test]
async fn failure_categories_keep_old_files_byte_identical() {
    let cases = [
        ("network", Mode::Unavailable),
        ("unimplemented", Mode::Unimplemented),
        ("rate_limited", Mode::RateLimited),
        ("denied", Mode::PermissionDenied),
        ("wrong_identity", Mode::WrongIdentity),
        ("wrong_key", Mode::WrongKey),
        ("wrong_not_after", Mode::WrongNotAfter),
    ];
    for (name, mode) in cases {
        let ctx = start_server(mode).await;
        let rep = reporter(&ctx);
        let before = read_triplet(&ctx.tls);
        let mut client = rep.connect().await.unwrap();
        let replaced = rep.renew_certificate_if_needed(&mut client).await;
        assert!(!replaced, "{name}: failed renewal reported success");
        assert_eq!(
            read_triplet(&ctx.tls),
            before,
            "{name}: failed renewal changed files"
        );
        assert_eq!(ctx.state.renew_calls.load(Ordering::SeqCst), 1);
        assert_no_temp_files(ctx.dir.path());
    }
}

#[tokio::test]
async fn disk_failure_keeps_old_files_byte_identical() {
    let ctx = start_server(Mode::Valid).await;
    let rep = reporter(&ctx);
    let before = read_triplet(&ctx.tls);
    let mut client = rep.connect().await.unwrap();

    #[cfg(unix)]
    let replaced = {
        use std::os::unix::fs::PermissionsExt;
        let original = std::fs::metadata(ctx.dir.path()).unwrap().permissions();
        std::fs::set_permissions(ctx.dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let replaced = rep.renew_certificate_if_needed(&mut client).await;
        std::fs::set_permissions(ctx.dir.path(), original).unwrap();
        replaced
    };
    #[cfg(windows)]
    let replaced = {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow reads (the agent reloads the certificate) but deny delete/rename.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&ctx.tls.client_cert)
            .unwrap();
        let replaced = rep.renew_certificate_if_needed(&mut client).await;
        drop(held);
        replaced
    };

    assert!(!replaced, "disk failure reported success");
    assert_eq!(ctx.state.renew_calls.load(Ordering::SeqCst), 1);
    assert_eq!(read_triplet(&ctx.tls), before, "disk failure changed files");
    assert_no_temp_files(ctx.dir.path());
}

#[tokio::test]
async fn unimplemented_is_tolerated_and_logged_once() {
    let ctx = start_server(Mode::Unimplemented).await;
    let rep = reporter(&ctx);
    let before = read_triplet(&ctx.tls);
    let mut client = rep.connect().await.unwrap();

    let capture = Capture::default();
    {
        let _guard = tracing::subscriber::set_default(capture.clone());
        assert!(!rep.renew_certificate_if_needed(&mut client).await);
        assert!(!rep.renew_certificate_if_needed(&mut client).await);
    }

    assert_eq!(ctx.state.renew_calls.load(Ordering::SeqCst), 2);
    assert_eq!(read_triplet(&ctx.tls), before);
    let events = capture.0.lock().unwrap().clone();
    let unimplemented = events
        .iter()
        .filter(|line| line.contains("renewal_unimplemented"))
        .count();
    assert_eq!(unimplemented, 1, "events: {events:?}");
    let all = events.join("\n");
    assert!(!all.contains("PRIVATE KEY"), "key material logged");
    assert!(!all.contains("CERTIFICATE REQUEST"), "CSR logged");
    for csr in ctx.state.csrs.lock().unwrap().iter() {
        let csr_text = String::from_utf8_lossy(csr);
        assert!(!all.contains(csr_text.as_ref()), "CSR body logged");
    }
}

#[tokio::test]
async fn renewal_failure_keeps_buffered_events_and_session_alive() {
    let ctx = start_server(Mode::Unavailable).await;
    let before = read_triplet(&ctx.tls);
    let buffer =
        AsyncBuffer::new(DiskBuffer::open(ctx.dir.path().join("buffer.dat"), 1 << 20).unwrap());
    let mut source = MockSource::new("inst-1", 100, Some(3));
    let batch = source.next_batch().await.unwrap().unwrap();
    let expected = batch.clone();
    buffer.append(batch).await.unwrap();
    let rep = Reporter::new(client_config(&ctx), buffer.clone());
    let (tx, rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move { rep.run(rx).await });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while ctx.state.received.lock().unwrap().len() < expected.len()
        || ctx.state.renew_calls.load(Ordering::SeqCst) == 0
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "renewal failure blocked event delivery"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tx.send(true).unwrap();
    task.await.unwrap();

    assert_eq!(*ctx.state.received.lock().unwrap(), expected);
    assert_eq!(buffer.len().await.unwrap(), 0);
    assert_eq!(read_triplet(&ctx.tls), before);
}

#[tokio::test]
async fn foreign_ca_chain_and_unchained_leaf_are_rejected_and_ca_untouched() {
    for mode in [Mode::ChainDifferentCa, Mode::LeafDifferentCa] {
        let ctx = start_server(mode).await;
        let rep = reporter(&ctx);
        let before = read_triplet(&ctx.tls);
        let mut client = rep.connect().await.unwrap();
        assert!(
            !rep.renew_certificate_if_needed(&mut client).await,
            "{mode:?} was accepted"
        );
        assert_eq!(
            read_triplet(&ctx.tls),
            before,
            "{mode:?}: rejected renewal changed files"
        );
        assert_eq!(ctx.state.renew_calls.load(Ordering::SeqCst), 1);
        assert_no_temp_files(ctx.dir.path());
    }
}

#[tokio::test]
async fn non_ca_chain_is_accepted_but_does_not_replace_ca() {
    let ctx = start_server(Mode::ChainNotCa).await;
    let rep = reporter(&ctx);
    let (old_key, old_cert, old_ca) = read_triplet(&ctx.tls);
    let mut client = rep.connect().await.unwrap();
    assert!(rep.renew_certificate_if_needed(&mut client).await);
    let (new_key, new_cert, new_ca) = read_triplet(&ctx.tls);
    assert_ne!(new_key, old_key);
    assert_ne!(new_cert, old_cert);
    assert_eq!(new_ca, old_ca, "non-CA chain must not replace ca.crt");
}
