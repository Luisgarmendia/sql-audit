//! SQL Server Audit source: polls `sys.fn_get_audit_file` after a persisted cursor.

use crate::audit_health::{parse_error_code, CoverageFacts, SharedPollHealth};
use crate::categories::SharedCategories;
use crate::exclusions::{
    build_predicates, uses_host_name, RuleSource, SharedExclusions, SELF_APPLICATION,
};
use crate::host_os::HostOs;
use crate::pb::{AuditEvent, Category, ExclusionRule, ReadingMode};
use crate::source::{Source, SourceError};
use crate::sqlserver_cursor::{
    discard, initial_cursor, Block, Cursor, Facts, Position, Staged, StartFrom,
};
use crate::sqlserver_files::{Folder, Listed, Listing, Poll, Tracker};
use crate::sqlserver_map::{action_ids, known_action_ids, AuditRow};
use crate::sqlserver_paging::{
    read_fitting, rules_limit, Cells, ReadError, Records, RuleFit, RuledRead,
};
use crate::turn::{PathReader, Turn};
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
/// How often a turn that waits for the rules is worth taking again.
const RULES_CHECK: Duration = Duration::from_secs(1);
const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// Idle polls log a heartbeat at most this often.
const IDLE_LOG_INTERVAL: Duration = Duration::from_secs(60);
/// Upper bound of pages a peek reads while looking for matching events.
const PEEK_MAX_PAGES: usize = 100;

/// A column of `sys.fn_get_audit_file` as the agent reads it.
///
/// Every text column is read as its UTF-16 bytes (`varbinary`) and decoded here:
/// SQL Server cuts values at UTF-16 units, so one can end in half a surrogate
/// pair, which the driver rejects for the whole result when read as text.
struct Column {
    name: &'static str,
    /// Select expression, aliased to `name`.
    expr: &'static str,
}

const fn column(name: &'static str, expr: &'static str) -> Column {
    Column { name, expr }
}

/// Columns of every supported SQL Server version, always selected. The types
/// are bounded by what the function declares (one record holds 4,000 units of
/// `statement` and of `additional_information`): `varbinary(max)` cost SQL
/// Server a large memory grant and over twice the CPU on a backlog.
const BASE_COLUMNS: &[Column] = &[
    column("event_time", "CAST(event_time AS datetime2(7))"),
    column(
        "action_id",
        "CAST(CAST(action_id AS nvarchar(8)) AS varbinary(16))",
    ),
    column(
        "class_type",
        "CAST(CAST(class_type AS nvarchar(8)) AS varbinary(16))",
    ),
    column("succeeded", "CAST(succeeded AS bit)"),
    column("session_id", "CAST(session_id AS int)"),
    column(
        "server_principal_name",
        "CAST(CAST(server_principal_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "database_name",
        "CAST(CAST(database_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "schema_name",
        "CAST(CAST(schema_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "object_name",
        "CAST(CAST(object_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "client_ip",
        "CAST(CAST(client_ip AS nvarchar(128)) AS varbinary(256))",
    ),
    column(
        "application_name",
        "CAST(CAST(application_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "statement",
        "CAST(CAST(statement AS nvarchar(4000)) AS varbinary(8000))",
    ),
    column(
        "additional_information",
        "CAST(CAST(additional_information AS nvarchar(4000)) AS varbinary(8000))",
    ),
    column(
        "file_name",
        "CAST(CAST(file_name AS nvarchar(520)) AS varbinary(1040))",
    ),
    column("audit_file_offset", "CAST(audit_file_offset AS bigint)"),
    column("sequence_number", "CAST(sequence_number AS bigint)"),
];

/// Attribution columns that older SQL Server versions lack: selected only when
/// the server reports them.
const EXTRA_COLUMNS: &[Column] = &[
    column(
        "session_server_principal_name",
        "CAST(CAST(session_server_principal_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "server_principal_sid",
        "CAST(server_principal_sid AS varbinary(85))",
    ),
    column(
        "database_principal_name",
        "CAST(CAST(database_principal_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "target_server_principal_name",
        "CAST(CAST(target_server_principal_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "target_database_principal_name",
        "CAST(CAST(target_database_principal_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "permission_bitmask",
        "CAST(permission_bitmask AS varbinary(16))",
    ),
    column("is_column_permission", "CAST(is_column_permission AS bit)"),
    column("transaction_id", "CAST(transaction_id AS bigint)"),
    column("affected_rows", "CAST(affected_rows AS bigint)"),
    column("response_rows", "CAST(response_rows AS bigint)"),
    column(
        "duration_milliseconds",
        "CAST(duration_milliseconds AS bigint)",
    ),
    column(
        "host_name",
        "CAST(CAST(host_name AS nvarchar(256)) AS varbinary(512))",
    ),
    column(
        "sequence_group_id",
        "CAST(sequence_group_id AS varbinary(85))",
    ),
    column(
        "connection_id",
        "CAST(CAST(connection_id AS nvarchar(36)) AS varbinary(72))",
    ),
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

/// The columns of a full read on this server.
fn read_columns(columns: &AuditColumns) -> impl Iterator<Item = &'static Column> + '_ {
    BASE_COLUMNS
        .iter()
        .chain(EXTRA_COLUMNS.iter().filter(|c| columns.has(c.name)))
}

/// The select list of a poll, or of one of its columns.
fn select_list(columns: &AuditColumns, only: Option<&str>) -> String {
    let list: Vec<String> = read_columns(columns)
        .filter(|c| only.map_or(true, |name| c.name == name))
        .map(|c| format!("{} AS {}", c.expr, c.name))
        .collect();
    format!("SELECT {}", list.join(", "))
}

/// `fn_get_audit_file` arguments of a full read.
const FILES_ALL: &str = " FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)";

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

/// A value bound to a query, in the order of its `@P` number.
#[derive(Debug, Clone, PartialEq)]
enum Bind {
    Text(String),
    Int(i64),
    Time(chrono::NaiveDateTime),
}

#[derive(Debug, Default)]
struct Binds(Vec<Bind>);

impl Binds {
    fn add(&mut self, value: Bind) -> String {
        self.0.push(value);
        format!("@P{}", self.0.len())
    }

    fn query(self, sql: String) -> Query<'static> {
        let mut query = Query::new(sql);
        for bind in self.0 {
            match bind {
                Bind::Text(value) => query.bind(value),
                Bind::Int(value) => query.bind(value),
                Bind::Time(value) => query.bind(value),
            }
        }
        query
    }
}

/// The creation time that ends an audit file name, as [`file_key`] reads it:
/// the digits before `.sqlaudit` back to the last `_`.
fn file_key_sql(name: &str) -> String {
    format!(
        "ISNULL(TRY_CONVERT(bigint, REVERSE(SUBSTRING(REVERSE({name}), 10, \
         CHARINDEX('_', REVERSE({name}) + '_', 10) - 10))), 0)"
    )
}

/// `FROM .. WHERE ..` of the rows after the cursor. `incremental` passes the
/// resume block to `fn_get_audit_file`, which then returns only what follows it;
/// the condition keeps a full read to the same rows. `filters` are ANDed in.
fn source_sql(
    cursor: &Cursor,
    incremental: bool,
    audit_path: &str,
    floor: bool,
    binds: &mut Binds,
) -> (String, Vec<String>) {
    let path = binds.add(Bind::Text(audit_path.to_string()));
    let mut start = "DEFAULT, DEFAULT".to_string();
    let mut conditions = Vec::new();
    if let Some(block) = &cursor.resume {
        let file = binds.add(Bind::Text(block.file.clone()));
        let offset = binds.add(Bind::Int(block.offset));
        if incremental {
            start = format!("{file}, {offset}");
        }
        let (key, of) = (file_key_sql("f.file_name"), file_key_sql(&file));
        conditions.push(format!(
            "({key} > {of} OR ({key} = {of} AND (f.file_name > {file} OR \
             (f.file_name = {file} AND f.audit_file_offset > {offset}))))"
        ));
    }
    if let (true, Some(p)) = (floor, &cursor.floor) {
        let time = binds.add(Bind::Time(p.event_time));
        let file = binds.add(Bind::Text(p.file_name.clone()));
        let offset = binds.add(Bind::Int(p.offset));
        let sequence = binds.add(Bind::Int(p.row_seq));
        conditions.push(format!(
            "(event_time > {time} OR (event_time = {time} AND (file_name > {file} OR \
             (file_name = {file} AND (audit_file_offset > {offset} OR \
             (audit_file_offset = {offset} AND sequence_number > {sequence}))))))"
        ));
    }
    (
        format!(" FROM sys.fn_get_audit_file({path}, {start}) AS f"),
        conditions,
    )
}

fn where_sql(conditions: &[String]) -> String {
    if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    }
}

/// Position order. What follows the block only makes the order repeat between
/// two reads of the same rows.
fn order_sql() -> String {
    format!(
        " ORDER BY {}, f.file_name, f.audit_file_offset, f.event_time, f.sequence_number, \
         f.session_id, f.action_id, CHECKSUM(f.statement)",
        file_key_sql("f.file_name")
    )
}

/// What one page read asks for.
struct PageQuery<'a> {
    cursor: &'a Cursor,
    incremental: bool,
    categories: &'a [Category],
    rules: &'a [ExclusionRule],
    skip: usize,
    take: usize,
    only: Option<&'a str>,
}

/// The rules this server can evaluate: a machine name condition cannot be true
/// where it has no such column, so its events are delivered.
fn usable_rules(rules: &[ExclusionRule], columns: &AuditColumns) -> Vec<ExclusionRule> {
    rules
        .iter()
        .filter(|r| columns.has("host_name") || !uses_host_name(r))
        .cloned()
        .collect()
}

/// Rows after the cursor that are in `categories` and pass every exclusion, in
/// position order.
fn page_sql(page: &PageQuery, audit_path: &str, columns: &AuditColumns) -> (String, Binds) {
    let mut binds = Binds::default();
    let (from, mut conditions) =
        source_sql(page.cursor, page.incremental, audit_path, true, &mut binds);
    conditions.extend(category_filter(page.categories));
    let rules = usable_rules(page.rules, columns);
    let predicates = build_predicates(&rules, binds.0.len() + 1);
    conditions.extend(predicates.sql);
    for value in predicates.params {
        binds.add(Bind::Text(value));
    }
    let number = |n: usize| Bind::Int(i64::try_from(n).unwrap_or(i64::MAX));
    let skip = binds.add(number(page.skip));
    let take = binds.add(number(page.take.max(1)));
    let sql = format!(
        "{}{from}{}{} OFFSET {skip} ROWS FETCH NEXT {take} ROWS ONLY",
        select_list(columns, page.only),
        where_sql(&conditions),
        order_sql()
    );
    (sql, binds)
}

/// The two newest blocks after the cursor, whatever they hold, and the time of
/// their newest record.
fn blocks_sql(cursor: &Cursor, incremental: bool, audit_path: &str) -> (String, Binds) {
    let mut binds = Binds::default();
    let (from, conditions) = source_sql(cursor, incremental, audit_path, false, &mut binds);
    let sql = format!(
        "SELECT TOP (2) CAST(CAST(f.file_name AS nvarchar(520)) AS varbinary(1040)) AS file_name, \
         CAST(f.audit_file_offset AS bigint) AS audit_file_offset, \
         CAST(MAX(f.event_time) AS datetime2(7)) AS event_time, \
         COUNT_BIG(*) AS records{from}{} \
         GROUP BY f.file_name, f.audit_file_offset \
         ORDER BY {} DESC, f.file_name DESC, f.audit_file_offset DESC",
        where_sql(&conditions),
        file_key_sql("f.file_name")
    );
    (sql, binds)
}

/// The newest record position seen in `files` (no category or exclusion filter: this is
/// how far SQL Server has written, matching or not).
fn newest_sql(files: &str) -> String {
    format!(
        "SELECT TOP (1) \
    CAST(event_time AS datetime2(7)) AS event_time, \
    CAST(CAST(file_name AS nvarchar(520)) AS varbinary(1040)) AS file_name, \
    CAST(audit_file_offset AS bigint) AS audit_file_offset, \
    CAST(sequence_number AS bigint) AS sequence_number\
    {files} \
    ORDER BY event_time DESC, file_name DESC, audit_file_offset DESC, sequence_number DESC"
    )
}

const NEWEST_FILE: &str =
    "SELECT TOP (1) CAST(CAST(file_name AS nvarchar(520)) AS varbinary(1040)) AS file_name \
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
    /// The batch last returned, on disk too until [`Source::commit`] saves its
    /// position.
    pending: Option<Staged>,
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
    /// How many of them SQL Server can run.
    fit: RuleFit,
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
    /// The last incremental read fell back to scanning every file.
    full_scan_fallback: bool,
    /// How far each audit file has been read.
    tracker: Tracker,
    /// The file the reads are restricted to; the whole pattern otherwise.
    target: Option<String>,
    /// That the files cannot be listed was already reported.
    listing_logged: bool,
    /// The names of the instance, asked once per connection.
    names: Vec<String>,
    /// Since when the first poll has been waiting for the rules.
    gate_since: Option<tokio::time::Instant>,
    gate_warned: bool,
    /// A turn is running; still set at the next one when its future was dropped.
    busy: bool,
    /// The pending batch is buffered and its position could not be saved yet.
    unsaved: bool,
    /// A batch file that could not be read, where it was put aside.
    damaged: Option<PathBuf>,
    damaged_told: bool,
    /// Files of other servers found since the start.
    ignored: usize,
    /// Time of the newest record SQL Server had written at the last read.
    newest_time: Option<chrono::NaiveDateTime>,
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
        let mut needs_init = !cfg.state_path.exists();
        let mut cursor = Cursor::load(&cfg.state_path)?;
        let recover_marker = recover_if_asked(&cfg.state_path, &mut cursor)?;
        reread_if_asked(&cfg.state_path, &mut cursor)?;
        if recover_marker {
            needs_init = false;
        }
        let (pending, damaged) = Staged::recover(&cfg.state_path, &cursor)?;
        let categories = SharedCategories::new(cfg.categories.clone());
        Ok(Self {
            cfg,
            tds,
            client: None,
            cursor,
            needs_init,
            pending,
            backoff: BACKOFF_INITIAL,
            pattern_hint_logged: false,
            fallback_logged: false,
            last_query: Duration::ZERO,
            polls: 0,
            last_idle_log: Instant::now(),
            exclusions: SharedExclusions::default(),
            categories,
            applied: Vec::new(),
            fit: RuleFit::default(),
            gate_first_poll: false,
            rules_wait: RULES_WAIT,
            columns: None,
            host_os: None,
            health: None,
            full_scan_fallback: false,
            tracker: Tracker::default(),
            target: None,
            listing_logged: false,
            names: Vec::new(),
            gate_since: None,
            gate_warned: false,
            busy: false,
            unsaved: false,
            damaged,
            damaged_told: false,
            ignored: 0,
            newest_time: None,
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

    /// Publishes the reading mode of the poll: fallback wins for this poll, then the
    /// whole-pattern or per-file path; a failed poll keeps the previous mode.
    fn publish_reading_mode(&mut self, poll: &Result<Poll, String>) {
        let fallback = std::mem::replace(&mut self.full_scan_fallback, false);
        let Some(health) = &self.health else {
            return;
        };
        let mode = if fallback {
            ReadingMode::FullScanFallback
        } else {
            match poll {
                Ok(result) if result.whole_pattern => ReadingMode::WholePattern,
                Ok(_) => ReadingMode::PerFile,
                Err(_) => return,
            }
        };
        health.set_reading_mode(&self.cfg.audit_path, Some(mode));
    }

    fn record_poll(&self) {
        if let Some(health) = &self.health {
            health.record_poll(&self.cfg.audit_path, self.newest_time);
        }
    }

    /// Files that are gone unread: logged, and shown in the path's health.
    fn record_ignored(&mut self, ignored: &[String]) {
        for file in ignored {
            self.ignored += 1;
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                ignored_so_far = self.ignored,
                "audit file of another server ignored: {file}; if this server used that \
                 name before, see the documentation"
            );
        }
    }

    fn report_damaged(&mut self) {
        let Some(aside) = &self.damaged else {
            return;
        };
        if self.damaged_told {
            return;
        }
        self.damaged_told = true;
        let message = format!(
            "the pending batch file was damaged and is kept as {}; its rows are sent again \
             under new numbers",
            aside.display()
        );
        self.record_lost(&[message]);
    }

    /// Saves the position of the buffered batch; `false` while it cannot.
    fn save_position(&mut self) -> bool {
        let Some(staged) = &self.pending else {
            self.unsaved = false;
            return true;
        };
        if let Err(error) = staged.commit(&self.cfg.state_path) {
            self.unsaved = true;
            let error = error.to_string();
            tracing::error!(instance_id = %self.cfg.instance_id, error = %error, "cannot save the audit position; will retry");
            self.record_error(&error);
            return false;
        }
        let unreadable = staged
            .events
            .iter()
            .filter(|e| e.raw.contains("\"unreadable\":["))
            .count() as u64;
        if let Some(health) = &self.health {
            health.record_delivered(&self.cfg.audit_path, &staged.events);
        }
        self.cursor = staged.next.clone();
        self.pending = None;
        self.unsaved = false;
        if let (Some(health), true) = (&self.health, unreadable > 0) {
            let now = chrono::DateTime::from_timestamp_millis(crate::logs::now_unix_ms())
                .unwrap_or_default()
                .naive_utc();
            health.record_unreadable(&self.cfg.audit_path, unreadable, now);
        }
        true
    }

    fn record_lost(&self, warnings: &[String]) {
        for warning in warnings {
            tracing::warn!(instance_id = %self.cfg.instance_id, "{warning}");
            if let Some(health) = &self.health {
                let now = chrono::DateTime::from_timestamp_millis(crate::logs::now_unix_ms())
                    .unwrap_or_default()
                    .naive_utc();
                health.record_notice(&self.cfg.audit_path, warning, now);
            }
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
        self.rules_known(source);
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
            self.host_os = None;
            self.names.clear();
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

    /// Connected, with the columns of this server known.
    async fn ready(&mut self) -> Result<AuditColumns, ReadError> {
        self.connect().await.map_err(ReadError::Retry)?;
        if let Some(columns) = &self.columns {
            return Ok(columns.clone());
        }
        let Some(client) = self.client.as_mut() else {
            return Err(ReadError::Retry("no connection".into()));
        };
        match detect_columns(client).await {
            Ok(columns) => {
                tracing::info!(
                    instance_id = %self.cfg.instance_id,
                    extra_columns = EXTRA_COLUMNS.iter().filter(|c| columns.has(c.name)).count(),
                    "detected the audit columns this SQL Server provides"
                );
                self.columns = Some(columns.clone());
                Ok(columns)
            }
            Err(e) => {
                // Never fail the poll for this: read the base columns and detect
                // again on the next read.
                tracing::warn!(
                    instance_id = %self.cfg.instance_id,
                    error = %self.cfg.connection.redact(&e),
                    "could not list the audit columns; reading the base columns only"
                );
                Ok(AuditColumns::default())
            }
        }
    }

    async fn rows_of(&mut self, sql: String, binds: Binds) -> Result<Vec<Row>, ReadError> {
        let Some(client) = self.client.as_mut() else {
            return Err(ReadError::Retry("no connection".into()));
        };
        tracing::debug!(instance_id = %self.cfg.instance_id, sql = %sql, "sql poll query");
        let query = binds.query(sql);
        tokio::time::timeout(IO_TIMEOUT, async {
            query.query(client).await?.into_first_result().await
        })
        .await
        .map_err(|_| ReadError::Retry("query timed out".into()))?
        .map_err(|e| {
            let message = format!("query: {e}");
            if is_decode_error(&e) {
                ReadError::Decode(message)
            } else {
                ReadError::Retry(message)
            }
        })
    }

    /// Whether a failed incremental read is worth repeating over every file.
    fn falls_back(&mut self, cursor: &Cursor, error: &ReadError) -> bool {
        let ReadError::Retry(message) = error else {
            return false;
        };
        if cursor.resume.is_none() || is_transport_error(message) || rules_limit(message).is_some()
        {
            return false;
        }
        if !self.fallback_logged {
            self.fallback_logged = true;
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                error = %self.redact(message),
                cursor = %cursor.describe(),
                "incremental audit read failed (cursor file gone?); reading all files"
            );
        }
        self.full_scan_fallback = true;
        true
    }

    /// What is new after `cursor`.
    async fn read_new(&mut self, cursor: &Cursor) -> Result<Poll, String> {
        let started = Instant::now();
        let rules = self.exclusions.get();
        if rules != self.applied {
            let columns = self.ready().await.map_err(ReadError::message)?;
            let usable = usable_rules(&rules, &columns);
            tracing::info!(
                instance_id = %self.cfg.instance_id,
                rules = rules.len(),
                ignored = build_predicates(&usable, 1).skipped + rules.len() - usable.len(),
                "exclusions changed for the SQL poll; the cursor is not rewound \
                 (rows already read or skipped are not re-read)"
            );
            self.applied = rules;
        }
        self.fit.follow(&self.applied);
        self.newest_time = None;
        let mut tracker = std::mem::take(&mut self.tracker);
        let instance_id = self.cfg.instance_id.clone();
        let categories = self.active_categories();
        let batch = self.cfg.batch_size;
        let poll = tracker
            .poll(self, cursor, batch, &instance_id, &categories)
            .await;
        self.tracker = tracker;
        self.publish_reading_mode(&poll);
        if let (Ok(result), Some(health)) = (&poll, &self.health) {
            if let Some(coverage) = result.coverage {
                health.set_coverage(
                    &self.cfg.audit_path,
                    CoverageFacts {
                        audit_files: coverage.audit_files,
                        oldest_file_unix_ms: coverage.oldest_file_unix_ms,
                        total_file_bytes: coverage.total_file_bytes,
                    },
                );
            }
        }
        if let Some(health) = &self.health {
            health.set_degraded(&self.cfg.audit_path, self.fit.degraded());
        }
        self.last_query = started.elapsed();
        poll
    }

    async fn fetch(&mut self) -> Result<Poll, String> {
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
        self.read_new(&cursor).await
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
            let poll = self.read_new(&cursor).await.map_err(|e| fail(self, e))?;
            queries.push(self.last_query);
            read += poll.rows;
            filtered += poll.rows.saturating_sub(poll.events.len());
            events.extend(poll.events);
            cursor = poll.next;
            if !poll.full || events.len() >= max_events {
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
pub(crate) fn decode_utf16(bytes: &[u8]) -> (String, Option<u16>, Option<u16>) {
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
struct RowReader<F> {
    cell: F,
    unreadable: Vec<&'static str>,
}

impl<'a, F: Fn(&str) -> Option<&'a tiberius::ColumnData<'static>>> RowReader<F> {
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
pub(crate) fn read_row<'a>(
    cell: impl Fn(&str) -> Option<&'a tiberius::ColumnData<'static>>,
) -> AuditRow {
    let mut cells = RowReader {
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

/// Whether a query failed decoding what it received. It says nothing yet about
/// any row: see [`Pager::page`].
fn is_decode_error(error: &tiberius::error::Error) -> bool {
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

/// A page read, whatever rules it ends up with.
struct PageRead<'a> {
    source: &'a mut SqlServerSource,
    at: &'a Cursor,
    skip: usize,
    take: usize,
    only: Option<&'static str>,
    categories: &'a [Category],
}

impl RuledRead for PageRead<'_> {
    async fn rows(&mut self, rules: &[ExclusionRule]) -> Result<Vec<Cells>, ReadError> {
        let source = &mut *self.source;
        let columns = source.ready().await?;
        let mut page = PageQuery {
            cursor: self.at,
            incremental: true,
            categories: self.categories,
            rules,
            skip: self.skip,
            take: self.take,
            only: self.only,
        };
        let path = source.path();
        let (sql, binds) = page_sql(&page, &path, &columns);
        let rows = match source.rows_of(sql, binds).await {
            Err(e) if source.falls_back(self.at, &e) => {
                page.incremental = false;
                let (sql, binds) = page_sql(&page, &path, &columns);
                source.rows_of(sql, binds).await
            }
            other => other,
        };
        // A failed query may leave the connection in the middle of an answer.
        let rows = rows.map_err(|e| {
            source.client = None;
            e
        })?;
        Ok(rows
            .iter()
            .map(|row| {
                row.cells()
                    .filter_map(|(column, data)| {
                        read_columns(&columns)
                            .find(|c| c.name == column.name())
                            .map(|c| (c.name, data.clone()))
                    })
                    .collect()
            })
            .collect())
    }
}

impl Records for SqlServerSource {
    async fn read(
        &mut self,
        at: &Cursor,
        skip: usize,
        take: usize,
        only: Option<&'static str>,
    ) -> Result<Vec<Cells>, ReadError> {
        let categories = self.active_categories();
        let rules = self.applied.clone();
        let mut fit = std::mem::take(&mut self.fit);
        let before = fit.degraded();
        let mut page = PageRead {
            source: self,
            at,
            skip,
            take,
            only,
            categories: &categories,
        };
        let first = skip == 0 && only.is_none();
        let rows = read_fitting(&mut fit, &mut page, &rules, first).await;
        self.fit = fit;
        if let Some(degraded) = self.fit.degraded().filter(|d| before.as_ref() != Some(d)) {
            tracing::warn!(instance_id = %self.cfg.instance_id, "{degraded}");
        }
        rows
    }

    async fn newest(&mut self, at: &Cursor) -> Result<Vec<(Block, i64)>, ReadError> {
        self.ready().await?;
        let path = self.path();
        let (sql, binds) = blocks_sql(at, true, &path);
        let rows = match self.rows_of(sql, binds).await {
            Err(e) if self.falls_back(at, &e) => {
                let (sql, binds) = blocks_sql(at, false, &path);
                self.rows_of(sql, binds).await?
            }
            other => other?,
        };
        let mut blocks = Vec::with_capacity(rows.len());
        for row in &rows {
            let time = row.try_get("event_time").ok().flatten();
            self.newest_time = self.newest_time.max(time);
            let number = |column: &str| -> Result<i64, ReadError> {
                row.try_get(column)
                    .map(Option::unwrap_or_default)
                    .map_err(|e| ReadError::Decode(format!("column {column}: {e}")))
            };
            let block = Block {
                file: wide_text(row, "file_name")
                    .map_err(ReadError::Decode)?
                    .unwrap_or_default(),
                offset: number("audit_file_offset")?,
            };
            blocks.push((block, number("records")?));
        }
        Ok(blocks)
    }

    fn columns(&self) -> Vec<&'static str> {
        let detected = self.columns.clone().unwrap_or_default();
        read_columns(&detected).map(|c| c.name).collect()
    }

    fn reconnect(&mut self) {
        self.client = None;
    }
}

/// The directory and the file filter of an audit path pattern.
fn split_pattern(pattern: &str) -> Option<(&str, &str)> {
    let at = pattern.rfind(['\\', '/'])?;
    let (directory, file) = pattern.split_at(at + 1);
    (!file.is_empty()).then_some((directory, file))
}

/// The files of a folder, without its subfolders (SQL Server 2017 and later).
const LIST_FILES: &str = "SELECT \
    CAST(CAST(full_filesystem_path AS nvarchar(520)) AS varbinary(1040)) AS path, \
    CAST(size_in_bytes AS bigint) AS size, \
    CAST(CONVERT(nvarchar(33), creation_time, 126) AS varbinary(66)) AS created, \
    CAST(CONVERT(nvarchar(33), last_write_time, 126) AS varbinary(66)) AS written \
    FROM sys.dm_os_enumerate_filesystem(@P1, @P2) WHERE is_directory = 0 AND level = 0";
/// The same without what may tell a change, should the view lack a column.
const LIST_NAMES: &str = "SELECT \
    CAST(CAST(full_filesystem_path AS nvarchar(520)) AS varbinary(1040)) AS path \
    FROM sys.dm_os_enumerate_filesystem(@P1, @P2) WHERE is_directory = 0 AND level = 0";
/// SQL Server errors that say the listing will never work here: no permission,
/// or no such view.
const UNLISTABLE: &[i32] = &[208, 229, 297, 300, 371, 2812];
/// The file each audit of this instance is writing.
const CURRENT_FILES: &str = "SELECT \
    CAST(CAST(audit_file_path AS nvarchar(520)) AS varbinary(1040)) AS path \
    FROM sys.dm_server_audit_status WHERE audit_file_path IS NOT NULL";
const SERVER_NAMES: &str = "SELECT \
    CAST(CAST(SERVERPROPERTY(N'ServerName') AS nvarchar(256)) AS varbinary(512)) AS name, \
    CAST(CAST(@@SERVERNAME AS nvarchar(256)) AS varbinary(512)) AS local_name";
const FILE_SERVER: &str = "SELECT TOP (1) \
    CAST(CAST(server_instance_name AS nvarchar(256)) AS varbinary(512)) AS name \
    FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)";

/// What a listing row says of its file; `None` when it says nothing.
fn facts_of(row: &Row) -> Option<Facts> {
    Some(Facts {
        size: row.try_get("size").ok().flatten()?,
        created: wide_text(row, "created").ok().flatten()?,
        written: wide_text(row, "written").ok().flatten()?,
    })
}

impl SqlServerSource {
    /// What the reads cover.
    fn path(&self) -> String {
        self.target
            .clone()
            .unwrap_or_else(|| self.cfg.audit_path.clone())
    }

    /// The text column `path` of every row of `sql`.
    async fn paths(&mut self, sql: &str, binds: Binds) -> Result<Vec<String>, ReadError> {
        let rows = self.rows_of(sql.to_string(), binds).await?;
        rows.iter()
            .filter_map(|row| {
                wide_text(row, "path")
                    .map_err(ReadError::Decode)
                    .transpose()
            })
            .collect()
    }
}

impl Folder for SqlServerSource {
    async fn list(&mut self) -> Result<Option<Listing>, ReadError> {
        self.ready().await?;
        let pattern = self.cfg.audit_path.clone();
        let Some((directory, filter)) = split_pattern(&pattern) else {
            return Ok(None);
        };
        let binds = || {
            let mut binds = Binds::default();
            binds.add(Bind::Text(directory.to_string()));
            binds.add(Bind::Text(filter.to_string()));
            binds
        };
        // The files first: one that starts later is seen at the next poll.
        let mut rows = self.rows_of(LIST_FILES.to_string(), binds()).await;
        if let Err(ReadError::Retry(message)) = &rows {
            // An unknown column.
            if parse_error_code(message) == Some(207) {
                rows = self.rows_of(LIST_NAMES.to_string(), binds()).await;
            }
        }
        let rows = match rows {
            Ok(rows) => rows,
            Err(ReadError::Retry(message))
                if parse_error_code(&message).is_some_and(|c| UNLISTABLE.contains(&c)) =>
            {
                if !self.listing_logged {
                    self.listing_logged = true;
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %self.redact(&message),
                        "cannot list the audit files (SQL Server 2017 and VIEW SERVER STATE \
                         are needed)"
                    );
                }
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let mut files = Vec::with_capacity(rows.len());
        for row in &rows {
            if let Some(path) = wide_text(row, "path").map_err(ReadError::Decode)? {
                files.push(Listed {
                    path,
                    facts: facts_of(row),
                });
            }
        }
        let (current, problem) = match self.paths(CURRENT_FILES, Binds::default()).await {
            Ok(current) => (Some(current), None),
            Err(error) => (
                None,
                Some(format!(
                    "cannot ask which audit files are being written: {}",
                    error.message()
                )),
            ),
        };
        Ok(Some(Listing {
            files,
            current,
            problem,
        }))
    }

    async fn server_names(&mut self) -> Result<Vec<String>, ReadError> {
        if self.names.is_empty() {
            let rows = self
                .rows_of(SERVER_NAMES.to_string(), Binds::default())
                .await?;
            for row in &rows {
                for column in ["name", "local_name"] {
                    self.names
                        .extend(wide_text(row, column).map_err(ReadError::Decode)?);
                }
            }
        }
        Ok(self.names.clone())
    }

    async fn instance_of(&mut self, file: &str) -> Result<Option<String>, ReadError> {
        self.ready().await?;
        let mut binds = Binds::default();
        binds.add(Bind::Text(file.to_string()));
        let rows = self.rows_of(FILE_SERVER.to_string(), binds).await?;
        rows.first()
            .map(|row| {
                wide_text(row, "name")
                    .map(Option::unwrap_or_default)
                    .map_err(ReadError::Decode)
            })
            .transpose()
    }

    fn target(&mut self, file: Option<&str>) {
        self.target = file.map(str::to_string);
    }

    fn now_ms(&self) -> i64 {
        crate::logs::now_unix_ms()
    }
}

impl SqlServerSource {
    /// Reports a failed read and waits before the next one.
    async fn failed(&mut self, msg: &str) -> Turn {
        self.record_error(msg);
        let no_files = is_pattern_no_files_error(msg);
        if no_files && !self.pattern_hint_logged {
            self.pattern_hint_logged = true;
            let audits = match self.client.as_mut() {
                Some(client) => query_server_audits(client).await.ok(),
                None => None,
            };
            let os = self.host_os().await;
            let error = self.redact(&format_audit_path_failure(
                &self.cfg.audit_path,
                msg,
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
                error = %self.redact(msg),
                retry_in_secs = self.backoff.as_secs(),
                "sql server audit path still matches no files; will retry"
            );
        } else {
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                error = %self.redact(msg),
                retry_in_secs = self.backoff.as_secs(),
                "sql server audit read failed; will retry"
            );
        }
        self.client = None;
        self.columns = None;
        let wait = self.backoff;
        self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
        if no_files {
            Turn::Gone(wait)
        } else {
            Turn::Wait(wait)
        }
    }

    /// One poll that never sleeps: the caller decides when the next one is.
    async fn take_turn(&mut self) -> Result<Turn, SourceError> {
        self.report_damaged();
        if self.unsaved && !self.save_position() {
            return Ok(Turn::Wait(self.backoff));
        }
        if let Some(staged) = &self.pending {
            // A batch not yet committed goes out again as it was: reading the
            // files again could give its numbers to other rows.
            return Ok(Turn::Events(staged.events.clone()));
        }
        if self.gate_first_poll {
            let waited = self
                .gate_since
                .get_or_insert_with(tokio::time::Instant::now)
                .elapsed()
                >= self.rules_wait;
            let Some(source) = self.exclusions.first_known(waited) else {
                if waited && !self.gate_warned {
                    self.gate_warned = true;
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        "no exclusion rules fetched or persisted; the SQL poll waits for the first fetch"
                    );
                }
                return Ok(Turn::Wait(RULES_CHECK));
            };
            self.rules_known(source);
        }
        let poll = match self.fetch().await {
            Ok(poll) => poll,
            Err(msg) => return Ok(self.failed(&msg).await),
        };
        self.record_poll();
        self.record_lost(&poll.warnings);
        self.record_ignored(&poll.ignored);
        self.pattern_hint_logged = false;
        self.polls += 1;
        let recovery_completed = self.cursor.recovering && !poll.next.recovering;
        let Poll {
            next,
            events,
            full,
            rows,
            error,
            empty,
            ..
        } = poll;
        if events.is_empty() {
            // Nothing new: remember what is known to be read.
            if next != self.cursor {
                if let Err(error) = next.save(&self.cfg.state_path) {
                    return Ok(self.failed(&error.to_string()).await);
                }
                self.cursor = next;
            }
            if recovery_completed {
                tracing::info!(
                    instance_id = %self.cfg.instance_id,
                    cursor = %self.cursor.describe(),
                    "recovery pass complete: every surviving audit file was drained and new rows \
                     are normal events"
                );
            }
            if let Some(error) = error {
                // The other files had nothing: wait before retrying.
                let turn = self.failed(&error).await;
                // An emptied folder may be that of an audit that moved away.
                return Ok(match turn {
                    Turn::Wait(wait) if empty => Turn::Gone(wait),
                    other => other,
                });
            }
            self.backoff = BACKOFF_INITIAL;
            if self.last_idle_log.elapsed() >= IDLE_LOG_INTERVAL {
                self.last_idle_log = Instant::now();
                tracing::info!(
                    instance_id = %self.cfg.instance_id,
                    "sql poll idle: last cursor={}, polls={}",
                    self.cursor.describe(),
                    self.polls
                );
            }
            return Ok(if full { Turn::Again } else { Turn::Idle });
        }
        self.backoff = BACKOFF_INITIAL;
        if let Some(error) = error {
            self.record_error(&error);
            tracing::warn!(
                instance_id = %self.cfg.instance_id,
                error = %self.redact(&error),
                "one audit file could not be read; the others were"
            );
        }
        self.last_idle_log = Instant::now();
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            query_ms = u64::try_from(self.last_query.as_millis()).unwrap_or(u64::MAX),
            "sql poll: read={} emitted={} cursor={}",
            rows,
            events.len(),
            next.describe()
        );
        let staged = Staged { next, events };
        // Without it on disk the batch does not leave: it is read again.
        if let Err(error) = staged.stage(&self.cfg.state_path, &self.cursor) {
            return Ok(self.failed(&error.to_string()).await);
        }
        let events = staged.events.clone();
        self.pending = Some(staged);
        Ok(Turn::Events(events))
    }

    fn rules_known(&mut self, source: RuleSource) {
        self.gate_first_poll = false;
        tracing::info!(
            instance_id = %self.cfg.instance_id,
            rule_source = %source,
            rules = self.exclusions.get().len(),
            "first SQL poll starts with these exclusion rules"
        );
    }
}

/// An operator asks to read every audit file again by creating
/// `<cursor file>.reread`. The sequence goes on, so every row becomes a new
/// event: what was stored before is stored again.
fn reread_if_asked(state_path: &std::path::Path, cursor: &mut Cursor) -> Result<(), SourceError> {
    let mut marker = state_path.as_os_str().to_owned();
    marker.push(".reread");
    let marker = PathBuf::from(marker);
    if !marker.exists() {
        return Ok(());
    }
    *cursor = Cursor {
        sequence: cursor.sequence,
        // A renamed server still owns the files it wrote before.
        server_names: std::mem::take(&mut cursor.server_names),
        ..Cursor::default()
    };
    cursor.save(state_path)?;
    // Its numbers are already marked as used in the cursor.
    discard(state_path)?;
    std::fs::remove_file(&marker)
        .map_err(|e| SourceError::Read(format!("removing {}: {e}", marker.display())))?;
    tracing::warn!("reading every audit file again, as asked; rows already sent are sent again");
    Ok(())
}

/// An operator asks for a safe recovery pass by creating `<cursor file>.recover`.
/// The position resets like `.reread`, but the recovery flag is persisted until
/// every existing file is drained, and events emitted meanwhile are marked
/// recovered. Re-read rows get new sequence numbers like `.reread`; the control
/// plane deduplicates them by their source position.
fn recover_if_asked(
    state_path: &std::path::Path,
    cursor: &mut Cursor,
) -> Result<bool, SourceError> {
    let mut marker = state_path.as_os_str().to_owned();
    marker.push(".recover");
    let marker = PathBuf::from(marker);
    if !marker.exists() {
        return Ok(false);
    }
    *cursor = Cursor {
        sequence: cursor.sequence,
        // A renamed server still owns the files it wrote before.
        server_names: std::mem::take(&mut cursor.server_names),
        recovering: true,
        ..Cursor::default()
    };
    cursor.save(state_path)?;
    // Its numbers are already marked as used in the cursor.
    discard(state_path)?;
    std::fs::remove_file(&marker)
        .map_err(|e| SourceError::Read(format!("removing {}: {e}", marker.display())))?;
    tracing::warn!(
        "recovery pass started: re-reading the existing audit files for recovery; \
         rows already stored will not be duplicated"
    );
    Ok(true)
}

/// Timeouts and dropped connections: retrying with a full scan would not help.
fn is_transport_error(message: &str) -> bool {
    message.contains("timed out")
        || message.contains("no connection")
        || message.contains("os error")
}

impl PathReader for SqlServerSource {
    async fn turn(&mut self) -> Result<Turn, SourceError> {
        // A dropped turn may have left the connection in the middle of an answer.
        if std::mem::replace(&mut self.busy, true) {
            self.client = None;
            self.columns = None;
        }
        let turn = self.take_turn().await;
        self.busy = false;
        turn
    }

    fn committed(&mut self) -> Result<(), SourceError> {
        Source::commit(self)
    }

    fn use_exclusions(&mut self, exclusions: SharedExclusions) {
        SqlServerSource::use_exclusions(self, exclusions);
    }

    fn use_categories(&mut self, categories: SharedCategories) {
        SqlServerSource::use_categories(self, categories);
    }

    fn use_health(&mut self, health: SharedPollHealth) {
        SqlServerSource::use_health(self, health);
    }
}

impl Source for SqlServerSource {
    async fn next_batch(&mut self) -> Result<Option<Vec<AuditEvent>>, SourceError> {
        if self.pending.is_none() {
            self.await_first_rules().await;
        }
        loop {
            match self.turn().await? {
                Turn::Events(events) => return Ok(Some(events)),
                Turn::Again => {}
                // Caught up: waiting avoids re-reading our own audited queries.
                Turn::Idle => tokio::time::sleep(self.cfg.poll_interval).await,
                Turn::Wait(wait) | Turn::Gone(wait) => tokio::time::sleep(wait).await,
            }
        }
    }

    fn commit(&mut self) -> Result<(), SourceError> {
        // A failed save stops this path, not the collector: it is retried.
        self.save_position();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::{AuditEvent, ReadingMode};
    use crate::sqlserver_cursor::pending_path;
    use crate::sqlserver_map::{category_selected, classify};
    use crate::sqlserver_paging::{settle, Page};
    use chrono::NaiveDate;

    /// The SQL of a poll from the cursor's position, or of a first read.
    fn poll_sql(
        categories: &[Category],
        has_cursor: bool,
        incremental: bool,
        rules: &[ExclusionRule],
        columns: &AuditColumns,
    ) -> String {
        let cursor = Cursor {
            resume: has_cursor.then(|| Block {
                file: "f_1.sqlaudit".into(),
                offset: 4096,
            }),
            ..Cursor::default()
        };
        let page = PageQuery {
            cursor: &cursor,
            incremental,
            categories,
            rules,
            skip: 0,
            take: 1000,
            only: None,
        };
        page_sql(&page, "p", columns).0
    }

    fn build_batch(
        cursor: &Cursor,
        rows: &[AuditRow],
        instance_id: &str,
        categories: &[Category],
    ) -> (Cursor, Vec<AuditEvent>) {
        let page = Page {
            rows: rows.to_vec(),
            newest: Vec::new(),
            full: true,
        };
        settle(cursor, &page, instance_id, categories)
    }

    #[test]
    fn a_poll_reads_whole_position_order_after_the_resume_block() {
        let columns = AuditColumns::default();
        let inc = poll_sql(&[], true, true, &[], &columns);
        assert!(
            inc.contains("sys.fn_get_audit_file(@P1, @P2, @P3) AS f"),
            "{inc}"
        );
        assert!(inc.contains("f.audit_file_offset > @P3"), "{inc}");
        assert!(
            inc.ends_with("OFFSET @P5 ROWS FETCH NEXT @P6 ROWS ONLY"),
            "{inc}"
        );
        assert!(inc.contains("ORDER BY ISNULL(TRY_CONVERT(bigint"), "{inc}");
        assert!(
            !inc.contains("ORDER BY f.event_time") && !inc.contains("TOP"),
            "{inc}"
        );
        // Without the file, the same rows are kept by the condition alone.
        let full = poll_sql(&[], true, false, &[], &columns);
        assert!(full.contains("(@P1, DEFAULT, DEFAULT)"), "{full}");
        assert!(full.contains("f.audit_file_offset > @P3"), "{full}");
        let first = poll_sql(&[Category::Login], false, false, &[], &columns);
        assert!(first.contains("(@P1, DEFAULT, DEFAULT)"), "{first}");
        assert!(first.contains("WHERE (action_id IN"), "{first}");
        // The newest blocks are looked for after the same block, unfiltered.
        let cursor = Cursor {
            resume: Some(Block {
                file: "f_1.sqlaudit".into(),
                offset: 4096,
            }),
            floor: Some(Position {
                event_time: Default::default(),
                file_name: "f_1.sqlaudit".into(),
                offset: 1,
                row_seq: 1,
            }),
            ..Cursor::default()
        };
        let (newest, binds) = blocks_sql(&cursor, true, "p");
        assert!(newest.contains("SELECT TOP (2)"), "{newest}");
        assert!(
            newest.contains("GROUP BY f.file_name, f.audit_file_offset"),
            "{newest}"
        );
        assert!(!newest.contains("event_time >"), "{newest}");
        assert_eq!(binds.0.len(), 3);
    }

    #[test]
    fn an_older_cursor_keeps_its_position_as_a_floor() {
        let cursor = Cursor {
            floor: Some(Position {
                event_time: Default::default(),
                file_name: "f_1.sqlaudit".into(),
                offset: 9,
                row_seq: 2,
            }),
            ..Cursor::default()
        };
        let mut binds = Binds::default();
        let (from, conditions) = source_sql(&cursor, true, "p", true, &mut binds);
        assert!(from.contains("(@P1, DEFAULT, DEFAULT)"), "{from}");
        assert!(
            where_sql(&conditions).contains("event_time > @P2"),
            "{conditions:?}"
        );
        assert!(
            where_sql(&conditions).contains("sequence_number > @P5"),
            "{conditions:?}"
        );
    }

    #[test]
    fn exclusions_are_anded_after_the_categories_with_their_own_parameters() {
        let columns = AuditColumns::default();
        let sql = poll_sql(&[Category::Login], true, true, &[], &columns);
        let (where_part, _) = sql.split_once(" ORDER BY").unwrap();
        // The agent's own connection is always excluded.
        assert!(where_part.contains("@P4"), "{sql}");
        assert!(where_part.find("action_id IN").unwrap() < where_part.find("@P4").unwrap());
        assert!(
            sql.ends_with("OFFSET @P5 ROWS FETCH NEXT @P6 ROWS ONLY"),
            "{sql}"
        );
    }

    #[tokio::test]
    async fn a_position_that_cannot_be_saved_stops_its_path_and_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = source(dir.path(), CONN).unwrap();
        // The folder of the cursor file is not there: every write fails.
        let folder = dir.path().join("state");
        s.cfg.state_path = folder.join("s.cursor");
        let next = Cursor {
            sequence: 3,
            ..Cursor::default()
        };
        s.pending = Some(Staged {
            next: next.clone(),
            events: vec![AuditEvent::default()],
        });
        s.commit().expect("the collector goes on");
        let turn = s.turn().await.unwrap();
        assert!(matches!(turn, Turn::Wait(_)), "{turn:?}");
        std::fs::create_dir(&folder).unwrap();
        // Saved at the next turn, without sending the batch again.
        assert!(s.save_position());
        assert!(s.pending.is_none());
        assert_eq!(Cursor::load(&s.cfg.state_path).unwrap(), next);
    }

    #[cfg(windows)]
    #[test]
    fn a_second_agent_cannot_use_the_same_state_folder() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("s.cursor");
        let first = crate::audit_paths::lock_state(&state).unwrap();
        assert!(crate::audit_paths::lock_state(&state).is_err());
        drop(first);
        crate::audit_paths::lock_state(&state).unwrap();
    }

    #[test]
    fn a_pattern_is_listed_by_its_folder_and_file_filter() {
        assert_eq!(
            split_pattern("D:\\Audit\\*.sqlaudit"),
            Some(("D:\\Audit\\", "*.sqlaudit"))
        );
        assert_eq!(
            split_pattern("/var/opt/mssql/audit/a*.sqlaudit"),
            Some(("/var/opt/mssql/audit/", "a*.sqlaudit"))
        );
        assert_eq!(split_pattern("*.sqlaudit"), None);
        assert_eq!(split_pattern("D:\\Audit\\"), None);
    }

    #[tokio::test]
    async fn a_batch_out_when_the_process_stopped_goes_out_again_unread() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("s.cursor");
        let committed = Cursor {
            sequence: 5,
            ..Cursor::default()
        };
        committed.save(&state).unwrap();
        let staged = Staged {
            next: Cursor {
                sequence: 6,
                server_names: vec!["SRV".into()],
                ..Cursor::default()
            },
            events: vec![AuditEvent {
                id: "i-6".into(),
                sequence_no: 6,
                ..Default::default()
            }],
        };
        staged.stage(&state, &committed).unwrap();
        // The numbers are used from here on, whatever happens to the batch.
        assert_eq!(Cursor::load(&state).unwrap().sequence, 6);

        // Twice: nothing is committed yet. No SQL Server is reachable.
        for _ in 0..2 {
            let mut s = source(dir.path(), CONN).unwrap();
            let next = tokio::time::timeout(Duration::from_secs(5), s.next_batch());
            assert_eq!(next.await.unwrap().unwrap(), Some(staged.events.clone()));
        }
        let mut s = source(dir.path(), CONN).unwrap();
        s.commit().unwrap();
        assert_eq!(Cursor::load(&state).unwrap(), staged.next);
        assert!(!pending_path(&state).exists());
        assert!(source(dir.path(), CONN).unwrap().pending.is_none());

        // A damaged batch file is reported and kept aside; its numbers stay used.
        staged.stage(&state, &committed).unwrap();
        std::fs::write(pending_path(&state), b"torn").unwrap();
        let s = source(dir.path(), CONN).unwrap();
        assert!(s.pending.is_none() && s.cursor.sequence == 6);
        let aside = s.damaged.clone().expect("reported");
        assert_eq!(std::fs::read(aside).unwrap(), b"torn");
        assert!(!pending_path(&state).exists());
        // One older than what was saved since is not sent again.
        staged.stage(&state, &committed).unwrap();
        let later = Cursor {
            sequence: 9,
            ..Cursor::default()
        };
        later.save(&state).unwrap();
        assert!(source(dir.path(), CONN).unwrap().pending.is_none());
    }

    #[test]
    fn asking_to_read_again_starts_over_once_and_keeps_the_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        let mut cursor = Cursor {
            resume: Some(Block {
                file: "f_1.sqlaudit".into(),
                offset: 1,
            }),
            sequence: 41,
            ..Cursor::default()
        };
        cursor.save(&path).unwrap();
        std::fs::write(dir.path().join("c.cursor.reread"), "").unwrap();
        reread_if_asked(&path, &mut cursor).unwrap();
        let fresh = Cursor {
            sequence: 41,
            ..Cursor::default()
        };
        assert_eq!(cursor, fresh);
        assert_eq!(Cursor::load(&path).unwrap(), fresh);
        assert!(!dir.path().join("c.cursor.reread").exists());
    }

    #[test]
    fn recover_marker_resets_position_keeps_sequence_and_removes_the_marker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.cursor");
        let cursor = Cursor {
            last: Some(Position {
                event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                    .unwrap()
                    .and_hms_opt(1, 2, 3)
                    .unwrap(),
                file_name: "f_1.sqlaudit".into(),
                offset: 4096,
                row_seq: 1,
            }),
            resume: Some(Block {
                file: "f_1.sqlaudit".into(),
                offset: 1,
            }),
            done: vec![7],
            floor: Some(Position {
                event_time: Default::default(),
                file_name: "f_1.sqlaudit".into(),
                offset: 1,
                row_seq: 1,
            }),
            files: Some(std::collections::BTreeMap::from([(
                "f_1.sqlaudit".to_string(),
                Default::default(),
            )])),
            sequence: 41,
            server_names: vec!["SRV".into()],
            recovering: false,
        };
        cursor.save(&path).unwrap();
        Staged {
            next: cursor.clone(),
            events: vec![AuditEvent {
                id: "i-41".into(),
                sequence_no: 41,
                ..Default::default()
            }],
        }
        .stage(&path, &cursor)
        .unwrap();
        std::fs::write(dir.path().join("s.cursor.recover"), "").unwrap();

        let source = source(dir.path(), CONN).unwrap();
        let fresh = Cursor {
            sequence: 41,
            server_names: vec!["SRV".into()],
            recovering: true,
            ..Cursor::default()
        };
        assert_eq!(source.cursor, fresh);
        assert_eq!(Cursor::load(&path).unwrap(), fresh);
        assert!(!dir.path().join("s.cursor.recover").exists());
        assert!(!pending_path(&path).exists());
        assert!(source.pending.is_none());
    }

    #[test]
    fn reread_stays_destructive_and_emits_normal_events() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.cursor");
        let mut cursor = Cursor {
            last: Some(Position {
                event_time: NaiveDate::from_ymd_opt(2024, 3, 1)
                    .unwrap()
                    .and_hms_opt(1, 2, 3)
                    .unwrap(),
                file_name: "f_1.sqlaudit".into(),
                offset: 4096,
                row_seq: 1,
            }),
            sequence: 41,
            recovering: true,
            ..Cursor::default()
        };
        cursor.save(&path).unwrap();
        std::fs::write(dir.path().join("c.cursor.reread"), "").unwrap();
        reread_if_asked(&path, &mut cursor).unwrap();
        let fresh = Cursor {
            sequence: 41,
            ..Cursor::default()
        };
        assert_eq!(cursor, fresh);
        assert!(!Cursor::load(&path).unwrap().recovering);
        let (_, events) = build_batch(&cursor, &[row("SL", 1)], "i", &[]);
        assert_eq!(events.len(), 1);
        assert!(!events[0].recovered);
    }

    #[test]
    fn events_emitted_during_recovery_are_marked_and_after_clearing_are_not() {
        let rows = [row("SL", 1), row("CR", 2)];
        let recovering = Cursor {
            sequence: 10,
            recovering: true,
            ..Cursor::default()
        };
        let page = Page {
            rows: rows.to_vec(),
            newest: Vec::new(),
            full: true,
        };
        let (next, events) = settle(&recovering, &page, "i", &[]);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.recovered));
        assert_eq!(events[0].sequence_no, 11);
        assert!(next.recovering);

        let normal = Cursor {
            sequence: 10,
            ..Cursor::default()
        };
        let (next, events) = settle(&normal, &page, "i", &[]);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| !e.recovered));
        assert!(!next.recovering);
    }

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
    fn every_text_column_has_a_bounded_type_that_holds_a_whole_record() {
        let sql = poll_sql(&[], false, false, &[], &all_extras());
        // One record holds 4,000 units: 8,000 bytes. `max` types are costly.
        assert!(!sql.contains("(max)"), "{sql}");
        assert!(
            sql.contains("CAST(CAST(statement AS nvarchar(4000)) AS varbinary(8000)) AS statement"),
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
        assert!(sql.ends_with("ROWS ONLY"));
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
                "CAST(CAST(connection_id AS nvarchar(36)) AS varbinary(72)) AS connection_id"
            ),
            "{sql}"
        );
        assert!(sql.ends_with("ROWS ONLY"));
        let older = poll_sql(&[], false, false, &[], &AuditColumns::default());
        assert!(!older.contains("sequence_group_id") && !older.contains("connection_id"));
    }

    #[test]
    fn column_names_are_matched_case_insensitively() {
        let cols = AuditColumns::from_names(["Host_Name"]);
        assert!(poll_sql(&[], false, false, &[], &cols).contains("AS host_name"));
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
        assert!(!sql.contains("action_id IN"), "{sql}");
        assert!(sql.ends_with("ROWS ONLY"));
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

    #[test]
    fn reading_mode_tracks_poll_kind_fallback_and_resets_after_a_clean_poll() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = source(dir.path(), CONN).unwrap();
        let health = SharedPollHealth::default();
        s.use_health(health.clone());
        let at = NaiveDate::from_ymd_opt(2024, 3, 1)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        health.register(&s.cfg.audit_path, at);
        let mode = |health: &SharedPollHealth| {
            let built = crate::audit_health::build_health(
                &health.snapshot(),
                &Ok(crate::audit_health::SqlHealth::default()),
                at,
            );
            built[0].reading_mode
        };
        assert_eq!(mode(&health), ReadingMode::Unspecified as i32);
        s.publish_reading_mode(&Ok(Poll {
            whole_pattern: true,
            ..Poll::default()
        }));
        assert_eq!(mode(&health), ReadingMode::WholePattern as i32);
        s.publish_reading_mode(&Ok(Poll::default()));
        assert_eq!(mode(&health), ReadingMode::PerFile as i32);
        let cursor = full_cursor();
        assert!(s.falls_back(
            &cursor,
            &ReadError::Retry("error 33225: the initial offset is not valid".into())
        ));
        assert!(s.full_scan_fallback);
        s.publish_reading_mode(&Ok(Poll::default()));
        assert!(
            !s.full_scan_fallback,
            "fallback must clear after publishing"
        );
        assert_eq!(mode(&health), ReadingMode::FullScanFallback as i32);
        s.publish_reading_mode(&Ok(Poll::default()));
        assert_eq!(mode(&health), ReadingMode::PerFile as i32);
        // A failed poll does not invent a reading mode.
        s.publish_reading_mode(&Err("temporary failure".into()));
        assert_eq!(mode(&health), ReadingMode::PerFile as i32);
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
        s.pending = Some(Staged {
            next: Cursor {
                sequence: 5,
                ..Cursor::default()
            },
            events: Vec::new(),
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
    fn committing_events_counts_delivered_rows_per_audit_file_in_health() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = source(dir.path(), CONN).unwrap();
        let health = SharedPollHealth::default();
        s.use_health(health.clone());
        let event = AuditEvent {
            raw: r#"{"file_name":"C:\\a\\x.sqlaudit"}"#.into(),
            ..Default::default()
        };
        s.pending = Some(Staged {
            next: Cursor {
                sequence: 2,
                ..Cursor::default()
            },
            events: vec![event.clone(), event],
        });
        s.commit().unwrap();
        let built = crate::audit_health::build_health(
            &health.snapshot(),
            &Ok(crate::audit_health::SqlHealth::default()),
            NaiveDate::from_ymd_opt(2024, 3, 1)
                .unwrap()
                .and_hms_opt(10, 0, 0)
                .unwrap(),
        );
        assert_eq!(built.len(), 1);
        assert_eq!(
            built[0]
                .file_progress
                .iter()
                .map(|p| (p.file_name.as_str(), p.rows_delivered))
                .collect::<Vec<_>>(),
            [("C:\\a\\x.sqlaudit", 2)]
        );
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

    fn combined_rule(conditions: &[(&str, &str)]) -> ExclusionRule {
        ExclusionRule {
            id: "r".into(),
            field: String::new(),
            pattern: String::new(),
            conditions: conditions
                .iter()
                .map(|(field, pattern)| crate::pb::ExclusionCondition {
                    field: (*field).into(),
                    pattern: (*pattern).into(),
                })
                .collect(),
        }
    }

    /// A cursor with everything a file's read can bind.
    fn full_cursor() -> Cursor {
        Cursor {
            resume: Some(Block {
                file: "f_1.sqlaudit".into(),
                offset: 4096,
            }),
            floor: Some(Position {
                event_time: Default::default(),
                file_name: "f_1.sqlaudit".into(),
                offset: 4096,
                row_seq: 1,
            }),
            ..Cursor::default()
        }
    }

    fn page_of(
        rules: &[ExclusionRule],
        incremental: bool,
        only: Option<&str>,
        columns: &AuditColumns,
    ) -> (String, Binds) {
        let cursor = full_cursor();
        let page = PageQuery {
            cursor: &cursor,
            incremental,
            categories: &[],
            rules,
            skip: 3,
            take: 1,
            only,
        };
        page_sql(&page, "D:\\Audit\\f_1.sqlaudit", columns)
    }

    #[test]
    fn every_row_query_applies_combined_rules_and_no_position_query_does() {
        let rules = [combined_rule(&[
            ("principal", "svc"),
            ("database", "sales"),
        ])];
        // Pages, the pattern fallback and one column of one row.
        for (incremental, only) in [(true, None), (false, None), (true, Some("statement"))] {
            let (sql, binds) = page_of(&rules, incremental, only, &all_extras());
            assert!(sql.contains("server_principal_name") && sql.contains("database_name"));
            for value in ["svc", "sales"] {
                assert!(binds.0.contains(&Bind::Text(value.into())), "{sql}");
                assert!(!sql.contains(value), "{sql}");
            }
        }
        for incremental in [true, false] {
            let (sql, binds) = blocks_sql(&full_cursor(), incremental, "p");
            assert!(!sql.contains("server_principal_name"), "{sql}");
            assert!(!binds.0.contains(&Bind::Text("svc".into())));
        }
        for sql in [
            newest_sql(FILES_ALL),
            NEWEST_FILE.into(),
            FILE_SERVER.into(),
        ] {
            assert!(!sql.contains("WHERE"), "{sql}");
        }
    }

    #[test]
    fn a_rule_on_a_column_the_server_lacks_delivers_its_events() {
        let rules = [combined_rule(&[("principal", "svc"), ("host_name", "ws1")])];
        let (sql, binds) = page_of(&rules, true, None, &AuditColumns::default());
        assert!(!sql.contains("host_name"), "{sql}");
        assert!(!binds.0.contains(&Bind::Text("svc".into())), "{sql}");
        let (sql, binds) = page_of(&rules, true, None, &all_extras());
        assert!(sql.contains("ISNULL(host_name"), "{sql}");
        assert!(binds.0.contains(&Bind::Text("svc".into())), "{sql}");
    }

    #[test]
    fn a_file_read_with_the_most_conditions_fits_in_one_query() {
        let single = combined_rule(&[("principal", "u*")]);
        let largest = vec![("database", "d"); crate::exclusions::MAX_PARAMS];
        for rules in [
            vec![single; crate::exclusions::MAX_PARAMS],
            vec![combined_rule(&largest)],
        ] {
            let (sql, binds) = page_of(&rules, true, None, &all_extras());
            // Path, resume (2), floor (4), self-exclusion, conditions, skip and take.
            assert_eq!(binds.0.len(), 1 + 2 + 4 + 1 + 2000 + 2);
            assert!(sql.contains(&format!("@P{} ROWS ONLY", binds.0.len())));
            // sp_executesql takes the text and the declarations as two more.
            assert!(binds.0.len() + 2 <= 2100);
        }
    }

    #[tokio::test]
    async fn rules_changed_after_a_crash_leave_the_pending_batch_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let events = vec![AuditEvent {
            sequence_no: 1,
            principal: "svc".into(),
            database_name: Some("sales".into()),
            ..AuditEvent::default()
        }];
        // The position moved, so the batch is not yet committed.
        let staged = Staged {
            next: Cursor {
                sequence: 1,
                resume: full_cursor().resume,
                ..Cursor::default()
            },
            events: events.clone(),
        };
        staged
            .stage(&dir.path().join("s.cursor"), &Cursor::default())
            .unwrap();
        let shared = SharedExclusions::default();
        shared.set(vec![combined_rule(&[
            ("principal", "svc"),
            ("database", "sales"),
        ])]);
        let mut src = source(dir.path(), CONN).unwrap().with_exclusions(shared);
        assert!(src.pending.is_some(), "the batch was not recovered");
        // A turn never sleeps: without the batch this fails instead of retrying.
        let turn = PathReader::turn(&mut src).await.unwrap();
        assert!(
            matches!(&turn, Turn::Events(sent) if *sent == events),
            "another batch went out"
        );
        assert!(src.client.is_none(), "the files were read again");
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
