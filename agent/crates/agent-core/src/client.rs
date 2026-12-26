//! gRPC reporter: streams buffered events to controld and acks them on acceptance.
//!
//! The channel is always mutual TLS (A3/A8): the agent presents its client certificate
//! and trusts only the control plane's CA. There is no plaintext mode.

use crate::audit_health::AuditHealthProvider;
use crate::audit_spec::AuditSpecProvider;
use crate::buffer::{AsyncBuffer, BufferError};
use crate::categories::{from_proto, SharedCategories};
use crate::exclusions::{clamp_refresh, SharedExclusions, DEFAULT_REFRESH};
use crate::logs::{LogBuffer, LOG_BATCH_ENTRIES, LOG_FLUSH_ENTRIES};
use crate::orders::RemoteActions;
use crate::pb::audit_service_client::AuditServiceClient;
use crate::pb::{
    AgentAction, AuditConfig, AuditEvent, DatabaseState, DatabaseStatus, FetchConfigRequest,
    HeartbeatRequest, RenewCertificateRequest, ReportDatabasesRequest, ReportLogsBatch,
    RestartBlocker,
};
use crate::renewal::{
    generate_csr, install_renewal, parse_client_certificate, renewal_check_delay, renewal_needed,
    validate_renewal_response, RenewalError, RENEWAL_TIMEOUT,
};
use crate::sqlserver::SqlConnection;
use crate::sqlserver_baseline::{
    read_baseline_snapshot, send_baseline_snapshot, BaselineSendOutcome, BASELINE_INTERVAL,
};
use crate::sqlserver_inventory::{
    batch_inventory, read_all_inventories, INVENTORY_BATCH_TABLES, INVENTORY_INTERVAL,
    INVENTORY_TIMEOUT,
};
use hyper_util::rt::TokioIo;
use prost::Message;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity, Uri};
use tower::service_fn;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const ADDRESS_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Default wait between heartbeats on a live connection (controld treats an agent as
/// online for 2 minutes after its last one).
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

/// Wait between agent-log reports on a live connection.
const LOG_FLUSH_INTERVAL: Duration = Duration::from_secs(5);

/// Matches controld's gRPC receive limit, used as the byte budget of one
/// `ReportEvents` call.
const MAX_REPORT_BYTES: usize = 4 * 1024 * 1024;

/// Number of leading events whose encoded size fits in `max_bytes`. The first
/// event is always included, so one oversized event cannot block the queue.
fn fit_batch(events: &[AuditEvent], max_bytes: usize) -> usize {
    let mut total = 0usize;
    for (i, event) in events.iter().enumerate() {
        let len = event.encoded_len();
        if i > 0 && total.saturating_add(len) > max_bytes {
            return i;
        }
        total = total.saturating_add(len);
    }
    events.len()
}

/// Joins an error and every `source()` cause as `outer: inner: root`.
fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        source = cause.source();
    }
    out
}

/// Connector failures before the TLS handshake.
#[derive(Debug)]
enum ConnectorError {
    NoHost,
    NoAddresses {
        host: String,
        port: u16,
    },
    Resolve {
        host: String,
        port: u16,
        source: std::io::Error,
    },
    AllFailed(Vec<(SocketAddr, String)>),
}

impl fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHost => f.write_str("endpoint URI has no host"),
            Self::NoAddresses { host, port } => {
                write!(f, "no addresses resolved for {host}:{port}")
            }
            Self::Resolve { host, port, .. } => write!(f, "resolve {host}:{port}"),
            Self::AllFailed(failures) => {
                let rendered: Vec<String> = failures
                    .iter()
                    .map(|(addr, err)| format!("{addr}: {err}"))
                    .collect();
                f.write_str(&rendered.join("; "))
            }
        }
    }
}

impl std::error::Error for ConnectorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Resolve { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn is_ipv6_link_local(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(_) => false,
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// IPv4 first, then non-link-local IPv6, then link-local IPv6, preserving lookup
/// order within each group and dropping duplicates.
fn order_addresses(addrs: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    fn rank(addr: &SocketAddr) -> u8 {
        match addr.ip() {
            IpAddr::V4(_) => 0,
            ip if is_ipv6_link_local(ip) => 2,
            IpAddr::V6(_) => 1,
        }
    }

    let mut unique = Vec::new();
    for addr in addrs {
        if !unique.contains(&addr) {
            unique.push(addr);
        }
    }
    unique.sort_by_key(rank);
    unique
}

async fn connect_uri(uri: Uri) -> Result<TokioIo<TcpStream>, ConnectorError> {
    let host = uri.host().ok_or(ConnectorError::NoHost)?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = uri.port_u16().unwrap_or(443);
    let resolved = tokio::net::lookup_host((host, port))
        .await
        .map_err(|source| ConnectorError::Resolve {
            host: host.to_string(),
            port,
            source,
        })?;
    let addresses = order_addresses(resolved);
    if addresses.is_empty() {
        return Err(ConnectorError::NoAddresses {
            host: host.to_string(),
            port,
        });
    }
    let mut failures = Vec::new();
    for addr in addresses {
        match tokio::time::timeout(ADDRESS_CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(TokioIo::new(stream));
            }
            Ok(Err(err)) => failures.push((addr, err.to_string())),
            Err(_) => failures.push((
                addr,
                format!("timed out after {}s", ADDRESS_CONNECT_TIMEOUT.as_secs()),
            )),
        }
    }
    Err(ConnectorError::AllFailed(failures))
}

/// Reporter failures. All of them leave unacked events in the buffer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Could not establish the channel.
    #[error("connect failed: {}", format_error_chain(.0))]
    Connect(#[from] tonic::transport::Error),
    /// A certificate or key file could not be read.
    #[error("read TLS file {path}: {source}")]
    TlsFile {
        path: String,
        source: std::io::Error,
    },
    /// The endpoint is not `https://`; plaintext is never used.
    #[error("endpoint must use https:// (mTLS is mandatory): {0}")]
    InsecureEndpoint(String),
    /// The server answered with an error status.
    #[error("rpc failed: {0}")]
    Rpc(Box<tonic::Status>),
    /// Buffer failure.
    #[error(transparent)]
    Buffer(#[from] BufferError),
    /// The summary does not account for every event sent, so nothing is acked.
    #[error("summary accounts for {accounted} of {sent} events")]
    SummaryMismatch { sent: usize, accounted: u64 },
}

impl From<tonic::Status> for ClientError {
    fn from(s: tonic::Status) -> Self {
        Self::Rpc(Box::new(s))
    }
}

/// mTLS material, the files written by `controld issue-agent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsConfig {
    /// Client certificate (`client.crt`).
    pub client_cert: PathBuf,
    /// Client private key (`client.key`).
    pub client_key: PathBuf,
    /// CA that signed the controld server certificate (`ca.crt`).
    pub ca_cert: PathBuf,
    /// Name to verify against the server certificate SAN; the endpoint host when `None`.
    pub domain: Option<String>,
}

impl TlsConfig {
    async fn load(&self) -> Result<ClientTlsConfig, ClientError> {
        let ca = read_file(&self.ca_cert).await?;
        let cert = read_file(&self.client_cert).await?;
        let key = read_file(&self.client_key).await?;
        let mut tls = ClientTlsConfig::new()
            .ca_certificate(Certificate::from_pem(ca))
            .identity(Identity::from_pem(cert, key));
        if let Some(domain) = &self.domain {
            tls = tls.domain_name(domain.clone());
        }
        Ok(tls)
    }
}

async fn read_file(path: &Path) -> Result<Vec<u8>, ClientError> {
    tokio::fs::read(path)
        .await
        .map_err(|source| ClientError::TlsFile {
            path: path.display().to_string(),
            source,
        })
}

pub(crate) async fn open_channel(endpoint: &str, tls: &TlsConfig) -> Result<Channel, ClientError> {
    // tonic enables rustls/ring, tiberius enables rustls/aws_lc_rs: set one process default.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let tls = tls.load().await?;
    Ok(Endpoint::from_shared(endpoint.to_string())?
        .tls_config(tls)?
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .connect_with_connector(service_fn(connect_uri))
        .await?)
}

/// Opens the mTLS channel to controld and drops it: checks files, handshake and trust,
/// sends no events and no heartbeat.
pub async fn probe_endpoint(endpoint: &str, tls: &TlsConfig) -> Result<(), ClientError> {
    if !endpoint.starts_with("https://") {
        return Err(ClientError::InsecureEndpoint(endpoint.to_string()));
    }
    open_channel(endpoint, tls).await.map(drop)
}

/// Reporter settings.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// controld address, e.g. `https://127.0.0.1:9443`.
    pub endpoint: String,
    pub tls: TlsConfig,
    pub instance_id: String,
    /// Max events per `ReportEvents` stream.
    pub batch_size: usize,
    /// Wait between checks when the buffer is empty.
    pub idle_poll: Duration,
    /// Wait between heartbeats while connected; [`HEARTBEAT_INTERVAL`] by default.
    pub heartbeat_interval: Duration,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
}

/// Deterministic exponential backoff, bounded by `max`.
#[derive(Debug, Clone)]
pub struct Backoff {
    initial: Duration,
    max: Duration,
    attempt: u32,
}

impl Backoff {
    pub fn new(initial: Duration, max: Duration) -> Self {
        Self {
            initial,
            max,
            attempt: 0,
        }
    }

    /// Returns the next delay and advances the sequence.
    pub fn next_delay(&mut self) -> Duration {
        let factor = 1u32.checked_shl(self.attempt).unwrap_or(u32::MAX);
        self.attempt = self.attempt.saturating_add(1);
        self.initial.saturating_mul(factor).min(self.max)
    }

    /// Restarts the sequence after a success.
    pub fn reset(&mut self) {
        self.attempt = 0;
    }
}

#[derive(Debug, Default)]
struct InventoryState {
    classification_warned: AtomicBool,
    unimplemented_logged: AtomicBool,
}

#[derive(Debug, Clone)]
struct InventoryReporter {
    connection: SqlConnection,
    state: Arc<InventoryState>,
}

#[derive(Debug, Default)]
struct BaselineState {
    unimplemented_logged: AtomicBool,
}

#[derive(Debug, Clone)]
struct BaselineReporter {
    connection: SqlConnection,
    state: Arc<BaselineState>,
}

#[derive(Debug, Default)]
struct RenewalState {
    unimplemented_logged: AtomicBool,
    next_check: Mutex<Option<tokio::time::Instant>>,
}

impl RenewalState {
    fn due(&self, now: tokio::time::Instant) -> bool {
        let next = self
            .next_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match *next {
            None => true,
            Some(at) => now >= at,
        }
    }

    fn schedule_next(&self, now: tokio::time::Instant) {
        let mut next = self
            .next_check
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *next = Some(now + renewal_check_delay(jitter_seed()));
    }
}

fn jitter_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// Streams the buffer to controld.
#[derive(Debug, Clone)]
pub struct Reporter {
    cfg: ClientConfig,
    buffer: AsyncBuffer,
    exclusions: SharedExclusions,
    categories: SharedCategories,
    inventory: Option<InventoryReporter>,
    baseline: Option<BaselineReporter>,
    renewal: Arc<RenewalState>,
    heartbeat_observer: Option<HeartbeatObserver>,
    audit_health: Option<AuditHealthProvider>,
    audit_spec: Option<AuditSpecProvider>,
    logs: Option<LogBuffer>,
    actions: Option<RemoteActions>,
}

/// Callback run after every successful heartbeat with the `apply_update_version`
/// of the response (empty when the operator named none).
#[derive(Clone)]
pub struct HeartbeatObserver(Arc<dyn Fn(&str) + Send + Sync>);

impl HeartbeatObserver {
    pub fn new(callback: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }
}

impl std::fmt::Debug for HeartbeatObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeartbeatObserver")
    }
}

impl Reporter {
    pub fn new(cfg: ClientConfig, buffer: AsyncBuffer) -> Self {
        Self {
            cfg,
            buffer,
            exclusions: SharedExclusions::default(),
            categories: SharedCategories::default(),
            inventory: None,
            baseline: None,
            renewal: Arc::new(RenewalState::default()),
            heartbeat_observer: None,
            audit_health: None,
            audit_spec: None,
            logs: None,
            actions: None,
        }
    }

    /// Ships the agent's own buffered log lines over this reporter's mTLS
    /// connection.
    #[must_use]
    pub fn with_logs(mut self, logs: LogBuffer) -> Self {
        self.logs = Some(logs);
        self
    }

    /// Adds the audit health from `provider` to every heartbeat.
    #[must_use]
    pub fn with_audit_health(mut self, provider: AuditHealthProvider) -> Self {
        self.audit_health = Some(provider);
        self
    }

    /// Adds the audit specification state from `provider` to every heartbeat.
    #[must_use]
    pub fn with_audit_spec(mut self, provider: AuditSpecProvider) -> Self {
        self.audit_spec = Some(provider);
        self
    }

    /// Calls `observer` after every successful heartbeat.
    #[must_use]
    pub fn with_heartbeat_observer(mut self, observer: HeartbeatObserver) -> Self {
        self.heartbeat_observer = Some(observer);
        self
    }

    /// Advertises and runs controld's remote orders.
    #[must_use]
    pub fn with_remote_actions(mut self, actions: RemoteActions) -> Self {
        self.actions = Some(actions);
        self
    }

    /// The actions this reporter can carry out, and why it cannot restart.
    async fn supported_actions(&self) -> (Vec<AgentAction>, RestartBlocker) {
        let Some(actions) = &self.actions else {
            return (Vec::new(), RestartBlocker::Unspecified);
        };
        let asked = actions.clone();
        let blocker = tokio::task::spawn_blocking(move || asked.restart_blocker())
            .await
            .unwrap_or(RestartBlocker::RecoveryUnverified);
        let mut supported = Vec::new();
        if blocker == RestartBlocker::Unspecified {
            supported.push(AgentAction::Restart);
        }
        if self.inventory.is_some() {
            supported.push(AgentAction::ReadInventory);
        }
        (supported, blocker)
    }

    /// Publishes the exclusion rules fetched from controld into `exclusions`.
    #[must_use]
    pub fn with_exclusions(mut self, exclusions: SharedExclusions) -> Self {
        self.exclusions = exclusions;
        self
    }

    /// Publishes the instance categories fetched from controld into `categories`.
    #[must_use]
    pub fn with_categories(mut self, categories: SharedCategories) -> Self {
        self.categories = categories;
        self
    }

    /// Sends read-only SQL Server baseline snapshots over this reporter's mTLS
    /// connection after the first config/heartbeat cycle and every 6 hours.
    #[must_use]
    pub fn with_baseline(mut self, connection: SqlConnection) -> Self {
        self.baseline = Some(BaselineReporter {
            connection,
            state: Arc::new(BaselineState::default()),
        });
        self
    }

    /// Sends read-only SQL Server table-inventory snapshots over this reporter's
    /// mTLS connection after the first config/heartbeat cycle and every 6 hours.
    #[must_use]
    pub fn with_inventory(mut self, connection: SqlConnection) -> Self {
        self.inventory = Some(InventoryReporter {
            connection,
            state: Arc::new(InventoryState::default()),
        });
        self
    }

    /// Calls `FetchConfig`.
    pub async fn fetch_config(
        &self,
        client: &mut AuditServiceClient<Channel>,
    ) -> Result<AuditConfig, ClientError> {
        Ok(client
            .fetch_config(FetchConfigRequest {
                instance_id: self.cfg.instance_id.clone(),
            })
            .await?
            .into_inner())
    }

    /// Fetches the config and publishes its exclusions; returns the wait until the next
    /// refresh. A failure is not fatal (the last known rules stay in force): it is
    /// logged and the refresh is retried after the default interval.
    async fn refresh_config(&self, client: &mut AuditServiceClient<Channel>) -> Duration {
        match self.fetch_config(client).await {
            Ok(config) => {
                let rules = config.exclusions;
                let count = rules.len();
                for rule in &rules {
                    tracing::debug!(
                        instance_id = %self.cfg.instance_id,
                        field = %rule.field,
                        pattern = %rule.pattern,
                        conditions = ?rule.conditions,
                        "exclusion rule"
                    );
                }
                if self.exclusions.set(rules) {
                    tracing::info!(
                        instance_id = %self.cfg.instance_id,
                        "exclusions updated: {count} rules"
                    );
                }
                let categories = from_proto(&config.categories);
                let category_count = categories.len();
                if self.categories.set(categories) {
                    tracing::info!(
                        instance_id = %self.cfg.instance_id,
                        "categories updated: {category_count} categories"
                    );
                }
                clamp_refresh(config.config_refresh_seconds)
            }
            Err(error) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    error = %error,
                    "fetching config failed; keeping the current categories and exclusions"
                );
                DEFAULT_REFRESH
            }
        }
    }

    /// Reads and sends a read-only server baseline snapshot. A read failure is
    /// logged and retried on the next 6-hour cycle; a send failure or an
    /// `Unimplemented` control plane never interrupts event delivery.
    async fn report_baseline(&self, client: &mut AuditServiceClient<Channel>) {
        let Some(baseline) = self.baseline.as_ref() else {
            return;
        };
        let groups = match read_baseline_snapshot(&baseline.connection).await {
            Ok(groups) => groups,
            Err(error) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    error = %error,
                    "baseline read failed; will retry next cycle"
                );
                return;
            }
        };
        let outcome = send_baseline_snapshot(
            client,
            &self.cfg.instance_id,
            &groups,
            &baseline.state.unimplemented_logged,
        )
        .await;
        if let BaselineSendOutcome::Sent { items, batches } = outcome {
            tracing::debug!(
                instance_id = %self.cfg.instance_id,
                batches,
                items,
                "baseline reported"
            );
        }
    }

    /// Reads and sends the inventory snapshot of every readable user database,
    /// then the list of all databases with what could be read. A failure is
    /// logged without payloads and retried on the next cycle; an
    /// `Unimplemented` control plane is logged once at info and skipped.
    async fn report_inventory(&self, client: &mut AuditServiceClient<Channel>) {
        let Some(inventory) = self.inventory.as_ref() else {
            return;
        };
        let snapshots = match read_all_inventories(
            &inventory.connection,
            &self.cfg.instance_id,
            &inventory.state.classification_warned,
        )
        .await
        {
            Ok(snapshots) => snapshots,
            Err(error) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    error = %error,
                    "inventory read failed; will retry next cycle"
                );
                return;
            }
        };
        let mut statuses = Vec::with_capacity(snapshots.len());
        for snapshot in snapshots {
            let mut status = DatabaseStatus {
                database_name: snapshot.database_name.clone(),
                state: DatabaseState::Error as i32,
            };
            let tables = match snapshot.tables {
                Ok(tables) => tables,
                Err(skipped) => {
                    status.state = skipped as i32;
                    statuses.push(status);
                    continue;
                }
            };
            let batches = match batch_inventory(
                &self.cfg.instance_id,
                &snapshot.database_name,
                &tables,
                INVENTORY_BATCH_TABLES,
            ) {
                Ok(batches) => batches,
                Err(error) => {
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        database = %snapshot.database_name,
                        error = %error,
                        "inventory snapshot not sent; will retry next cycle"
                    );
                    statuses.push(status);
                    continue;
                }
            };
            let response = tokio::time::timeout(
                INVENTORY_TIMEOUT,
                client.report_inventory(tokio_stream::iter(batches)),
            )
            .await;
            match response {
                Ok(Ok(summary)) => {
                    let summary = summary.into_inner();
                    status.state = DatabaseState::Read as i32;
                    tracing::debug!(
                        instance_id = %self.cfg.instance_id,
                        database = %snapshot.database_name,
                        tables = summary.tables,
                        columns = summary.columns,
                        "inventory reported"
                    );
                }
                Ok(Err(status)) => {
                    if status.code() == tonic::Code::Unimplemented {
                        if !inventory
                            .state
                            .unimplemented_logged
                            .swap(true, Ordering::SeqCst)
                        {
                            tracing::info!(
                                instance_id = %self.cfg.instance_id,
                                "controld does not support inventory reporting; will retry next cycle"
                            );
                        }
                        return;
                    }
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        database = %snapshot.database_name,
                        error = %status.message(),
                        "inventory report failed; will retry next cycle"
                    );
                }
                Err(_) => {
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        database = %snapshot.database_name,
                        "inventory report timed out; will retry next cycle"
                    );
                }
            }
            statuses.push(status);
        }
        let request = ReportDatabasesRequest {
            instance_id: self.cfg.instance_id.clone(),
            databases: statuses,
        };
        match tokio::time::timeout(INVENTORY_TIMEOUT, client.report_databases(request)).await {
            Ok(Ok(_)) => {}
            // An older controld has no database list; the snapshots were sent.
            Ok(Err(status)) if status.code() == tonic::Code::Unimplemented => {}
            Ok(Err(status)) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    error = %status.message(),
                    "database list report failed; will retry next cycle"
                );
                return;
            }
            Err(_) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    "database list report timed out; will retry next cycle"
                );
                return;
            }
        }
        if let Some(actions) = &self.actions {
            actions.inventory_done();
        }
    }

    /// Checks the local client certificate and renews it when within the renewal
    /// window. Returns true when the key and certificate files were replaced.
    /// Failures are logged by category and status only, and keep the old pair.
    pub async fn renew_certificate_if_needed(
        &self,
        client: &mut AuditServiceClient<Channel>,
    ) -> bool {
        let local_pem = match tokio::fs::read(&self.cfg.tls.client_cert).await {
            Ok(bytes) => bytes,
            Err(_) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_local_cert",
                    status = "read_failed",
                    "client certificate renewal skipped"
                );
                return false;
            }
        };
        let local = match parse_client_certificate(&local_pem) {
            Ok(local) => local,
            Err(error) => {
                log_renewal_error(&self.cfg.instance_id, "renewal_local_cert", &error);
                return false;
            }
        };
        if !renewal_needed(SystemTime::now(), local.not_after) {
            return false;
        }
        let (new_key, csr_pem) = match generate_csr(&local.identity) {
            Ok(material) => material,
            Err(error) => {
                log_renewal_error(&self.cfg.instance_id, "renewal_csr", &error);
                return false;
            }
        };
        let response = match tokio::time::timeout(
            RENEWAL_TIMEOUT,
            client.renew_certificate(RenewCertificateRequest { csr_pem }),
        )
        .await
        {
            Ok(Ok(response)) => response.into_inner(),
            Ok(Err(status)) => {
                self.log_renewal_status(status);
                return false;
            }
            Err(_) => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_timeout",
                    status = "deadline_exceeded",
                    "client certificate renewal timed out; keeping the current certificate"
                );
                return false;
            }
        };
        let validated = match validate_renewal_response(&local.identity, &new_key, &response) {
            Ok(validated) => validated,
            Err(error) => {
                log_renewal_error(&self.cfg.instance_id, "renewal_response", &error);
                return false;
            }
        };
        match install_renewal(
            &self.cfg.tls.client_cert,
            &self.cfg.tls.client_key,
            &self.cfg.tls.ca_cert,
            &new_key,
            &validated,
        )
        .await
        {
            Ok(()) => {
                tracing::info!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewed",
                    status = "ok",
                    "client certificate renewed"
                );
                true
            }
            Err(error) => {
                log_renewal_error(&self.cfg.instance_id, "renewal_install", &error);
                false
            }
        }
    }

    async fn check_renewal(&self, client: &mut AuditServiceClient<Channel>) {
        if self.renewal.due(tokio::time::Instant::now()) {
            self.renew_certificate_if_needed(client).await;
            self.renewal.schedule_next(tokio::time::Instant::now());
        }
    }

    fn log_renewal_status(&self, status: tonic::Status) {
        match status.code() {
            tonic::Code::Unimplemented => {
                if !self
                    .renewal
                    .unimplemented_logged
                    .swap(true, Ordering::SeqCst)
                {
                    tracing::info!(
                        instance_id = %self.cfg.instance_id,
                        category = "renewal_unimplemented",
                        status = "unimplemented",
                        "controld does not support certificate renewal; will retry next cycle"
                    );
                }
            }
            tonic::Code::ResourceExhausted => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_rate_limited",
                    status = "resource_exhausted",
                    "client certificate renewal rate limited; will retry next cycle"
                );
            }
            tonic::Code::PermissionDenied => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_denied",
                    status = "permission_denied",
                    "client certificate renewal denied"
                );
            }
            tonic::Code::InvalidArgument => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_rejected",
                    status = "invalid_argument",
                    "client certificate renewal rejected"
                );
            }
            code => {
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    category = "renewal_rpc_failed",
                    status = ?code,
                    "client certificate renewal failed; keeping the current certificate"
                );
            }
        }
    }

    /// Connects to controld and sends a `Heartbeat`.
    pub async fn connect(&self) -> Result<AuditServiceClient<Channel>, ClientError> {
        if !self.cfg.endpoint.starts_with("https://") {
            return Err(ClientError::InsecureEndpoint(self.cfg.endpoint.clone()));
        }
        let channel = open_channel(&self.cfg.endpoint, &self.cfg.tls).await?;
        let mut client = AuditServiceClient::new(channel);
        let config_changed = self.heartbeat(&mut client).await?;
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            config_changed,
            "connected to controld"
        );
        Ok(client)
    }

    /// Sends one `Heartbeat`; returns the server's `config_changed` flag.
    pub async fn heartbeat(
        &self,
        client: &mut AuditServiceClient<Channel>,
    ) -> Result<bool, ClientError> {
        let audit_health = match &self.audit_health {
            Some(provider) => provider.collect().await,
            None => Vec::new(),
        };
        let audit_spec_state = match &self.audit_spec {
            Some(provider) => provider.collect().await,
            None => None,
        };
        let (supported, blocker) = self.supported_actions().await;
        let request = HeartbeatRequest {
            instance_id: self.cfg.instance_id.clone(),
            agent_version: crate::VERSION.to_string(),
            audit_health,
            audit_spec_state,
            supported_actions: supported.iter().map(|a| *a as i32).collect(),
            order_report: self.actions.as_ref().and_then(RemoteActions::report),
            started_unix_ms: self
                .actions
                .as_ref()
                .map_or(0, RemoteActions::started_unix_ms),
            os: std::env::consts::OS.to_string(),
            restart_blocker: blocker as i32,
        };
        let resp = client.heartbeat(request.clone()).await?.into_inner();
        if let Some(observer) = &self.heartbeat_observer {
            (observer.0)(&resp.apply_update_version);
        }
        if let (Some(actions), Some(order)) = (&self.actions, &resp.order) {
            // Recorded on disk first: a crash from here on cannot run it twice.
            if let Some(action) = actions.accept(order, &supported) {
                tracing::info!(
                    instance_id = %self.cfg.instance_id,
                    order_id = %order.id,
                    action = ?action,
                    "remote order received"
                );
                let ack = HeartbeatRequest {
                    order_report: actions.report(),
                    ..request
                };
                if let Err(status) = client.heartbeat(ack).await {
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %status.message(),
                        "acknowledging the remote order failed"
                    );
                }
                actions.run(action);
            }
        }
        Ok(resp.config_changed)
    }

    /// Sends one batch of the oldest buffered events and acks it. Returns how many
    /// events were removed from the buffer (0 when it was empty).
    ///
    /// The summary must account for the whole batch (`accepted + rejected`). Rejected
    /// events are removed too (re-sending invalid events would block the queue forever)
    /// but are logged at warn. Any error leaves the batch buffered.
    pub async fn flush_once(
        &self,
        client: &mut AuditServiceClient<Channel>,
    ) -> Result<usize, ClientError> {
        let mut batch = self.buffer.peek(self.cfg.batch_size.max(1)).await?;
        if batch.is_empty() {
            return Ok(0);
        }
        // One encoded message per event: keep the stream under the gRPC budget.
        batch.truncate(fit_batch(&batch, MAX_REPORT_BYTES));
        let sent = batch.len();
        let summary = client
            .report_events(tokio_stream::iter(batch))
            .await?
            .into_inner();
        let accounted = summary.accepted.saturating_add(summary.rejected);
        if accounted != sent as u64 {
            return Err(ClientError::SummaryMismatch { sent, accounted });
        }
        if summary.rejected > 0 {
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                rejected = summary.rejected,
                "controld rejected events; dropping them from the buffer"
            );
        }
        self.buffer.ack(sent).await?;
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            "reported {} events (accepted {}, rejected {})",
            sent,
            summary.accepted,
            summary.rejected
        );
        Ok(sent)
    }

    /// Sends the oldest buffered agent-log lines in one `ReportLogs` stream and
    /// acknowledges them. Returns how many were sent (0 when none). A summary
    /// that does not account for every entry leaves the entries buffered.
    pub async fn flush_logs_once(
        &self,
        client: &mut AuditServiceClient<Channel>,
    ) -> Result<usize, ClientError> {
        let Some(logs) = &self.logs else {
            return Ok(0);
        };
        let entries = logs.peek(LOG_FLUSH_ENTRIES);
        if entries.is_empty() {
            return Ok(0);
        }
        let sent = entries.len();
        let batches = entries
            .chunks(LOG_BATCH_ENTRIES)
            .map(|chunk| ReportLogsBatch {
                instance_id: self.cfg.instance_id.clone(),
                entries: chunk.iter().map(crate::logs::LogEntry::to_pb).collect(),
            })
            .collect::<Vec<_>>();
        let summary = client
            .report_logs(tokio_stream::iter(batches))
            .await?
            .into_inner();
        let accounted = summary.accepted.saturating_add(summary.dropped);
        if accounted != sent as u64 {
            return Err(ClientError::SummaryMismatch { sent, accounted });
        }
        logs.ack(sent);
        Ok(sent)
    }

    /// Runs until `shutdown` turns true (or its sender is dropped): connects, drains
    /// the buffer, and reconnects with bounded exponential backoff after any failure.
    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        let mut backoff = Backoff::new(self.cfg.backoff_initial, self.cfg.backoff_max);
        let mut last_inventory = None;
        let mut last_baseline = None;
        loop {
            if *shutdown.borrow() {
                return;
            }
            let result = self
                .session(
                    &mut shutdown,
                    &mut backoff,
                    &mut last_inventory,
                    &mut last_baseline,
                )
                .await;
            if let Some(logs) = &self.logs {
                logs.set_connected(false);
            }
            let err = match result {
                Ok(()) => return,
                Err(e) => e,
            };
            let delay = backoff.next_delay();
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                error = %err,
                retry_in_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                "report session failed; events stay buffered"
            );
            if sleep_or_stop(delay, &mut shutdown).await {
                return;
            }
        }
    }

    /// One connection: returns `Ok` only on shutdown.
    async fn session(
        &self,
        shutdown: &mut watch::Receiver<bool>,
        backoff: &mut Backoff,
        last_inventory: &mut Option<tokio::time::Instant>,
        last_baseline: &mut Option<tokio::time::Instant>,
    ) -> Result<(), ClientError> {
        let mut client = self.connect().await?;
        if let Some(logs) = &self.logs {
            logs.set_connected(true);
        }
        self.check_renewal(&mut client).await;
        let mut last_heartbeat = tokio::time::Instant::now();
        let mut refresh_every = self.refresh_config(&mut client).await;
        let mut last_refresh = tokio::time::Instant::now();
        let mut last_logs: Option<tokio::time::Instant> = None;
        let mut logs_supported = true;
        loop {
            self.check_renewal(&mut client).await;
            let mut config_changed = false;
            if last_heartbeat.elapsed() >= self.cfg.heartbeat_interval {
                config_changed = self.heartbeat(&mut client).await?;
                last_heartbeat = tokio::time::Instant::now();
            }
            if config_changed || last_refresh.elapsed() >= refresh_every {
                refresh_every = self.refresh_config(&mut client).await;
                last_refresh = tokio::time::Instant::now();
            }
            if self.inventory.is_some() {
                let ordered = self
                    .actions
                    .as_ref()
                    .is_some_and(RemoteActions::take_read_request);
                let due = match last_inventory.as_ref() {
                    None => true,
                    Some(at) => ordered || at.elapsed() >= INVENTORY_INTERVAL,
                };
                if due {
                    *last_inventory = Some(tokio::time::Instant::now());
                    self.report_inventory(&mut client).await;
                }
            }
            if self.baseline.is_some() {
                let due = match last_baseline.as_ref() {
                    None => true,
                    Some(at) => at.elapsed() >= BASELINE_INTERVAL,
                };
                if due {
                    *last_baseline = Some(tokio::time::Instant::now());
                    self.report_baseline(&mut client).await;
                }
            }
            if logs_supported
                && self.logs.is_some()
                && match last_logs {
                    None => true,
                    Some(at) => at.elapsed() >= LOG_FLUSH_INTERVAL,
                }
            {
                last_logs = Some(tokio::time::Instant::now());
                // Logs are best effort: a failure must not drop the session.
                match self.flush_logs_once(&mut client).await {
                    Ok(_) => {}
                    Err(ClientError::Rpc(status))
                        if status.code() == tonic::Code::Unimplemented =>
                    {
                        logs_supported = false;
                        tracing::info!(
                            instance_id = %self.cfg.instance_id,
                            "controld does not support agent log reporting; logs stay local"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(
                            instance_id = %self.cfg.instance_id,
                            error = %error,
                            "reporting agent logs failed; they stay buffered"
                        );
                    }
                }
            }
            let sent = self.flush_once(&mut client).await?;
            if sent > 0 {
                backoff.reset();
            } else if sleep_or_stop(self.cfg.idle_poll, shutdown).await {
                return Ok(());
            }
            if *shutdown.borrow() {
                return Ok(());
            }
        }
    }
}

fn log_renewal_error(instance_id: &str, category: &'static str, error: &RenewalError) {
    tracing::warn!(
        instance_id = %instance_id,
        category,
        status = error.code(),
        "client certificate renewal failed; keeping the current certificate"
    );
}

/// Sleeps for `delay`; returns true if shutdown was requested meanwhile.
pub(crate) async fn sleep_or_stop(delay: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        () = tokio::time::sleep(delay) => *shutdown.borrow(),
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fit_batch, format_error_chain, order_addresses, Backoff, ConnectorError,
        ADDRESS_CONNECT_TIMEOUT, MAX_REPORT_BYTES,
    };
    use crate::pb::AuditEvent;
    use crate::sqlserver_map::{normalize, AuditRow};
    use prost::Message;
    use std::fmt;
    use std::net::{Ipv6Addr, SocketAddr, SocketAddrV6};
    use std::time::Duration;

    fn encoded_len(events: &[AuditEvent]) -> usize {
        events.iter().map(Message::encoded_len).sum()
    }

    #[test]
    fn worst_case_statement_batch_is_split_under_the_grpc_limit() {
        // The longest statement the agent can emit: 12000 content bytes plus marker.
        let statement = "x".repeat(13_000);
        let events: Vec<AuditEvent> = (0..500)
            .map(|i| {
                let row = AuditRow {
                    statement: Some(statement.clone()),
                    ..Default::default()
                };
                normalize(&row, "inst", i)
            })
            .collect();
        assert!(events[0]
            .statement
            .as_deref()
            .is_some_and(|s| s.ends_with(" [truncated]")));
        let whole = encoded_len(&events);
        assert!(
            whole > MAX_REPORT_BYTES,
            "whole batch is only {whole} bytes"
        );

        let fitted = fit_batch(&events, MAX_REPORT_BYTES);
        assert!(fitted > 0 && fitted < events.len(), "fitted {fitted}");
        assert!(encoded_len(&events[..fitted]) <= MAX_REPORT_BYTES);
        // It is the longest prefix that fits, not an arbitrarily short one.
        assert!(encoded_len(&events[..=fitted]) > MAX_REPORT_BYTES);
    }

    #[test]
    fn one_event_larger_than_the_budget_is_still_sent_alone() {
        let events = vec![
            AuditEvent {
                id: "first".into(),
                ..Default::default()
            },
            AuditEvent {
                id: "second".into(),
                ..Default::default()
            },
        ];
        assert_eq!(fit_batch(&events, 0), 1);
        assert_eq!(fit_batch(&[], MAX_REPORT_BYTES), 0);
    }

    #[test]
    fn backoff_doubles_up_to_max_and_resets() {
        let ms = Duration::from_millis;
        let mut b = Backoff::new(ms(100), ms(500));
        let seq: Vec<_> = (0..5).map(|_| b.next_delay()).collect();
        assert_eq!(seq, [ms(100), ms(200), ms(400), ms(500), ms(500)]);
        for _ in 0..100 {
            assert_eq!(b.next_delay(), ms(500));
        }
        b.reset();
        assert_eq!(b.next_delay(), ms(100));
    }

    #[test]
    fn addresses_are_ordered_ipv4_then_non_link_local_then_link_local_and_deduped() {
        let v4_a: SocketAddr = "172.16.1.9:9443".parse().unwrap();
        let v4_b: SocketAddr = "172.26.160.1:9443".parse().unwrap();
        let v6_global: SocketAddr = "[2001:db8::1]:9443".parse().unwrap();
        let v6_link_a = SocketAddr::V6(SocketAddrV6::new(
            "fe80::f9e7:c895:7e5a:174a".parse::<Ipv6Addr>().unwrap(),
            9443,
            0,
            17,
        ));
        let v6_link_b = SocketAddr::V6(SocketAddrV6::new(
            "fe80::cf49:ef7b:db8f:c4c3".parse::<Ipv6Addr>().unwrap(),
            9443,
            0,
            39,
        ));
        let input = vec![v6_link_a, v4_a, v6_global, v6_link_b, v4_a, v6_link_a, v4_b];
        assert_eq!(
            order_addresses(input),
            vec![v4_a, v4_b, v6_global, v6_link_a, v6_link_b]
        );
    }

    #[test]
    fn single_address_is_unchanged() {
        let addr: SocketAddr = "127.0.0.1:9443".parse().unwrap();
        assert_eq!(order_addresses([addr]), vec![addr]);
    }

    #[derive(Debug)]
    struct ChainError {
        message: &'static str,
        source: Option<Box<ChainError>>,
    }

    impl fmt::Display for ChainError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.message)
        }
    }

    impl std::error::Error for ChainError {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.source
                .as_deref()
                .map(|e| e as &(dyn std::error::Error + 'static))
        }
    }

    #[test]
    fn error_chain_formatting_includes_every_source() {
        let error = ChainError {
            message: "outer",
            source: Some(Box::new(ChainError {
                message: "middle",
                source: Some(Box::new(ChainError {
                    message: "root",
                    source: None,
                })),
            })),
        };
        assert_eq!(format_error_chain(&error), "outer: middle: root");
    }

    #[test]
    fn all_addresses_failure_lists_each_address_and_error() {
        let a: SocketAddr = "172.16.1.9:9443".parse().unwrap();
        let b = SocketAddr::V6(SocketAddrV6::new(
            "fe80::1".parse::<Ipv6Addr>().unwrap(),
            9443,
            0,
            17,
        ));
        let error = ConnectorError::AllFailed(vec![
            (a, "Connection refused".into()),
            (b, "Network unreachable".into()),
        ]);
        assert_eq!(
            error.to_string(),
            "172.16.1.9:9443: Connection refused; [fe80::1%17]:9443: Network unreachable"
        );
        assert_eq!(ADDRESS_CONNECT_TIMEOUT, Duration::from_secs(3));
    }
}
