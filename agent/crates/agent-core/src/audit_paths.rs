//! Audit path settings, discovery and multi-path SQL Server reading.

use crate::audit_health::SharedPollHealth;
use crate::categories::SharedCategories;
use crate::exclusions::SharedExclusions;
use crate::host_os::HostOs;
use crate::pb::{AuditEvent, Category};
use crate::source::{Source, SourceError};
use crate::sqlserver::{open, run_query, text, SqlConnection, SqlServerConfig, SqlServerSource};
use crate::sqlserver_cursor::StartFrom;
use crate::sqlserver_map::event_id;
use crate::turn::{PathReader, Turn};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tiberius::Client;
use tiberius::Query;
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_util::compat::Compat;

/// How often AUTO mode re-reads the server audit catalog.
pub const REDISCOVERY_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Retry delay after a failed discovery; known paths keep being read meanwhile.
const DISCOVERY_RETRY: Duration = Duration::from_secs(60);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(30);

/// Server audits with their file path (NULL for non-file audits).
const DISCOVERY_SQL: &str = "SELECT CAST(sa.name AS nvarchar(128)) AS name, \
    CAST(sa.is_state_enabled AS int) AS is_state_enabled, \
    CAST(sfa.log_file_path AS nvarchar(520)) AS log_file_path \
    FROM sys.server_audits sa \
    LEFT JOIN sys.server_file_audits sfa ON sfa.audit_id = sa.audit_id \
    ORDER BY sa.name";

/// How `AUDIT_PATH` was configured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditPathSetting {
    /// One or more explicit `sys.fn_get_audit_file` patterns.
    Patterns(Vec<String>),
    /// Discover every enabled file audit, skipping `exclude` audit names.
    Auto { exclude: Vec<String> },
}

/// One row of the server audit catalog (`sys.server_audits` + `sys.server_file_audits`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditCatalogRow {
    pub name: String,
    pub enabled: bool,
    pub log_file_path: Option<String>,
}

/// One audit as reported by discovery and printed for the installer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    pub audit_name: String,
    /// `fn_get_audit_file` pattern; empty when the audit is not backed by files.
    pub path: String,
    pub enabled: bool,
    pub file_audit: bool,
}

/// Maps catalog rows to discovery entries. Non-file audits keep `file_audit=false`
/// and an empty path so they are listed but never read. Patterns are joined with the
/// separator of the SQL Server host OS.
pub fn audit_entries(rows: &[AuditCatalogRow], os: HostOs) -> Vec<AuditEntry> {
    rows.iter()
        .map(|row| {
            let path = row
                .log_file_path
                .as_deref()
                .map(|path| os.audit_pattern(path))
                .unwrap_or_default();
            let file_audit = !path.is_empty();
            AuditEntry {
                audit_name: row.name.clone(),
                path: if file_audit { path } else { String::new() },
                enabled: row.enabled,
                file_audit,
            }
        })
        .collect()
}

/// Paths AUTO reads: enabled file audits whose name is not excluded, deduplicated.
pub fn selected_paths(entries: &[AuditEntry], exclude: &[String]) -> Vec<String> {
    let exclude: BTreeSet<&str> = exclude
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect();
    let mut paths = BTreeSet::new();
    for entry in entries {
        if entry.enabled
            && entry.file_audit
            && !entry.path.is_empty()
            && !exclude.contains(entry.audit_name.trim())
        {
            paths.insert(entry.path.clone());
        }
    }
    paths.into_iter().collect()
}

/// The installer-facing JSON array, one object per audit.
pub fn discovery_json(entries: &[AuditEntry]) -> String {
    serde_json::to_string(entries).unwrap_or_else(|_| "[]".to_string())
}

/// Runs a discovery and formats its result as the installer JSON.
pub async fn discovery_report(discovery: &mut impl AuditDiscovery) -> Result<String, SourceError> {
    Ok(discovery_json(&discovery.discover().await?))
}

/// The set of audit paths currently read. Removed paths are only dropped from the
/// set: their cursor files are never touched, so a reappearing path resumes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathSet {
    active: BTreeSet<String>,
}

/// Paths added and removed by one re-discovery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

impl PathSet {
    pub fn with_paths(paths: impl IntoIterator<Item = String>) -> Self {
        Self {
            active: paths.into_iter().collect(),
        }
    }

    pub fn active(&self) -> impl Iterator<Item = &str> {
        self.active.iter().map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Replaces the active set, reporting what changed.
    pub fn apply(&mut self, paths: impl IntoIterator<Item = String>) -> PathChange {
        let next: BTreeSet<String> = paths.into_iter().collect();
        let added = next.difference(&self.active).cloned().collect();
        let removed = self.active.difference(&next).cloned().collect();
        self.active = next;
        PathChange { added, removed }
    }
}

/// Stable 64-bit hash (FNV-1a) used to name one cursor file per audit path.
fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A file beside `base` with `suffix` appended to its name.
fn sibling_path(base: &Path, suffix: &str) -> PathBuf {
    match base.file_name() {
        Some(name) => {
            let mut name = name.to_os_string();
            name.push(suffix);
            let mut path = base.to_path_buf();
            path.set_file_name(name);
            path
        }
        None => PathBuf::from(format!("{}{suffix}", base.display())),
    }
}

/// Cursor file of one audit pattern beside the base cursor file. The full pattern is
/// part of the key, so equal file names in two directories never share a cursor.
pub fn path_state_path(base: &Path, pattern: &str) -> PathBuf {
    sibling_path(base, &format!(".{:016x}", stable_hash(pattern.as_bytes())))
}

/// Bits reserved for the per-path sequence namespace (a path never shares an
/// event id with another path).
const NAMESPACE_SHIFT: u32 = 48;

/// Maps each audit path to its sequence namespace. Entries are kept forever, so a
/// removed path keeps its ids when it reappears.
#[derive(Debug, Default, Serialize, Deserialize)]
struct NamespaceStore {
    #[serde(default)]
    next: u16,
    #[serde(default)]
    namespaces: BTreeMap<String, u16>,
    /// The discovered paths being read: one that discovery no longer finds is
    /// still read to its end, also after a restart.
    #[serde(default)]
    reading: BTreeSet<String>,
}

impl NamespaceStore {
    fn load(path: &Path) -> Result<Self, SourceError> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| SourceError::Read(format!("corrupt audit path namespaces: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(SourceError::Read(format!(
                "reading audit path namespaces: {e}"
            ))),
        }
    }

    fn save(&self, path: &Path) -> Result<(), SourceError> {
        let body = serde_json::to_vec(self)
            .map_err(|e| SourceError::Read(format!("encoding audit path namespaces: {e}")))?;
        crate::sqlserver_cursor::write_durably(path, &body)
    }

    /// Namespace of `path`, assigning the next free one on first use.
    fn assign(&mut self, path: &str) -> Result<u16, SourceError> {
        if let Some(namespace) = self.namespaces.get(path) {
            return Ok(*namespace);
        }
        let namespace = self.next.max(1);
        self.next = namespace
            .checked_add(1)
            .ok_or_else(|| SourceError::Read("too many audit paths".into()))?;
        self.namespaces.insert(path.to_string(), namespace);
        Ok(namespace)
    }

    fn sequence_base(&self, path: &str) -> u64 {
        self.namespaces
            .get(path)
            .map_or(0, |namespace| u64::from(*namespace) << NAMESPACE_SHIFT)
    }
}

type CatalogConnection = (Client<Compat<TcpStream>>, HostOs);

async fn connect_catalog(conn: &SqlConnection) -> Result<CatalogConnection, SourceError> {
    let tds = conn.tds()?;
    let mut client = tokio::time::timeout(DISCOVERY_TIMEOUT, open(&tds))
        .await
        .map_err(|_| SourceError::Read("audit discovery connect timed out".into()))?
        .map_err(|error| SourceError::Read(conn.redact(&error)))?;
    let os = HostOs::detect(&mut client).await;
    Ok((client, os))
}

async fn read_catalog(
    conn: &SqlConnection,
    (client, os): &mut CatalogConnection,
) -> Result<Vec<AuditEntry>, SourceError> {
    let fail = |error: String| SourceError::Read(conn.redact(&error));
    let rows = run_query(client, Query::new(DISCOVERY_SQL))
        .await
        .map_err(fail)?;
    let mut catalog = Vec::with_capacity(rows.len());
    for row in &rows {
        let name = text(row, "name").map_err(fail)?.unwrap_or_default();
        let enabled = row
            .try_get::<i32, _>("is_state_enabled")
            .ok()
            .flatten()
            .unwrap_or(0)
            != 0;
        let log_file_path = text(row, "log_file_path").map_err(fail)?;
        catalog.push(AuditCatalogRow {
            name,
            enabled,
            log_file_path,
        });
    }
    Ok(audit_entries(&catalog, *os))
}

/// Reads the SQL Server audit catalog. Read-only: one SELECT over the catalog views.
pub async fn discover_audits(conn: &SqlConnection) -> Result<Vec<AuditEntry>, SourceError> {
    read_catalog(conn, &mut connect_catalog(conn).await?).await
}

/// Where AUTO discovery comes from; [`SqlServerDiscovery`] in production.
pub trait AuditDiscovery: Send {
    fn discover(&mut self) -> impl Future<Output = Result<Vec<AuditEntry>, SourceError>> + Send;
}

/// Discovery through the configured SQL Server connection.
pub struct SqlServerDiscovery {
    connection: SqlConnection,
    /// Kept between discoveries.
    open: Option<CatalogConnection>,
}

impl SqlServerDiscovery {
    pub fn new(connection: SqlConnection) -> Self {
        Self {
            connection,
            open: None,
        }
    }
}

impl AuditDiscovery for SqlServerDiscovery {
    async fn discover(&mut self) -> Result<Vec<AuditEntry>, SourceError> {
        // Taken out while in use: a failed or dropped query leaves none behind.
        if let Some(mut open) = self.open.take() {
            if let Ok(entries) = read_catalog(&self.connection, &mut open).await {
                self.open = Some(open);
                return Ok(entries);
            }
            // The server may have restarted since: try once on a new one.
        }
        let mut open = connect_catalog(&self.connection).await?;
        let entries = read_catalog(&self.connection, &mut open).await?;
        self.open = Some(open);
        Ok(entries)
    }
}

/// Settings of a [`MultiPathSource`].
pub struct MultiPathConfig {
    pub connection: SqlConnection,
    pub paths: AuditPathSetting,
    pub instance_id: String,
    /// Base cursor file: a lone explicit path keeps it, every other path gets a
    /// derived file keyed by its full pattern.
    pub state_path: PathBuf,
    pub poll_interval: Duration,
    pub batch_size: usize,
    pub start_from: StartFrom,
    pub categories: Vec<Category>,
}

struct AutoState<D> {
    discovery: D,
    exclude: Vec<String>,
    next_at: Instant,
    last_error: Option<String>,
}

/// Now, UTC, for the health of a path.
fn now() -> chrono::NaiveDateTime {
    chrono::DateTime::from_timestamp_millis(crate::logs::now_unix_ms())
        .unwrap_or_default()
        .naive_utc()
}

/// Reads every configured audit path, one SQL source per pattern, and refreshes the
/// AUTO path set at startup and every [`REDISCOVERY_INTERVAL`].
pub struct MultiPathSource<D = SqlServerDiscovery, R = SqlServerSource> {
    cfg: MultiPathConfig,
    paths: PathSet,
    sources: BTreeMap<String, R>,
    open: Box<dyn Fn(SqlServerConfig) -> Result<R, SourceError> + Send + Sync>,
    /// When each path that has nothing to do is worth another turn.
    due: BTreeMap<String, Instant>,
    /// The path whose turn was last.
    last: Option<String>,
    /// Paths that could not be opened, and why: shown in their health.
    unopened: BTreeMap<String, String>,
    /// Discoveries in a row that did not name each path read.
    missed: BTreeMap<String, u32>,
    /// Held while this process uses the state folder.
    _lock: Option<std::fs::File>,
    pending: Option<String>,
    auto: Option<AutoState<D>>,
    exclusions: SharedExclusions,
    categories: SharedCategories,
    /// One explicit path keeps the legacy sequence space; every other mode gives
    /// each path its own namespace so ids never collide across directories.
    single_path: bool,
    namespaces: NamespaceStore,
    namespace_path: PathBuf,
    health: SharedPollHealth,
}

impl MultiPathSource<SqlServerDiscovery> {
    /// Builds the production source (SQL discovery for AUTO). No connection yet.
    pub fn new(cfg: MultiPathConfig) -> Result<Self, SourceError> {
        let discovery = SqlServerDiscovery::new(cfg.connection.clone());
        let lock = lock_state(&cfg.state_path)?;
        let mut source = Self::with_discovery(cfg, discovery)?;
        source._lock = lock;
        Ok(source)
    }
}

/// Keeps a second agent out of the state folder: two would give the same
/// numbers to different rows. Only Windows can do this with the standard
/// library (a file nobody else may open, released when the process ends).
pub(crate) fn lock_state(state_path: &Path) -> Result<Option<std::fs::File>, SourceError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let path = sibling_path(state_path, ".lock");
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .share_mode(0)
            .open(&path)
            .map(Some)
            .map_err(|e| {
                SourceError::Read(format!(
                    "another agent is using this state folder ({}): {e}",
                    path.display()
                ))
            })
    }
    #[cfg(not(windows))]
    {
        let _ = state_path;
        Ok(None)
    }
}

impl<D: AuditDiscovery> MultiPathSource<D> {
    /// Builds a source with an injected discovery (tests never reach SQL).
    pub fn with_discovery(cfg: MultiPathConfig, discovery: D) -> Result<Self, SourceError> {
        Self::with_readers(cfg, discovery, Box::new(SqlServerSource::new))
    }
}

impl<D: AuditDiscovery, R: PathReader> MultiPathSource<D, R> {
    /// Builds a source that opens each path with `open`.
    pub(crate) fn with_readers(
        cfg: MultiPathConfig,
        discovery: D,
        open: Box<dyn Fn(SqlServerConfig) -> Result<R, SourceError> + Send + Sync>,
    ) -> Result<Self, SourceError> {
        // Validate the connection settings even when AUTO starts with no path.
        cfg.connection.tds()?;
        let single_path =
            matches!(&cfg.paths, AuditPathSetting::Patterns(paths) if paths.len() == 1);
        let namespace_path = sibling_path(&cfg.state_path, ".paths");
        let namespaces = if single_path {
            NamespaceStore::default()
        } else {
            NamespaceStore::load(&namespace_path)?
        };
        let (paths, auto) = match &cfg.paths {
            AuditPathSetting::Patterns(patterns) => (PathSet::with_paths(patterns.clone()), None),
            AuditPathSetting::Auto { exclude } => (
                PathSet::default(),
                Some(AutoState {
                    discovery,
                    exclude: exclude.clone(),
                    next_at: Instant::now(),
                    last_error: None,
                }),
            ),
        };
        // agent.conf CATEGORIES seeds the shared holder until controld replaces it.
        let categories = SharedCategories::new(cfg.categories.clone());
        let mut source = Self {
            cfg,
            paths,
            sources: BTreeMap::new(),
            open,
            due: BTreeMap::new(),
            last: None,
            missed: BTreeMap::new(),
            _lock: None,
            unopened: BTreeMap::new(),
            pending: None,
            auto,
            exclusions: SharedExclusions::default(),
            categories,
            single_path,
            namespaces,
            namespace_path,
            health: SharedPollHealth::default(),
        };
        source.sync_sources();
        Ok(source)
    }

    /// Uses the reporter's central exclusion rules for every current and future path.
    #[must_use]
    pub fn with_exclusions(mut self, exclusions: SharedExclusions) -> Self {
        self.exclusions = exclusions.clone();
        for source in self.sources.values_mut() {
            source.use_exclusions(exclusions.clone());
        }
        self
    }

    /// Uses the reporter's instance categories for every current and future path.
    #[must_use]
    pub fn with_categories(mut self, categories: SharedCategories) -> Self {
        self.categories = categories.clone();
        for source in self.sources.values_mut() {
            source.use_categories(categories.clone());
        }
        self
    }

    /// Publishes every path's poll results into `health` (the heartbeat reads it).
    #[must_use]
    pub fn with_health(mut self, health: SharedPollHealth) -> Self {
        for source in self.sources.values_mut() {
            source.use_health(health.clone());
        }
        for path in self.sources.keys() {
            health.register(path, now());
        }
        for (path, error) in &self.unopened {
            health.record_error(path, error);
        }
        self.health = health;
        self
    }

    /// Cursor file of one pattern: the base file for a lone explicit path (existing
    /// deployments keep their cursor), a per-pattern file otherwise.
    fn cursor_path(&self, pattern: &str) -> PathBuf {
        match &self.cfg.paths {
            AuditPathSetting::Patterns(paths) if paths.len() == 1 => self.cfg.state_path.clone(),
            _ => path_state_path(&self.cfg.state_path, pattern),
        }
    }

    fn source_for(&self, pattern: &str) -> Result<R, SourceError> {
        let mut source = (self.open)(SqlServerConfig {
            connection: self.cfg.connection.clone(),
            audit_path: pattern.to_string(),
            instance_id: self.cfg.instance_id.clone(),
            state_path: self.cursor_path(pattern),
            poll_interval: self.cfg.poll_interval,
            batch_size: self.cfg.batch_size,
            start_from: self.cfg.start_from,
            categories: self.cfg.categories.clone(),
        })?;
        source.use_exclusions(self.exclusions.clone());
        source.use_categories(self.categories.clone());
        source.use_health(self.health.clone());
        self.health.register(pattern, now());
        Ok(source)
    }

    /// Opens sources for added paths and drops removed explicit ones. A path
    /// discovery no longer finds stays until it is read to its end. Cursor files
    /// are never deleted: a path resumes from its cursor when it reappears.
    fn sync_sources(&mut self) {
        let active: BTreeSet<String> = self.paths.active().map(str::to_string).collect();
        let mut wanted = active.clone();
        if self.auto.is_some() {
            wanted.extend(self.namespaces.reading.iter().cloned());
        } else {
            self.sources.retain(|path, _| active.contains(path));
        }
        self.unopened.clear();
        for path in &wanted {
            if self.sources.contains_key(path) {
                continue;
            }
            if !self.single_path {
                if let Err(error) = self.namespaces.assign(path) {
                    tracing::error!(path = %path, error = %error, "cannot assign an event namespace; skipping it");
                    self.unopened.insert(path.clone(), error.to_string());
                    continue;
                }
                if self.auto.is_some() {
                    self.namespaces.reading.insert(path.clone());
                }
                if let Err(error) = self.namespaces.save(&self.namespace_path) {
                    tracing::error!(path = %path, error = %error, "cannot persist the event namespace; skipping it");
                    self.unopened.insert(path.clone(), error.to_string());
                    continue;
                }
            }
            match self.source_for(path) {
                Ok(source) => {
                    self.sources.insert(path.clone(), source);
                }
                Err(error) => {
                    tracing::error!(
                        path = %path,
                        error = %error,
                        "cannot open audit path; skipping it"
                    );
                    self.unopened.insert(path.clone(), error.to_string());
                }
            }
        }
        let sources = &self.sources;
        self.health.retain(|path| wanted.contains(path));
        for (path, error) in &self.unopened {
            self.health.record_error(path, error);
        }
        self.due.retain(|path, _| sources.contains_key(path));
    }

    /// Drops a path that discovery no longer finds, now that it has nothing more.
    /// One answer without it is not enough: it must be two in a row.
    fn retire(&mut self, path: &str) {
        if self.auto.is_none() || self.missed.get(path).map_or(true, |n| *n < 2) {
            return;
        }
        tracing::info!(path = %path, "removed audit path read to its end");
        self.sources.remove(path);
        self.due.remove(path);
        self.health.retain(|p| p != path);
        self.namespaces.reading.remove(path);
        if let Err(error) = self.namespaces.save(&self.namespace_path) {
            tracing::error!(path = %path, error = %error, "cannot persist the audit paths");
        }
    }

    /// The next path after the last one whose turn has come.
    fn next_due(&self, now: Instant) -> Option<String> {
        let ready = |path: &&String| self.due.get(*path).map_or(true, |due| *due <= now);
        let after = |path: &&String| self.last.as_ref().map_or(true, |last| *path > last);
        self.sources
            .keys()
            .filter(after)
            .find(ready)
            .or_else(|| self.sources.keys().find(ready))
            .cloned()
    }

    /// When a path is due again or discovery is.
    fn next_wake(&self) -> Instant {
        let now = Instant::now();
        let paths = self.sources.keys().filter_map(|path| self.due.get(path));
        paths
            .copied()
            .chain(self.auto.as_ref().map(|auto| auto.next_at))
            .min()
            .filter(|wake| *wake > now)
            .unwrap_or(now + self.cfg.poll_interval)
    }

    /// Sequence base added to this path's events; 0 for a lone explicit path.
    fn sequence_base(&self, path: &str) -> u64 {
        if self.single_path {
            0
        } else {
            self.namespaces.sequence_base(path)
        }
    }

    /// Re-discovers AUTO paths when due. Failures keep the known paths and are
    /// logged once per distinct error, then retried after [`DISCOVERY_RETRY`].
    async fn maybe_discover(&mut self) {
        let due = self
            .auto
            .as_ref()
            .is_some_and(|auto| Instant::now() >= auto.next_at);
        if !due {
            return;
        }
        let result = match self.auto.as_mut() {
            Some(auto) => auto.discovery.discover().await,
            None => return,
        };
        match result {
            Ok(entries) => {
                let selected = match &self.auto {
                    Some(auto) => selected_paths(&entries, &auto.exclude),
                    None => return,
                };
                let change = self.paths.apply(selected);
                if !change.added.is_empty() || !change.removed.is_empty() {
                    tracing::info!(
                        added = change.added.len(),
                        removed = change.removed.len(),
                        active = self.paths.len(),
                        "audit paths rediscovered"
                    );
                }
                self.sync_sources();
                let active: BTreeSet<&str> = self.paths.active().collect();
                for path in self.sources.keys() {
                    if active.contains(path.as_str()) {
                        self.missed.remove(path);
                    } else {
                        *self.missed.entry(path.clone()).or_default() += 1;
                    }
                }
                if let Some(auto) = &mut self.auto {
                    auto.next_at = Instant::now() + REDISCOVERY_INTERVAL;
                    auto.last_error = None;
                }
            }
            Err(error) => {
                let message = error.to_string();
                let first = self
                    .auto
                    .as_ref()
                    .is_some_and(|auto| auto.last_error.as_deref() != Some(message.as_str()));
                if first {
                    tracing::warn!(
                        error = %message,
                        known_paths = self.paths.len(),
                        "audit path discovery failed; keeping known paths and retrying"
                    );
                } else {
                    tracing::debug!(error = %message, "audit path discovery still failing");
                }
                if let Some(auto) = &mut self.auto {
                    auto.last_error = Some(message);
                    auto.next_at = Instant::now() + DISCOVERY_RETRY;
                }
            }
        }
    }
}

/// One turn per path that is due, sleeping only when none is: an idle, failing
/// or waiting path delays the others by at most one poll.
impl<D: AuditDiscovery, R: PathReader> Source for MultiPathSource<D, R> {
    async fn next_batch(&mut self) -> Result<Option<Vec<AuditEvent>>, SourceError> {
        loop {
            self.maybe_discover().await;
            let Some(path) = self.next_due(Instant::now()) else {
                tokio::time::sleep_until(self.next_wake()).await;
                continue;
            };
            let base = self.sequence_base(&path);
            self.last = Some(path.clone());
            let Some(source) = self.sources.get_mut(&path) else {
                continue;
            };
            let turn = source.turn().await?;
            let now = Instant::now();
            match turn {
                Turn::Events(mut events) => {
                    self.due.remove(&path);
                    if base != 0 {
                        for event in &mut events {
                            event.sequence_no = base.saturating_add(event.sequence_no);
                            event.id = event_id(&event.instance_id, event.sequence_no);
                        }
                    }
                    self.pending = Some(path);
                    return Ok(Some(events));
                }
                Turn::Again => {
                    self.due.remove(&path);
                }
                Turn::Idle => {
                    self.due.insert(path.clone(), now + self.cfg.poll_interval);
                    self.retire(&path);
                }
                Turn::Gone(wait) => {
                    self.due.insert(path.clone(), now + wait);
                    self.retire(&path);
                }
                Turn::Wait(wait) => {
                    self.due.insert(path, now + wait);
                }
            }
        }
    }

    fn commit(&mut self) -> Result<(), SourceError> {
        if let Some(path) = self.pending.take() {
            if let Some(source) = self.sources.get_mut(&path) {
                source.committed()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlserver_cursor::{Cursor, Position};
    use chrono::NaiveDate;

    fn entry(name: &str, path: &str, enabled: bool, file_audit: bool) -> AuditEntry {
        AuditEntry {
            audit_name: name.into(),
            path: path.into(),
            enabled,
            file_audit,
        }
    }

    fn position(file: &str, offset: i64) -> Position {
        Position {
            event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_opt(1, 2, 3)
                .unwrap(),
            file_name: file.into(),
            offset,
            row_seq: 1,
        }
    }

    #[test]
    fn pattern_appends_the_wildcard_and_normalizes_the_trailing_separator() {
        let win = HostOs::Windows;
        assert_eq!(
            win.audit_pattern("F:\\SQLAudit\\"),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        assert_eq!(
            win.audit_pattern("F:\\SQLAudit"),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        assert_eq!(
            win.audit_pattern("F:\\SQLAudit\\\\"),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        assert_eq!(
            win.audit_pattern("  F:\\SQLAudit\\  "),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        // A UNC share keeps both leading separators.
        assert_eq!(
            win.audit_pattern("\\\\server\\share\\audit\\"),
            "\\\\server\\share\\audit\\*.sqlaudit"
        );
        assert_eq!(
            win.audit_pattern("\\\\server\\share"),
            "\\\\server\\share\\*.sqlaudit"
        );
    }

    #[test]
    fn catalog_rows_become_entries_with_file_audits_supported() {
        let rows = [
            AuditCatalogRow {
                name: "FILE".into(),
                enabled: true,
                log_file_path: Some("F:\\SQLAudit\\".into()),
            },
            AuditCatalogRow {
                name: "APP".into(),
                enabled: true,
                log_file_path: None,
            },
            AuditCatalogRow {
                name: "OFF".into(),
                enabled: false,
                log_file_path: Some("G:\\Audit".into()),
            },
        ];
        assert_eq!(
            audit_entries(&rows, HostOs::Windows),
            vec![
                entry("FILE", "F:\\SQLAudit\\*.sqlaudit", true, true),
                entry("APP", "", true, false),
                entry("OFF", "G:\\Audit\\*.sqlaudit", false, true),
            ]
        );
    }

    #[test]
    fn linux_catalog_rows_become_posix_patterns() {
        let rows = [
            AuditCatalogRow {
                name: "FILE".into(),
                enabled: true,
                log_file_path: Some("/var/opt/mssql/audit/".into()),
            },
            AuditCatalogRow {
                name: "APP".into(),
                enabled: true,
                log_file_path: None,
            },
        ];
        assert_eq!(
            audit_entries(&rows, HostOs::Linux),
            vec![
                entry("FILE", "/var/opt/mssql/audit/*.sqlaudit", true, true),
                entry("APP", "", true, false),
            ]
        );
    }

    #[test]
    fn auto_reads_only_enabled_file_audits_that_are_not_excluded() {
        let entries = vec![
            entry("A", "C:\\a\\*.sqlaudit", true, true),
            entry("B", "C:\\b\\*.sqlaudit", false, true),
            entry("C", "", true, false),
            entry("D", "C:\\d\\*.sqlaudit", true, true),
            entry("A", "C:\\a\\*.sqlaudit", true, true),
        ];
        assert_eq!(
            selected_paths(&entries, &["D".into()]),
            vec!["C:\\a\\*.sqlaudit".to_string()]
        );
        assert_eq!(
            selected_paths(&entries, &[]),
            vec![
                "C:\\a\\*.sqlaudit".to_string(),
                "C:\\d\\*.sqlaudit".to_string()
            ]
        );
    }

    #[test]
    fn discovery_json_is_the_installer_contract() {
        let entries = vec![
            entry("TEST", "F:\\SQLAudit\\*.sqlaudit", true, true),
            entry("APP", "", false, false),
        ];
        assert_eq!(
            discovery_json(&entries),
            r#"[{"audit_name":"TEST","path":"F:\\SQLAudit\\*.sqlaudit","enabled":true,"file_audit":true},{"audit_name":"APP","path":"","enabled":false,"file_audit":false}]"#
        );
    }

    #[test]
    fn rediscovery_adds_and_removes_paths() {
        let mut paths = PathSet::with_paths(["C:\\a\\*.sqlaudit".to_string()]);
        let change = paths.apply([
            "C:\\a\\*.sqlaudit".to_string(),
            "C:\\b\\*.sqlaudit".to_string(),
        ]);
        assert_eq!(change.added, vec!["C:\\b\\*.sqlaudit".to_string()]);
        assert!(change.removed.is_empty());
        assert_eq!(paths.len(), 2);
        let change = paths.apply(["C:\\b\\*.sqlaudit".to_string()]);
        assert_eq!(change.removed, vec!["C:\\a\\*.sqlaudit".to_string()]);
        assert_eq!(
            paths.active().collect::<Vec<_>>(),
            vec!["C:\\b\\*.sqlaudit"]
        );
        // Applying the same set changes nothing.
        assert_eq!(
            paths.apply(["C:\\b\\*.sqlaudit".to_string()]),
            PathChange::default()
        );
    }

    #[test]
    fn cursor_files_are_isolated_per_path_and_survive_removal() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("audit-buffer.dat.cursor");
        let a_path = "C:\\a\\*.sqlaudit";
        let b_path = "C:\\b\\*.sqlaudit";
        let a = path_state_path(&base, a_path);
        let b = path_state_path(&base, b_path);
        assert_ne!(a, b);
        assert_ne!(a, base);
        // Equal file names in two directories keep independent positions.
        let cursor_a = Cursor {
            last: Some(position("C:\\a\\same.sqlaudit", 10)),
            sequence: 1,
            ..Default::default()
        };
        let cursor_b = Cursor {
            last: Some(position("C:\\b\\same.sqlaudit", 99)),
            sequence: 2,
            ..Default::default()
        };
        cursor_a.save(&a).unwrap();
        cursor_b.save(&b).unwrap();
        let mut paths = PathSet::with_paths([a_path.to_string(), b_path.to_string()]);
        paths.apply([b_path.to_string()]);
        assert!(a.exists());
        assert_eq!(Cursor::load(&a).unwrap(), cursor_a);
        assert_eq!(Cursor::load(&b).unwrap(), cursor_b);
        // The same path always derives the same file (resumes after reappearing).
        assert_eq!(path_state_path(&base, a_path), a);
    }

    use crate::sqlserver::Secret;
    use std::collections::VecDeque;

    struct MockDiscovery {
        results: VecDeque<Result<Vec<AuditEntry>, SourceError>>,
    }

    impl AuditDiscovery for MockDiscovery {
        async fn discover(&mut self) -> Result<Vec<AuditEntry>, SourceError> {
            self.results.pop_front().unwrap_or_else(|| Ok(Vec::new()))
        }
    }

    fn multi_cfg(dir: &Path, paths: AuditPathSetting) -> MultiPathConfig {
        MultiPathConfig {
            connection: SqlConnection::ConnectionString(Secret::new(
                "Server=tcp:localhost,1433;User Id=sa;Password=x",
            )),
            paths,
            instance_id: "i".into(),
            state_path: dir.join("audit-buffer.dat.cursor"),
            poll_interval: Duration::from_millis(1),
            batch_size: 10,
            start_from: StartFrom::Now,
            categories: Vec::new(),
        }
    }

    #[tokio::test]
    async fn discovery_report_formats_a_mock_source_as_installer_json() {
        let mut discovery = MockDiscovery {
            results: VecDeque::from([Ok(vec![
                entry("TEST", "F:\\SQLAudit\\*.sqlaudit", true, true),
                entry("APP", "", false, false),
            ])]),
        };
        assert_eq!(
            discovery_report(&mut discovery).await.unwrap(),
            r#"[{"audit_name":"TEST","path":"F:\\SQLAudit\\*.sqlaudit","enabled":true,"file_audit":true},{"audit_name":"APP","path":"","enabled":false,"file_audit":false}]"#
        );
    }

    #[tokio::test]
    async fn auto_discovery_populates_sources_and_rediscovery_replaces_them() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let b = "C:\\b\\*.sqlaudit".to_string();
        let base = dir.path().join("audit-buffer.dat.cursor");
        let cursor_a = Cursor {
            last: Some(position("C:\\a\\old.sqlaudit", 7)),
            sequence: 3,
            ..Default::default()
        };
        cursor_a.save(&path_state_path(&base, &a)).unwrap();
        let discovery = MockDiscovery {
            results: VecDeque::from([
                Ok(vec![entry("A", &a, true, true), entry("B", &b, true, true)]),
                Ok(vec![entry("B", &b, true, true)]),
            ]),
        };
        let mut source = MultiPathSource::with_discovery(
            multi_cfg(
                dir.path(),
                AuditPathSetting::Auto {
                    exclude: Vec::new(),
                },
            ),
            discovery,
        )
        .unwrap();
        assert!(source.sources.is_empty());
        source.maybe_discover().await;
        assert_eq!(
            source.sources.keys().cloned().collect::<Vec<_>>(),
            vec![a.clone(), b.clone()]
        );
        // Force the next re-discovery: B stays, A is dropped.
        source.auto.as_mut().unwrap().next_at = Instant::now();
        source.maybe_discover().await;
        assert_eq!(source.paths.len(), 1);
        source.retire(&a);
        assert_eq!(source.sources.len(), 2, "one answer closes nothing");
        source.auto.as_mut().unwrap().next_at = Instant::now();
        source.maybe_discover().await;
        source.retire(&a);
        assert_eq!(
            source.sources.keys().cloned().collect::<Vec<_>>(),
            vec![b.clone()]
        );
        // A's cursor survived the removal.
        assert_eq!(Cursor::load(&path_state_path(&base, &a)).unwrap(), cursor_a);
    }

    #[test]
    fn local_categories_are_the_initial_multi_path_value() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let mut cfg = multi_cfg(dir.path(), AuditPathSetting::Patterns(vec![a.clone()]));
        cfg.categories = vec![Category::Login];
        let source = MultiPathSource::new(cfg).unwrap();
        assert_eq!(
            source.sources[&a].active_categories(),
            vec![Category::Login]
        );
    }

    #[tokio::test]
    async fn shared_categories_reach_existing_and_rediscovered_sources() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let b = "C:\\b\\*.sqlaudit".to_string();
        let c = "C:\\c\\*.sqlaudit".to_string();
        let discovery = MockDiscovery {
            results: VecDeque::from([
                Ok(vec![entry("A", &a, true, true), entry("B", &b, true, true)]),
                Ok(vec![
                    entry("A", &a, true, true),
                    entry("B", &b, true, true),
                    entry("C", &c, true, true),
                ]),
            ]),
        };
        let mut source = MultiPathSource::with_discovery(
            multi_cfg(
                dir.path(),
                AuditPathSetting::Auto {
                    exclude: Vec::new(),
                },
            ),
            discovery,
        )
        .unwrap();
        let shared = SharedCategories::new(vec![Category::Login]);
        source = source.with_categories(shared.clone());
        source.maybe_discover().await;
        assert_eq!(source.sources.len(), 2);

        shared.set(vec![Category::Ddl]);
        for sql in source.sources.values() {
            assert_eq!(sql.active_categories(), vec![Category::Ddl]);
        }

        // A path added by a later discovery shares the same holder.
        source.auto.as_mut().unwrap().next_at = Instant::now();
        source.maybe_discover().await;
        assert_eq!(source.sources.len(), 3);
        shared.set(Vec::new());
        for sql in source.sources.values() {
            assert!(sql.active_categories().is_empty());
        }
    }

    #[tokio::test]
    async fn discovery_failure_keeps_known_paths_and_retries() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let discovery = MockDiscovery {
            results: VecDeque::from([
                Ok(vec![entry("A", &a, true, true)]),
                Err(SourceError::Read("login failed".into())),
                Ok(vec![entry("A", &a, true, true)]),
            ]),
        };
        let mut source = MultiPathSource::with_discovery(
            multi_cfg(
                dir.path(),
                AuditPathSetting::Auto {
                    exclude: Vec::new(),
                },
            ),
            discovery,
        )
        .unwrap();
        source.maybe_discover().await;
        assert_eq!(source.paths.len(), 1);
        source.auto.as_mut().unwrap().next_at = Instant::now();
        source.maybe_discover().await;
        assert_eq!(source.paths.len(), 1);
        assert!(source.auto.as_ref().unwrap().last_error.is_some());
        source.auto.as_mut().unwrap().next_at = Instant::now();
        source.maybe_discover().await;
        assert_eq!(source.paths.len(), 1);
        assert!(source.auto.as_ref().unwrap().last_error.is_none());
    }

    #[test]
    fn single_explicit_path_keeps_the_base_cursor_file() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let b = "C:\\b\\*.sqlaudit".to_string();
        let source = MultiPathSource::new(multi_cfg(
            dir.path(),
            AuditPathSetting::Patterns(vec![a.clone()]),
        ))
        .unwrap();
        assert_eq!(
            source.cursor_path(&a),
            dir.path().join("audit-buffer.dat.cursor")
        );
        drop(source);
        let source = MultiPathSource::new(multi_cfg(
            dir.path(),
            AuditPathSetting::Patterns(vec![a.clone(), b.clone()]),
        ))
        .unwrap();
        assert_ne!(source.cursor_path(&a), source.cursor_path(&b));
        assert_ne!(
            source.cursor_path(&a),
            dir.path().join("audit-buffer.dat.cursor")
        );
    }

    #[test]
    fn path_namespaces_are_unique_stable_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("audit-buffer.dat.cursor.paths");
        let mut store = NamespaceStore::default();
        let a = store.assign("C:\\a\\*.sqlaudit").unwrap();
        let b = store.assign("C:\\b\\*.sqlaudit").unwrap();
        assert_ne!(a, b);
        assert_eq!(store.assign("C:\\a\\*.sqlaudit").unwrap(), a);
        store.save(&file).unwrap();
        let mut reloaded = NamespaceStore::load(&file).unwrap();
        assert_eq!(reloaded.assign("C:\\a\\*.sqlaudit").unwrap(), a);
        let c = reloaded.assign("C:\\c\\*.sqlaudit").unwrap();
        assert_ne!(c, a);
        assert_ne!(c, b);
        assert_ne!(
            reloaded.sequence_base("C:\\a\\*.sqlaudit"),
            reloaded.sequence_base("C:\\b\\*.sqlaudit")
        );
        assert_eq!(
            reloaded.sequence_base("C:\\a\\*.sqlaudit"),
            u64::from(a) << NAMESPACE_SHIFT
        );
        // The same local sequence in two paths yields different event ids.
        assert_ne!(
            event_id("i", reloaded.sequence_base("C:\\a\\*.sqlaudit") + 1),
            event_id("i", reloaded.sequence_base("C:\\b\\*.sqlaudit") + 1)
        );
    }

    #[test]
    fn multi_path_sequences_are_namespaced_and_single_path_is_legacy() {
        let dir = tempfile::tempdir().unwrap();
        let a = "C:\\a\\*.sqlaudit".to_string();
        let b = "C:\\b\\*.sqlaudit".to_string();
        let cfg = || {
            multi_cfg(
                dir.path(),
                AuditPathSetting::Patterns(vec![a.clone(), b.clone()]),
            )
        };
        let source = MultiPathSource::new(cfg()).unwrap();
        let (base_a, base_b) = (source.sequence_base(&a), source.sequence_base(&b));
        assert_ne!(base_a, 0);
        assert_ne!(base_a, base_b);
        // A restarted source keeps the namespaces, so replayed rows keep their ids.
        drop(source);
        let again = MultiPathSource::new(cfg()).unwrap();
        assert_eq!(
            (again.sequence_base(&a), again.sequence_base(&b)),
            (base_a, base_b)
        );
        // A lone explicit path keeps the legacy sequence space.
        drop(again);
        let single = MultiPathSource::new(multi_cfg(
            dir.path(),
            AuditPathSetting::Patterns(vec![a.clone()]),
        ))
        .unwrap();
        assert_eq!(single.sequence_base(&a), 0);
    }
}

#[cfg(test)]
#[path = "audit_paths_turn_tests.rs"]
mod turn_tests;
