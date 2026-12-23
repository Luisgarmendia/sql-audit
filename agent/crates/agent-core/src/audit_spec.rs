//! Audit specification state: the audit configuration SQL Server actually has.
//!
//! The heartbeat carries it so controld can detect drift. The agent only reports facts
//! (server specification groups, `SqlAuditPlatform*` database specifications); it never
//! decides what is wrong. Collection is throttled ([`AuditSpecProvider::throttled`]) and
//! cached: catalog reads run every few heartbeats, the cached value rides the others.

use crate::audit_health::parse_error_code;
use crate::pb::{AuditSpecState, DatabaseAuditSpec, DatabaseAuditSpecDetail, ServerAuditSpec};
use crate::sqlserver::{run_query, text};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tiberius::{Client, Query};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

/// Heartbeats between catalog reads (30 s heartbeats: about 5 minutes).
pub const SPEC_EVERY_HEARTBEATS: u32 = 10;
/// Most databases read in one collection; the rest are left out of the report.
pub const MAX_DATABASES: usize = 200;
/// Name prefix of the specifications the platform creates.
pub const PLATFORM_SPEC_PREFIX: &str = "SqlAuditPlatform";
/// Longest error text sent to controld.
const MAX_ERROR_CHARS: usize = 512;
/// SQL Server errors meaning "this login may not read the catalog": 229 permission
/// denied, 262 denied in database, 297 and 300 missing server/database permission,
/// 916 database not accessible for the user.
const PERMISSION_CODES: [i32; 5] = [229, 262, 297, 300, 916];

const SERVER_SPECS_SQL: &str = "SELECT CAST(s.name AS nvarchar(128)) AS spec_name, \
    CAST(s.is_state_enabled AS int) AS enabled, \
    CAST(d.audit_action_name AS nvarchar(128)) AS action_name \
    FROM sys.server_audit_specifications s \
    LEFT JOIN sys.server_audit_specification_details d \
    ON d.server_specification_id = s.server_specification_id \
    ORDER BY s.name, d.audit_action_name";
const DATABASES_SQL: &str = "SELECT TOP (201) CAST(name AS nvarchar(128)) AS name \
    FROM sys.databases WHERE state = 0 AND database_id <> 2 AND HAS_DBACCESS(name) = 1 \
    ORDER BY database_id";

/// One flat row of a specification catalog joined with its details. A specification
/// without details has `action: None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpecRow {
    pub name: String,
    pub enabled: bool,
    pub action: Option<String>,
    /// `class` of a database specification detail (0 database, 1 object, 3 schema).
    pub class: Option<i32>,
    pub schema: Option<String>,
    pub object: Option<String>,
}

fn truncate(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

fn class_name(class: Option<i32>) -> &'static str {
    match class {
        Some(1) => "OBJECT",
        Some(3) => "SCHEMA",
        _ => "DATABASE",
    }
}

/// Server specifications with their action groups, the platform ones first (so a cap
/// downstream never cuts them while foreign ones are kept), then in catalog order.
pub fn build_server_specs(rows: &[SpecRow]) -> Vec<ServerAuditSpec> {
    let mut specs: Vec<ServerAuditSpec> = Vec::new();
    for row in rows {
        if specs.last().map(|s| s.name.as_str()) != Some(row.name.as_str()) {
            specs.push(ServerAuditSpec {
                name: row.name.clone(),
                enabled: row.enabled,
                action_groups: Vec::new(),
            });
        }
        if let (Some(spec), Some(action)) = (specs.last_mut(), &row.action) {
            spec.action_groups.push(action.clone());
        }
    }
    specs.sort_by_key(|s| !s.name.starts_with(PLATFORM_SPEC_PREFIX));
    specs
}

/// Platform database specifications of `database`; other specifications are left out.
pub fn build_database_specs(database: &str, rows: &[SpecRow]) -> Vec<DatabaseAuditSpec> {
    let mut specs: Vec<DatabaseAuditSpec> = Vec::new();
    for row in rows
        .iter()
        .filter(|r| r.name.starts_with(PLATFORM_SPEC_PREFIX))
    {
        if specs.last().map(|s| s.name.as_str()) != Some(row.name.as_str()) {
            specs.push(DatabaseAuditSpec {
                database: database.to_string(),
                name: row.name.clone(),
                enabled: row.enabled,
                details: Vec::new(),
            });
        }
        if let (Some(spec), Some(action)) = (specs.last_mut(), &row.action) {
            spec.details.push(DatabaseAuditSpecDetail {
                audit_action_name: action.clone(),
                class: class_name(row.class).to_string(),
                schema: row.schema.clone().unwrap_or_default(),
                object: row.object.clone().unwrap_or_default(),
            });
        }
    }
    specs
}

/// The state from the catalog reads of one collection: the server specifications and
/// one result per database. A server read failure becomes `config_error_*`; a database
/// that failed is skipped, except for a permission error, which is reported (a missing
/// grant must be visible, not silent). The state is `truncated` (a missing specification
/// proves nothing) when databases were left out (`more_databases`) or a read failed for
/// a reason other than permissions, master included.
pub fn build_spec_state(
    server: Result<Vec<SpecRow>, String>,
    databases: Vec<(String, Result<Vec<SpecRow>, String>)>,
    more_databases: bool,
) -> AuditSpecState {
    let mut state = AuditSpecState {
        truncated: more_databases,
        ..Default::default()
    };
    let denied =
        |message: &str| parse_error_code(message).is_some_and(|c| PERMISSION_CODES.contains(&c));
    let mut error: Option<String> = None;
    match server {
        Ok(rows) => state.server_specs = build_server_specs(&rows),
        Err(message) => {
            state.truncated |= !denied(&message);
            error = Some(message);
        }
    }
    for (database, result) in databases {
        match result {
            Ok(rows) => state
                .database_specs
                .extend(build_database_specs(&database, &rows)),
            Err(message) => {
                if !denied(&message) {
                    state.truncated = true;
                } else if error.is_none() {
                    error = Some(message);
                }
            }
        }
    }
    if let Some(message) = error {
        state.config_error_code = parse_error_code(&message);
        state.config_error_message = Some(truncate(&message));
    }
    state
}

fn bracket(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

// sys.all_objects, not sys.objects: the latter hides system objects such as
// sys.xp_cmdshell, whose EXECUTE detail would lose its schema and object.
fn database_specs_sql(database: &str) -> String {
    let db = bracket(database);
    format!(
        "SELECT CAST(s.name AS nvarchar(128)) AS spec_name, \
         CAST(s.is_state_enabled AS int) AS enabled, \
         CAST(d.audit_action_name AS nvarchar(128)) AS action_name, \
         CAST(d.class AS int) AS class, \
         CAST(sc.name AS nvarchar(128)) AS schema_name, \
         CAST(o.name AS nvarchar(128)) AS object_name \
         FROM {db}.sys.database_audit_specifications s \
         LEFT JOIN {db}.sys.database_audit_specification_details d \
         ON d.database_specification_id = s.database_specification_id \
         LEFT JOIN {db}.sys.all_objects o ON d.class = 1 AND o.object_id = d.major_id \
         LEFT JOIN {db}.sys.schemas sc \
         ON sc.schema_id = CASE WHEN d.class = 3 THEN d.major_id ELSE o.schema_id END \
         WHERE s.name LIKE N'{PLATFORM_SPEC_PREFIX}%' \
         ORDER BY s.name, d.audit_action_name"
    )
}

fn spec_rows(rows: &[tiberius::Row]) -> Result<Vec<SpecRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(SpecRow {
                name: text(row, "spec_name")?.unwrap_or_default(),
                enabled: row.try_get::<i32, _>("enabled").ok().flatten().unwrap_or(0) != 0,
                action: text(row, "action_name")?,
                class: row.try_get::<i32, _>("class").ok().flatten(),
                schema: text(row, "schema_name").ok().flatten(),
                object: text(row, "object_name").ok().flatten(),
            })
        })
        .collect()
}

/// The first [`MAX_DATABASES`] names, and whether more were left out.
fn limit_databases(mut names: Vec<String>) -> (Vec<String>, bool) {
    let more = names.len() > MAX_DATABASES;
    names.truncate(MAX_DATABASES);
    (names, more)
}

/// Reads the specification catalogs over `client`: the server ones, then each online,
/// accessible database (at most [`MAX_DATABASES`]).
pub(crate) async fn read_audit_specs(client: &mut Client<Compat<TcpStream>>) -> AuditSpecState {
    let server = match run_query(client, Query::new(SERVER_SPECS_SQL)).await {
        Ok(rows) => spec_rows(&rows),
        Err(e) => Err(e),
    };
    let mut names = Vec::new();
    if let Ok(rows) = run_query(client, Query::new(DATABASES_SQL)).await {
        for row in &rows {
            if let Ok(Some(name)) = text(row, "name") {
                names.push(name);
            }
        }
    }
    let (names, more_databases) = limit_databases(names);
    let mut databases = Vec::with_capacity(names.len());
    for name in names {
        let result = match run_query(client, Query::new(database_specs_sql(&name))).await {
            Ok(rows) => spec_rows(&rows),
            Err(e) => Err(e),
        };
        databases.push((name, result));
    }
    build_spec_state(server, databases, more_databases)
}

type SpecFuture = Pin<Box<dyn Future<Output = Option<AuditSpecState>> + Send>>;

/// Supplies the `audit_spec_state` of each heartbeat.
#[derive(Clone)]
pub struct AuditSpecProvider(Arc<dyn Fn() -> SpecFuture + Send + Sync>);

impl AuditSpecProvider {
    /// A provider that runs `provider` on every heartbeat.
    pub fn new<F, Fut>(provider: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<AuditSpecState>> + Send + 'static,
    {
        Self(Arc::new(move || Box::pin(provider())))
    }

    /// A provider that runs `collect` on the first call and then every `every` calls,
    /// and returns the cached last result on the calls in between.
    pub fn throttled<F, Fut>(every: u32, collect: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = AuditSpecState> + Send + 'static,
    {
        struct Throttle {
            calls: u32,
            last: Option<AuditSpecState>,
        }
        let every = every.max(1);
        let collect = Arc::new(collect);
        let state = Arc::new(tokio::sync::Mutex::new(Throttle {
            calls: 0,
            last: None,
        }));
        Self::new(move || {
            let state = state.clone();
            let collect = collect.clone();
            async move {
                let mut state = state.lock().await;
                if state.calls % every == 0 {
                    state.last = Some(collect().await);
                }
                state.calls = state.calls.wrapping_add(1);
                state.last.clone()
            }
        })
    }

    pub(crate) async fn collect(&self) -> Option<AuditSpecState> {
        (self.0)().await
    }
}

impl std::fmt::Debug for AuditSpecProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuditSpecProvider")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn row(name: &str, enabled: bool, action: Option<&str>) -> SpecRow {
        SpecRow {
            name: name.into(),
            enabled,
            action: action.map(Into::into),
            ..Default::default()
        }
    }

    fn db_row(name: &str, enabled: bool, action: &str, class: i32, s: &str, o: &str) -> SpecRow {
        SpecRow {
            class: Some(class),
            schema: (!s.is_empty()).then(|| s.to_string()),
            object: (!o.is_empty()).then(|| o.to_string()),
            ..row(name, enabled, Some(action))
        }
    }

    #[test]
    fn server_spec_lists_its_groups_and_state() {
        let rows = vec![
            row("SqlAuditPlatform_Server", true, Some("AUDIT_CHANGE_GROUP")),
            row("SqlAuditPlatform_Server", true, Some("FAILED_LOGIN_GROUP")),
            row("Other", false, None),
        ];
        let specs = build_server_specs(&rows);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].name, "SqlAuditPlatform_Server");
        assert!(specs[0].enabled);
        assert_eq!(
            specs[0].action_groups,
            vec!["AUDIT_CHANGE_GROUP", "FAILED_LOGIN_GROUP"]
        );
        assert!(!specs[1].enabled);
        assert!(specs[1].action_groups.is_empty());
    }

    #[test]
    fn database_specs_keep_platform_ones_with_class_schema_and_object() {
        let rows = vec![
            db_row("SqlAuditPlatform_DB", true, "INSERT", 1, "dbo", "orders"),
            db_row("SqlAuditPlatform_DB", true, "UPDATE", 3, "sales", ""),
            db_row(
                "SqlAuditPlatform_DB",
                true,
                "SCHEMA_OBJECT_CHANGE_GROUP",
                0,
                "",
                "",
            ),
            row("UserSpec", true, Some("SELECT")),
            row("SqlAuditPlatform_Off", false, None),
        ];
        let specs = build_database_specs("evodb", &rows);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].database, "evodb");
        assert_eq!(specs[0].name, "SqlAuditPlatform_DB");
        let d = &specs[0].details;
        assert_eq!(
            (
                d[0].class.as_str(),
                d[0].schema.as_str(),
                d[0].object.as_str()
            ),
            ("OBJECT", "dbo", "orders")
        );
        assert_eq!(d[0].audit_action_name, "INSERT");
        assert_eq!(
            (
                d[1].class.as_str(),
                d[1].schema.as_str(),
                d[1].object.as_str()
            ),
            ("SCHEMA", "sales", "")
        );
        assert_eq!(d[2].class, "DATABASE");
        assert!(!specs[1].enabled);
        assert!(specs[1].details.is_empty());
    }

    #[test]
    fn database_specs_keep_system_object_details() {
        // sys.xp_cmdshell is a system object: the catalog read must not drop it.
        let rows = vec![db_row(
            "SqlAuditPlatform_DB",
            true,
            "EXECUTE",
            1,
            "sys",
            "xp_cmdshell",
        )];
        let specs = build_database_specs("master", &rows);
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].database, "master");
        let d = &specs[0].details;
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].audit_action_name, "EXECUTE");
        assert_eq!(
            (
                d[0].class.as_str(),
                d[0].schema.as_str(),
                d[0].object.as_str()
            ),
            ("OBJECT", "sys", "xp_cmdshell")
        );
    }

    #[test]
    fn state_skips_inaccessible_databases_and_has_no_error() {
        let state = build_spec_state(
            Ok(vec![row("S", true, Some("AUDIT_CHANGE_GROUP"))]),
            vec![
                (
                    "a".into(),
                    Ok(vec![row("SqlAuditPlatform_DB", true, Some("SELECT"))]),
                ),
                (
                    "offline".into(),
                    Err("query: login failed (code: 4060, state: 1)".into()),
                ),
            ],
            false,
        );
        assert!(
            state.truncated,
            "a skipped database makes the report partial"
        );
        assert_eq!(state.server_specs.len(), 1);
        assert_eq!(state.database_specs.len(), 1);
        assert_eq!(state.database_specs[0].database, "a");
        assert_eq!(state.config_error_code, None);
        assert_eq!(state.config_error_message, None);
    }

    #[test]
    fn server_permission_error_becomes_config_error() {
        let msg = "query: Token error: 'The SELECT permission was denied' (code: 229, state: 5, class: 14)";
        let state = build_spec_state(Err(msg.into()), vec![], false);
        assert!(state.server_specs.is_empty());
        assert_eq!(state.config_error_code, Some(229));
        assert!(state
            .config_error_message
            .as_deref()
            .unwrap()
            .contains("permission was denied"));
    }

    #[test]
    fn database_permission_error_is_reported_but_keeps_other_specs() {
        let state = build_spec_state(
            Ok(vec![]),
            vec![
                (
                    "x".into(),
                    Err("query: denied (code: 297, state: 1)".into()),
                ),
                ("y".into(), Ok(vec![row("SqlAuditPlatform_DB", true, None)])),
            ],
            false,
        );
        assert_eq!(state.config_error_code, Some(297));
        assert_eq!(state.database_specs.len(), 1);
    }

    #[test]
    fn error_without_a_code_has_message_only_and_is_truncated() {
        let long = "e".repeat(2_000);
        let state = build_spec_state(Err(long), vec![], false);
        assert_eq!(state.config_error_code, None);
        assert_eq!(state.config_error_message.unwrap().chars().count(), 512);
    }

    #[test]
    fn platform_server_specs_are_listed_first() {
        let mut rows: Vec<SpecRow> = (0..20)
            .map(|i| row(&format!("Other{i:02}"), true, Some("A")))
            .collect();
        rows.push(row("SqlAuditPlatform_Server", true, Some("B")));
        let specs = build_server_specs(&rows);
        assert_eq!(specs.len(), 21);
        assert_eq!(specs[0].name, "SqlAuditPlatform_Server");
        assert_eq!(specs[1].name, "Other00");
    }

    #[test]
    fn more_databases_than_the_limit_mark_the_state_truncated() {
        let names: Vec<String> = (0..=MAX_DATABASES).map(|i| format!("db{i}")).collect();
        let (kept, more) = limit_databases(names);
        assert_eq!(kept.len(), MAX_DATABASES);
        assert!(more);
        let (kept, more) = limit_databases(vec!["a".into()]);
        assert_eq!((kept.len(), more), (1, false));
        assert!(DATABASES_SQL.contains(&format!("TOP ({})", MAX_DATABASES + 1)));
        assert!(build_spec_state(Ok(vec![]), vec![], true).truncated);
    }

    #[test]
    fn unreadable_database_for_another_reason_marks_the_state_truncated() {
        let ok = |n: &str| {
            (
                n.to_string(),
                Ok(vec![row("SqlAuditPlatform_DB", true, None)]),
            )
        };
        let failed = |n: &str, msg: &str| (n.to_string(), Err(msg.to_string()));
        // master failed for a non-permission reason: partial, no config error.
        let state = build_spec_state(
            Ok(vec![]),
            vec![
                failed("master", "query: timeout (code: 1205, state: 1)"),
                ok("a"),
            ],
            false,
        );
        assert!(state.truncated);
        assert_eq!(state.config_error_code, None);
        // A server read failure that is not a permission one is partial too.
        let state = build_spec_state(Err("query: broken pipe".into()), vec![], false);
        assert!(state.truncated);
        // A permission error is reported through config_error_*, not as truncated.
        let state = build_spec_state(
            Ok(vec![]),
            vec![failed("x", "query: denied (code: 297, state: 1)")],
            false,
        );
        assert!(!state.truncated);
        assert_eq!(state.config_error_code, Some(297));
        // Everything read: complete.
        assert!(!build_spec_state(Ok(vec![]), vec![ok("master")], false).truncated);
    }

    #[test]
    fn database_sql_quotes_the_database_name() {
        let sql = database_specs_sql("we]ird");
        assert!(sql.contains("[we]]ird].sys.database_audit_specifications"));
    }

    #[test]
    fn database_sql_reads_all_objects_including_system_ones() {
        // sys.objects hides system objects such as sys.xp_cmdshell.
        assert!(database_specs_sql("master").contains("sys.all_objects"));
    }

    #[tokio::test]
    async fn throttled_provider_collects_every_n_calls_and_caches_between() {
        let runs = Arc::new(AtomicU32::new(0));
        let counter = runs.clone();
        let provider = AuditSpecProvider::throttled(3, move || {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            async move {
                AuditSpecState {
                    config_error_code: Some(n as i32),
                    ..Default::default()
                }
            }
        });
        let mut seen = Vec::new();
        for _ in 0..7 {
            seen.push(provider.collect().await.unwrap().config_error_code);
        }
        assert_eq!(runs.load(Ordering::SeqCst), 3);
        assert_eq!(seen, [1, 1, 1, 2, 2, 2, 3].map(Some).to_vec());
    }
}
