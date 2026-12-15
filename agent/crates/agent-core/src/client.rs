//! gRPC reporter: streams buffered events to controld and acks them on acceptance.
//!
//! The channel is always mutual TLS (A3/A8): the agent presents its client certificate
//! and trusts only the control plane's CA. There is no plaintext mode.

use crate::buffer::{AsyncBuffer, BufferError};
use crate::pb::audit_service_client::AuditServiceClient;
use crate::pb::HeartbeatRequest;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};

const AGENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Reporter failures. All of them leave unacked events in the buffer.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// Could not establish the channel.
    #[error("connect failed: {0}")]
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

async fn open_channel(endpoint: &str, tls: &TlsConfig) -> Result<Channel, ClientError> {
    let tls = tls.load().await?;
    Ok(Endpoint::from_shared(endpoint.to_string())?
        .tls_config(tls)?
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .connect()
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

/// Streams the buffer to controld.
#[derive(Debug, Clone)]
pub struct Reporter {
    cfg: ClientConfig,
    buffer: AsyncBuffer,
}

impl Reporter {
    pub fn new(cfg: ClientConfig, buffer: AsyncBuffer) -> Self {
        Self { cfg, buffer }
    }

    /// Connects to controld and sends a `Heartbeat`.
    pub async fn connect(&self) -> Result<AuditServiceClient<Channel>, ClientError> {
        if !self.cfg.endpoint.starts_with("https://") {
            return Err(ClientError::InsecureEndpoint(self.cfg.endpoint.clone()));
        }
        let channel = open_channel(&self.cfg.endpoint, &self.cfg.tls).await?;
        let mut client = AuditServiceClient::new(channel);
        let resp = client
            .heartbeat(HeartbeatRequest {
                instance_id: self.cfg.instance_id.clone(),
                agent_version: AGENT_VERSION.to_string(),
            })
            .await?
            .into_inner();
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            config_changed = resp.config_changed,
            "connected to controld"
        );
        Ok(client)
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
        let batch = self.buffer.peek(self.cfg.batch_size.max(1)).await?;
        if batch.is_empty() {
            return Ok(0);
        }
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
        tracing::debug!(
            instance_id = %self.cfg.instance_id,
            accepted = summary.accepted,
            "batch acknowledged"
        );
        Ok(sent)
    }

    /// Runs until `shutdown` turns true (or its sender is dropped): connects, drains
    /// the buffer, and reconnects with bounded exponential backoff after any failure.
    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        let mut backoff = Backoff::new(self.cfg.backoff_initial, self.cfg.backoff_max);
        loop {
            if *shutdown.borrow() {
                return;
            }
            let err = match self.session(&mut shutdown, &mut backoff).await {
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
    ) -> Result<(), ClientError> {
        let mut client = self.connect().await?;
        loop {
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

/// Sleeps for `delay`; returns true if shutdown was requested meanwhile.
async fn sleep_or_stop(delay: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        () = tokio::time::sleep(delay) => *shutdown.borrow(),
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
    }
}

#[cfg(test)]
mod tests {
    use super::Backoff;
    use std::time::Duration;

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
}
