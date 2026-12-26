//! Audit health: what the agent knows about each audit path at heartbeat time.
//!
//! The poll loop caches the newest record position and the last read error per path
//! ([`SharedPollHealth`]); the heartbeat adds one cheap catalog read (audit enabled,
//! runtime status, free disk as seen by SQL Server) and builds [`AuditHealth`] messages.
//! Collection never touches the poll's connection or cursor.

use crate::audit_spec::{read_audit_specs, AuditSpecProvider, SPEC_EVERY_HEARTBEATS};
use crate::host_os::HostOs;
use crate::pb::{AuditEvent, AuditHealth, AuditSpecState, FileProgress, ReadingMode};
use crate::sqlserver::{open, run_query, text, SqlConnection};
use chrono::NaiveDateTime;
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tiberius::{Client, Query};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

/// Upper bound of one health collection (connect plus the three catalog queries).
const COLLECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Upper bound of one audit specification collection (many databases).
const SPEC_COLLECT_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a path may wait for its first poll before its health says so.
const UNREAD_SHOWN_AFTER_SECONDS: i64 = 5 * 60;
/// How long an unreadable record keeps the path's notice shown.
const UNREADABLE_SHOWN_SECONDS: i64 = 10 * 60;
/// Longest error text sent to controld.
const MAX_ERROR_CHARS: usize = 512;

const AUDITS_SQL: &str = "SELECT CAST(sa.name AS nvarchar(128)) AS name, \
    CAST(sa.is_state_enabled AS int) AS is_state_enabled, \
    CAST(sfa.log_file_path AS nvarchar(520)) AS log_file_path, \
    CAST(sfa.max_file_size AS bigint) AS max_file_size, \
    CAST(sfa.max_rollover_files AS int) AS max_rollover_files \
    FROM sys.server_audits sa \
    LEFT JOIN sys.server_file_audits sfa ON sfa.audit_id = sa.audit_id";
/// Needs VIEW SERVER STATE; a failure only drops `status_desc`.
const STATUS_SQL: &str = "SELECT CAST(sa.name AS nvarchar(128)) AS name, \
    CAST(st.status_desc AS nvarchar(60)) AS status_desc \
    FROM sys.dm_server_audit_status st \
    JOIN sys.server_audits sa ON sa.audit_id = st.audit_id";
/// SQL Server 2017+ and VIEW SERVER STATE; a failure only drops the disk fields.
const DRIVES_SQL: &str = "SELECT CAST(fixed_drive_path AS nvarchar(260)) AS fixed_drive_path, \
    CAST(free_space_in_bytes AS bigint) AS free_space_in_bytes \
    FROM sys.dm_os_enumerate_fixed_drives";

/// What the poll of one audit path last saw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathObservation {
    /// `event_time` (UTC) of the newest record SQL Server had written at the last poll.
    pub newest: Option<NaiveDateTime>,
    /// Error code (when SQL Server gave one) and message of the last failed poll.
    pub error: Option<(Option<i32>, String)>,
    /// Records sent marked as unreadable since the agent started.
    pub unreadable: u64,
    /// When the last of them was sent.
    pub unreadable_at: Option<NaiveDateTime>,
    /// The last thing the reading warned of, and when.
    pub notice: Option<(String, NaiveDateTime)>,
    /// What the path does worse than asked, for as long as it does.
    pub degraded: Option<String>,
    /// Since when the path is waiting for its first successful poll.
    pub unread_since: Option<NaiveDateTime>,
    /// Coverage facts from the last successful folder listing.
    pub coverage: Option<CoverageFacts>,
    /// Rows delivered per audit file since the agent started (bounded).
    pub file_progress: BTreeMap<String, FileProgressEntry>,
    /// Monotonic tick used to order file progress from newest to oldest.
    pub progress_tick: u64,
    /// How the path is currently being read; `None` when unknown.
    pub reading_mode: Option<ReadingMode>,
}

/// Folder coverage facts measured by the agent from one listing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoverageFacts {
    pub audit_files: u32,
    pub oldest_file_unix_ms: i64,
    pub total_file_bytes: i64,
}

/// Delivered rows of one audit file and when it was last updated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileProgressEntry {
    pub rows_delivered: u64,
    pub newest: u64,
}

/// Most audit files whose delivered rows are tracked and reported per path.
pub const MAX_FILE_PROGRESS_FILES: usize = 200;

/// Per-path poll results, written by the sources and read by the heartbeat.
#[derive(Debug, Clone, Default)]
pub struct SharedPollHealth(Arc<Mutex<BTreeMap<String, PathObservation>>>);

impl SharedPollHealth {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PathObservation>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A poll of `path` succeeded: records the newest record time and clears the error.
    pub fn record_poll(&self, path: &str, newest: Option<NaiveDateTime>) {
        let mut map = self.lock();
        let entry = map.entry(path.to_string()).or_default();
        entry.newest = newest.or(entry.newest);
        entry.error = None;
        entry.unread_since = None;
    }

    /// A poll of `path` failed with `message` (already redacted).
    pub fn record_error(&self, path: &str, message: &str) {
        let error = (parse_error_code(message), truncate(message));
        self.lock().entry(path.to_string()).or_default().error = Some(error);
    }

    /// `count` records of `path` were sent marked as unreadable.
    pub fn record_unreadable(&self, path: &str, count: u64, at: NaiveDateTime) {
        let mut map = self.lock();
        let entry = map.entry(path.to_string()).or_default();
        entry.unreadable = entry.unreadable.saturating_add(count);
        entry.unreadable_at = Some(at);
    }

    /// Something was lost or may be missing; shown like an unreadable record.
    pub fn record_notice(&self, path: &str, message: &str, at: NaiveDateTime) {
        let mut map = self.lock();
        map.entry(path.to_string()).or_default().notice = Some((truncate(message), at));
    }

    /// What `path` currently does worse than asked; `None` once it does not.
    pub fn set_degraded(&self, path: &str, message: Option<String>) {
        let mut map = self.lock();
        map.entry(path.to_string()).or_default().degraded = message.map(|m| truncate(&m));
    }

    /// How `path` is currently being read; `None` when unknown.
    pub fn set_reading_mode(&self, path: &str, mode: Option<ReadingMode>) {
        let mut map = self.lock();
        map.entry(path.to_string()).or_default().reading_mode = mode;
    }

    /// Coverage facts of the last folder listing of `path`.
    pub fn set_coverage(&self, path: &str, facts: CoverageFacts) {
        let mut map = self.lock();
        map.entry(path.to_string()).or_default().coverage = Some(facts);
    }

    /// `events` of `path` were delivered: tallies them per audit file.
    pub fn record_delivered(&self, path: &str, events: &[AuditEvent]) {
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        for event in events {
            if let Some(file) = raw_file_name(&event.raw) {
                *counts.entry(file).or_default() += 1;
            }
        }
        if counts.is_empty() {
            return;
        }
        let mut map = self.lock();
        let entry = map.entry(path.to_string()).or_default();
        for (file, rows) in counts {
            entry.progress_tick = entry.progress_tick.saturating_add(1);
            let tick = entry.progress_tick;
            let slot = entry.file_progress.entry(file).or_default();
            slot.rows_delivered = slot.rows_delivered.saturating_add(rows);
            slot.newest = tick;
            while entry.file_progress.len() > MAX_FILE_PROGRESS_FILES {
                let victim = entry
                    .file_progress
                    .iter()
                    .min_by(|a, b| {
                        (a.1.rows_delivered, a.1.newest, a.0.as_str()).cmp(&(
                            b.1.rows_delivered,
                            b.1.newest,
                            b.0.as_str(),
                        ))
                    })
                    .map(|(name, _)| name.clone());
                let Some(victim) = victim else { break };
                entry.file_progress.remove(&victim);
            }
        }
    }

    /// `path` is to be read, from `at` on. A path already known keeps its state.
    pub fn register(&self, path: &str, at: NaiveDateTime) {
        self.lock()
            .entry(path.to_string())
            .or_insert_with(|| PathObservation {
                unread_since: Some(at),
                ..Default::default()
            });
    }

    /// Drops the paths that are no longer read.
    pub fn retain(&self, active: impl Fn(&str) -> bool) {
        self.lock().retain(|path, _| active(path));
    }

    pub fn snapshot(&self) -> BTreeMap<String, PathObservation> {
        self.lock().clone()
    }
}

fn spec_failure(message: &str) -> AuditSpecState {
    AuditSpecState {
        config_error_code: parse_error_code(message),
        config_error_message: Some(truncate(message)),
        ..Default::default()
    }
}

fn truncate(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

fn raw_file_name(raw: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let name = value.get("file_name")?.as_str()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// SQL Server error number in a tiberius error text (`... (code: 33224, state: ...`).
pub fn parse_error_code(message: &str) -> Option<i32> {
    let rest = message.split("(code: ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// One row of `sys.server_audits` (+ file path, limits and runtime status).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogAudit {
    pub name: String,
    pub enabled: bool,
    pub log_file_path: Option<String>,
    pub status_desc: Option<String>,
    pub max_file_size_mb: i64,
    pub max_rollover_files: u32,
}

/// One row of `sys.dm_os_enumerate_fixed_drives`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedDrive {
    pub path: String,
    pub free_bytes: i64,
}

/// What the heartbeat read from SQL Server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SqlHealth {
    pub audits: Vec<CatalogAudit>,
    /// Empty when the DMV is unavailable or denied.
    pub drives: Vec<FixedDrive>,
    /// OS of the SQL Server host; decides how audit paths are joined and matched.
    pub host_os: HostOs,
}

/// Free bytes of the volume that holds the audit folder of `pattern`, as listed by
/// SQL Server. Windows: the drive letter (`None` for UNC paths). Linux: the longest
/// listed mount point that is a path prefix of the folder; `None` when the DMV lists
/// no such mount (it may return nothing or only drive-like paths), and for any
/// volume SQL Server did not list.
fn free_bytes(pattern: &str, os: HostOs, drives: &[FixedDrive]) -> Option<i64> {
    match os {
        HostOs::Windows => windows_free_bytes(pattern, drives),
        HostOs::Linux => posix_free_bytes(pattern, drives),
    }
}

fn posix_free_bytes(pattern: &str, drives: &[FixedDrive]) -> Option<i64> {
    let folder = pattern.trim();
    let folder = folder.rfind('/').map_or(folder, |i| &folder[..i]);
    drives
        .iter()
        .filter_map(|d| {
            let mount = d.path.trim();
            if !mount.starts_with('/') {
                return None;
            }
            let mount = mount.trim_end_matches('/');
            let covers = folder == mount
                || folder
                    .strip_prefix(mount)
                    .is_some_and(|rest| rest.starts_with('/'));
            covers.then_some((mount.len(), d.free_bytes))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, free)| free)
}

fn windows_free_bytes(pattern: &str, drives: &[FixedDrive]) -> Option<i64> {
    let mut chars = pattern.trim().chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    if chars.next() != Some(':') {
        return None;
    }
    drives
        .iter()
        .find(|d| {
            let mut c = d.path.trim().chars();
            c.next().is_some_and(|l| l.eq_ignore_ascii_case(&letter)) && c.next() == Some(':')
        })
        .map(|d| d.free_bytes)
}

/// Health of every path in `observed`. `sql` is the catalog read of this heartbeat, or
/// the reason it failed; a failure is reported as the path's error when the poll has
/// none of its own.
pub fn build_health(
    observed: &BTreeMap<String, PathObservation>,
    sql: &Result<SqlHealth, String>,
    now: NaiveDateTime,
) -> Vec<AuditHealth> {
    observed
        .iter()
        .map(|(path, obs)| {
            let mut health = AuditHealth {
                path: path.clone(),
                ..Default::default()
            };
            if let Some(coverage) = obs.coverage {
                health.audit_files = coverage.audit_files;
                health.oldest_file_unix_ms = coverage.oldest_file_unix_ms;
                health.total_file_bytes = coverage.total_file_bytes;
            }
            let mut progress: Vec<(u64, u64, String)> = obs
                .file_progress
                .iter()
                .filter(|(_, entry)| entry.rows_delivered > 0)
                .map(|(name, entry)| (entry.rows_delivered, entry.newest, name.clone()))
                .collect();
            progress.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            progress.truncate(MAX_FILE_PROGRESS_FILES);
            health.file_progress = progress
                .into_iter()
                .map(|(rows_delivered, _, file_name)| FileProgress {
                    file_name,
                    rows_delivered,
                })
                .collect();
            health.degraded_message = obs.degraded.clone().unwrap_or_default();
            health.reading_mode = obs.reading_mode.unwrap_or(ReadingMode::Unspecified) as i32;
            if let Some(newest) = obs.newest {
                health.newest_event_unix_ms = Some(newest.and_utc().timestamp_millis());
                health.lag_seconds = Some((now - newest).num_seconds().max(0));
            }
            let mut error = obs.error.clone();
            match sql {
                Ok(sql) => {
                    let audit = sql.audits.iter().find(|a| {
                        a.log_file_path.as_deref().is_some_and(|p| {
                            sql.host_os.audit_pattern(p).eq_ignore_ascii_case(path)
                        })
                    });
                    if let Some(audit) = audit {
                        health.audit_name = audit.name.clone();
                        health.enabled = Some(audit.enabled);
                        health.status_desc = audit.status_desc.clone();
                        health.max_file_size_bytes =
                            audit.max_file_size_mb.saturating_mul(1024 * 1024);
                        health.max_rollover_files = audit.max_rollover_files;
                    }
                    health.disk_free_bytes = free_bytes(path, sql.host_os, &sql.drives);
                }
                Err(reason) => {
                    error = error.or_else(|| Some((None, truncate(reason))));
                }
            }
            // Informational notices are shown for a while, then cleared, so that a
            // later problem changes the status again and is notified. They never
            // replace a read error.
            let recent = obs
                .unreadable_at
                .is_some_and(|at| (now - at).num_seconds() < UNREADABLE_SHOWN_SECONDS);
            let live_notice = obs
                .notice
                .as_ref()
                .filter(|(_, at)| (now - *at).num_seconds() < UNREADABLE_SHOWN_SECONDS);
            // A quiet path has been polled; this one never was.
            let unread = obs
                .unread_since
                .is_some_and(|since| (now - since).num_seconds() >= UNREAD_SHOWN_AFTER_SECONDS);
            let notice = if recent {
                Some(format!(
                    "{} audit record(s) since the agent started could not be read in full; \
                     sent marked as unreadable",
                    obs.unreadable
                ))
            } else if let Some((message, _)) = live_notice {
                Some(message.clone())
            } else if unread {
                Some("this audit path has not been read since the agent started".to_string())
            } else {
                None
            };
            if let Some(message) = notice {
                health.notice = Some(truncate(&message));
            }
            if let Some((code, message)) = error {
                health.last_error_code = code;
                health.last_error_message = Some(message);
            }
            health
        })
        .collect()
}

async fn read_sql_health(
    client: &mut Client<Compat<TcpStream>>,
    host_os: HostOs,
) -> Result<SqlHealth, String> {
    let rows = run_query(client, Query::new(AUDITS_SQL)).await?;
    let mut audits = Vec::with_capacity(rows.len());
    for row in &rows {
        audits.push(CatalogAudit {
            name: text(row, "name")?.unwrap_or_default(),
            enabled: row
                .try_get::<i32, _>("is_state_enabled")
                .ok()
                .flatten()
                .unwrap_or(0)
                != 0,
            log_file_path: text(row, "log_file_path")?,
            status_desc: None,
            max_file_size_mb: row
                .try_get::<i64, _>("max_file_size")
                .ok()
                .flatten()
                .unwrap_or(0)
                .max(0),
            max_rollover_files: row
                .try_get::<i32, _>("max_rollover_files")
                .ok()
                .flatten()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
        });
    }
    if let Ok(rows) = run_query(client, Query::new(STATUS_SQL)).await {
        for row in &rows {
            let (Ok(Some(name)), Ok(status)) = (text(row, "name"), text(row, "status_desc")) else {
                continue;
            };
            for audit in audits.iter_mut().filter(|a| a.name == name) {
                audit.status_desc.clone_from(&status);
            }
        }
    }
    let mut drives = Vec::new();
    if let Ok(rows) = run_query(client, Query::new(DRIVES_SQL)).await {
        for row in &rows {
            let (Ok(Some(path)), Ok(Some(free_bytes))) = (
                text(row, "fixed_drive_path"),
                row.try_get::<i64, _>("free_space_in_bytes"),
            ) else {
                continue;
            };
            drives.push(FixedDrive { path, free_bytes });
        }
    }
    Ok(SqlHealth {
        audits,
        drives,
        host_os,
    })
}

/// The collector's connection and the host OS asked once on it.
struct HealthConn {
    client: Client<Compat<TcpStream>>,
    host_os: Option<HostOs>,
}

impl HealthConn {
    async fn open(connection: &SqlConnection) -> Result<Self, String> {
        let tds = connection.tds().map_err(|e| e.to_string())?;
        Ok(Self {
            client: open(&tds).await?,
            host_os: None,
        })
    }

    async fn read(&mut self) -> Result<SqlHealth, String> {
        let host_os = match self.host_os {
            Some(os) => os,
            None => *self.host_os.insert(HostOs::detect(&mut self.client).await),
        };
        read_sql_health(&mut self.client, host_os).await
    }
}

/// Reads the catalog health over its own connection (never the poll's).
#[derive(Clone)]
pub struct AuditHealthCollector {
    connection: SqlConnection,
    poll: SharedPollHealth,
    client: Arc<tokio::sync::Mutex<Option<HealthConn>>>,
}

impl AuditHealthCollector {
    pub fn new(connection: SqlConnection, poll: SharedPollHealth) -> Self {
        Self {
            connection,
            poll,
            client: Arc::default(),
        }
    }

    async fn read(&self) -> Result<SqlHealth, String> {
        let mut slot = self.client.lock().await;
        let result = async {
            if slot.is_none() {
                *slot = Some(HealthConn::open(&self.connection).await?);
            }
            match slot.as_mut() {
                Some(conn) => conn.read().await,
                None => Err("no connection".into()),
            }
        }
        .await;
        if result.is_err() {
            *slot = None;
        }
        result.map_err(|e| self.connection.redact(&e))
    }

    /// The audit specification state, read over the same connection as the health.
    /// Bounded by [`SPEC_COLLECT_TIMEOUT`]; a failure is reported as `config_error_*`,
    /// never as an error of the heartbeat.
    pub async fn collect_specs(&self) -> AuditSpecState {
        let mut slot = self.client.lock().await;
        let result = tokio::time::timeout(SPEC_COLLECT_TIMEOUT, async {
            if slot.is_none() {
                *slot = Some(HealthConn::open(&self.connection).await?);
            }
            match slot.as_mut() {
                Some(conn) => Ok(read_audit_specs(&mut conn.client).await),
                None => Err("no connection".to_string()),
            }
        })
        .await;
        match result {
            Ok(Ok(state)) => state,
            Ok(Err(reason)) => {
                *slot = None;
                spec_failure(&self.connection.redact(&reason))
            }
            Err(_) => {
                // The abandoned connection may be mid-query: reconnect next time.
                *slot = None;
                spec_failure("audit specification query timed out")
            }
        }
    }

    /// The provider the [`crate::Reporter`] calls on every heartbeat; it reads the
    /// catalog every [`SPEC_EVERY_HEARTBEATS`] heartbeats and caches the result.
    pub fn spec_provider(self) -> AuditSpecProvider {
        AuditSpecProvider::throttled(SPEC_EVERY_HEARTBEATS, move || {
            let collector = self.clone();
            async move { collector.collect_specs().await }
        })
    }

    /// Health of every polled path. Bounded by [`COLLECT_TIMEOUT`]; failures become
    /// per-path errors.
    pub async fn collect(&self) -> Vec<AuditHealth> {
        let observed = self.poll.snapshot();
        if observed.is_empty() {
            return Vec::new();
        }
        let sql = match tokio::time::timeout(COLLECT_TIMEOUT, self.read()).await {
            Ok(result) => result,
            Err(_) => {
                // The abandoned connection may be mid-query: reconnect next time.
                *self.client.lock().await = None;
                Err("health query timed out".to_string())
            }
        };
        let now_ms = crate::logs::now_unix_ms();
        let now = chrono::DateTime::from_timestamp_millis(now_ms)
            .map(|t| t.naive_utc())
            .unwrap_or_default();
        build_health(&observed, &sql, now)
    }

    /// The provider the [`crate::Reporter`] calls on every heartbeat.
    pub fn provider(self) -> AuditHealthProvider {
        AuditHealthProvider::new(move || {
            let collector = self.clone();
            async move { collector.collect().await }
        })
    }
}

type HealthFuture = Pin<Box<dyn Future<Output = Vec<AuditHealth>> + Send>>;

/// Supplies the `audit_health` of each heartbeat.
#[derive(Clone)]
pub struct AuditHealthProvider(Arc<dyn Fn() -> HealthFuture + Send + Sync>);

impl AuditHealthProvider {
    pub fn new<F, Fut>(provider: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Vec<AuditHealth>> + Send + 'static,
    {
        Self(Arc::new(move || Box::pin(provider())))
    }

    pub(crate) async fn collect(&self) -> Vec<AuditHealth> {
        (self.0)().await
    }
}

impl std::fmt::Debug for AuditHealthProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuditHealthProvider")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(h: u32, m: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2024, 3, 1)
            .unwrap()
            .and_hms_opt(h, m, s)
            .unwrap()
    }

    const PATH: &str = "D:\\Audit\\*.sqlaudit";

    fn observed(obs: PathObservation) -> BTreeMap<String, PathObservation> {
        BTreeMap::from([(PATH.to_string(), obs)])
    }

    fn catalog() -> SqlHealth {
        SqlHealth {
            audits: vec![CatalogAudit {
                name: "SQLAudit".into(),
                enabled: true,
                log_file_path: Some("D:\\Audit\\".into()),
                status_desc: Some("STARTED".into()),
                ..Default::default()
            }],
            drives: vec![
                FixedDrive {
                    path: "C:\\".into(),
                    free_bytes: 1,
                },
                FixedDrive {
                    path: "d:\\".into(),
                    free_bytes: 5_000,
                },
            ],
            host_os: HostOs::Windows,
        }
    }

    fn linux_catalog(drives: &[(&str, i64)]) -> SqlHealth {
        SqlHealth {
            audits: vec![CatalogAudit {
                name: "SQLAudit".into(),
                enabled: true,
                log_file_path: Some("/var/opt/mssql/audit".into()),
                status_desc: Some("STARTED".into()),
                ..Default::default()
            }],
            drives: drives
                .iter()
                .map(|(path, free_bytes)| FixedDrive {
                    path: (*path).into(),
                    free_bytes: *free_bytes,
                })
                .collect(),
            host_os: HostOs::Linux,
        }
    }

    const LINUX_PATH: &str = "/var/opt/mssql/audit/*.sqlaudit";

    #[test]
    fn linux_health_matches_the_pattern_and_the_longest_mount_prefix() {
        let obs = BTreeMap::from([(LINUX_PATH.to_string(), PathObservation::default())]);
        let sql = linux_catalog(&[
            ("/", 1),
            ("/var/opt/mssql/", 99),
            ("/var/opt/mssqlx", 7),
            ("/var", 5),
        ]);
        let health = build_health(&obs, &Ok(sql), at(10, 0, 0));
        assert_eq!(health[0].audit_name, "SQLAudit");
        assert_eq!(health[0].status_desc.as_deref(), Some("STARTED"));
        assert_eq!(health[0].disk_free_bytes, Some(99));
    }

    #[test]
    fn a_degraded_path_is_said_for_as_long_as_it_is() {
        let health = SharedPollHealth::default();
        health.set_degraded("p", Some("rules not applied".into()));
        assert_eq!(
            health.snapshot()["p"].degraded.as_deref(),
            Some("rules not applied")
        );
        health.record_poll("p", None);
        assert!(health.snapshot()["p"].degraded.is_some());
        health.set_degraded("p", None);
        assert_eq!(health.snapshot()["p"].degraded, None);
    }

    #[test]
    fn unreadable_records_stay_counted_in_the_path_health() {
        let health = SharedPollHealth::default();
        health.record_unreadable("p", 1, at(9, 0, 0));
        health.record_unreadable("p", 2, at(10, 0, 0));
        health.record_poll("p", None);
        let observed = health.snapshot();
        let sql = Ok(linux_catalog(&[]));
        let built = build_health(&observed, &sql, at(10, 9, 59));
        assert_eq!(
            built[0].notice.as_deref(),
            Some(
                "3 audit record(s) since the agent started could not be read in full; \
                 sent marked as unreadable"
            )
        );
        assert_eq!(built[0].last_error_code, None);
        assert_eq!(built[0].last_error_message, None);
        // Ten clean minutes later the path is healthy again.
        let built = build_health(&observed, &sql, at(10, 10, 0));
        assert_eq!(built[0].notice, None);
    }

    #[test]
    fn a_path_never_read_says_so_and_a_quiet_one_does_not() {
        let health = SharedPollHealth::default();
        health.register("never", at(10, 0, 0));
        health.register("quiet", at(10, 0, 0));
        health.record_poll("quiet", None);
        // Registering it again changes nothing.
        health.register("quiet", at(10, 4, 0));
        health.register("never", at(10, 4, 0));
        let observed = health.snapshot();
        let sql = Ok(linux_catalog(&[]));
        let message = |now| {
            build_health(&observed, &sql, now)
                .into_iter()
                .map(|h| {
                    assert_eq!(h.last_error_code, None);
                    assert_eq!(h.last_error_message, None);
                    (h.path, h.notice)
                })
                .collect::<Vec<_>>()
        };
        let none = [("never".to_string(), None), ("quiet".to_string(), None)];
        assert_eq!(message(at(10, 4, 59)), none);
        assert_eq!(
            message(at(10, 5, 0)),
            [
                (
                    "never".to_string(),
                    Some("this audit path has not been read since the agent started".to_string())
                ),
                ("quiet".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_lost_file_is_shown_for_a_while() {
        let health = SharedPollHealth::default();
        health.record_notice("p", "audit file x was removed", at(10, 0, 0));
        health.record_poll("p", None);
        let observed = health.snapshot();
        let sql = Ok(linux_catalog(&[]));
        let message = |now| {
            let health = build_health(&observed, &sql, now);
            assert_eq!(health[0].last_error_code, None);
            assert_eq!(health[0].last_error_message, None);
            health[0].notice.clone()
        };
        assert_eq!(
            message(at(10, 9, 0)).as_deref(),
            Some("audit file x was removed")
        );
        assert_eq!(message(at(10, 10, 0)), None);
    }

    #[test]
    fn linux_health_uses_root_and_omits_disk_without_a_posix_mount() {
        let obs = BTreeMap::from([(LINUX_PATH.to_string(), PathObservation::default())]);
        let root_only = build_health(&obs, &Ok(linux_catalog(&[("/", 42)])), at(10, 0, 0));
        assert_eq!(root_only[0].disk_free_bytes, Some(42));
        // Only drive letters, a sibling directory, or nothing at all: no disk, no error.
        for drives in [vec![("C:\\", 1)], vec![("/var/opt/mssqlx", 7)], Vec::new()] {
            let health = build_health(&obs, &Ok(linux_catalog(&drives)), at(10, 0, 0));
            assert_eq!(health[0].disk_free_bytes, None, "{drives:?}");
            assert_eq!(health[0].last_error_message, None);
        }
    }

    #[test]
    fn health_combines_catalog_cached_poll_and_lag() {
        let obs = observed(PathObservation {
            newest: Some(at(10, 0, 0)),
            ..Default::default()
        });
        let health = build_health(&obs, &Ok(catalog()), at(10, 5, 30));
        assert_eq!(health.len(), 1);
        let h = &health[0];
        assert_eq!(h.path, PATH);
        assert_eq!(h.audit_name, "SQLAudit");
        assert_eq!(h.enabled, Some(true));
        assert_eq!(h.status_desc.as_deref(), Some("STARTED"));
        assert_eq!(
            h.newest_event_unix_ms,
            Some(at(10, 0, 0).and_utc().timestamp_millis())
        );
        assert_eq!(h.lag_seconds, Some(330));
        assert_eq!(h.disk_free_bytes, Some(5_000));
        assert_eq!(h.disk_total_bytes, None);
        assert_eq!(h.last_error_code, None);
        assert_eq!(h.last_error_message, None);
    }

    #[test]
    fn missing_files_error_is_recorded_with_its_code() {
        let poll = SharedPollHealth::default();
        poll.record_error(
            PATH,
            "query: Token error: 'Cannot bulk load.' on server S executing  on line 1 (code: 33224, state: 1, class: 16)",
        );
        let health = build_health(&poll.snapshot(), &Ok(catalog()), at(10, 0, 0));
        assert_eq!(health[0].last_error_code, Some(33224));
        assert!(health[0]
            .last_error_message
            .as_deref()
            .unwrap()
            .contains("Cannot bulk load"));
        assert_eq!(health[0].notice, None);
        assert_eq!(health[0].newest_event_unix_ms, None);
        assert_eq!(health[0].lag_seconds, None);
    }

    #[test]
    fn a_real_error_and_a_notice_coexist_in_their_own_fields() {
        let poll = SharedPollHealth::default();
        poll.record_error(PATH, "query timed out");
        poll.record_unreadable(PATH, 2, at(10, 0, 0));
        let health = build_health(&poll.snapshot(), &Ok(catalog()), at(10, 1, 0));
        let h = &health[0];
        assert_eq!(h.last_error_code, None);
        assert_eq!(h.last_error_message.as_deref(), Some("query timed out"));
        assert_eq!(
            h.notice.as_deref(),
            Some(
                "2 audit record(s) since the agent started could not be read in full; \
                 sent marked as unreadable"
            )
        );
    }

    #[test]
    fn a_successful_poll_clears_the_error_and_keeps_the_newest_time() {
        let poll = SharedPollHealth::default();
        poll.record_poll(PATH, Some(at(9, 0, 0)));
        poll.record_error(PATH, "query timed out");
        poll.record_poll(PATH, None);
        let snap = poll.snapshot();
        assert_eq!(snap[PATH].error, None);
        assert_eq!(snap[PATH].newest, Some(at(9, 0, 0)));
        assert_eq!(parse_error_code("query timed out"), None);
    }

    #[test]
    fn disk_is_omitted_for_unc_paths_and_unlisted_drives() {
        let unc = "\\\\fileserver\\audit\\*.sqlaudit".to_string();
        let other = "E:\\Audit\\*.sqlaudit".to_string();
        let obs = BTreeMap::from([
            (unc.clone(), PathObservation::default()),
            (other.clone(), PathObservation::default()),
        ]);
        let health = build_health(&obs, &Ok(catalog()), at(10, 0, 0));
        assert!(health.iter().all(|h| h.disk_free_bytes.is_none()));
        // Without the DMV (older version, no permission) the local drive is omitted too.
        let mut no_dmv = catalog();
        no_dmv.drives.clear();
        let obs = observed(PathObservation::default());
        let health = build_health(&obs, &Ok(no_dmv), at(10, 0, 0));
        assert_eq!(health[0].disk_free_bytes, None);
        assert_eq!(health[0].enabled, Some(true));
    }

    #[test]
    fn a_failed_catalog_read_is_a_health_error_not_a_crash() {
        let obs = observed(PathObservation::default());
        let health = build_health(&obs, &Err("sql login: refused".into()), at(10, 0, 0));
        assert_eq!(health[0].enabled, None);
        assert_eq!(health[0].last_error_code, None);
        assert_eq!(
            health[0].last_error_message.as_deref(),
            Some("sql login: refused")
        );
        assert_eq!(health[0].notice, None);
    }

    #[test]
    fn health_reports_coverage_facts_and_catalog_limits() {
        let poll = SharedPollHealth::default();
        poll.set_coverage(
            PATH,
            CoverageFacts {
                audit_files: 3,
                oldest_file_unix_ms: 1_700_000_000_000,
                total_file_bytes: 9_000,
            },
        );
        let mut sql = catalog();
        sql.audits[0].max_file_size_mb = 256;
        sql.audits[0].max_rollover_files = 50;
        let health = build_health(&poll.snapshot(), &Ok(sql), at(10, 0, 0));
        let h = &health[0];
        assert_eq!(h.audit_files, 3);
        assert_eq!(h.oldest_file_unix_ms, 1_700_000_000_000);
        assert_eq!(h.total_file_bytes, 9_000);
        assert_eq!(h.max_file_size_bytes, 268_435_456);
        assert_eq!(h.max_rollover_files, 50);
    }

    #[test]
    fn degraded_text_is_reported_as_degraded_not_as_a_read_error() {
        let poll = SharedPollHealth::default();
        poll.set_degraded(
            PATH,
            Some("SQL Server cannot run the exclusion rules (error 8632)".into()),
        );
        let health = build_health(&poll.snapshot(), &Ok(catalog()), at(10, 0, 0));
        let h = &health[0];
        assert_eq!(
            h.degraded_message,
            "SQL Server cannot run the exclusion rules (error 8632)"
        );
        assert_eq!(h.last_error_code, None);
        assert_eq!(h.last_error_message, None);
    }

    fn event_from(file: &str) -> crate::pb::AuditEvent {
        crate::pb::AuditEvent {
            raw: format!(r#"{{"file_name":"{file}"}}"#),
            ..Default::default()
        }
    }

    #[test]
    fn reading_mode_is_reported_and_unknown_stays_unspecified() {
        for (mode, want) in [
            (Some(ReadingMode::PerFile), ReadingMode::PerFile),
            (Some(ReadingMode::WholePattern), ReadingMode::WholePattern),
            (
                Some(ReadingMode::FullScanFallback),
                ReadingMode::FullScanFallback,
            ),
            (None, ReadingMode::Unspecified),
        ] {
            let obs = observed(PathObservation {
                reading_mode: mode,
                ..Default::default()
            });
            let health = build_health(&obs, &Ok(catalog()), at(10, 0, 0));
            assert_eq!(health[0].reading_mode, want as i32, "mode {mode:?}");
        }
    }

    #[test]
    fn reading_mode_setter_tracks_the_current_state() {
        let poll = SharedPollHealth::default();
        poll.register("p", at(10, 0, 0));
        assert_eq!(poll.snapshot()["p"].reading_mode, None);
        poll.set_reading_mode("p", Some(ReadingMode::WholePattern));
        assert_eq!(
            poll.snapshot()["p"].reading_mode,
            Some(ReadingMode::WholePattern)
        );
        poll.set_reading_mode("p", Some(ReadingMode::PerFile));
        assert_eq!(
            poll.snapshot()["p"].reading_mode,
            Some(ReadingMode::PerFile)
        );
    }

    #[test]
    fn file_progress_is_busy_first_then_newest_and_capped() {
        let poll = SharedPollHealth::default();
        poll.record_delivered(PATH, &[event_from("old.sqlaudit")]);
        poll.record_delivered(PATH, &[event_from("new.sqlaudit")]);
        poll.record_delivered(
            PATH,
            &[event_from("busy.sqlaudit"), event_from("busy.sqlaudit")],
        );
        let health = build_health(&poll.snapshot(), &Ok(catalog()), at(10, 0, 0));
        let files: Vec<_> = health[0]
            .file_progress
            .iter()
            .map(|p| (p.file_name.as_str(), p.rows_delivered))
            .collect();
        assert_eq!(
            files,
            [
                ("busy.sqlaudit", 2),
                ("new.sqlaudit", 1),
                ("old.sqlaudit", 1)
            ]
        );

        let many: Vec<_> = (0..250)
            .map(|i| event_from(&format!("f{i}.sqlaudit")))
            .collect();
        poll.record_delivered(PATH, &many);
        let snapshot = poll.snapshot();
        assert!(snapshot[PATH].file_progress.len() <= MAX_FILE_PROGRESS_FILES);
        let health = build_health(&snapshot, &Ok(catalog()), at(10, 0, 0));
        assert_eq!(health[0].file_progress.len(), MAX_FILE_PROGRESS_FILES);
        assert!(health[0].file_progress.iter().all(|p| p.rows_delivered > 0));
    }
}
