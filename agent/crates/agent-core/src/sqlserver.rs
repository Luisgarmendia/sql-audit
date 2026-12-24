//! SQL Server Audit source: polls `sys.fn_get_audit_file` after a persisted cursor.

use crate::audit_health::SharedPollHealth;
use crate::categories::SharedCategories;
use crate::exclusions::{build_predicates, SharedExclusions, SELF_APPLICATION};
use crate::host_os::HostOs;
use crate::pb::{AuditEvent, Category, ExclusionRule};
use crate::source::{Source, SourceError};
use crate::sqlserver_cursor::{initial_cursor, Cursor, Position, StartFrom};
use crate::sqlserver_map::{
    action_ids, category_selected, classify, known_action_ids, normalize, AuditRow,
    STATEMENT_READ_CHARS,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tiberius::{AuthMethod, Client, Config, Query, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const IO_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the first poll waits for a successful config fetch before it falls back to
/// the persisted rules.
const RULES_WAIT: Duration = Duration::from_secs(30);
const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// Idle polls log a heartbeat at most this often.
const IDLE_LOG_INTERVAL: Duration = Duration::from_secs(60);
/// Upper bound of pages a peek reads while looking for matching events.
const PEEK_MAX_PAGES: usize = 100;

/// Columns that exist in every supported SQL Server version, always selected.
///
/// Every text column is read as its UTF-16 bytes (`varbinary`) and decoded here:
/// SQL Server cuts values at UTF-16 units, so one can end in half a surrogate
/// pair, which the driver rejects for the whole result when read as text.
/// `statement` and `additional_information` are cut to [`STATEMENT_READ_CHARS`]
/// characters, more than one record holds.
const BASE_COLUMNS: &str = "SELECT TOP (@P2) \
    CAST(event_time AS datetime2(7)) AS event_time, \
    CAST(CAST(action_id AS nvarchar(8)) AS varbinary(max)) AS action_id, \
    CAST(CAST(class_type AS nvarchar(8)) AS varbinary(max)) AS class_type, \
    CAST(succeeded AS bit) AS succeeded, \
    CAST(session_id AS int) AS session_id, \
    CAST(CAST(server_principal_name AS nvarchar(256)) AS varbinary(max)) AS server_principal_name, \
    CAST(CAST(database_name AS nvarchar(256)) AS varbinary(max)) AS database_name, \
    CAST(CAST(schema_name AS nvarchar(256)) AS varbinary(max)) AS schema_name, \
    CAST(CAST(object_name AS nvarchar(256)) AS varbinary(max)) AS object_name, \
    CAST(CAST(client_ip AS nvarchar(128)) AS varbinary(max)) AS client_ip, \
    CAST(CAST(application_name AS nvarchar(256)) AS varbinary(max)) AS application_name, \
    CAST(LEFT(CAST(statement AS nvarchar(max)), {READ_CHARS}) AS varbinary(max)) AS statement, \
    CAST(LEFT(CAST(additional_information AS nvarchar(max)), {READ_CHARS}) AS varbinary(max)) AS additional_information, \
    CAST(CAST(file_name AS nvarchar(520)) AS varbinary(max)) AS file_name, \
    CAST(audit_file_offset AS bigint) AS audit_file_offset, \
    CAST(sequence_number AS bigint) AS sequence_number";

/// The columns of a [`Shape::Minimal`] read.
const MINIMAL_COLUMNS: &str = "SELECT TOP (@P2) \
    CAST(event_time AS datetime2(7)) AS event_time, \
    CAST(CAST(action_id AS nvarchar(8)) AS varbinary(max)) AS action_id, \
    CAST(CAST(file_name AS nvarchar(520)) AS varbinary(max)) AS file_name, \
    CAST(audit_file_offset AS bigint) AS audit_file_offset, \
    CAST(sequence_number AS bigint) AS sequence_number";

/// An attribution column of `sys.fn_get_audit_file` that older SQL Server versions lack:
/// selected only when the server reports it.
struct ExtraColumn {
    name: &'static str,
    /// Select expression, aliased to `name` by [`select_list`].
    expr: &'static str,
}

const EXTRA_COLUMNS: &[ExtraColumn] = &[
    ExtraColumn {
        name: "session_server_principal_name",
        expr: "CAST(CAST(session_server_principal_name AS nvarchar(256)) AS varbinary(max))",
    },
    ExtraColumn {
        name: "server_principal_sid",
        expr: "CAST(server_principal_sid AS varbinary(85))",
    },
    ExtraColumn {
        name: "database_principal_name",
        expr: "CAST(CAST(database_principal_name AS nvarchar(256)) AS varbinary(max))",
    },
    ExtraColumn {
        name: "target_server_principal_name",
        expr: "CAST(CAST(target_server_principal_name AS nvarchar(256)) AS varbinary(max))",
    },
    ExtraColumn {
        name: "target_database_principal_name",
        expr: "CAST(CAST(target_database_principal_name AS nvarchar(256)) AS varbinary(max))",
    },
    ExtraColumn {
        name: "permission_bitmask",
        expr: "CAST(permission_bitmask AS varbinary(16))",
    },
    ExtraColumn {
        name: "is_column_permission",
        expr: "CAST(is_column_permission AS bit)",
    },
    ExtraColumn {
        name: "transaction_id",
        expr: "CAST(transaction_id AS bigint)",
    },
    ExtraColumn {
        name: "affected_rows",
        expr: "CAST(affected_rows AS bigint)",
    },
    ExtraColumn {
        name: "response_rows",
        expr: "CAST(response_rows AS bigint)",
    },
    ExtraColumn {
        name: "duration_milliseconds",
        expr: "CAST(duration_milliseconds AS bigint)",
    },
    ExtraColumn {
        name: "host_name",
        expr: "CAST(CAST(host_name AS nvarchar(256)) AS varbinary(max))",
    },
    ExtraColumn {
        name: "sequence_group_id",
        expr: "CAST(sequence_group_id AS varbinary(85))",
    },
    ExtraColumn {
        name: "connection_id",
        expr: "CAST(CAST(connection_id AS nvarchar(36)) AS varbinary(max))",
    },
];

/// Columns the connected server's `sys.fn_get_audit_file` returns (lowercase names).
/// The default is empty: only the base columns are selected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct AuditColumns(HashSet<String>);

impl AuditColumns {
    fn from_names<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> Self {
        Self(
            names
                .into_iter()
                .map(|n| n.as_ref().to_ascii_lowercase())
                .collect(),
        )
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

/// Lists the columns of `sys.fn_get_audit_file` on this server.
const AUDIT_COLUMNS: &str = "SELECT CAST(name AS nvarchar(128)) AS name \
    FROM sys.all_columns WHERE object_id = OBJECT_ID(N'sys.fn_get_audit_file')";

/// The select list of a poll: the base columns plus the extra ones `columns` has.
fn select_list(columns: &AuditColumns) -> String {
    let mut list = BASE_COLUMNS.replace("{READ_CHARS}", &STATEMENT_READ_CHARS.to_string());
    for c in EXTRA_COLUMNS.iter().filter(|c| columns.has(c.name)) {
        list.push_str(&format!(", {} AS {}", c.expr, c.name));
    }
    list
}
/// Same key order as `Position`'s derived `Ord`.
const ORDER: &str = " ORDER BY event_time, file_name, audit_file_offset, sequence_number";
const AFTER_CURSOR: &str = " WHERE event_time > @P3 OR (event_time = @P3 AND \
    (file_name > @P4 OR (file_name = @P4 AND (audit_file_offset > @P5 OR \
    (audit_file_offset = @P5 AND sequence_number > @P6)))))";
/// `fn_get_audit_file` arguments of a full read.
const FILES_ALL: &str = " FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)";
/// Incremental read: starts at the cursor's file and offset (`@P4`, `@P5`) instead of
/// scanning every file. The tuple filter still decides which rows are new.
const FILES_FROM_CURSOR: &str = " FROM sys.fn_get_audit_file(@P1, @P4, @P5)";

/// SQL predicate selecting the rows of `categories` (empty or all five = no filter).
/// Built from the mapping table of `sqlserver_map`: known ids by category, and for
/// `admin` also every id the table does not map (including a missing id), because
/// unknown actions classify as admin.
fn category_filter(categories: &[Category]) -> Option<String> {
    let mut wanted: Vec<Category> = Vec::new();
    for c in categories {
        if !wanted.contains(c) {
            wanted.push(*c);
        }
    }
    let list = |ids: Vec<&str>| {
        ids.iter()
            .map(|id| format!("'{id}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let non_admin = [
        Category::Login,
        Category::Permission,
        Category::Ddl,
        Category::Dml,
    ];
    let admin = wanted.contains(&Category::Admin);
    let mut selected: Vec<&str> = non_admin
        .iter()
        .filter(|c| wanted.contains(c))
        .flat_map(|c| action_ids(*c))
        .collect();
    if admin {
        selected.extend(action_ids(Category::Admin));
    }
    if wanted.is_empty() || (admin && selected.len() == known_action_ids().len()) {
        return None;
    }
    let mut terms = Vec::new();
    if !selected.is_empty() {
        terms.push(format!("action_id IN ({})", list(selected)));
    }
    if admin {
        terms.push(format!(
            "action_id IS NULL OR action_id NOT IN ({})",
            list(known_action_ids())
        ));
    }
    if terms.is_empty() {
        // Only categories without audit actions (e.g. unspecified): nothing matches.
        return Some("1 = 0".into());
    }
    Some(format!("({})", terms.join(" OR ")))
}

/// First parameter number free for exclusions: after the cursor's `@P3..@P6` when
/// there is a cursor, else after `@P1` (path) and `@P2` (limit).
fn first_exclusion_param(has_cursor: bool) -> usize {
    if has_cursor {
        7
    } else {
        3
    }
}

fn files_clause(has_cursor: bool, incremental: bool) -> &'static str {
    if has_cursor && incremental {
        FILES_FROM_CURSOR
    } else {
        FILES_ALL
    }
}

/// The SQL of one poll: rows after the cursor (when `has_cursor`) that are in
/// `categories` and pass every `exclusions` predicate, in cursor order. `incremental`
/// reads from the cursor's file onward (needs `has_cursor`); otherwise every file is read.
#[cfg(test)]
fn poll_sql(
    categories: &[Category],
    has_cursor: bool,
    incremental: bool,
    exclusions: &[String],
    columns: &AuditColumns,
) -> String {
    poll_sql_shaped(
        categories,
        has_cursor,
        incremental,
        exclusions,
        columns,
        Shape::Full,
    )
}

fn poll_sql_shaped(
    categories: &[Category],
    has_cursor: bool,
    incremental: bool,
    exclusions: &[String],
    columns: &AuditColumns,
    shape: Shape,
) -> String {
    let files = files_clause(has_cursor, incremental);
    let mut conditions = Vec::new();
    if has_cursor {
        conditions.push(format!("({})", AFTER_CURSOR.trim_start_matches(" WHERE ")));
    }
    conditions.extend(category_filter(categories));
    conditions.extend(exclusions.iter().cloned());
    let filter = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    let select = match shape {
        Shape::Full => select_list(columns),
        Shape::Minimal => MINIMAL_COLUMNS.to_string(),
    };
    format!("{select}{files}{filter}{ORDER}")
}

/// The newest record position seen in `files` (no category or exclusion filter: this is
/// how far SQL Server has written, matching or not).
fn newest_sql(files: &str) -> String {
    format!(
        "SELECT TOP (1) \
    CAST(event_time AS datetime2(7)) AS event_time, \
    CAST(CAST(file_name AS nvarchar(520)) AS varbinary(max)) AS file_name, \
    CAST(audit_file_offset AS bigint) AS audit_file_offset, \
    CAST(sequence_number AS bigint) AS sequence_number\
    {files} \
    ORDER BY event_time DESC, file_name DESC, audit_file_offset DESC, sequence_number DESC"
    )
}

/// Where the scan position may jump after a poll: the newest position SQL Server had
/// written *before* the poll ran, but only when the poll's page was not full. Then every
/// row up to that position that matched the filter and exclusions is already in the page,
/// so the rest is known not to match and later polls need not re-read it. A full page
/// might hide matching rows beyond it, so the scan stays at the page's last row.
fn scan_target(
    after: Option<&Position>,
    newest: Option<&Position>,
    page_full: bool,
) -> Option<Position> {
    if page_full {
        return None;
    }
    let newest = newest?;
    match after {
        Some(p) if p >= newest => None,
        _ => Some(newest.clone()),
    }
}

/// Moves `next` to [`scan_target`]; true when it moved. The event sequence is unchanged.
fn advance_scan(next: &mut Cursor, newest: Option<&Position>, page_full: bool) -> bool {
    match scan_target(next.last.as_ref(), newest, page_full) {
        Some(target) => {
            next.last = Some(target);
            true
        }
        None => false,
    }
}

/// Normalizes a page and moves the cursor past what is known to be read.
fn settle(
    cursor: &Cursor,
    page: &Page,
    instance_id: &str,
    categories: &[Category],
) -> (Cursor, Vec<AuditEvent>) {
    let (mut next, events) = build_batch(cursor, &page.rows, instance_id, categories);
    advance_scan(&mut next, page.newest.as_ref(), page.full);
    (next, events)
}

/// Rows of one poll plus the newest position seen right before it (with a cursor only).
struct Page {
    rows: Vec<AuditRow>,
    /// More rows may follow: the page reached the limit it was read with.
    full: bool,
    newest: Option<Position>,
}
const NEWEST_FILE: &str =
    "SELECT TOP (1) CAST(CAST(file_name AS nvarchar(520)) AS varbinary(max)) AS file_name \
    FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT) \
    ORDER BY event_time DESC, file_name DESC, audit_file_offset DESC";
const FILE_ROWS: &str =
    "SELECT COUNT_BIG(*) AS n FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)";
const SERVER_AUDITS: &str = "SELECT CAST(sa.name AS nvarchar(128)) AS name, \
    CAST(sa.is_state_enabled AS int) AS is_state_enabled, \
    CAST(sfa.log_file_path AS nvarchar(520)) AS log_file_path, \
    (SELECT COUNT_BIG(*) FROM sys.server_audit_specifications sas \
     WHERE sas.audit_guid = sa.audit_guid) AS spec_count \
    FROM sys.server_audits sa \
    LEFT JOIN sys.server_file_audits sfa ON sfa.audit_id = sa.audit_id \
    ORDER BY sa.name";

/// A value that never appears in `Debug` output (passwords, connection strings).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// How the agent authenticates to SQL Server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlAuth {
    /// Windows integrated authentication (Windows hosts only).
    Windows,
    /// SQL Server login.
    Sql { user: String, password: Secret },
}

/// How to reach SQL Server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlConnection {
    /// ADO-style connection string (override). Secret: never logged.
    ConnectionString(Secret),
    /// Host, port and authentication, as written in `agent.conf`.
    Direct {
        host: String,
        port: u16,
        auth: SqlAuth,
        trust_cert: bool,
    },
}

impl SqlConnection {
    /// Removes secrets (password, whole connection string) from error text.
    pub(crate) fn redact(&self, msg: &str) -> String {
        match self {
            Self::ConnectionString(conn) => {
                let conn = conn.expose();
                let mut out = msg.replace(conn, "<connection string>");
                for part in conn.split(';') {
                    let Some((k, v)) = part.split_once('=') else {
                        continue;
                    };
                    let k = k.trim().to_ascii_lowercase();
                    if (k == "password" || k == "pwd") && !v.trim().is_empty() {
                        out = out.replace(v.trim().trim_matches(|c| c == '{' || c == '}'), "***");
                    }
                }
                out
            }
            Self::Direct {
                auth: SqlAuth::Sql { password, .. },
                ..
            } if !password.expose().is_empty() => msg.replace(password.expose(), "***"),
            Self::Direct { .. } => msg.to_string(),
        }
    }

    /// Builds the tiberius configuration.
    pub(crate) fn tds(&self) -> Result<Config, SourceError> {
        match self {
            Self::ConnectionString(conn) => {
                let mut tds = Config::from_ado_string(conn.expose())
                    .map_err(|_| SourceError::Read("invalid SQL connection string".into()))?;
                tds.application_name(SELF_APPLICATION);
                Ok(tds)
            }
            Self::Direct {
                host,
                port,
                auth,
                trust_cert,
            } => {
                let mut tds = Config::new();
                tds.host(host);
                tds.port(*port);
                tds.authentication(match auth {
                    SqlAuth::Windows => windows_auth()?,
                    SqlAuth::Sql { user, password } => {
                        AuthMethod::sql_server(user, password.expose())
                    }
                });
                if *trust_cert {
                    tds.trust_cert();
                }
                tds.application_name(SELF_APPLICATION);
                Ok(tds)
            }
        }
    }
}

#[cfg(windows)]
#[allow(clippy::unnecessary_wraps)]
fn windows_auth() -> Result<AuthMethod, SourceError> {
    Ok(AuthMethod::Integrated)
}

#[cfg(not(windows))]
fn windows_auth() -> Result<AuthMethod, SourceError> {
    Err(SourceError::Read(
        "Windows authentication (SQL_AUTH=windows) is only supported on Windows; use SQL_AUTH=sql"
            .into(),
    ))
}

/// Settings of a [`SqlServerSource`].
pub struct SqlServerConfig {
    pub connection: SqlConnection,
    /// File pattern for `sys.fn_get_audit_file`, e.g. `C:\SQLAudit\*.sqlaudit`.
    pub audit_path: String,
    pub instance_id: String,
    /// Cursor state file (kept next to the buffer).
    pub state_path: PathBuf,
    pub poll_interval: Duration,
    pub batch_size: usize,
    /// Where to begin when no cursor file exists yet.
    pub start_from: StartFrom,
    /// Categories to emit; empty means all. Skipped rows still advance the cursor.
    pub categories: Vec<Category>,
}

/// Reads SQL Server Audit files through a live connection and emits canonical events.
pub struct SqlServerSource {
    cfg: SqlServerConfig,
    tds: Config,
    client: Option<Client<Compat<TcpStream>>>,
    cursor: Cursor,
    /// True until the cursor file exists (first run): the start position is chosen then.
    needs_init: bool,
    /// Cursor after the batch last returned; persisted by [`Source::commit`].
    pending: Option<Cursor>,
    backoff: Duration,
    pattern_hint_logged: bool,
    /// The cursor's file vanished and the full-scan fallback was already reported.
    fallback_logged: bool,
    /// How long the last audit query took.
    last_query: Duration,
    /// Polls since start (successful reads, with or without rows).
    polls: u64,
    last_idle_log: Instant,
    /// Central exclusion rules, refreshed by the reporter.
    exclusions: SharedExclusions,
    /// Instance categories, refreshed by the reporter (`agent.conf` until then).
    categories: SharedCategories,
    /// Rules the last poll used, to report changes.
    applied: Vec<ExclusionRule>,
    /// The first poll waits for known rules (set by [`Self::with_exclusions`]).
    gate_first_poll: bool,
    rules_wait: Duration,
    /// Columns of `fn_get_audit_file` on the connected server; detected once per
    /// connection (`None` until then, and again after a reconnect).
    columns: Option<AuditColumns>,
    /// OS of the SQL Server host on this connection; detected on first use.
    host_os: Option<HostOs>,
    /// Where each poll publishes the newest record time and the last error (heartbeat health).
    health: Option<SharedPollHealth>,
}

pub(crate) async fn open(tds: &Config) -> Result<Client<Compat<TcpStream>>, String> {
    let tcp = TcpStream::connect(tds.get_addr())
        .await
        .map_err(|e| format!("tcp connect: {e}"))?;
    tcp.set_nodelay(true).map_err(|e| format!("tcp: {e}"))?;
    Client::connect(tds.clone(), tcp.compat_write())
        .await
        .map_err(|e| format!("sql login: {e}"))
}

pub(crate) async fn run_query(
    client: &mut Client<Compat<TcpStream>>,
    query: Query<'_>,
) -> Result<Vec<Row>, String> {
    tokio::time::timeout(IO_TIMEOUT, async {
        query.query(client).await?.into_first_result().await
    })
    .await
    .map_err(|_| "query timed out".to_string())?
    .map_err(|e| format!("query: {e}"))
}

/// Every result set of a multi-statement batch.
async fn run_batch(
    client: &mut Client<Compat<TcpStream>>,
    query: Query<'_>,
) -> Result<Vec<Vec<Row>>, String> {
    tokio::time::timeout(IO_TIMEOUT, async {
        query.query(client).await?.into_results().await
    })
    .await
    .map_err(|_| "query timed out".to_string())?
    .map_err(|e| {
        let bad_row = if is_row_error(&e) { ROW_ERROR } else { "" };
        format!("{bad_row}query: {e}")
    })
}

fn read_position(r: &Row) -> Result<Position, String> {
    Ok(Position {
        event_time: r
            .try_get("event_time")
            .map_err(|e| format!("column event_time: {e}"))?
            .ok_or("event_time is null")?,
        file_name: wide_text(r, "file_name")?.unwrap_or_default(),
        offset: r
            .try_get("audit_file_offset")
            .map_err(|e| format!("column audit_file_offset: {e}"))?
            .unwrap_or(0),
        row_seq: r
            .try_get("sequence_number")
            .map_err(|e| format!("column sequence_number: {e}"))?
            .unwrap_or(0),
    })
}

/// Position of the newest existing audit record, if any.
async fn newest_position(
    client: &mut Client<Compat<TcpStream>>,
    audit_path: &str,
) -> Result<Option<Position>, String> {
    let mut query = Query::new(newest_sql(FILES_ALL));
    query.bind(audit_path);
    let rows = run_query(client, query).await?;
    rows.first().map(read_position).transpose()
}

impl SqlServerSource {
    /// Validates the connection settings and loads the persisted cursor. No connection yet.
    pub fn new(cfg: SqlServerConfig) -> Result<Self, SourceError> {
        let tds = cfg.connection.tds()?;
        let needs_init = !cfg.state_path.exists();
        let cursor = Cursor::load(&cfg.state_path)?;
        let categories = SharedCategories::new(cfg.categories.clone());
        Ok(Self {
            cfg,
            tds,
            client: None,
            cursor,
            needs_init,
            pending: None,
            backoff: BACKOFF_INITIAL,
            pattern_hint_logged: false,
            fallback_logged: false,
            last_query: Duration::ZERO,
            polls: 0,
            last_idle_log: Instant::now(),
            exclusions: SharedExclusions::default(),
            categories,
            applied: Vec::new(),
            gate_first_poll: false,
            rules_wait: RULES_WAIT,
            columns: None,
            host_os: None,
            health: None,
        })
    }

    /// Uses `exclusions` (refreshed by the reporter) instead of a private, empty set. The
    /// first poll then waits until the rules are known (fetched, or persisted after the
    /// wait bound), so no row is read without the rules the agent last knew.
    #[must_use]
    pub fn with_exclusions(mut self, exclusions: SharedExclusions) -> Self {
        self.use_exclusions(exclusions);
        self
    }

    /// Applies exclusions to an already built source (used when a multi-path
    /// source adds a path after startup).
    pub(crate) fn use_exclusions(&mut self, exclusions: SharedExclusions) {
        self.exclusions = exclusions;
        self.gate_first_poll = true;
    }

    /// Publishes every poll's newest record time and last error into `health`.
    pub(crate) fn use_health(&mut self, health: SharedPollHealth) {
        self.health = Some(health);
    }

    fn record_poll(&self, page: &Page) {
        if let Some(health) = &self.health {
            let newest = [
                page.newest.as_ref().map(|p| p.event_time),
                page.rows.last().map(|r| r.event_time),
            ]
            .into_iter()
            .flatten()
            .max();
            health.record_poll(&self.cfg.audit_path, newest);
        }
    }

    fn record_error(&self, message: &str) {
        if let Some(health) = &self.health {
            health.record_error(&self.cfg.audit_path, &self.redact(message));
        }
    }

    /// Applies the reporter's shared categories (used when a multi-path source adds a
    /// path after startup).
    pub(crate) fn use_categories(&mut self, categories: SharedCategories) {
        self.categories = categories;
    }

    /// Categories the next poll uses: the latest value from controld, or the local
    /// `agent.conf` value until the first successful fetch.
    pub(crate) fn active_categories(&self) -> Vec<Category> {
        self.categories.get()
    }

    /// Overrides the bound of the first wait for a config fetch (30 s by default).
    #[must_use]
    pub fn with_rules_wait(mut self, wait: Duration) -> Self {
        self.rules_wait = wait;
        self
    }

    /// Blocks until the rules for the first poll are known; waiting never touches the cursor.
    async fn await_first_rules(&mut self) {
        if !self.gate_first_poll {
            return;
        }
        let source = self.exclusions.wait_first(self.rules_wait).await;
        self.gate_first_poll = false;
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            rule_source = %source,
            rules = self.exclusions.get().len(),
            "first SQL poll starts with these exclusion rules"
        );
    }

    fn redact(&self, msg: &str) -> String {
        self.cfg.connection.redact(msg)
    }

    async fn connect(&mut self) -> Result<(), String> {
        if self.client.is_none() {
            let c = tokio::time::timeout(IO_TIMEOUT, open(&self.tds))
                .await
                .map_err(|_| "connect timed out".to_string())??;
            self.client = Some(c);
            self.columns = None;
            self.host_os = None;
        }
        Ok(())
    }

    /// OS of the SQL Server host, asked once per connection (Windows without one).
    async fn host_os(&mut self) -> HostOs {
        if let Some(os) = self.host_os {
            return os;
        }
        let Some(client) = self.client.as_mut() else {
            return HostOs::default();
        };
        *self.host_os.insert(HostOs::detect(client).await)
    }

    /// The cursor a source without state file starts from (not persisted here).
    async fn start_cursor(&mut self) -> Result<Cursor, String> {
        let Some(client) = self.client.as_mut() else {
            return Err("no connection".into());
        };
        let newest = match self.cfg.start_from {
            StartFrom::Now => newest_position(client, &self.cfg.audit_path).await?,
            StartFrom::Beginning => None,
        };
        Ok(initial_cursor(self.cfg.start_from, newest))
    }

    /// Up to `limit` rows of the selected categories strictly after `cursor`, in cursor
    /// order. Reads from the cursor's file onward; when that fails (e.g. the file was
    /// rolled away) the poll falls back to reading every file and warns once.
    async fn rows_after(&mut self, cursor: &Cursor, limit: usize) -> Result<Page, String> {
        let started = Instant::now();
        let mut attempt = (limit, Shape::Full);
        let result = loop {
            match self.read_after(cursor, attempt).await {
                Err(e) if e.starts_with(ROW_ERROR) => {
                    // A decoding failure can leave the stream unusable.
                    self.client = None;
                    let Some(next) = next_attempt(attempt) else {
                        break Err(e);
                    };
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %self.redact(&e),
                        cursor = %cursor.describe(),
                        rows = next.0,
                        minimal = next.1 == Shape::Minimal,
                        "an audit row cannot be decoded; reading past it"
                    );
                    attempt = next;
                    if let Err(e) = self.connect().await {
                        break Err(e);
                    }
                }
                other => break other,
            }
        };
        self.last_query = started.elapsed();
        result
    }

    async fn read_after(
        &mut self,
        cursor: &Cursor,
        (limit, shape): (usize, Shape),
    ) -> Result<Page, String> {
        let incremental = cursor.last.is_some();
        match self.run_poll(cursor, limit, incremental, shape).await {
            Err(e) if incremental && !is_transport_error(&e) && !e.starts_with(ROW_ERROR) => {
                if !self.fallback_logged {
                    self.fallback_logged = true;
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %self.redact(&e),
                        cursor = %cursor.describe(),
                        "incremental audit read failed (cursor file gone?); reading all files"
                    );
                }
                self.run_poll(cursor, limit, false, shape).await
            }
            other => other,
        }
    }

    async fn run_poll(
        &mut self,
        cursor: &Cursor,
        limit: usize,
        incremental: bool,
        shape: Shape,
    ) -> Result<Page, String> {
        let rules = self.exclusions.get();
        let has_cursor = cursor.last.is_some();
        let predicates = build_predicates(&rules, first_exclusion_param(has_cursor));
        if rules != self.applied {
            tracing::info!(
                instance_id = %self.cfg.instance_id,
                rules = rules.len(),
                ignored = predicates.skipped,
                "exclusions changed for the SQL poll; the cursor is not rewound \
                 (rows already read or skipped are not re-read)"
            );
            self.applied = rules;
        }
        let categories = self.active_categories();
        let Some(client) = self.client.as_mut() else {
            return Err("no connection".into());
        };
        let columns = match &self.columns {
            Some(columns) => columns.clone(),
            None => match detect_columns(client).await {
                Ok(columns) => {
                    tracing::info!(
                        instance_id = %self.cfg.instance_id,
                        extra_columns = EXTRA_COLUMNS.iter().filter(|c| columns.has(c.name)).count(),
                        "detected the audit columns this SQL Server provides"
                    );
                    self.columns = Some(columns.clone());
                    columns
                }
                Err(e) => {
                    // Never fail the poll for this: read the base columns and detect
                    // again on the next poll.
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %self.cfg.connection.redact(&e),
                        "could not list the audit columns; reading the base columns only"
                    );
                    AuditColumns::default()
                }
            },
        };
        let limit = i64::try_from(limit.max(1)).unwrap_or(i64::MAX);
        let mut sql = poll_sql_shaped(
            &categories,
            has_cursor,
            incremental,
            &predicates.sql,
            &columns,
            shape,
        );
        if has_cursor {
            // Same round trip: the newest position is read before the poll, so rows
            // written after it are never skipped by a scan-position advance.
            let files = files_clause(has_cursor, incremental);
            sql = format!("{}; {sql}", newest_sql(files));
        }
        tracing::debug!(
            instance_id = %self.cfg.instance_id,
            limit,
            cursor = %cursor.describe(),
            row_seq = cursor.last.as_ref().map(|p| p.row_seq),
            incremental,
            sql = %sql,
            "sql poll query"
        );
        let mut query = Query::new(sql);
        query.bind(self.cfg.audit_path.as_str());
        query.bind(limit);
        if let Some(p) = &cursor.last {
            query.bind(p.event_time);
            query.bind(p.file_name.as_str());
            query.bind(p.offset);
            query.bind(p.row_seq);
        }
        for value in &predicates.params {
            query.bind(value.as_str());
        }
        let mut sets = run_batch(client, query).await?.into_iter();
        let newest = if has_cursor {
            sets.next()
                .and_then(|rows| rows.first().map(read_position))
                .transpose()?
        } else {
            None
        };
        let rows = sets
            .next()
            .unwrap_or_default()
            .iter()
            .map(|row| {
                let mut read = read_row(|name| {
                    row.cells()
                        .find(|(column, _)| column.name() == name)
                        .map(|(_, data)| data)
                });
                if shape == Shape::Minimal {
                    read.unreadable.push("record");
                }
                read
            })
            .collect::<Vec<_>>();
        let full = page_was_full(rows.len(), usize::try_from(limit).unwrap_or(usize::MAX));

        Ok(Page { rows, full, newest })
    }

    async fn fetch(&mut self) -> Result<Page, String> {
        self.connect().await?;
        if self.needs_init {
            let cursor = self.start_cursor().await?;
            cursor
                .save(&self.cfg.state_path)
                .map_err(|e| e.to_string())?;
            self.cursor = cursor;
            self.needs_init = false;
        }
        let cursor = self.cursor.clone();
        self.rows_after(&cursor, self.cfg.batch_size).await
    }

    /// Read-only look at what the next polls would emit: connects, resolves the start
    /// cursor (without saving it) and maps up to `max_events` events after it. Never
    /// advances or persists the cursor.
    pub async fn peek(&mut self, max_events: usize) -> Result<Peek, SourceError> {
        let fail = |this: &Self, e: String| SourceError::Read(this.redact(&e));
        self.connect().await.map_err(|e| fail(self, e))?;
        let (start, initialised) = if self.needs_init {
            (self.start_cursor().await.map_err(|e| fail(self, e))?, true)
        } else {
            (self.cursor.clone(), false)
        };
        let mut cursor = start.clone();
        let (mut read, mut filtered) = (0, 0);
        let mut events = Vec::new();
        let mut queries = Vec::new();
        for _ in 0..PEEK_MAX_PAGES {
            let page = self
                .rows_after(&cursor, self.cfg.batch_size)
                .await
                .map_err(|e| fail(self, e))?;
            queries.push(self.last_query);
            let more = page.full;
            let rows = &page.rows;
            if rows.is_empty() {
                advance_scan(&mut cursor, page.newest.as_ref(), false);
                break;
            }
            let (next, batch) = settle(
                &cursor,
                &page,
                &self.cfg.instance_id,
                &self.active_categories(),
            );
            read += rows.len();
            filtered += rows.len() - batch.len();
            events.extend(batch);
            cursor = next;
            if !more {
                break;
            }
            if events.len() >= max_events {
                break;
            }
        }
        events.truncate(max_events);
        Ok(Peek {
            start,
            initialised,
            read,
            filtered,
            end: cursor,
            queries,
            events,
        })
    }
}

/// Result of [`SqlServerSource::peek`].
#[derive(Debug)]
pub struct Peek {
    /// Cursor the peek started from (what `START_FROM` would initialise when `initialised`).
    pub start: Cursor,
    /// True when no cursor file exists yet, so `start` was derived from `START_FROM`.
    pub initialised: bool,
    /// Audit rows read after `start`, before category filtering.
    pub read: usize,
    /// Rows read that the category filter dropped.
    pub filtered: usize,
    /// Cursor after the rows read (never saved).
    pub end: Cursor,
    /// Duration of each audit query issued.
    pub queries: Vec<Duration>,
    pub events: Vec<AuditEvent>,
}

/// Server audit configuration read from `sys.server_audits` and related views.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ServerAudit {
    name: String,
    running: bool,
    file_path: Option<String>,
    spec_count: i64,
}

fn is_pattern_no_files_error(message: &str) -> bool {
    message.contains("33224")
        || message
            .to_ascii_lowercase()
            .contains("did not return any files")
}

fn suggest_pattern(path: &str, os: HostOs) -> String {
    let trimmed = path.trim();
    if trimmed.contains('*') {
        return trimmed.to_string();
    }
    if trimmed.to_ascii_lowercase().ends_with(".sqlaudit") {
        if let Some(index) = trimmed.rfind(['\\', '/']) {
            return format!("{}*.sqlaudit", &trimmed[..=index]);
        }
        return "*.sqlaudit".into();
    }
    if trimmed.ends_with('\\') || trimmed.ends_with('/') {
        format!("{trimmed}*.sqlaudit")
    } else {
        format!("{trimmed}{}*.sqlaudit", os.separator())
    }
}

fn format_audit_path_failure(
    audit_path: &str,
    error: &str,
    audits: Option<&[ServerAudit]>,
    os: HostOs,
) -> String {
    if !is_pattern_no_files_error(error) {
        return error.to_string();
    }
    let mut out = String::from("no .sqlaudit files match.");
    if let Some(audits) = audits {
        if audits.is_empty() {
            out.push_str(" no server audit is configured — run setup-sql-audit.sql as sysadmin.");
        } else {
            let described: Vec<String> = audits
                .iter()
                .map(|audit| {
                    let state = if audit.running { 1 } else { 0 };
                    match audit
                        .file_path
                        .as_deref()
                        .filter(|path| !path.trim().is_empty())
                    {
                        Some(path) => {
                            format!("{} (running={state}) -> {path}", audit.name)
                        }
                        None => format!("{} (running={state})", audit.name),
                    }
                })
                .collect();
            out.push_str(" SQL Server audits configured: ");
            out.push_str(&described.join("; "));
            out.push('.');
            let patterns: Vec<String> = audits
                .iter()
                .filter_map(|audit| {
                    audit
                        .file_path
                        .as_deref()
                        .filter(|path| !path.trim().is_empty())
                        .map(|path| suggest_pattern(path, os))
                })
                .collect();
            if !patterns.is_empty() {
                out.push_str(" Use pattern ");
                out.push_str(&patterns.join(" or "));
                out.push('.');
            }
            if audits.iter().all(|audit| audit.spec_count == 0) {
                out.push_str(
                    " No server audit specification is configured; run setup-sql-audit.sql as sysadmin.",
                );
            }
        }
    }
    if !audit_path.contains('*') {
        out.push_str(&format!(
            " Configured path has no wildcard; use pattern {}.",
            suggest_pattern(audit_path, os)
        ));
    }
    out
}

/// Audit file facts reported by [`check_sql_server`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFiles {
    /// Rows across every file matching the configured pattern.
    pub total_rows: i64,
    /// File holding the newest record; `None` when the path has no records.
    pub newest_file: Option<String>,
    pub newest_file_rows: i64,
}

/// Outcome of [`check_sql_server`] once the connection succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlCheck {
    /// Login the server sees (`SUSER_SNAME()`).
    pub login: String,
    /// The audit path read, or why it could not be read.
    pub audit: Result<AuditFiles, String>,
}

/// Read-only diagnostics: connects, counts rows across the audit pattern and in the
/// newest file. Errors never contain the password.
pub async fn check_sql_server(
    conn: &SqlConnection,
    audit_path: &str,
) -> Result<SqlCheck, SourceError> {
    let fail = |msg: String| SourceError::Read(conn.redact(&msg));
    let tds = conn.tds()?;
    let mut client = tokio::time::timeout(IO_TIMEOUT, open(&tds))
        .await
        .map_err(|_| fail("connect timed out".into()))?
        .map_err(fail)?;
    let rows = run_query(
        &mut client,
        Query::new("SELECT CAST(SUSER_SNAME() AS nvarchar(256)) AS login_name"),
    )
    .await
    .map_err(fail)?;
    let login = rows
        .first()
        .and_then(|r| r.try_get::<&str, _>("login_name").ok().flatten())
        .unwrap_or_default()
        .to_string();
    let audit = match read_audit_files(&mut client, audit_path).await {
        Ok(files) => Ok(files),
        Err(message) => {
            let message = if is_pattern_no_files_error(&message) {
                let audits = query_server_audits(&mut client).await.ok();
                let os = HostOs::detect(&mut client).await;
                format_audit_path_failure(audit_path, &message, audits.as_deref(), os)
            } else {
                message
            };
            Err(conn.redact(&message))
        }
    };
    Ok(SqlCheck { login, audit })
}

async fn query_server_audits(
    client: &mut Client<Compat<TcpStream>>,
) -> Result<Vec<ServerAudit>, String> {
    let rows = run_query(client, Query::new(SERVER_AUDITS)).await?;
    rows.iter()
        .map(|row| {
            Ok(ServerAudit {
                name: text(row, "name")?.unwrap_or_default(),
                running: row
                    .try_get::<i32, _>("is_state_enabled")
                    .ok()
                    .flatten()
                    .unwrap_or(0)
                    != 0,
                file_path: text(row, "log_file_path")?,
                spec_count: row
                    .try_get::<i64, _>("spec_count")
                    .ok()
                    .flatten()
                    .unwrap_or(0),
            })
        })
        .collect()
}

async fn count_audit_rows(
    client: &mut Client<Compat<TcpStream>>,
    path: &str,
) -> Result<i64, String> {
    let mut query = Query::new(FILE_ROWS);
    query.bind(path);
    let rows = run_query(client, query).await?;
    Ok(rows
        .first()
        .and_then(|r| r.try_get::<i64, _>("n").ok().flatten())
        .unwrap_or(0))
}

async fn read_audit_files(
    client: &mut Client<Compat<TcpStream>>,
    audit_path: &str,
) -> Result<AuditFiles, String> {
    let total_rows = count_audit_rows(client, audit_path).await?;
    let mut query = Query::new(NEWEST_FILE);
    query.bind(audit_path);
    let rows = run_query(client, query).await?;
    let Some(file) = rows
        .first()
        .map(|r| wide_text(r, "file_name"))
        .transpose()?
    else {
        return Ok(AuditFiles {
            total_rows,
            newest_file: None,
            newest_file_rows: 0,
        });
    };
    let file = file.unwrap_or_default();
    let newest_file_rows = count_audit_rows(client, &file).await?;
    Ok(AuditFiles {
        total_rows,
        newest_file: Some(file),
        newest_file_rows,
    })
}

/// Normalizes `rows` after `cursor`. Rows outside `categories` (empty = all) are skipped
/// but still advance the position; only emitted events consume a sequence number.
fn build_batch(
    cursor: &Cursor,
    rows: &[AuditRow],
    instance_id: &str,
    categories: &[Category],
) -> (Cursor, Vec<AuditEvent>) {
    let mut next = cursor.clone();
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        let (category, _) = classify(row.action_id.as_deref(), row.class_type.as_deref());
        // A row without a readable position cannot move the scan; the rows
        // after it do.
        let placed = !row.unreadable.iter().any(|column| {
            matches!(
                *column,
                "event_time" | "file_name" | "audit_file_offset" | "sequence_number"
            )
        });
        // An unreadable row is never filtered out: what it was is not known.
        if !row.unreadable.is_empty() || category_selected(categories, category) {
            next.sequence += 1;
            let mut timed;
            let mut row = row;
            if row.unreadable.contains(&"event_time") {
                timed = row.clone();
                timed.event_time = next
                    .last
                    .as_ref()
                    .map_or_else(Default::default, |p| p.event_time);
                row = &timed;
            }
            if !row.unreadable.is_empty() {
                tracing::warn!(
                    instance_id,
                    file = row.file_name.as_deref().unwrap_or(""),
                    offset = row.audit_file_offset,
                    columns = %row.unreadable.join(", "),
                    "audit record not read in full; sent marked as unreadable"
                );
            }
            events.push(normalize(row, instance_id, next.sequence));
        }
        if placed {
            next.last = Some(Position {
                event_time: row.event_time,
                file_name: row.file_name.clone().unwrap_or_default(),
                offset: row.audit_file_offset,
                row_seq: row.sequence_number,
            });
        }
    }
    (next, events)
}

pub(crate) fn text(row: &Row, col: &str) -> Result<Option<String>, String> {
    row.try_get::<&str, _>(col)
        .map(|v| v.map(str::to_string))
        .map_err(|e| format!("column {col}: {e}"))
}

/// The columns `fn_get_audit_file` has on the connected server.
async fn detect_columns(client: &mut Client<Compat<TcpStream>>) -> Result<AuditColumns, String> {
    let rows = run_query(client, Query::new(AUDIT_COLUMNS)).await?;
    let mut names = Vec::with_capacity(rows.len());
    for row in &rows {
        names.extend(text(row, "name")?);
    }
    Ok(AuditColumns::from_names(names))
}

/// A text column read as `varbinary`: the text, with U+FFFD for what is not valid
/// UTF-16, and the surrogate halves it starts and ends with.
fn decode_utf16(bytes: &[u8]) -> (String, Option<u16>, Option<u16>) {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    (
        String::from_utf16_lossy(&units),
        units
            .first()
            .copied()
            .filter(|u| (0xDC00..=0xDFFF).contains(u)),
        units
            .last()
            .copied()
            .filter(|u| (0xD800..=0xDBFF).contains(u)),
    )
}

fn wide_text(row: &Row, col: &str) -> Result<Option<String>, String> {
    row.try_get::<&[u8], _>(col)
        .map(|v| v.map(|bytes| decode_utf16(bytes).0))
        .map_err(|e| format!("column {col}: {e}"))
}

/// The values of one row. A column the server does not provide, or a NULL, is
/// `None`; so is a value that cannot be converted, which is noted.
struct Cells<F> {
    cell: F,
    unreadable: Vec<&'static str>,
}

impl<'a, F: Fn(&str) -> Option<&'a tiberius::ColumnData<'static>>> Cells<F> {
    fn value<T: tiberius::FromSql<'a>>(&mut self, column: &'static str) -> Option<T> {
        match (self.cell)(column).map(T::from_sql)? {
            Ok(value) => value,
            Err(_) => {
                self.unreadable.push(column);
                None
            }
        }
    }

    fn text(&mut self, column: &'static str) -> Option<String> {
        self.value::<&[u8]>(column).map(|b| decode_utf16(b).0)
    }

    fn bytes(&mut self, column: &'static str) -> Option<Vec<u8>> {
        self.value::<&[u8]>(column).map(<[u8]>::to_vec)
    }
}

/// One audit row. It never fails: what cannot be read is listed in
/// `unreadable` and the rest is kept.
fn read_row<'a>(cell: impl Fn(&str) -> Option<&'a tiberius::ColumnData<'static>>) -> AuditRow {
    let mut cells = Cells {
        cell,
        unreadable: Vec::new(),
    };
    let event_time = cells.value("event_time").unwrap_or_else(|| {
        cells.unreadable.push("event_time");
        Default::default()
    });
    let mut row = AuditRow {
        event_time,
        session_server_principal_name: cells.text("session_server_principal_name"),
        server_principal_sid: cells.bytes("server_principal_sid"),
        database_principal_name: cells.text("database_principal_name"),
        target_server_principal_name: cells.text("target_server_principal_name"),
        target_database_principal_name: cells.text("target_database_principal_name"),
        permission_bitmask: cells.bytes("permission_bitmask"),
        is_column_permission: cells.value("is_column_permission"),
        transaction_id: cells.value("transaction_id"),
        affected_rows: cells.value("affected_rows"),
        response_rows: cells.value("response_rows"),
        duration_milliseconds: cells.value("duration_milliseconds"),
        sequence_group_id: cells.bytes("sequence_group_id"),
        connection_id: cells.text("connection_id"),
        host_name: cells.text("host_name"),
        action_id: cells.text("action_id"),
        class_type: cells.text("class_type"),
        succeeded: cells.value("succeeded").unwrap_or(false),
        session_id: cells.value("session_id"),
        server_principal_name: cells.text("server_principal_name"),
        database_name: cells.text("database_name"),
        schema_name: cells.text("schema_name"),
        object_name: cells.text("object_name"),
        client_ip: cells.text("client_ip"),
        application_name: cells.text("application_name"),
        additional_information: cells.text("additional_information"),
        file_name: cells.text("file_name"),
        audit_file_offset: cells.value("audit_file_offset").unwrap_or(0),
        sequence_number: cells.value("sequence_number").unwrap_or(0),
        ..Default::default()
    };
    if let Some(bytes) = cells.value::<&[u8]>("statement") {
        let (statement, head, tail) = decode_utf16(bytes);
        row.statement = Some(statement);
        row.statement_head_surrogate = head;
        row.statement_tail_surrogate = tail;
    }
    row.unreadable = cells.unreadable;
    row
}

/// What a poll selects: everything, or only where a row is and its action, to get
/// past a row the full read cannot decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Full,
    Minimal,
}

/// Marks the error of a result that was received but could not be decoded.
const ROW_ERROR: &str = "undecodable row: ";

/// How to read again after a result could not be decoded: one row at a time,
/// then only where that row is and its action. `None` when even that fails.
fn next_attempt((limit, shape): (usize, Shape)) -> Option<(usize, Shape)> {
    match shape {
        Shape::Full if limit > 1 => Some((1, Shape::Full)),
        Shape::Full => Some((1, Shape::Minimal)),
        Shape::Minimal => None,
    }
}

/// Whether a query failed on the content of what it returned. Connection, TLS and
/// SQL Server errors (permissions among them) are retried as they are.
fn is_row_error(error: &tiberius::error::Error) -> bool {
    use tiberius::error::Error;
    matches!(
        error,
        Error::Utf8
            | Error::Utf16
            | Error::ParseInt(_)
            | Error::Conversion(_)
            | Error::Encoding(_)
            | Error::Protocol(_)
    )
}

/// Timeouts and dropped connections: retrying with a full scan would not help.
fn is_transport_error(message: &str) -> bool {
    message.contains("timed out")
        || message.contains("no connection")
        || message.contains("os error")
}

/// True when a page of `read` rows may be followed by more rows already in the files.
fn page_was_full(read: usize, batch_size: usize) -> bool {
    read >= batch_size.max(1)
}

impl Source for SqlServerSource {
    async fn next_batch(&mut self) -> Result<Option<Vec<AuditEvent>>, SourceError> {
        loop {
            // A batch not yet committed is re-read from the old cursor.
            self.pending = None;
            self.await_first_rules().await;
            match self.fetch().await {
                Ok(page) if page.rows.is_empty() => {
                    self.record_poll(&page);
                    self.backoff = BACKOFF_INITIAL;
                    self.pattern_hint_logged = false;
                    self.polls += 1;
                    // Nothing matched: whatever SQL Server wrote up to now was filtered or
                    // excluded, so persist that position instead of re-scanning it.
                    let mut next = self.cursor.clone();
                    if advance_scan(&mut next, page.newest.as_ref(), false) {
                        next.save(&self.cfg.state_path)?;
                        tracing::debug!(
                            instance_id = %self.cfg.instance_id,
                            cursor = %next.describe(),
                            "scan position advanced past rows that do not match"
                        );
                        self.cursor = next;
                    }
                    if self.last_idle_log.elapsed() >= IDLE_LOG_INTERVAL {
                        self.last_idle_log = Instant::now();
                        tracing::info!(
                            instance_id = %self.cfg.instance_id,
                            "sql poll idle: last cursor={}, polls={}",
                            self.cursor.describe(),
                            self.polls
                        );
                    }
                    tokio::time::sleep(self.cfg.poll_interval).await;
                }
                Ok(page) => {
                    self.record_poll(&page);
                    self.backoff = BACKOFF_INITIAL;
                    self.pattern_hint_logged = false;
                    let rows = &page.rows;
                    let unreadable = rows.iter().filter(|r| !r.unreadable.is_empty()).count();
                    if let (Some(health), true) = (&self.health, unreadable > 0) {
                        health.record_unreadable(
                            &self.cfg.audit_path,
                            u64::try_from(unreadable).unwrap_or(u64::MAX),
                        );
                    }
                    let (next, events) = settle(
                        &self.cursor,
                        &page,
                        &self.cfg.instance_id,
                        &self.active_categories(),
                    );
                    self.polls += 1;
                    self.last_idle_log = Instant::now();
                    tracing::info!(
                        instance_id = %self.cfg.instance_id,
                        query_ms = u64::try_from(self.last_query.as_millis()).unwrap_or(u64::MAX),
                        "sql poll: read={} emitted={} filtered={} cursor={}",
                        rows.len(),
                        events.len(),
                        rows.len() - events.len(),
                        next.describe()
                    );
                    if events.is_empty() {
                        // Everything was filtered out: move past it without emitting.
                        let more = page.full;
                        next.save(&self.cfg.state_path)?;
                        self.cursor = next;
                        if !more {
                            // Caught up: waiting avoids re-reading our own audited queries.
                            tokio::time::sleep(self.cfg.poll_interval).await;
                        }
                        continue;
                    }
                    self.pending = Some(next);
                    return Ok(Some(events));
                }
                Err(msg) => {
                    self.record_error(&msg);
                    let no_files = is_pattern_no_files_error(&msg);
                    if no_files && !self.pattern_hint_logged {
                        self.pattern_hint_logged = true;
                        let audits = match self.client.as_mut() {
                            Some(client) => query_server_audits(client).await.ok(),
                            None => None,
                        };
                        let os = self.host_os().await;
                        let error = self.redact(&format_audit_path_failure(
                            &self.cfg.audit_path,
                            &msg,
                            audits.as_deref(),
                            os,
                        ));
                        tracing::warn!(
                            instance_id = %self.cfg.instance_id,
                            error = %error,
                            retry_in_secs = self.backoff.as_secs(),
                            "sql server audit path matches no files; will retry"
                        );
                    } else if no_files {
                        tracing::debug!(
                            instance_id = %self.cfg.instance_id,
                            error = %self.redact(&msg),
                            retry_in_secs = self.backoff.as_secs(),
                            "sql server audit path still matches no files; will retry"
                        );
                    } else {
                        tracing::warn!(
                            instance_id = %self.cfg.instance_id,
                            error = %self.redact(&msg),
                            retry_in_secs = self.backoff.as_secs(),
                            "sql server audit read failed; will retry"
                        );
                    }
                    self.client = None;
                    tokio::time::sleep(self.backoff).await;
                    self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    fn commit(&mut self) -> Result<(), SourceError> {
        if let Some(next) = self.pending.take() {
            next.save(&self.cfg.state_path)?;
            self.cursor = next;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    const CONN: &str = "Server=tcp:localhost,1433;User Id=sa;Password=x";

    fn source(dir: &std::path::Path, conn: &str) -> Result<SqlServerSource, SourceError> {
        source_with(dir, conn, Vec::new())
    }

    fn source_with(
        dir: &std::path::Path,
        conn: &str,
        categories: Vec<Category>,
    ) -> Result<SqlServerSource, SourceError> {
        SqlServerSource::new(SqlServerConfig {
            connection: SqlConnection::ConnectionString(Secret::new(conn)),
            audit_path: "C:\\a\\*.sqlaudit".into(),
            instance_id: "i".into(),
            state_path: dir.join("s.cursor"),
            poll_interval: Duration::from_millis(1),
            batch_size: 10,
            start_from: StartFrom::Now,
            categories,
        })
    }

    fn row(action: &str, offset: i64) -> AuditRow {
        AuditRow {
            event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_opt(1, 2, 3)
                .unwrap(),
            action_id: Some(action.into()),
            class_type: Some("U ".into()),
            succeeded: true,
            file_name: Some("f.sqlaudit".into()),
            audit_file_offset: offset,
            ..Default::default()
        }
    }

    fn all_extras() -> AuditColumns {
        AuditColumns::from_names(EXTRA_COLUMNS.iter().map(|c| c.name))
    }

    #[test]
    fn select_list_reads_statement_text_without_the_4000_cast() {
        let sql = poll_sql(&[], false, false, &[], &AuditColumns::default());
        assert!(!sql.contains("nvarchar(4000)"), "{sql}");
        assert!(
            sql.contains(
                "CAST(LEFT(CAST(statement AS nvarchar(max)), 12001) AS varbinary(max)) AS statement"
            ),
            "{sql}"
        );
        assert!(sql.contains("AS additional_information"), "{sql}");
    }

    #[test]
    fn select_list_adds_every_available_extra_column() {
        let sql = poll_sql(&[], false, false, &[], &all_extras());
        for c in EXTRA_COLUMNS {
            assert!(sql.contains(&format!("AS {}", c.name)), "{}: {sql}", c.name);
        }
        assert!(
            sql.contains("CAST(server_principal_sid AS varbinary(85))"),
            "{sql}"
        );
        assert!(
            sql.contains("CAST(permission_bitmask AS varbinary(16))"),
            "{sql}"
        );
        assert!(sql.ends_with(ORDER));
    }

    #[test]
    fn select_list_omits_columns_the_server_does_not_have() {
        // An older server: only some of the extra columns exist.
        let older = AuditColumns::from_names(["host_name", "transaction_id", "unrelated"]);
        let sql = poll_sql(&[], false, false, &[], &older);
        assert!(sql.contains("AS host_name") && sql.contains("AS transaction_id"));
        for c in EXTRA_COLUMNS {
            if c.name != "host_name" && c.name != "transaction_id" {
                assert!(!sql.contains(c.name), "{} must be omitted: {sql}", c.name);
            }
        }
        assert!(!sql.contains("unrelated"), "{sql}");
        // No column known at all: the base columns still select.
        let none = poll_sql(&[], false, false, &[], &AuditColumns::default());
        assert!(none.contains("AS sequence_number") && !none.contains("host_name"));
    }

    #[test]
    fn split_record_and_connection_columns_are_read_only_where_they_exist() {
        let both = AuditColumns::from_names(["sequence_group_id", "connection_id"]);
        let sql = poll_sql(&[], false, false, &[], &both);
        assert!(
            sql.contains("CAST(sequence_group_id AS varbinary(85)) AS sequence_group_id"),
            "{sql}"
        );
        assert!(
            sql.contains(
                "CAST(CAST(connection_id AS nvarchar(36)) AS varbinary(max)) AS connection_id"
            ),
            "{sql}"
        );
        assert!(sql.ends_with(ORDER));
        let older = poll_sql(&[], false, false, &[], &AuditColumns::default());
        assert!(!older.contains("sequence_group_id") && !older.contains("connection_id"));
    }

    #[test]
    fn column_names_are_matched_case_insensitively() {
        let cols = AuditColumns::from_names(["Host_Name"]);
        assert!(poll_sql(&[], false, false, &[], &cols).contains("AS host_name"));
    }

    #[test]
    fn cursor_queries_use_the_full_ordering_key() {
        assert!(ORDER.ends_with("event_time, file_name, audit_file_offset, sequence_number"));
        assert!(AFTER_CURSOR.contains("audit_file_offset = @P5 AND sequence_number > @P6"));
        assert!(newest_sql(FILES_ALL).contains("sequence_number DESC"));
    }

    #[test]
    fn local_categories_seed_the_filter_until_the_server_value_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = source_with(dir.path(), CONN, vec![Category::Login]).unwrap();
        assert_eq!(src.active_categories(), vec![Category::Login]);
        let shared = SharedCategories::new(vec![Category::Ddl]);
        src.use_categories(shared.clone());
        assert_eq!(src.active_categories(), vec![Category::Ddl]);
        shared.set(Vec::new());
        assert!(src.active_categories().is_empty());
        assert!(category_selected(&src.active_categories(), Category::Admin));
    }

    #[test]
    fn changed_shared_categories_change_the_sql_predicate_and_selected_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = source(dir.path(), CONN).unwrap();
        let shared = SharedCategories::new(vec![Category::Login]);
        src.use_categories(shared.clone());
        let before = poll_sql(
            &src.active_categories(),
            false,
            false,
            &[],
            &AuditColumns::default(),
        );
        assert!(
            before.contains("'LGIS'") && !before.contains("'CR'"),
            "{before}"
        );

        shared.set(vec![Category::Ddl]);
        let after = poll_sql(
            &src.active_categories(),
            false,
            false,
            &[],
            &AuditColumns::default(),
        );
        assert!(
            after.contains("'CR'") && !after.contains("'LGIS'"),
            "{after}"
        );
        assert_ne!(before, after);

        let rows = [row("LGIS", 1), row("CR", 2)];
        let (_, events) = build_batch(&Cursor::default(), &rows, "i", &src.active_categories());
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "CREATE_TABLE");

        // Empty means all: both rows are emitted again.
        shared.set(Vec::new());
        let (_, events) = build_batch(&Cursor::default(), &rows, "i", &src.active_categories());
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn empty_categories_add_no_action_filter() {
        assert_eq!(category_filter(&[]), None);
        let sql = poll_sql(&[], false, false, &[], &AuditColumns::default());
        assert!(
            !sql.contains("action_id IN") && !sql.contains("WHERE"),
            "{sql}"
        );
        assert!(sql.ends_with(ORDER));
    }

    #[test]
    fn all_categories_selected_is_no_filter() {
        let all = [
            Category::Login,
            Category::Ddl,
            Category::Dml,
            Category::Permission,
            Category::Admin,
        ];
        assert_eq!(category_filter(&all), None);
    }

    #[test]
    fn category_filter_lists_the_action_ids_of_the_selection() {
        let login = category_filter(&[Category::Login]).unwrap();
        for id in action_ids(Category::Login) {
            assert!(login.contains(&format!("'{id}'")), "{id}: {login}");
        }
        let mixed =
            category_filter(&[Category::Login, Category::Permission, Category::Ddl]).unwrap();
        for c in [Category::Login, Category::Permission, Category::Ddl] {
            for id in action_ids(c) {
                assert!(mixed.contains(&format!("'{id}'")), "{id}: {mixed}");
            }
        }
        for c in [Category::Dml, Category::Admin] {
            for id in action_ids(c) {
                assert!(!mixed.contains(&format!("'{id}'")), "{id}: {mixed}");
            }
        }
        // Repeats change nothing; dml never leaks in.
        assert_eq!(
            category_filter(&[Category::Ddl, Category::Ddl]),
            category_filter(&[Category::Ddl])
        );
        let ddl = category_filter(&[Category::Ddl]).unwrap();
        assert!(!ddl.contains("'SL'"));
        assert!(!ddl.contains("'ALST'"));
    }

    #[test]
    fn admin_means_not_in_every_known_id() {
        // The IN list is what admin wants explicitly; the NOT IN list is every known id,
        // so anything else (groups included) stays admin through the catch-all.
        fn wanted(filter: &str) -> &str {
            filter.split(" OR action_id IS NULL").next().unwrap()
        }
        fn excluded(filter: &str) -> &str {
            filter.split("action_id NOT IN (").nth(1).unwrap()
        }
        let filter = category_filter(&[Category::Admin]).unwrap();
        for id in action_ids(Category::Admin) {
            assert!(wanted(&filter).contains(&format!("'{id}'")), "{id}");
        }
        for id in action_ids(Category::Login) {
            assert!(!wanted(&filter).contains(&format!("'{id}'")), "{id}");
        }
        for id in known_action_ids() {
            assert!(excluded(&filter).contains(&format!("'{id}'")), "{id}");
        }
        let both = category_filter(&[Category::Login, Category::Admin]).unwrap();
        for id in action_ids(Category::Login) {
            assert!(wanted(&both).contains(&format!("'{id}'")), "{id}");
        }
        for id in action_ids(Category::Ddl) {
            assert!(!wanted(&both).contains(&format!("'{id}'")), "{id}");
        }
    }

    #[test]
    fn alter_settings_is_kept_by_admin_and_excluded_by_other_categories() {
        // ALST is mapped to admin, so the admin filter must name it as a wanted id:
        // the NOT IN list alone would drop it. Unknown ids stay in through that list.
        let filter = category_filter(&[Category::Admin]).unwrap();
        assert!(filter.starts_with("(action_id IN ('ALST',"), "{filter}");
        assert!(filter.contains("action_id NOT IN ("), "{filter}");
        // A subset without admin excludes it, like any other admin action.
        let login = category_filter(&[Category::Login]).unwrap();
        assert!(login.contains("'LGIS'"), "{login}");
        assert!(!login.contains("'ALST'"), "{login}");
        // No filter at all keeps it.
        assert_eq!(category_filter(&[]), None);
    }

    #[test]
    fn alter_settings_is_emitted_only_when_admin_is_selected() {
        let mut r = row("ALST", 4);
        r.class_type = Some("SERVER".into());
        let (next, events) = build_batch(&Cursor::default(), &[r.clone()], "i", &[Category::Admin]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "ALTER_SETTINGS");
        assert_eq!(events[0].category, Category::Admin as i32);
        assert_eq!(next.sequence, 1);
        let (next, events) = build_batch(&Cursor::default(), &[r], "i", &[Category::Login]);
        assert!(events.is_empty());
        assert_eq!(next.sequence, 0);
        assert_eq!(next.last.unwrap().offset, 4);
    }

    #[test]
    fn filter_ids_agree_with_classify() {
        for c in [
            Category::Login,
            Category::Ddl,
            Category::Dml,
            Category::Permission,
            Category::Admin,
        ] {
            for id in action_ids(c) {
                assert_eq!(classify(Some(id), None).0, c);
            }
        }
    }

    #[test]
    fn poll_sql_combines_cursor_and_category_filter() {
        let sql = poll_sql(
            &[Category::Login],
            true,
            false,
            &[],
            &AuditColumns::default(),
        );
        assert!(sql.contains("FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)"));
        assert!(sql.contains(" WHERE (event_time > @P3 OR "), "{sql}");
        assert!(sql.contains(") AND (action_id IN ("), "{sql}");
        assert!(sql.contains("'LGIS'") && sql.contains("'AUTH'"), "{sql}");
        assert!(!sql.contains("'SL'"), "{sql}");
        assert!(sql.ends_with(ORDER));
        // Without a cursor there is only the category filter.
        let first = poll_sql(
            &[Category::Login],
            false,
            false,
            &[],
            &AuditColumns::default(),
        );
        assert!(first.contains(" WHERE (action_id IN ("), "{first}");
        assert!(!first.contains("@P3"));
    }

    #[test]
    fn incremental_read_starts_at_the_cursor_file_and_offset() {
        let inc = poll_sql(&[], true, true, &[], &AuditColumns::default());
        assert!(
            inc.contains("FROM sys.fn_get_audit_file(@P1, @P4, @P5)"),
            "{inc}"
        );
        // The tuple filter stays so rows at the same offset with a lower seq are excluded.
        assert!(inc.contains("sequence_number > @P6"));
        // Fallback and no-cursor polls read every file.
        for sql in [
            poll_sql(&[], true, false, &[], &AuditColumns::default()),
            poll_sql(&[], false, true, &[], &AuditColumns::default()),
        ] {
            assert!(
                sql.contains("fn_get_audit_file(@P1, DEFAULT, DEFAULT)"),
                "{sql}"
            );
        }
    }

    #[test]
    fn exclusions_are_anded_into_the_poll_after_cursor_and_categories() {
        let preds = build_predicates(&[], first_exclusion_param(true));
        let sql = poll_sql(
            &[Category::Login],
            true,
            true,
            &preds.sql,
            &AuditColumns::default(),
        );
        assert!(
            sql.contains(") AND (action_id IN (") && sql.contains(")) AND NOT ("),
            "{sql}"
        );
        assert!(sql.contains("= @P7)"), "{sql}");
        assert!(sql.ends_with(ORDER));
        // Without a cursor the parameters start right after path and limit.
        let preds = build_predicates(&[], first_exclusion_param(false));
        let first = poll_sql(&[], false, false, &preds.sql, &AuditColumns::default());
        assert!(
            first.contains(" WHERE NOT (") && first.contains("@P3"),
            "{first}"
        );
        assert!(!first.contains("@P7"));
        // The newest-position read has no filters and shares the file clause.
        let newest = newest_sql(files_clause(true, true));
        assert!(
            newest.contains("fn_get_audit_file(@P1, @P4, @P5) ORDER BY event_time DESC"),
            "{newest}"
        );
        assert!(!newest.contains("WHERE"));
    }

    #[test]
    fn the_connection_reports_the_agent_application_name() {
        let conn = SqlConnection::Direct {
            host: "h".into(),
            port: 1433,
            auth: SqlAuth::Sql {
                user: "u".into(),
                password: Secret::new("p"),
            },
            trust_cert: true,
        };
        assert!(format!("{:?}", conn.tds().unwrap()).contains(SELF_APPLICATION));
        let ado = SqlConnection::ConnectionString(Secret::new(CONN));
        assert!(format!("{:?}", ado.tds().unwrap()).contains(SELF_APPLICATION));
    }

    fn pos(offset: i64, row_seq: i64) -> Position {
        Position {
            event_time: row("SL", 0).event_time,
            file_name: "f.sqlaudit".into(),
            offset,
            row_seq,
        }
    }

    #[test]
    fn scan_position_advances_only_past_rows_known_not_to_match() {
        let (old, new) = (pos(5, 0), pos(9, 0));
        // Empty poll: jump to the newest position seen before it.
        assert_eq!(
            scan_target(Some(&old), Some(&new), false),
            Some(new.clone())
        );
        // Nothing newer, or no newest read: stay.
        assert_eq!(scan_target(Some(&new), Some(&new), false), None);
        assert_eq!(scan_target(Some(&new), Some(&old), false), None);
        assert_eq!(scan_target(Some(&old), None, false), None);
        // Same record, later row.
        assert_eq!(
            scan_target(Some(&pos(5, 1)), Some(&pos(5, 2)), false),
            Some(pos(5, 2))
        );
        // A full page may hide matching rows beyond it: never jump.
        assert_eq!(scan_target(Some(&old), Some(&new), true), None);
        // No position yet: take the newest.
        assert_eq!(scan_target(None, Some(&new), false), Some(new));
    }

    #[test]
    fn advance_scan_keeps_the_event_sequence() {
        let mut next = Cursor {
            last: Some(pos(1, 0)),
            sequence: 7,
        };
        assert!(advance_scan(&mut next, Some(&pos(4, 0)), false));
        assert_eq!((next.last.clone(), next.sequence), (Some(pos(4, 0)), 7));
        assert!(!advance_scan(&mut next, Some(&pos(9, 0)), true));
        assert_eq!(next.last, Some(pos(4, 0)));
    }

    #[test]
    fn transport_errors_do_not_trigger_the_full_scan_fallback() {
        assert!(is_transport_error("query timed out"));
        assert!(is_transport_error("no connection"));
        assert!(!is_transport_error(
            "query: Msg 33223 initial file not found"
        ));
    }

    #[test]
    fn rows_of_one_record_advance_the_cursor_by_sequence_number() {
        let mut a = row("SL", 5);
        a.sequence_number = 100;
        let (next, _) = build_batch(&Cursor::default(), &[a], "i", &[]);
        let p = next.last.unwrap();
        assert_eq!((p.offset, p.row_seq), (5, 100));
    }

    #[test]
    fn a_full_page_means_more_rows_may_wait() {
        assert!(page_was_full(10, 10));
        assert!(!page_was_full(9, 10));
        assert!(!page_was_full(0, 10));
    }

    #[test]
    fn invalid_connection_string_is_rejected_without_echo() {
        let dir = tempfile::tempdir().unwrap();
        let err = source(dir.path(), "Server=;;;Password=hunter2;=").err();
        if let Some(e) = err {
            assert!(!e.to_string().contains("hunter2"));
        }
    }

    #[test]
    fn redact_hides_password() {
        let dir = tempfile::tempdir().unwrap();
        let s = source(
            dir.path(),
            "Server=tcp:localhost,1433;User Id=sa;Password=hunter2;TrustServerCertificate=true",
        )
        .unwrap();
        let out = s.redact("login failed for hunter2 at Server=tcp:localhost,1433;User Id=sa;Password=hunter2;TrustServerCertificate=true");
        assert!(!out.contains("hunter2"), "{out}");
    }

    #[test]
    fn direct_connection_redacts_password_in_errors_and_debug() {
        let conn = SqlConnection::Direct {
            host: "h".into(),
            port: 1433,
            auth: SqlAuth::Sql {
                user: "sa".into(),
                password: Secret::new("hunter2"),
            },
            trust_cert: true,
        };
        assert!(!conn.redact("login failed: hunter2").contains("hunter2"));
        assert!(!format!("{conn:?}").contains("hunter2"));
        assert!(conn.tds().is_ok());
    }

    #[cfg(not(windows))]
    #[test]
    fn windows_auth_is_a_clear_error_off_windows() {
        let conn = SqlConnection::Direct {
            host: "h".into(),
            port: 1433,
            auth: SqlAuth::Windows,
            trust_cert: false,
        };
        let e = conn.tds().err().unwrap().to_string();
        assert!(e.contains("only supported on Windows"), "{e}");
    }

    #[test]
    fn commit_persists_pending_cursor_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = source(dir.path(), CONN).unwrap();
        s.commit().unwrap();
        assert!(!dir.path().join("s.cursor").exists());
        s.pending = Some(Cursor {
            last: None,
            sequence: 5,
        });
        s.commit().unwrap();
        assert_eq!(
            Cursor::load(&dir.path().join("s.cursor")).unwrap().sequence,
            5
        );
        assert!(s.pending.is_none());
        // A reopened source resumes from the stored sequence and does not re-initialise.
        let s2 = source(dir.path(), CONN).unwrap();
        assert_eq!(s2.cursor.sequence, 5);
        assert!(!s2.needs_init);
    }

    #[test]
    fn fresh_source_needs_cursor_init() {
        let dir = tempfile::tempdir().unwrap();
        assert!(source(dir.path(), CONN).unwrap().needs_init);
    }

    #[test]
    fn filtered_rows_advance_the_cursor_but_are_not_emitted() {
        let rows = [row("LGIS", 1), row("CR", 2), row("LGIF", 3)];
        let (next, events) = build_batch(&Cursor::default(), &rows, "i", &[Category::Ddl]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "CREATE_TABLE");
        assert_eq!(events[0].sequence_no, 1);
        assert_eq!(next.sequence, 1);
        assert_eq!(next.last.unwrap().offset, 3);
    }

    #[test]
    fn empty_category_list_emits_everything() {
        let rows = [row("LGIS", 1), row("CR", 2)];
        let (next, events) = build_batch(&Cursor::default(), &rows, "i", &[]);
        assert_eq!(events.len(), 2);
        assert_eq!(next.sequence, 2);
    }

    #[test]
    fn rows_that_are_all_filtered_still_move_the_position() {
        let (next, events) =
            build_batch(&Cursor::default(), &[row("LGIS", 7)], "i", &[Category::Ddl]);
        assert!(events.is_empty());
        assert_eq!(next.sequence, 0);
        assert_eq!(next.last.unwrap().offset, 7);
    }

    const ERR_33224: &str = "query: The specified pattern did not return any files or does not represent a valid file share. code 33224";

    #[test]
    fn pattern_no_files_error_detection() {
        assert!(is_pattern_no_files_error(ERR_33224));
        assert!(is_pattern_no_files_error(
            "The specified pattern did not return any files"
        ));
        assert!(!is_pattern_no_files_error("login failed"));
    }

    #[test]
    fn audit_path_failure_names_configured_audit_and_patterns() {
        let audits = [ServerAudit {
            name: "TEST".into(),
            running: true,
            file_path: Some("F:\\SQLAudit\\".into()),
            spec_count: 1,
        }];
        let msg =
            format_audit_path_failure("D:\\SqlAudit\\", ERR_33224, Some(&audits), HostOs::Windows);
        assert_eq!(
            msg,
            "no .sqlaudit files match. SQL Server audits configured: TEST (running=1) -> F:\\SQLAudit\\. Use pattern F:\\SQLAudit\\*.sqlaudit. Configured path has no wildcard; use pattern D:\\SqlAudit\\*.sqlaudit."
        );
    }

    #[test]
    fn audit_path_failure_on_linux_suggests_posix_patterns() {
        let audits = [ServerAudit {
            name: "TEST".into(),
            running: true,
            file_path: Some("/var/opt/mssql/audit/".into()),
            spec_count: 1,
        }];
        let msg = format_audit_path_failure(
            "/var/opt/mssql/audit",
            ERR_33224,
            Some(&audits),
            HostOs::Linux,
        );
        assert_eq!(
            msg,
            "no .sqlaudit files match. SQL Server audits configured: TEST (running=1) -> /var/opt/mssql/audit/. Use pattern /var/opt/mssql/audit/*.sqlaudit. Configured path has no wildcard; use pattern /var/opt/mssql/audit/*.sqlaudit."
        );
    }

    #[test]
    fn audit_path_failure_with_wildcard_skips_corrected_path_hint() {
        let audits = [ServerAudit {
            name: "TEST".into(),
            running: false,
            file_path: Some("F:\\SQLAudit\\".into()),
            spec_count: 1,
        }];
        let msg = format_audit_path_failure(
            "F:\\SQLAudit\\*.sqlaudit",
            ERR_33224,
            Some(&audits),
            HostOs::Windows,
        );
        assert_eq!(
            msg,
            "no .sqlaudit files match. SQL Server audits configured: TEST (running=0) -> F:\\SQLAudit\\. Use pattern F:\\SQLAudit\\*.sqlaudit."
        );
    }

    #[test]
    fn audit_path_failure_reports_no_configured_audit() {
        let msg =
            format_audit_path_failure("D:\\SqlAudit\\", ERR_33224, Some(&[]), HostOs::Windows);
        assert_eq!(
            msg,
            "no .sqlaudit files match. no server audit is configured — run setup-sql-audit.sql as sysadmin. Configured path has no wildcard; use pattern D:\\SqlAudit\\*.sqlaudit."
        );
    }

    #[test]
    fn audit_path_failure_mentions_missing_specification() {
        let audits = [ServerAudit {
            name: "TEST".into(),
            running: true,
            file_path: Some("F:\\SQLAudit\\".into()),
            spec_count: 0,
        }];
        let msg = format_audit_path_failure(
            "F:\\SQLAudit\\*.sqlaudit",
            ERR_33224,
            Some(&audits),
            HostOs::Windows,
        );
        assert_eq!(
            msg,
            "no .sqlaudit files match. SQL Server audits configured: TEST (running=1) -> F:\\SQLAudit\\. Use pattern F:\\SQLAudit\\*.sqlaudit. No server audit specification is configured; run setup-sql-audit.sql as sysadmin."
        );
    }

    #[test]
    fn audit_path_failure_preserves_unrelated_errors() {
        assert_eq!(
            format_audit_path_failure("D:\\SqlAudit\\", "login failed", Some(&[]), HostOs::Windows),
            "login failed"
        );
        assert_eq!(
            format_audit_path_failure("D:\\SqlAudit\\", "connection reset", None, HostOs::Windows),
            "connection reset"
        );
    }

    #[tokio::test]
    async fn without_known_rules_the_source_does_not_poll_or_move_the_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let mut src = source(dir.path(), CONN)
            .unwrap()
            .with_exclusions(SharedExclusions::default())
            .with_rules_wait(Duration::from_millis(10));
        let polled =
            tokio::time::timeout(Duration::from_millis(300), Source::next_batch(&mut src)).await;
        assert!(polled.is_err(), "the source returned without known rules");
        assert!(
            !dir.path().join("s.cursor").exists(),
            "the cursor was written"
        );
        assert!(src.client.is_none(), "the source connected to SQL Server");
    }

    #[tokio::test]
    async fn first_poll_without_rules_must_not_connect() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hits.clone();
        std::thread::spawn(move || {
            for s in listener.incoming() {
                if s.is_ok() {
                    h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
        let conn = format!("Server=tcp:127.0.0.1,{port};User Id=sa;Password=x");
        let dir = tempfile::tempdir().unwrap();
        let mut src = source(dir.path(), &conn)
            .unwrap()
            .with_exclusions(SharedExclusions::default());
        let _ =
            tokio::time::timeout(Duration::from_millis(1500), Source::next_batch(&mut src)).await;
        assert_eq!(
            hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the first poll connected with no rules known"
        );
    }
}

#[cfg(test)]
#[path = "sqlserver_rows_tests.rs"]
mod rows_tests;
