mod common;

use agent_core::pb::audit_service_server::{AuditService, AuditServiceServer};
use agent_core::pb::{
    AgentAction, AgentLogEntry, AgentOrder, AgentOrderState, AuditConfig, AuditEvent, AuditHealth,
    AuditSpecState, BaselineBatch, BaselineSummary, Category, DownloadAgentUpdateRequest,
    DownloadAgentUpdateResponse, ExclusionRule, FetchConfigRequest, GetAgentUpdateInfoRequest,
    GetAgentUpdateInfoResponse, HeartbeatRequest, HeartbeatResponse, InventoryBatch,
    RenewCertificateRequest, RenewCertificateResponse, ReportInventorySummary, ReportLogsBatch,
    ReportLogsSummary, ReportSummary, RestartBlocker,
};
use agent_core::{
    batch_baseline, send_baseline_snapshot, AsyncBuffer, AuditHealthProvider, AuditSpecProvider,
    BaselineGroup, BaselineSendOutcome, ClientConfig, DiskBuffer, HeartbeatObserver, LogBuffer,
    LogEntry, MockSource, OrderLedger, RemoteActions, Reporter, Secret, SharedCategories,
    SharedExclusions, Source, SqlAuth, SqlConnection, TlsConfig,
};
use common::Pki;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tonic::{Request, Response, Status, Streaming};

#[derive(Default)]
struct State {
    received: Mutex<Vec<AuditEvent>>,
    logs: Mutex<Vec<AgentLogEntry>>,
    heartbeats: Mutex<Vec<HeartbeatRequest>>,
    fail_first: AtomicUsize,
    fail_heartbeats_after: AtomicUsize,
    summary_override: Mutex<Option<(u64, u64)>>,
    apply_version: Mutex<String>,
    config: Mutex<AuditConfig>,
    fail_config: AtomicBool,
    fetches: AtomicUsize,
    config_changed: AtomicBool,
    order: Mutex<Option<agent_core::pb::AgentOrder>>,
    baseline_batches: Mutex<Vec<BaselineBatch>>,
    baseline_calls: AtomicUsize,
    baseline_unimplemented: AtomicBool,
}

struct Mock(Arc<State>);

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
        let left = self.0.fail_first.load(Ordering::SeqCst);
        if left > 0 {
            self.0.fail_first.store(left - 1, Ordering::SeqCst);
            return Err(Status::internal("boom"));
        }
        let n = got.len() as u64;
        self.0.received.lock().unwrap().extend(got);
        let (accepted, rejected) = self.0.summary_override.lock().unwrap().unwrap_or((n, 0));
        Ok(Response::new(ReportSummary { accepted, rejected }))
    }

    async fn report_inventory(
        &self,
        _: Request<Streaming<InventoryBatch>>,
    ) -> Result<Response<ReportInventorySummary>, Status> {
        Err(Status::unimplemented("not used"))
    }

    async fn report_baseline(
        &self,
        request: Request<Streaming<BaselineBatch>>,
    ) -> Result<Response<BaselineSummary>, Status> {
        self.0.baseline_calls.fetch_add(1, Ordering::SeqCst);
        let mut stream = request.into_inner();
        let mut batches = Vec::new();
        while let Some(batch) = stream.message().await? {
            batches.push(batch);
        }
        if self.0.baseline_unimplemented.load(Ordering::SeqCst) {
            return Err(Status::unimplemented("baseline not supported"));
        }
        let items: i64 = batches
            .iter()
            .map(|b| i64::try_from(b.items.len()).unwrap_or(i64::MAX))
            .sum();
        self.0.baseline_batches.lock().unwrap().extend(batches);
        Ok(Response::new(BaselineSummary { items }))
    }

    async fn report_databases(
        &self,
        _request: Request<agent_core::pb::ReportDatabasesRequest>,
    ) -> Result<Response<agent_core::pb::ReportDatabasesResponse>, Status> {
        Ok(Response::new(Default::default()))
    }

    async fn report_logs(
        &self,
        request: Request<Streaming<ReportLogsBatch>>,
    ) -> Result<Response<ReportLogsSummary>, Status> {
        let mut stream = request.into_inner();
        let mut accepted = 0u64;
        while let Some(batch) = stream.message().await? {
            if batch.instance_id != "inst-1" {
                return Err(Status::invalid_argument("unexpected instance"));
            }
            accepted += batch.entries.len() as u64;
            self.0.logs.lock().unwrap().extend(batch.entries);
        }
        Ok(Response::new(ReportLogsSummary {
            accepted,
            dropped: 0,
        }))
    }

    async fn fetch_config(
        &self,
        _: Request<FetchConfigRequest>,
    ) -> Result<Response<AuditConfig>, Status> {
        self.0.fetches.fetch_add(1, Ordering::SeqCst);
        if self.0.fail_config.load(Ordering::SeqCst) {
            return Err(Status::internal("config boom"));
        }
        Ok(Response::new(self.0.config.lock().unwrap().clone()))
    }

    async fn heartbeat(
        &self,
        request: Request<HeartbeatRequest>,
    ) -> Result<Response<HeartbeatResponse>, Status> {
        let mut hb = self.0.heartbeats.lock().unwrap();
        hb.push(request.into_inner());
        let limit = self.0.fail_heartbeats_after.load(Ordering::SeqCst);
        if limit > 0 && hb.len() == limit + 1 {
            return Err(Status::internal("heartbeat boom"));
        }
        drop(hb);
        Ok(Response::new(HeartbeatResponse {
            config_changed: self.0.config_changed.swap(false, Ordering::SeqCst),
            apply_update_version: self.0.apply_version.lock().unwrap().clone(),
            order: self.0.order.lock().unwrap().clone(),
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

async fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition not reached in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn server_config_replaces_local_categories_and_exclusions_and_failure_keeps_them() {
    let (addr, state, tls, _keep) = start_server().await;
    let rule = ExclusionRule {
        id: "r1".into(),
        field: "principal".into(),
        pattern: "svc_*".into(),
        conditions: Vec::new(),
    };
    *state.config.lock().unwrap() = AuditConfig {
        instance_id: "inst-1".into(),
        categories: vec![Category::Login as i32, Category::Ddl as i32],
        exclusions: vec![rule.clone()],
        config_refresh_seconds: 0,
    };
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let exclusions = SharedExclusions::default();
    let categories = SharedCategories::new(vec![Category::Dml]);
    let mut config = cfg(addr, tls);
    config.heartbeat_interval = Duration::from_millis(20);
    let reporter = Reporter::new(config, buffer)
        .with_exclusions(exclusions.clone())
        .with_categories(categories.clone());
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move { reporter.run(rx).await });

    // The first successful fetch replaces the local initial values.
    wait_until(|| {
        categories.get() == vec![Category::Login, Category::Ddl]
            && exclusions.get() == vec![rule.clone()]
    })
    .await;

    // A failed fetch keeps the last known categories and exclusions.
    *state.config.lock().unwrap() = AuditConfig::default();
    state.fail_config.store(true, Ordering::SeqCst);
    state.config_changed.store(true, Ordering::SeqCst);
    let before = state.fetches.load(Ordering::SeqCst);
    wait_until(|| state.fetches.load(Ordering::SeqCst) > before).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(categories.get(), vec![Category::Login, Category::Ddl]);
    assert_eq!(exclusions.get(), vec![rule]);

    // An empty server list means all categories (and no exclusions).
    state.fail_config.store(false, Ordering::SeqCst);
    state.config_changed.store(true, Ordering::SeqCst);
    wait_until(|| categories.get().is_empty() && exclusions.get().is_empty()).await;
    assert!(agent_core::category_selected(
        &categories.get(),
        Category::Admin
    ));

    tx.send(true).unwrap();
    task.await.unwrap();
}

async fn start_server() -> (SocketAddr, Arc<State>, TlsConfig, tempfile::TempDir) {
    let pki = Pki::new();
    let dir = tempfile::tempdir().unwrap();
    let tls = Pki::client_files(dir.path(), &pki, &pki);
    let state = Arc::new(State::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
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

fn cfg(addr: SocketAddr, tls: TlsConfig) -> ClientConfig {
    ClientConfig {
        endpoint: format!("https://{addr}"),
        tls,
        instance_id: "inst-1".into(),
        batch_size: 4,
        idle_poll: Duration::from_millis(10),
        heartbeat_interval: Duration::from_secs(30),
        backoff_initial: Duration::from_millis(10),
        backoff_max: Duration::from_millis(40),
    }
}

async fn filled_buffer(dir: &tempfile::TempDir, n: u64) -> (AsyncBuffer, Vec<AuditEvent>) {
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let mut src = MockSource::new("inst-1", 100, Some(n));
    let batch = src.next_batch().await.unwrap().unwrap();
    buffer.append(batch.clone()).await.unwrap();
    (buffer, batch)
}

#[tokio::test]
async fn flush_sends_events_heartbeats_and_acks() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, sent) = filled_buffer(&dir, 3).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer.clone());

    let mut client = reporter.connect().await.unwrap();
    let n = reporter.flush_once(&mut client).await.unwrap();

    assert_eq!(n, 3);
    assert_eq!(*state.received.lock().unwrap(), sent);
    assert_eq!(buffer.len().await.unwrap(), 0);
    {
        let hb = state.heartbeats.lock().unwrap();
        assert_eq!(hb.len(), 1);
        assert_eq!(hb[0].instance_id, "inst-1");
        assert_eq!(hb[0].agent_version, agent_core::VERSION);
    }
    // Nothing left: a further flush is a no-op.
    assert_eq!(reporter.flush_once(&mut client).await.unwrap(), 0);
}

#[tokio::test]
async fn buffered_logs_are_shipped_and_acked() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let logs = LogBuffer::new(10, 1 << 20);
    logs.push(LogEntry::new(1, "info", "agent_core::client", "hello"));
    logs.push(LogEntry::new(2, "warn", "agent_core::buffer", "world"));
    let reporter = Reporter::new(cfg(addr, tls), buffer).with_logs(logs.clone());

    let mut client = reporter.connect().await.unwrap();
    assert_eq!(reporter.flush_logs_once(&mut client).await.unwrap(), 2);
    assert_eq!(reporter.flush_logs_once(&mut client).await.unwrap(), 0);

    let shipped = state.logs.lock().unwrap();
    assert_eq!(shipped.len(), 2);
    assert_eq!(shipped[0].message, "hello");
    assert_eq!(shipped[1].level, "warn");
    drop(shipped);
    assert!(logs.is_empty());
}

#[tokio::test]
async fn heartbeat_observer_sees_the_named_apply_version() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = seen.clone();
    let reporter = Reporter::new(cfg(addr, tls), buffer).with_heartbeat_observer(
        HeartbeatObserver::new(move |named| sink.lock().unwrap().push(named.to_string())),
    );

    let mut client = reporter.connect().await.unwrap();
    *state.apply_version.lock().unwrap() = "0.2.0".into();
    reporter.heartbeat(&mut client).await.unwrap();

    assert_eq!(
        *seen.lock().unwrap(),
        vec![String::new(), "0.2.0".to_string()]
    );
}

#[tokio::test]
async fn server_error_keeps_events_buffered() {
    let (addr, state, tls, _keep) = start_server().await;
    state.fail_first.store(1, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let (buffer, sent) = filled_buffer(&dir, 3).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer.clone());

    let mut client = reporter.connect().await.unwrap();
    assert!(reporter.flush_once(&mut client).await.is_err());
    assert_eq!(buffer.len().await.unwrap(), 3);
    assert!(state.received.lock().unwrap().is_empty());

    // Retry after the failure delivers the same events in order.
    reporter.flush_once(&mut client).await.unwrap();
    assert_eq!(*state.received.lock().unwrap(), sent);
    assert_eq!(buffer.len().await.unwrap(), 0);
}

#[tokio::test]
async fn inconsistent_summary_keeps_events_and_rejected_are_acked() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 3).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer.clone());
    let mut client = reporter.connect().await.unwrap();

    *state.summary_override.lock().unwrap() = Some((1, 0));
    assert!(reporter.flush_once(&mut client).await.is_err());
    assert_eq!(buffer.len().await.unwrap(), 3);

    *state.summary_override.lock().unwrap() = Some((2, 1));
    assert_eq!(reporter.flush_once(&mut client).await.unwrap(), 3);
    assert_eq!(buffer.len().await.unwrap(), 0);
}

#[tokio::test]
async fn run_sends_periodic_heartbeats_while_connected() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let mut config = cfg(addr, tls);
    config.heartbeat_interval = Duration::from_millis(50);
    let reporter = Reporter::new(config, buffer);
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move { reporter.run(rx).await });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while state.heartbeats.lock().unwrap().len() < 3 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no periodic heartbeats"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tx.send(true).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn heartbeat_error_triggers_reconnect() {
    let (addr, state, tls, _keep) = start_server().await;
    // Heartbeat #1 is the connect-time one; #2 (first periodic) fails.
    state.fail_heartbeats_after.store(1, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let (buffer, sent) = filled_buffer(&dir, 3).await;
    let mut config = cfg(addr, tls);
    config.heartbeat_interval = Duration::from_millis(50);
    let reporter = Reporter::new(config, buffer.clone());
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move { reporter.run(rx).await });

    // After the failure the session reconnects (a new connect-time heartbeat) and keeps going.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while state.heartbeats.lock().unwrap().len() < 4 {
        assert!(tokio::time::Instant::now() < deadline, "no reconnect");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tx.send(true).unwrap();
    task.await.unwrap();

    assert_eq!(*state.received.lock().unwrap(), sent);
    assert_eq!(buffer.len().await.unwrap(), 0);
}

#[tokio::test]
async fn connect_fails_when_controld_is_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 2).await;
    let pki = Pki::new();
    let tls = Pki::client_files(dir.path(), &pki, &pki);
    let reporter = Reporter::new(cfg(addr, tls), buffer.clone());

    assert!(reporter.connect().await.is_err());
    assert_eq!(buffer.len().await.unwrap(), 2);
}

#[tokio::test]
async fn run_pipeline_retries_with_backoff_until_all_events_delivered() {
    let (addr, state, tls, _keep) = start_server().await;
    state.fail_first.store(2, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let mut src = MockSource::new("inst-1", 3, Some(10));
    let mut expected = Vec::new();
    while let Some(batch) = src.next_batch().await.unwrap() {
        expected.extend(batch.clone());
        buffer.append(batch).await.unwrap();
    }

    let reporter = Reporter::new(cfg(addr, tls), buffer.clone());
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move { reporter.run(rx).await });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while buffer.len().await.unwrap() > 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "buffer never drained"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tx.send(true).unwrap();
    task.await.unwrap();

    assert_eq!(*state.received.lock().unwrap(), expected);
}

#[tokio::test]
async fn heartbeat_carries_the_audit_health_of_the_provider() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let reporter = Reporter::new(cfg(addr, tls), buffer).with_audit_health(
        AuditHealthProvider::new(|| async {
            vec![AuditHealth {
                path: "D:\\Audit\\*.sqlaudit".into(),
                enabled: Some(false),
                last_error_code: Some(33224),
                ..Default::default()
            }]
        }),
    );

    let _client = reporter.connect().await.unwrap();

    let hb = state.heartbeats.lock().unwrap();
    assert_eq!(hb.len(), 1);
    assert_eq!(hb[0].audit_health.len(), 1);
    assert_eq!(hb[0].audit_health[0].path, "D:\\Audit\\*.sqlaudit");
    assert_eq!(hb[0].audit_health[0].enabled, Some(false));
    assert_eq!(hb[0].audit_health[0].last_error_code, Some(33224));
    assert_eq!(hb[0].audit_health[0].disk_free_bytes, None);
}

#[tokio::test]
async fn heartbeat_without_a_provider_sends_no_health() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let reporter = Reporter::new(cfg(addr, tls), buffer);

    let _client = reporter.connect().await.unwrap();

    assert!(state.heartbeats.lock().unwrap()[0].audit_health.is_empty());
}

#[tokio::test]
async fn heartbeat_carries_the_audit_spec_state_only_with_a_provider() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let plain = Reporter::new(cfg(addr, tls.clone()), buffer.clone());
    let _c = plain.connect().await.unwrap();
    assert_eq!(state.heartbeats.lock().unwrap()[0].audit_spec_state, None);

    let reporter =
        Reporter::new(cfg(addr, tls), buffer).with_audit_spec(AuditSpecProvider::new(|| async {
            Some(AuditSpecState {
                config_error_code: Some(229),
                ..Default::default()
            })
        }));
    let _client = reporter.connect().await.unwrap();

    let hb = state.heartbeats.lock().unwrap();
    assert_eq!(hb.len(), 2);
    assert_eq!(
        hb[1].audit_spec_state.as_ref().unwrap().config_error_code,
        Some(229)
    );
}

#[tokio::test]
async fn heartbeat_omits_the_audit_spec_state_when_nothing_was_collected() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let buffer = AsyncBuffer::new(DiskBuffer::open(dir.path().join("b"), 1 << 20).unwrap());
    let reporter = Reporter::new(cfg(addr, tls), buffer)
        .with_audit_spec(AuditSpecProvider::new(|| async { None }));

    let _client = reporter.connect().await.unwrap();

    assert_eq!(state.heartbeats.lock().unwrap()[0].audit_spec_state, None);
}

fn reports(state: &State) -> Vec<(String, AgentOrderState)> {
    let heartbeats = state.heartbeats.lock().unwrap();
    heartbeats
        .iter()
        .filter_map(|hb| hb.order_report.as_ref())
        .map(|report| (report.id.clone(), report.state()))
        .collect()
}

fn order(id: &str, action: AgentAction) -> Option<AgentOrder> {
    Some(AgentOrder {
        id: id.into(),
        action: action as i32,
    })
}

#[tokio::test]
async fn restart_order_is_acknowledged_then_run_once_across_processes() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 2).await;
    let ledger = dir.path().join("order.json");
    let restarts = Arc::new(AtomicUsize::new(0));
    let start = |started| {
        let count = restarts.clone();
        Reporter::new(cfg(addr, tls.clone()), buffer.clone()).with_remote_actions(
            RemoteActions::new(OrderLedger::open(&ledger), started).with_restart(
                Arc::new(|| Ok(())),
                move || {
                    count.fetch_add(1, Ordering::SeqCst);
                },
            ),
        )
    };
    *state.order.lock().unwrap() = order("o-1", AgentAction::Restart);
    let first = start(1_000);
    let mut client = first.connect().await.unwrap();
    first.heartbeat(&mut client).await.unwrap();

    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    {
        let heartbeats = state.heartbeats.lock().unwrap();
        assert_eq!(
            heartbeats[0].supported_actions().collect::<Vec<_>>(),
            vec![AgentAction::Restart]
        );
        assert_eq!(heartbeats[0].started_unix_ms, 1_000);
        assert_eq!(heartbeats[0].os, std::env::consts::OS);
    }
    assert!(reports(&state).contains(&("o-1".into(), AgentOrderState::Received)));
    assert!(!reports(&state).contains(&("o-1".into(), AgentOrderState::Done)));
    // Buffered events are untouched by the order.
    assert_eq!(buffer.len().await.unwrap(), 2);

    // The next process reports it done and never runs the same id again.
    let second = start(2_000);
    let mut client = second.connect().await.unwrap();
    second.heartbeat(&mut client).await.unwrap();
    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    assert_eq!(
        reports(&state).last(),
        Some(&("o-1".into(), AgentOrderState::Done))
    );
}

#[tokio::test]
async fn an_agent_not_running_as_a_service_never_restarts() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer).with_remote_actions(RemoteActions::new(
        OrderLedger::open(dir.path().join("order.json")),
        1,
    ));
    *state.order.lock().unwrap() = order("o-1", AgentAction::Restart);
    let mut client = reporter.connect().await.unwrap();
    reporter.heartbeat(&mut client).await.unwrap();

    assert!(state.heartbeats.lock().unwrap()[0]
        .supported_actions
        .is_empty());
    assert!(reports(&state).is_empty());
}

#[tokio::test]
async fn an_unverified_service_manager_is_not_offered_a_restart() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer).with_remote_actions(
        RemoteActions::new(OrderLedger::open(dir.path().join("order.json")), 1).with_restart(
            Arc::new(|| Err(RestartBlocker::RecoveryNotConfigured)),
            || panic!("must not restart"),
        ),
    );
    *state.order.lock().unwrap() = order("o-1", AgentAction::Restart);
    let mut client = reporter.connect().await.unwrap();
    reporter.heartbeat(&mut client).await.unwrap();

    let heartbeats = state.heartbeats.lock().unwrap();
    assert!(heartbeats[0].supported_actions.is_empty());
    assert_eq!(
        heartbeats[0].restart_blocker(),
        RestartBlocker::RecoveryNotConfigured
    );
    assert!(heartbeats.iter().all(|hb| hb.order_report.is_none()));
}

fn baseline_groups() -> Vec<BaselineGroup> {
    vec![
        BaselineGroup {
            section: "server_config".into(),
            database_name: String::new(),
            items: vec![
                agent_core::pb::BaselineItem {
                    key: "xp_cmdshell".into(),
                    value: r#"{"value":0,"value_in_use":0,"is_dynamic":true,"is_advanced":true}"#
                        .into(),
                },
                agent_core::pb::BaselineItem {
                    key: "max degree of parallelism".into(),
                    value: r#"{"value":0,"value_in_use":0,"is_dynamic":true,"is_advanced":true}"#
                        .into(),
                },
            ],
        },
        BaselineGroup {
            section: "db_roles".into(),
            database_name: "TestDb".into(),
            items: vec![agent_core::pb::BaselineItem {
                key: r#"["db_datareader","app"]"#.into(),
                value: r#"{"role":"db_datareader","member":"app"}"#.into(),
            }],
        },
    ]
}

#[tokio::test]
async fn baseline_snapshot_streams_batches_in_order_and_marks_only_the_last_complete() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer);
    let mut client = reporter.connect().await.unwrap();
    let groups = baseline_groups();
    let expected = batch_baseline("inst-1", &groups).unwrap();
    let logged = AtomicBool::new(false);

    let outcome = send_baseline_snapshot(&mut client, "inst-1", &groups, &logged).await;

    assert_eq!(
        outcome,
        BaselineSendOutcome::Sent {
            items: 3,
            batches: expected.len(),
        }
    );
    assert_eq!(*state.baseline_batches.lock().unwrap(), expected);
    let received = state.baseline_batches.lock().unwrap();
    assert_eq!(received.len(), 2);
    assert!(!received[0].complete);
    assert!(received[1].complete);
    assert_eq!(received[0].section, "server_config");
    assert_eq!(received[1].database_name, "TestDb");
    assert!(!logged.load(Ordering::SeqCst));
}

#[tokio::test]
async fn baseline_unimplemented_is_skipped_and_logged_once() {
    let (addr, state, tls, _keep) = start_server().await;
    state.baseline_unimplemented.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer);
    let mut client = reporter.connect().await.unwrap();
    let groups = baseline_groups();
    let logged = AtomicBool::new(false);

    let first = send_baseline_snapshot(&mut client, "inst-1", &groups, &logged).await;
    let second = send_baseline_snapshot(&mut client, "inst-1", &groups, &logged).await;

    assert_eq!(first, BaselineSendOutcome::Unimplemented);
    assert_eq!(second, BaselineSendOutcome::Unimplemented);
    assert!(logged.load(Ordering::SeqCst));
    assert_eq!(state.baseline_calls.load(Ordering::SeqCst), 2);
    assert!(state.baseline_batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn baseline_cap_failure_sends_nothing() {
    let (addr, state, tls, _keep) = start_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (buffer, _) = filled_buffer(&dir, 1).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer);
    let mut client = reporter.connect().await.unwrap();
    let groups = vec![BaselineGroup {
        section: "logins".into(),
        database_name: String::new(),
        items: vec![agent_core::pb::BaselineItem {
            key: "k".repeat(agent_core::BASELINE_MAX_KEY_BYTES + 1),
            value: "{}".into(),
        }],
    }];
    let logged = AtomicBool::new(false);

    let outcome = send_baseline_snapshot(&mut client, "inst-1", &groups, &logged).await;

    assert_eq!(outcome, BaselineSendOutcome::Failed);
    assert_eq!(state.baseline_calls.load(Ordering::SeqCst), 0);
    assert!(state.baseline_batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn baseline_read_failure_does_not_block_event_delivery() {
    let (addr, state, tls, _keep) = start_server().await;
    let closed_port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let connection = SqlConnection::Direct {
        host: "127.0.0.1".into(),
        port: closed_port,
        auth: SqlAuth::Sql {
            user: "agent".into(),
            password: Secret::new("unused"),
        },
        trust_cert: true,
    };
    let dir = tempfile::tempdir().unwrap();
    let (buffer, sent) = filled_buffer(&dir, 3).await;
    let reporter = Reporter::new(cfg(addr, tls), buffer.clone()).with_baseline(connection);
    let (tx, rx) = watch::channel(false);
    let task = tokio::spawn(async move { reporter.run(rx).await });

    wait_until(|| state.received.lock().unwrap().len() == sent.len()).await;
    assert_eq!(*state.received.lock().unwrap(), sent);
    assert_eq!(buffer.len().await.unwrap(), 0);
    tx.send(true).unwrap();
    task.await.unwrap();
}
