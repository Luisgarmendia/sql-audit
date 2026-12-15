//! SQL Audit agent entrypoint: wiring, config and lifecycle only (ADR A1).
//!
//! Runs the pipeline `MockSource -> DiskBuffer -> Reporter`. The real SQL Server
//! source replaces the mock in a follow-up.

mod config;

use agent_core::{
    AsyncBuffer, BufferError, ClientConfig, DiskBuffer, MockSource, Reporter, Source, TlsConfig,
};
use anyhow::{Context, Result};
use config::Config;
use std::time::Duration;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

const BATCH_SIZE: usize = 100;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = Config::parse(std::env::args().skip(1), |k| std::env::var(k).ok())
        .context("invalid configuration")?;
    tracing::info!(
        instance_id = %cfg.instance_id,
        controld_addr = %cfg.controld_addr,
        tls_ca = %cfg.tls_ca.display(),
        buffer_path = %cfg.buffer_path.display(),
        buffer_max_bytes = cfg.buffer_max_bytes,
        "starting agent {}",
        agent_core::name()
    );

    let disk = DiskBuffer::open(&cfg.buffer_path, cfg.buffer_max_bytes)
        .context("opening on-disk buffer")?;
    tracing::info!(recovered_events = disk.len(), "buffer opened");
    let buffer = AsyncBuffer::new(disk);

    let (stop_tx, stop_rx) = watch::channel(false);
    let reporter = Reporter::new(
        ClientConfig {
            endpoint: cfg.controld_addr.clone(),
            tls: TlsConfig {
                client_cert: cfg.tls_cert.clone(),
                client_key: cfg.tls_key.clone(),
                ca_cert: cfg.tls_ca.clone(),
                domain: cfg.tls_domain.clone(),
            },
            instance_id: cfg.instance_id.clone(),
            batch_size: BATCH_SIZE,
            idle_poll: Duration::from_secs(1),
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
        },
        buffer.clone(),
    );
    let report_task = tokio::spawn({
        let stop = stop_rx.clone();
        async move { reporter.run(stop).await }
    });

    let source =
        MockSource::new(cfg.instance_id.clone(), 5, None).with_delay(Duration::from_secs(1));
    let collect_task = tokio::spawn(collect(source, buffer, stop_rx));

    tokio::signal::ctrl_c()
        .await
        .context("waiting for ctrl-c")?;
    tracing::info!("shutdown requested");
    stop_tx.send(true).context("signalling shutdown")?;
    report_task.await.context("report task")?;
    collect_task.await.context("collect task")?
}

/// Moves batches from the source into the buffer. A full buffer stops pulling from
/// the source and retries the held batch (backpressure); nothing is dropped.
async fn collect(
    mut source: impl Source,
    buffer: AsyncBuffer,
    mut stop: watch::Receiver<bool>,
) -> Result<()> {
    loop {
        let batch = tokio::select! {
            r = source.next_batch() => r.context("reading source")?,
            _ = stop.changed() => return Ok(()),
        };
        let Some(batch) = batch else { return Ok(()) };
        loop {
            match buffer.append(batch.clone()).await {
                Ok(()) => break,
                Err(BufferError::Full { needed, available }) => {
                    tracing::warn!(needed, available, "buffer full; applying backpressure");
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(500)) => {}
                        _ = stop.changed() => return Ok(()),
                    }
                }
                Err(e) => return Err(e).context("appending to buffer"),
            }
        }
    }
}
