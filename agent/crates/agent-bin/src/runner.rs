//! The collect -> buffer -> report pipeline, shared by the foreground run and the
//! Windows service. The caller decides what "stop" means (ctrl-c, SCM Stop).

use crate::config::{Config, SourceKind};
use agent_core::{
    staging_dir, AgentUpdater, AsyncBuffer, BufferError, ClientConfig, DiskBuffer, MockSource,
    Reporter, SharedExclusions, Source, SqlServerConfig, SqlServerSource, TlsConfig,
    HEARTBEAT_INTERVAL,
};
use anyhow::{Context, Result};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::watch;

/// Events per gRPC report.
const BATCH_SIZE: usize = 100;
/// Audit rows read per SQL poll (bounded; a full page is followed by an immediate re-poll).
const SQL_BATCH_SIZE: usize = 1000;

/// SQL Server source settings derived from `cfg`; the cursor file sits next to the buffer.
pub fn sql_source_config(cfg: &Config) -> Result<SqlServerConfig> {
    let (Some(conn), Some(audit_path)) = (cfg.sql.clone(), cfg.audit_path.clone()) else {
        anyhow::bail!("sqlserver source needs SQL connection settings and an audit path");
    };
    let mut state_path = cfg.buffer_path.clone().into_os_string();
    state_path.push(".cursor");
    Ok(SqlServerConfig {
        connection: conn,
        audit_path,
        instance_id: cfg.instance_id.clone(),
        state_path: state_path.into(),
        poll_interval: Duration::from_secs(cfg.poll_seconds),
        batch_size: SQL_BATCH_SIZE,
        start_from: cfg.start_from,
        categories: cfg.categories.clone(),
    })
}

/// Runs the pipeline until `shutdown` resolves, then stops the collector and the
/// reporter gracefully (buffered events stay on disk).
pub async fn run(cfg: Config, shutdown: impl Future<Output = Result<()>>) -> Result<()> {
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

    let exclusions = SharedExclusions::default();
    let (stop_tx, stop_rx) = watch::channel(false);
    let tls = TlsConfig {
        client_cert: cfg.tls_cert.clone(),
        client_key: cfg.tls_key.clone(),
        ca_cert: cfg.tls_ca.clone(),
        domain: cfg.tls_domain.clone(),
    };
    // The buffer lives in the agent data directory; staged updates sit beside it
    // and never replace the running binary, the configuration or the buffer.
    let data_dir = cfg
        .buffer_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let updater = AgentUpdater::new(
        cfg.controld_addr.clone(),
        tls.clone(),
        agent_core::VERSION,
        staging_dir(&data_dir),
    );
    let reporter = Reporter::new(
        ClientConfig {
            endpoint: cfg.controld_addr.clone(),
            tls,
            instance_id: cfg.instance_id.clone(),
            batch_size: BATCH_SIZE,
            idle_poll: Duration::from_secs(1),
            heartbeat_interval: HEARTBEAT_INTERVAL,
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
        },
        buffer.clone(),
    )
    .with_exclusions(exclusions.clone());
    let reporter = if cfg.source == SourceKind::SqlServer {
        match cfg.sql.clone() {
            Some(connection) => reporter.with_inventory(connection),
            None => anyhow::bail!("sqlserver source needs SQL connection settings"),
        }
    } else {
        reporter
    };
    let report_task = tokio::spawn({
        let stop = stop_rx.clone();
        async move { reporter.run(stop).await }
    });
    let update_task = tokio::spawn({
        let stop = stop_rx.clone();
        async move { updater.run(stop).await }
    });

    let collect_task = match cfg.source {
        SourceKind::Mock => {
            let source = MockSource::new(cfg.instance_id.clone(), 5, None)
                .with_delay(Duration::from_secs(1));
            tokio::spawn(collect(source, buffer, stop_rx))
        }
        SourceKind::SqlServer => {
            let source = SqlServerSource::new(sql_source_config(&cfg)?)
                .context("opening SQL Server source")?
                .with_exclusions(exclusions);
            tokio::spawn(collect(source, buffer, stop_rx))
        }
    };

    shutdown.await?;
    tracing::info!("shutdown requested");
    stop_tx.send(true).context("signalling shutdown")?;
    report_task.await.context("report task")?;
    update_task.await.context("update task")?;
    collect_task.await.context("collect task")??;
    Ok(())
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
                Ok(()) => {
                    source.commit().context("committing source position")?;
                    break;
                }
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
