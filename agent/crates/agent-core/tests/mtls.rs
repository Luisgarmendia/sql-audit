mod common;

use agent_core::pb::audit_service_server::{AuditService, AuditServiceServer};
use agent_core::pb::{
    AuditConfig, AuditEvent, BaselineBatch, BaselineSummary, DownloadAgentUpdateRequest,
    DownloadAgentUpdateResponse, FetchConfigRequest, GetAgentUpdateInfoRequest,
    GetAgentUpdateInfoResponse, HeartbeatRequest, HeartbeatResponse, InventoryBatch,
    RenewCertificateRequest, RenewCertificateResponse, ReportInventorySummary, ReportLogsBatch,
    ReportLogsSummary, ReportSummary,
};
use agent_core::{AsyncBuffer, ClientConfig, ClientError, DiskBuffer, Reporter, TlsConfig};
use common::Pki;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tonic::{Request, Response, Status, Streaming};

struct Mock(Arc<AtomicUsize>);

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
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(HeartbeatResponse {
            config_changed: false,
            ..Default::default()
        }))
    }

    async fn renew_certificate(
        &self,
        _: Request<RenewCertificateRequest>,
    ) -> Result<Response<RenewCertificateResponse>, Status> {
        Err(Status::unimplemented("not used"))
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

/// In-process tonic mTLS server; the counter tracks heartbeats that got through.
async fn start_mtls_server(server_pki: &Pki) -> (SocketAddr, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let svc = AuditServiceServer::new(Mock(hits.clone()));
    let tls = server_pki.server_tls();
    tokio::spawn(async move {
        let _ = tonic::transport::Server::builder()
            .tls_config(tls)
            .unwrap()
            .add_service(svc)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await;
    });
    (addr, hits)
}

fn reporter(endpoint: String, tls: TlsConfig, dir: &tempfile::TempDir) -> Reporter {
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    Reporter::new(
        ClientConfig {
            endpoint,
            instance_id: "inst-1".into(),
            batch_size: 4,
            idle_poll: Duration::from_millis(10),
            heartbeat_interval: Duration::from_secs(30),
            backoff_initial: Duration::from_millis(10),
            backoff_max: Duration::from_millis(40),
            tls,
        },
        buffer,
    )
}

#[tokio::test]
async fn valid_identity_and_ca_root_connect() {
    let pki = Pki::new();
    let (addr, hits) = start_mtls_server(&pki).await;
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &pki, &pki);

    reporter(format!("https://{addr}"), tls, &dir)
        .connect()
        .await
        .unwrap();

    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn wrong_ca_root_is_rejected() {
    let pki = Pki::new();
    let other = Pki::new();
    let (addr, hits) = start_mtls_server(&pki).await;
    let dir = tempfile::tempdir().unwrap();
    // Valid client cert, but the agent trusts a different CA than the server's.
    let tls = Pki::client_files(dir.path(), &pki, &other);

    let res = reporter(format!("https://{addr}"), tls, &dir)
        .connect()
        .await;

    assert!(res.is_err(), "server cert from an untrusted CA must fail");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn client_cert_from_a_foreign_ca_is_rejected() {
    let pki = Pki::new();
    let other = Pki::new();
    let (addr, hits) = start_mtls_server(&pki).await;
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &other, &pki);

    let res = reporter(format!("https://{addr}"), tls, &dir)
        .connect()
        .await;

    assert!(res.is_err(), "server must reject a foreign client cert");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn missing_ca_root_file_fails_before_connecting() {
    let pki = Pki::new();
    let (addr, hits) = start_mtls_server(&pki).await;
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &pki, &pki);
    std::fs::remove_file(&tls.ca_cert).unwrap();

    let res = reporter(format!("https://{addr}"), tls, &dir)
        .connect()
        .await;

    assert!(matches!(res, Err(ClientError::TlsFile { .. })), "{res:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plaintext_endpoint_is_refused() {
    let pki = Pki::new();
    let (addr, hits) = start_mtls_server(&pki).await;
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &pki, &pki);

    let res = reporter(format!("http://{addr}"), tls, &dir)
        .connect()
        .await;

    assert!(
        matches!(res, Err(ClientError::InsecureEndpoint(_))),
        "{res:?}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}
