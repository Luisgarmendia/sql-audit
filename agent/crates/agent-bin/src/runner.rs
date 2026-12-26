//! The collect -> buffer -> report pipeline, shared by the foreground run and the
//! Windows service. The caller decides what "stop" means (ctrl-c, SCM Stop).

use crate::config::{Config, SourceKind};
use agent_core::pb::RestartBlocker;
use agent_core::{
    staging_dir, AgentUpdater, Applier, ApplyError, ApplyOutcome, ApplyRequest, ApplyStep,
    AsyncBuffer, AuditHealthCollector, AuditPathSetting, BufferError, ClientConfig, Clock,
    DiskBuffer, FileRuleStore, HeartbeatObserver, LogBuffer, MockSource, MultiPathConfig,
    MultiPathSource, OrderLedger, RealFs, RemoteActions, Reporter, RestartGuard, SharedCategories,
    SharedExclusions, SharedPollHealth, Source, SqlServerConfig, StartupAction, SystemClock,
    TlsConfig, HEARTBEAT_INTERVAL,
};
use anyhow::{Context, Result};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

pub(crate) type SelfApplier = Applier<RealFs, SystemClock>;

/// Startup update check result: the applier to hand to [`run`], an exit to return
/// before config/logging, and a deferred log notice when the guard blocked exit.
pub(crate) struct Startup {
    applier: Option<Arc<SelfApplier>>,
    exit: Option<Result<()>>,
    notice: Option<RollbackNotice>,
    early: Option<EarlyNotice>,
}

/// Lines of a verified startup rollback. Logging is initialized later, so the
/// caller writes them to its early sink (stderr or the service log file) before
/// returning the exit.
pub(crate) struct EarlyNotice {
    lines: Vec<String>,
}

impl EarlyNotice {
    fn verified(attempts: u64, swapped: &Result<(), ApplyError>) -> Self {
        let mut lines = vec![format!(
            "ERROR agent update did not start cleanly; rolling back (attempts={attempts})"
        )];
        match swapped {
            Ok(()) => lines.push(
                "ERROR previous agent version restored; the restart guard verified that service recovery will start the agent again"
                    .to_string(),
            ),
            Err(error) => lines.push(format!("ERROR agent update rollback failed: {error}")),
        }
        Self { lines }
    }

    pub(crate) fn write_to(&self, writer: &mut impl std::io::Write) -> std::io::Result<()> {
        for line in &self.lines {
            writeln!(writer, "{line}")?;
        }
        writer.flush()
    }
}

struct RollbackNotice {
    attempts: u64,
    swapped: Result<(), ApplyError>,
    blocker: RestartBlocker,
}

enum RollbackOutcome {
    Verified(Result<(), ApplyError>),
    Blocked {
        swapped: Result<(), ApplyError>,
        blocker: RestartBlocker,
    },
}

impl Startup {
    pub(crate) fn take_exit(&mut self) -> Option<Result<()>> {
        self.exit.take()
    }

    pub(crate) fn log_notice(&self) {
        if let Some(notice) = &self.notice {
            notice.log();
        }
    }

    pub(crate) fn write_early_notice(
        &self,
        writer: &mut impl std::io::Write,
    ) -> std::io::Result<()> {
        match &self.early {
            Some(notice) => notice.write_to(writer),
            None => Ok(()),
        }
    }

    pub(crate) fn applier(self) -> Option<Arc<SelfApplier>> {
        self.applier
    }
}

impl RollbackNotice {
    fn log(&self) {
        tracing::error!(
            attempts = self.attempts,
            "agent update did not start cleanly; rolling back"
        );
        match &self.swapped {
            Ok(()) => tracing::error!(
                blocker = ?self.blocker,
                "previous agent version restored; it takes effect at the next start because nothing is verified to start the agent again"
            ),
            Err(error) => tracing::error!(%error, "agent update rollback failed"),
        }
    }
}

/// Performs the startup rollback check before config validation and logging init.
/// The returned applier carries the pending-update state for the whole run so
/// [`run`] never calls `on_start` again.
pub(crate) fn startup(data_dir: &Path, guard: &RestartGuard) -> Startup {
    let applier = match std::env::current_exe() {
        Ok(exe) => Some(Arc::new(Applier::new(
            exe,
            staging_dir(data_dir),
            agent_core::VERSION,
            RealFs,
            SystemClock::new(),
        ))),
        Err(error) => {
            tracing::warn!(%error, "cannot locate the executable; agent self-update disabled");
            None
        }
    };
    let Some(applier) = applier else {
        return Startup {
            applier: None,
            exit: None,
            notice: None,
            early: None,
        };
    };
    if let StartupAction::Rollback { attempts } = applier.on_start() {
        let outcome = rollback_outcome(guard, || applier.rollback());
        return match outcome {
            RollbackOutcome::Verified(swapped) => {
                let early = EarlyNotice::verified(attempts, &swapped);
                Startup {
                    applier: Some(applier),
                    exit: Some(rolled_back(swapped)),
                    notice: None,
                    early: Some(early),
                }
            }
            RollbackOutcome::Blocked { swapped, blocker } => Startup {
                applier: Some(applier),
                exit: None,
                notice: Some(RollbackNotice {
                    attempts,
                    swapped,
                    blocker,
                }),
                early: None,
            },
        };
    }
    Startup {
        applier: Some(applier),
        exit: None,
        notice: None,
        early: None,
    }
}

/// How often the unconfirmed-update timeout is checked.
const CONFIRMATION_POLL: Duration = Duration::from_secs(5);

/// Why the pipeline stopped before a shutdown request.
enum Trigger {
    /// The operator named the staged version (heartbeat `apply_update_version`).
    Apply(String),
    /// The new binary ran 10 minutes without a successful heartbeat.
    Rollback,
    /// The console ordered a restart (running as a service only).
    Restart,
}

/// How one pipeline run ended.
enum Ended {
    Shutdown,
    Trigger(Trigger),
}

/// Events per gRPC report.
/// Persisted exclusion rules, in the agent data directory.
const EXCLUSIONS_FILE: &str = "exclusions.json";
/// Last handled remote order, in the agent data directory.
const ORDER_FILE: &str = "remote-order.json";
const BATCH_SIZE: usize = 100;
/// Audit rows read per SQL poll (bounded; a full page is followed by an immediate re-poll).
const SQL_BATCH_SIZE: usize = 1000;

/// SQL Server source settings derived from `cfg`; the cursor file sits next to the buffer.
pub fn sql_source_config(cfg: &Config) -> Result<SqlServerConfig> {
    let (Some(conn), Some(setting)) = (cfg.sql.clone(), cfg.audit_path.clone()) else {
        anyhow::bail!("sqlserver source needs SQL connection settings and an audit path");
    };
    let audit_path = match setting {
        AuditPathSetting::Patterns(paths) if paths.len() == 1 => paths[0].clone(),
        AuditPathSetting::Patterns(_) => {
            anyhow::bail!("--peek supports a single AUDIT_PATH pattern")
        }
        AuditPathSetting::Auto { .. } => {
            anyhow::bail!("--peek needs an explicit AUDIT_PATH (AUTO is not supported)")
        }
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

/// Multi-path SQL Server source settings: one source per audit path, cursors beside
/// the buffer, AUTO discovery for `AUDIT_PATH=AUTO`.
pub fn multi_path_config(cfg: &Config) -> Result<MultiPathConfig> {
    let (Some(connection), Some(paths)) = (cfg.sql.clone(), cfg.audit_path.clone()) else {
        anyhow::bail!("sqlserver source needs SQL connection settings and an audit path");
    };
    let mut state_path = cfg.buffer_path.clone().into_os_string();
    state_path.push(".cursor");
    Ok(MultiPathConfig {
        connection,
        paths,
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
///
/// An update apply or rollback, or a restart ordered from the console, also stops
/// the pipeline through the same path and then ends with an error, so the process
/// exits non-zero and the service recovery restarts it. The service is never
/// touched here. Every such exit first asks `guard` whether the service manager
/// would really start the process again; if not, the agent stays running.
pub async fn run(
    cfg: Config,
    logs: Option<LogBuffer>,
    shutdown: impl Future<Output = Result<()>>,
    guard: RestartGuard,
    applier: Option<Arc<SelfApplier>>,
) -> Result<()> {
    let data_dir = data_dir(&cfg);
    let (trigger_tx, mut trigger_rx) = mpsc::unbounded_channel();
    let mut shutdown = std::pin::pin!(shutdown);
    let restart_tx = trigger_tx.clone();
    let actions = RemoteActions::new(
        OrderLedger::open(data_dir.join(ORDER_FILE)),
        agent_core::now_unix_ms(),
    )
    .with_restart(guard.clone(), move || {
        let _ = restart_tx.send(Trigger::Restart);
    });
    loop {
        let ended = run_pipeline(
            &cfg,
            shutdown.as_mut(),
            applier.clone(),
            &trigger_tx,
            &mut trigger_rx,
            logs.clone(),
            (actions.clone(), guard.clone()),
        )
        .await?;
        let Ended::Trigger(trigger) = ended else {
            return Ok(());
        };
        let exit = on_trigger(
            trigger,
            &guard,
            &actions,
            |version| match &applier {
                Some(applier) => applier.apply(version),
                // Only an applier sends the update triggers.
                None => Err(ApplyError::NotApplicable("self-update is disabled".into())),
            },
            || applier.as_deref().map_or(Ok(()), finish_rollback),
        );
        if let Some(exit) = exit {
            return exit;
        }
    }
}

/// Rolls back a version that did not start cleanly; `Some` ends the process.
///
/// The swap comes first, whatever `guard` says: the running version is likely
/// about to crash, and the previous binary must already be on disk when it does.
/// The process only exits when something will start it again.
fn rollback_outcome(
    guard: &RestartGuard,
    rollback: impl FnOnce() -> Result<(), ApplyError>,
) -> RollbackOutcome {
    let swapped = rollback();
    match guard() {
        Ok(()) => RollbackOutcome::Verified(swapped),
        Err(blocker) => RollbackOutcome::Blocked { swapped, blocker },
    }
}

/// Acts on a pipeline trigger; `Some` ends the process. It only ends when `guard`
/// verifies, right now, that the service manager will start it again.
fn on_trigger(
    trigger: Trigger,
    guard: &RestartGuard,
    actions: &RemoteActions,
    apply: impl FnOnce(&str) -> Result<(), ApplyError>,
    rollback: impl FnOnce() -> Result<()>,
) -> Option<Result<()>> {
    if let Err(blocker) = guard() {
        if matches!(trigger, Trigger::Restart) {
            actions.refuse_restart();
        }
        tracing::warn!(
            blocker = ?blocker,
            "not exiting: the service manager would not start the agent again"
        );
        return None;
    }
    match trigger {
        Trigger::Restart => Some(Err(anyhow::anyhow!(
            "restart ordered from the console; exiting so service recovery restarts it"
        ))),
        Trigger::Apply(version) => match apply(&version) {
            Ok(()) => {
                tracing::info!(
                    version = %version,
                    "agent update applied; exiting so service recovery restarts it"
                );
                Some(Err(anyhow::anyhow!(
                    "agent updated to {version}; exiting so service recovery restarts it"
                )))
            }
            Err(error) => {
                tracing::error!(%error, "agent update not applied; keeping the current version");
                None
            }
        },
        Trigger::Rollback => Some(rollback()),
    }
}

fn finish_rollback(applier: &SelfApplier) -> Result<()> {
    rolled_back(applier.rollback())
}

fn rolled_back(swapped: Result<(), ApplyError>) -> Result<()> {
    match swapped {
        Ok(()) => anyhow::bail!(
            "agent update rolled back to the previous binary; exiting so service recovery restarts it"
        ),
        Err(error) => anyhow::bail!("agent update rollback failed: {error}"),
    }
}

/// The agent data directory: where the buffer lives.
fn data_dir(cfg: &Config) -> PathBuf {
    crate::config::data_dir_of_buffer(&cfg.buffer_path)
}

async fn run_pipeline(
    cfg: &Config,
    shutdown: std::pin::Pin<&mut impl Future<Output = Result<()>>>,
    applier: Option<Arc<SelfApplier>>,
    trigger_tx: &mpsc::UnboundedSender<Trigger>,
    trigger_rx: &mut mpsc::UnboundedReceiver<Trigger>,
    logs: Option<LogBuffer>,
    (actions, guard): (RemoteActions, RestartGuard),
) -> Result<Ended> {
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

    // Rules persist next to the buffer so the first SQL poll after a restart has them.
    let exclusions = SharedExclusions::with_store(Arc::new(FileRuleStore::new(
        data_dir(cfg).join(EXCLUSIONS_FILE),
    )));
    // agent.conf CATEGORIES is the initial value; controld's FetchConfig replaces it.
    let categories = SharedCategories::new(cfg.categories.clone());
    let (stop_tx, stop_rx) = watch::channel(false);
    let tls = TlsConfig {
        client_cert: cfg.tls_cert.clone(),
        client_key: cfg.tls_key.clone(),
        ca_cert: cfg.tls_ca.clone(),
        domain: cfg.tls_domain.clone(),
    };
    // The buffer lives in the agent data directory; staged updates sit beside it
    // and never replace the running binary, the configuration or the buffer.
    let data_dir = data_dir(cfg);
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
    .with_exclusions(exclusions.clone())
    .with_categories(categories.clone())
    .with_remote_actions(actions);
    let reporter = match logs {
        Some(logs) => reporter.with_logs(logs),
        None => reporter,
    };
    let (target_tx, target_rx) = watch::channel::<Option<String>>(None);
    let apply_request = Mutex::new(ApplyRequest::new());
    let request_clock = SystemClock::new();
    let reporter = match &applier {
        Some(applier) => {
            let applier = applier.clone();
            let trigger_tx = trigger_tx.clone();
            let guard = guard.clone();
            // The version whose wait was already logged: one line, not one per heartbeat.
            let waiting = Mutex::new(String::new());
            reporter.with_heartbeat_observer(HeartbeatObserver::new(move |named| {
                applier.confirm();
                if named.is_empty() {
                    return;
                }
                // The updater stages this exact target without waiting for its
                // hourly check.
                let _ = target_tx.send_if_modified(|target| {
                    if target.as_deref() == Some(named) {
                        false
                    } else {
                        *target = Some(named.to_string());
                        true
                    }
                });
                let staged = applier.staged_version();
                let step = match apply_request.lock() {
                    Ok(mut request) => request.named(named, request_clock.now(), staged.as_deref()),
                    Err(_) => return,
                };
                match step {
                    ApplyStep::Attempt => match applier.check_apply(named) {
                        Ok(()) => {
                            if let Err(blocker) = guard() {
                                if let Ok(mut logged) = waiting.lock() {
                                    if *logged != named {
                                        *logged = named.to_string();
                                        tracing::warn!(
                                            version = %named,
                                            blocker = ?blocker,
                                            "agent update waits: the service manager would not start the agent again"
                                        );
                                    }
                                }
                                return;
                            }
                            if let Ok(mut request) = apply_request.lock() {
                                request.succeeded();
                            }
                            tracing::info!(
                                version = %named,
                                "agent update request accepted; applying it"
                            );
                            let _ = trigger_tx.send(Trigger::Apply(named.to_string()));
                        }
                        Err(error) => {
                            let outcome = apply_request
                                .lock()
                                .map(|mut request| request.failed(request_clock.now()));
                            match outcome {
                                Ok(ApplyOutcome::Retry { attempts, retry_in }) => tracing::warn!(
                                    version = %named,
                                    %error,
                                    attempts,
                                    retry_in_ms =
                                        u64::try_from(retry_in.as_millis()).unwrap_or(u64::MAX),
                                    "ignoring update request"
                                ),
                                Ok(ApplyOutcome::GaveUp { attempts }) => tracing::warn!(
                                    version = %named,
                                    %error,
                                    attempts,
                                    "giving up on update request"
                                ),
                                Err(_) => tracing::warn!(
                                    version = %named,
                                    %error,
                                    "ignoring update request"
                                ),
                            }
                        }
                    },
                    ApplyStep::Wait { retry_in } => tracing::debug!(
                        version = %named,
                        retry_in_ms = u64::try_from(retry_in.as_millis()).unwrap_or(u64::MAX),
                        "update request is waiting for its retry"
                    ),
                    ApplyStep::GaveUp => tracing::debug!(
                        version = %named,
                        "update request was already abandoned"
                    ),
                }
            }))
        }
        None => reporter,
    };
    // The SQL source publishes poll results here; the heartbeat reads them.
    let poll_health = SharedPollHealth::default();
    let reporter = if cfg.source == SourceKind::SqlServer {
        match cfg.sql.clone() {
            Some(connection) => {
                let collector = AuditHealthCollector::new(connection.clone(), poll_health.clone());
                reporter
                    .with_audit_health(collector.clone().provider())
                    .with_audit_spec(collector.spec_provider())
                    .with_inventory(connection.clone())
                    .with_baseline(connection)
            }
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
        async move { updater.run(stop, target_rx).await }
    });

    let timeout_task = applier
        .filter(|applier| applier.is_unconfirmed())
        .map(|applier| {
            let trigger_tx = trigger_tx.clone();
            let mut stop = stop_rx.clone();
            let guard = guard.clone();
            tokio::spawn(async move {
                let mut logged = false;
                loop {
                    if applier.timed_out() {
                        match guard() {
                            Ok(()) => {
                                tracing::error!("agent update unconfirmed after 10 minutes");
                                let _ = trigger_tx.send(Trigger::Rollback);
                                return;
                            }
                            Err(blocker) if !logged => {
                                logged = true;
                                tracing::error!(
                                    blocker = ?blocker,
                                    "agent update unconfirmed; rollback waits because nothing would start the agent again"
                                );
                            }
                            Err(_) => {}
                        }
                    }
                    tokio::select! {
                        () = tokio::time::sleep(CONFIRMATION_POLL) => {}
                        _ = stop.changed() => return,
                    }
                }
            })
        });

    let collect_task = match cfg.source {
        SourceKind::Mock => {
            let source = MockSource::new(cfg.instance_id.clone(), 5, None)
                .with_delay(Duration::from_secs(1));
            tokio::spawn(collect(source, buffer, stop_rx))
        }
        SourceKind::SqlServer => {
            let source = MultiPathSource::new(multi_path_config(cfg)?)
                .context("opening SQL Server source")?
                .with_exclusions(exclusions)
                .with_categories(categories)
                .with_health(poll_health);
            tokio::spawn(collect(source, buffer, stop_rx))
        }
    };

    let ended = tokio::select! {
        result = shutdown => {
            result?;
            tracing::info!("shutdown requested");
            Ended::Shutdown
        }
        Some(trigger) = trigger_rx.recv() => {
            tracing::info!("stopping the pipeline for an update step or a restart order");
            Ended::Trigger(trigger)
        }
    };
    stop_tx.send(true).context("signalling shutdown")?;
    report_task.await.context("report task")?;
    update_task.await.context("update task")?;
    if let Some(task) = timeout_task {
        task.await.context("update confirmation task")?;
    }
    collect_task.await.context("collect task")??;
    Ok(ended)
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

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::pb::{AgentAction, AgentOrder, AgentOrderState, RestartBlocker};
    use std::cell::Cell;

    fn restart_ordered(dir: &Path) -> RemoteActions {
        let mut ledger = OrderLedger::open(dir.join("order.json"));
        ledger.accept(&AgentOrder {
            id: "r".into(),
            action: AgentAction::Restart as i32,
        });
        RemoteActions::new(ledger, 1)
    }

    fn state(actions: &RemoteActions) -> AgentOrderState {
        actions.report().expect("an order").state()
    }

    #[test]
    fn nothing_exits_when_the_service_manager_would_not_start_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let actions = restart_ordered(dir.path());
        let blocked: RestartGuard = Arc::new(|| Err(RestartBlocker::RecoveryNotConfigured));
        for trigger in [
            Trigger::Apply("9.0.0".into()),
            Trigger::Rollback,
            Trigger::Restart,
        ] {
            let outcome = on_trigger(
                trigger,
                &blocked,
                &actions,
                |_| panic!("must not swap the binary"),
                || panic!("must not roll back"),
            );
            assert!(outcome.is_none());
        }
        assert_eq!(state(&actions), AgentOrderState::Refused);
    }

    #[test]
    fn a_startup_rollback_swaps_first_and_exits_only_when_it_will_be_started_again() {
        for (verified, should_exit) in [(true, true), (false, false)] {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let asked = calls.clone();
            let guard: RestartGuard = Arc::new(move || {
                asked.lock().unwrap().push("guard");
                if verified {
                    Ok(())
                } else {
                    Err(RestartBlocker::RecoveryUnverified)
                }
            });
            let outcome = rollback_outcome(&guard, || {
                calls.lock().unwrap().push("swap");
                Ok(())
            });
            let exits = match outcome {
                RollbackOutcome::Verified(swapped) => rolled_back(swapped).is_err(),
                RollbackOutcome::Blocked { .. } => false,
            };
            assert_eq!(exits, should_exit);
            // A version about to crash must already be gone from disk.
            assert_eq!(*calls.lock().unwrap(), ["swap", "guard"]);
        }
        let failed = || Err(ApplyError::Swap("locked".into()));
        let verified: RestartGuard = Arc::new(|| Ok(()));
        let exits = match rollback_outcome(&verified, failed) {
            RollbackOutcome::Verified(swapped) => rolled_back(swapped).is_err(),
            RollbackOutcome::Blocked { .. } => false,
        };
        assert!(exits);
        let blocked: RestartGuard = Arc::new(|| Err(RestartBlocker::NotAService));
        assert!(matches!(
            rollback_outcome(&blocked, failed),
            RollbackOutcome::Blocked { .. }
        ));
    }

    #[test]
    fn a_verified_startup_rollback_logs_the_guard_verified_restore() {
        let mut out = Vec::new();
        EarlyNotice::verified(4, &Ok(()))
            .write_to(&mut out)
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("previous agent version restored; the restart guard verified"),
            "{text}"
        );
        assert!(
            !text.contains("nothing is verified to start the agent again"),
            "{text}"
        );

        let mut out = Vec::new();
        EarlyNotice::verified(4, &Err(ApplyError::Swap("locked".into())))
            .write_to(&mut out)
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("agent update rollback failed: locked"),
            "{text}"
        );
        assert!(!text.contains("restart guard verified"), "{text}");
    }

    #[test]
    fn a_verified_service_exits_for_restart_update_and_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let actions = restart_ordered(dir.path());
        let verified: RestartGuard = Arc::new(|| Ok(()));
        let applied = Cell::new(false);
        let apply = |_: &str| {
            applied.set(true);
            Ok(())
        };
        let update = on_trigger(
            Trigger::Apply("9.0.0".into()),
            &verified,
            &actions,
            apply,
            || Ok(()),
        );
        assert!(update.is_some_and(|r| r.is_err()) && applied.get());
        let failed = on_trigger(
            Trigger::Apply("9.0.0".into()),
            &verified,
            &actions,
            |_| Err(ApplyError::Swap("locked".into())),
            || Ok(()),
        );
        assert!(failed.is_none());
        let rollback = on_trigger(
            Trigger::Rollback,
            &verified,
            &actions,
            |_| Ok(()),
            || anyhow::bail!("rolled back"),
        );
        assert!(rollback.is_some_and(|r| r.is_err()));
        let restart = on_trigger(Trigger::Restart, &verified, &actions, |_| Ok(()), || Ok(()));
        assert!(restart.is_some_and(|r| r.is_err()));
        assert_eq!(state(&actions), AgentOrderState::Received);
    }
}
