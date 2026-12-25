//! Read-only SQL Server baseline: server and database configuration, permissions,
//! role membership, logins and database principals.
//!
//! The snapshot is read with the agent login and without changing any server state.
//! Every query is part of the snapshot: a failure aborts the whole snapshot so a
//! transient read error can never look like removed configuration.

use crate::pb::{audit_service_client::AuditServiceClient, BaselineBatch, BaselineItem};
use crate::sqlserver::{open, run_query, text, SqlConnection};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tiberius::{Client, Query, Row};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;
use tonic::transport::Channel;

/// How often the agent sends a full baseline snapshot.
pub const BASELINE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Upper bound of items in one `BaselineBatch` message.
pub const BASELINE_BATCH_ITEMS: usize = 500;
/// Maximum items in one complete snapshot.
pub const BASELINE_MAX_ITEMS: usize = 50_000;
/// Maximum key length of one item, in UTF-8 bytes.
pub const BASELINE_MAX_KEY_BYTES: usize = 256;
/// Maximum value length of one item, in UTF-8 bytes.
pub const BASELINE_MAX_VALUE_BYTES: usize = 1_000;
/// Bound for the baseline SQL connection and the baseline RPC.
pub const BASELINE_TIMEOUT: Duration = Duration::from_secs(30);

/// Section names of the baseline snapshot.
pub const SECTION_SERVER_CONFIG: &str = "server_config";
pub const SECTION_SERVER_PERMISSIONS: &str = "server_permissions";
pub const SECTION_SERVER_ROLES: &str = "server_roles";
pub const SECTION_LOGINS: &str = "logins";
pub const SECTION_DATABASES: &str = "databases";
pub const SECTION_DB_PERMISSIONS: &str = "db_permissions";
pub const SECTION_DB_ROLES: &str = "db_roles";
pub const SECTION_DB_PRINCIPALS: &str = "db_principals";

const SERVER_CONFIG_SQL: &str = "SELECT CAST(name AS nvarchar(128)) AS name, \
    CAST(value AS bigint) AS value, \
    CAST(value_in_use AS bigint) AS value_in_use, \
    CAST(ISNULL(is_dynamic, 0) AS int) AS is_dynamic, \
    CAST(ISNULL(is_advanced, 0) AS int) AS is_advanced \
    FROM sys.configurations ORDER BY name";

const SERVER_PERMISSIONS_SQL: &str = "SELECT CAST(g.name AS nvarchar(128)) AS grantee, \
    CAST(p.class_desc AS nvarchar(60)) AS class_desc, \
    CAST(p.permission_name AS nvarchar(128)) AS permission_name, \
    CAST(p.state_desc AS nvarchar(60)) AS state_desc, \
    CAST(gr.name AS nvarchar(128)) AS grantor, \
    CAST(p.major_id AS int) AS major_id, \
    CAST(p.minor_id AS int) AS minor_id, \
    CAST(NULL AS nvarchar(128)) AS schema_name, \
    CAST(NULL AS nvarchar(128)) AS object_name, \
    CAST(NULL AS nvarchar(128)) AS column_name \
    FROM sys.server_permissions p \
    LEFT JOIN sys.server_principals g ON g.principal_id = p.grantee_principal_id \
    LEFT JOIN sys.server_principals gr ON gr.principal_id = p.grantor_principal_id \
    ORDER BY g.name, p.class_desc, p.permission_name, p.major_id, p.minor_id, p.state_desc";

const SERVER_ROLES_SQL: &str = "SELECT CAST(r.name AS nvarchar(128)) AS role_name, \
    CAST(m.name AS nvarchar(128)) AS member_name \
    FROM sys.server_role_members rm \
    JOIN sys.server_principals r ON r.principal_id = rm.role_principal_id \
    JOIN sys.server_principals m ON m.principal_id = rm.member_principal_id \
    ORDER BY r.name, m.name";

const LOGINS_SQL: &str = "SELECT CAST(name AS nvarchar(128)) AS name, \
    CAST(type_desc AS nvarchar(60)) AS type_desc, \
    CAST(ISNULL(is_disabled, 0) AS int) AS is_disabled, \
    CAST(ISNULL(default_database_name, N'') AS nvarchar(128)) AS default_database \
    FROM sys.server_principals \
    WHERE type <> 'R' \
    ORDER BY name";

const DATABASES_SQL: &str = "SELECT CAST(name AS nvarchar(128)) AS name, \
    CAST(state AS int) AS state_id, \
    CAST(state_desc AS nvarchar(60)) AS state_desc, \
    CAST(ISNULL(is_trustworthy_on, 0) AS int) AS trustworthy, \
    CAST(ISNULL(is_db_chaining_on, 0) AS int) AS db_chaining, \
    CAST(ISNULL(is_auto_close_on, 0) AS int) AS auto_close, \
    CAST(ISNULL(recovery_model_desc, N'') AS nvarchar(60)) AS recovery, \
    CAST(ISNULL(SUSER_SNAME(owner_sid), N'') AS nvarchar(128)) AS owner_name, \
    CAST(ISNULL(is_read_only, 0) AS int) AS read_only \
    FROM sys.databases ORDER BY name";

/// One stream-aligned batch group: all items of one section (and database).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BaselineGroup {
    pub section: String,
    pub database_name: String,
    pub items: Vec<BaselineItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfigRow {
    pub name: String,
    pub value: Option<i64>,
    pub value_in_use: Option<i64>,
    pub is_dynamic: bool,
    pub is_advanced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PermissionRow {
    pub grantee: String,
    pub class: String,
    pub permission: String,
    pub state: String,
    pub grantor: Option<String>,
    pub major_id: i32,
    pub minor_id: i32,
    pub schema: Option<String>,
    pub object: Option<String>,
    pub column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleMemberRow {
    pub role: String,
    pub member: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginRow {
    pub name: String,
    pub login_type: String,
    pub disabled: bool,
    pub default_database: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DatabaseRow {
    pub name: String,
    pub state: String,
    pub trustworthy: bool,
    pub db_chaining: bool,
    pub auto_close: bool,
    pub recovery: String,
    pub owner: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DatabasePrincipalRow {
    pub name: String,
    pub principal_type: String,
    pub default_schema: String,
    pub owner: String,
    pub is_fixed_role: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum BaselineError {
    #[error("baseline snapshot has {count} items, over the {max} item limit")]
    TooManyItems { count: usize, max: usize },
    #[error("baseline item key in {section} is {len} bytes, over the {max} byte limit")]
    KeyTooLong {
        section: String,
        len: usize,
        max: usize,
    },
    #[error("baseline item value in {section} is {len} bytes, over the {max} byte limit")]
    ValueTooLong {
        section: String,
        len: usize,
        max: usize,
    },
    #[error("encoding baseline item: {0}")]
    Encode(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaselineSendOutcome {
    Sent { items: u64, batches: usize },
    Unimplemented,
    Failed,
}

#[derive(Serialize)]
struct ConfigValue {
    value: Option<i64>,
    value_in_use: Option<i64>,
    is_dynamic: bool,
    is_advanced: bool,
}

#[derive(Serialize)]
struct PermissionValue<'a> {
    grantee: &'a str,
    class: &'a str,
    permission: &'a str,
    state: &'a str,
    grantor: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    object: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<&'a str>,
}

#[derive(Serialize)]
struct RoleValue<'a> {
    role: &'a str,
    member: &'a str,
}

#[derive(Serialize)]
struct LoginValue<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    login_type: &'a str,
    disabled: bool,
    default_database: &'a str,
}

#[derive(Serialize)]
struct DatabaseValue<'a> {
    name: &'a str,
    state: &'a str,
    trustworthy: bool,
    db_chaining: bool,
    auto_close: bool,
    recovery: &'a str,
    owner: &'a str,
    read_only: bool,
}

#[derive(Serialize)]
struct DatabasePrincipalValue<'a> {
    name: &'a str,
    #[serde(rename = "type")]
    principal_type: &'a str,
    default_schema: &'a str,
    owner: &'a str,
    is_fixed_role: bool,
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String, BaselineError> {
    serde_json::to_string(value).map_err(|error| BaselineError::Encode(error.to_string()))
}

/// Maps `sys.configurations` rows: key is the option name; value is compact JSON
/// `{"value","value_in_use","is_dynamic","is_advanced"}`.
pub fn server_config_items(rows: &[ConfigRow]) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            Ok(BaselineItem {
                key: row.name.clone(),
                value: to_json(&ConfigValue {
                    value: row.value,
                    value_in_use: row.value_in_use,
                    is_dynamic: row.is_dynamic,
                    is_advanced: row.is_advanced,
                })?,
            })
        })
        .collect()
}

/// Maps server or database permission rows: the key is the JSON tuple
/// `[grantee, class, permission, major_id, minor_id]` (state and grantor excluded
/// so a state change is a change of the same item); the value is compact JSON
/// `{"grantee","class","permission","state","grantor"}`.
pub fn permission_items(rows: &[PermissionRow]) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            let key = to_json(&(
                &row.grantee,
                &row.class,
                &row.permission,
                row.major_id,
                row.minor_id,
            ))?;
            let value = to_json(&PermissionValue {
                grantee: &row.grantee,
                class: &row.class,
                permission: &row.permission,
                state: &row.state,
                grantor: row.grantor.as_deref(),
                schema: row.schema.as_deref(),
                object: row.object.as_deref(),
                column: if row.minor_id > 0 {
                    row.column.as_deref()
                } else {
                    None
                },
            })?;
            Ok(BaselineItem { key, value })
        })
        .collect()
}

/// Maps server or database role memberships: the key is the JSON tuple
/// `[role, member]`; the value is compact JSON `{"role","member"}`.
pub fn role_items(rows: &[RoleMemberRow]) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            Ok(BaselineItem {
                key: to_json(&(&row.role, &row.member))?,
                value: to_json(&RoleValue {
                    role: &row.role,
                    member: &row.member,
                })?,
            })
        })
        .collect()
}

/// Maps login rows: key is the login name; value is compact JSON
/// `{"name","type","disabled","default_database"}`.
pub fn login_items(rows: &[LoginRow]) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            Ok(BaselineItem {
                key: row.name.clone(),
                value: to_json(&LoginValue {
                    name: &row.name,
                    login_type: &row.login_type,
                    disabled: row.disabled,
                    default_database: &row.default_database,
                })?,
            })
        })
        .collect()
}

/// Maps `sys.databases` rows: key is the database name; value is compact JSON
/// `{"name","state","trustworthy","db_chaining","auto_close","recovery","owner","read_only"}`.
pub fn database_items(rows: &[DatabaseRow]) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            Ok(BaselineItem {
                key: row.name.clone(),
                value: to_json(&DatabaseValue {
                    name: &row.name,
                    state: &row.state,
                    trustworthy: row.trustworthy,
                    db_chaining: row.db_chaining,
                    auto_close: row.auto_close,
                    recovery: &row.recovery,
                    owner: &row.owner,
                    read_only: row.read_only,
                })?,
            })
        })
        .collect()
}

/// Maps `sys.database_principals` rows: key is the principal name; value is compact
/// JSON `{"name","type","default_schema","owner","is_fixed_role"}`.
pub fn database_principal_items(
    rows: &[DatabasePrincipalRow],
) -> Result<Vec<BaselineItem>, BaselineError> {
    rows.iter()
        .map(|row| {
            Ok(BaselineItem {
                key: row.name.clone(),
                value: to_json(&DatabasePrincipalValue {
                    name: &row.name,
                    principal_type: &row.principal_type,
                    default_schema: &row.default_schema,
                    owner: &row.owner,
                    is_fixed_role: row.is_fixed_role,
                })?,
            })
        })
        .collect()
}

/// Validates the snapshot caps and splits groups into batches of at most
/// [`BASELINE_BATCH_ITEMS`], preserving group order. Only the final batch of the
/// whole snapshot has `complete = true`. An empty snapshot sends one complete
/// `server_config` batch with no items.
pub fn batch_baseline(
    instance_id: &str,
    groups: &[BaselineGroup],
) -> Result<Vec<BaselineBatch>, BaselineError> {
    let total = groups
        .iter()
        .fold(0usize, |sum, group| sum.saturating_add(group.items.len()));
    if total > BASELINE_MAX_ITEMS {
        return Err(BaselineError::TooManyItems {
            count: total,
            max: BASELINE_MAX_ITEMS,
        });
    }
    for group in groups {
        for item in &group.items {
            if item.key.len() > BASELINE_MAX_KEY_BYTES {
                return Err(BaselineError::KeyTooLong {
                    section: group.section.clone(),
                    len: item.key.len(),
                    max: BASELINE_MAX_KEY_BYTES,
                });
            }
            if item.value.len() > BASELINE_MAX_VALUE_BYTES {
                return Err(BaselineError::ValueTooLong {
                    section: group.section.clone(),
                    len: item.value.len(),
                    max: BASELINE_MAX_VALUE_BYTES,
                });
            }
        }
    }
    if total == 0 {
        return Ok(vec![BaselineBatch {
            instance_id: instance_id.to_owned(),
            section: SECTION_SERVER_CONFIG.to_owned(),
            database_name: String::new(),
            items: Vec::new(),
            complete: true,
        }]);
    }
    let mut batches = Vec::new();
    let mut seen = 0usize;
    for group in groups {
        for chunk in group.items.chunks(BASELINE_BATCH_ITEMS) {
            seen += chunk.len();
            batches.push(BaselineBatch {
                instance_id: instance_id.to_owned(),
                section: group.section.clone(),
                database_name: group.database_name.clone(),
                items: chunk.to_vec(),
                complete: seen == total,
            });
        }
    }
    Ok(batches)
}

/// Streams a prepared snapshot with `ReportBaseline`. Failures are logged and
/// returned as `Failed`; an older control plane answering `Unimplemented` is
/// logged once at info and returned as `Unimplemented` so the next cycle retries.
pub async fn send_baseline_snapshot(
    client: &mut AuditServiceClient<Channel>,
    instance_id: &str,
    groups: &[BaselineGroup],
    unimplemented_logged: &AtomicBool,
) -> BaselineSendOutcome {
    let batches = match batch_baseline(instance_id, groups) {
        Ok(batches) => batches,
        Err(error) => {
            tracing::warn!(
                instance_id = %instance_id,
                error = %error,
                "baseline snapshot not sent; will retry next cycle"
            );
            return BaselineSendOutcome::Failed;
        }
    };
    let count = batches.len();
    let response = tokio::time::timeout(
        BASELINE_TIMEOUT,
        client.report_baseline(tokio_stream::iter(batches)),
    )
    .await;
    match response {
        Ok(Ok(summary)) => {
            let summary = summary.into_inner();
            BaselineSendOutcome::Sent {
                items: u64::try_from(summary.items).unwrap_or(0),
                batches: count,
            }
        }
        Ok(Err(status)) if status.code() == tonic::Code::Unimplemented => {
            if !unimplemented_logged.swap(true, Ordering::SeqCst) {
                tracing::info!(
                    instance_id = %instance_id,
                    "controld does not support baseline reporting; will retry next cycle"
                );
            }
            BaselineSendOutcome::Unimplemented
        }
        Ok(Err(status)) => {
            tracing::warn!(
                instance_id = %instance_id,
                error = %status.message(),
                "baseline report failed; will retry next cycle"
            );
            BaselineSendOutcome::Failed
        }
        Err(_) => {
            tracing::warn!(
                instance_id = %instance_id,
                "baseline report timed out; will retry next cycle"
            );
            BaselineSendOutcome::Failed
        }
    }
}

fn quote_identifier(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn database_permissions_sql(database: &str) -> String {
    let db = quote_identifier(database);
    format!(
        "SELECT CAST(g.name AS nvarchar(128)) AS grantee, \
         CAST(p.class_desc AS nvarchar(60)) AS class_desc, \
         CAST(p.permission_name AS nvarchar(128)) AS permission_name, \
         CAST(p.state_desc AS nvarchar(60)) AS state_desc, \
         CAST(gr.name AS nvarchar(128)) AS grantor, \
         CAST(p.major_id AS int) AS major_id, \
         CAST(p.minor_id AS int) AS minor_id, \
         CAST(s.name AS nvarchar(128)) AS schema_name, \
         CAST(o.name AS nvarchar(128)) AS object_name, \
         CAST(c.name AS nvarchar(128)) AS column_name \
         FROM {db}.sys.database_permissions p \
         LEFT JOIN {db}.sys.database_principals g ON g.principal_id = p.grantee_principal_id \
         LEFT JOIN {db}.sys.database_principals gr ON gr.principal_id = p.grantor_principal_id \
         LEFT JOIN {db}.sys.objects o \
         ON p.class_desc = N'OBJECT_OR_COLUMN' AND o.object_id = p.major_id \
         LEFT JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
         LEFT JOIN {db}.sys.columns c \
         ON p.class_desc = N'OBJECT_OR_COLUMN' AND p.minor_id > 0 \
         AND c.object_id = p.major_id AND c.column_id = p.minor_id \
         ORDER BY g.name, p.class_desc, p.permission_name, p.major_id, p.minor_id, p.state_desc"
    )
}

fn database_roles_sql(database: &str) -> String {
    let db = quote_identifier(database);
    format!(
        "SELECT CAST(r.name AS nvarchar(128)) AS role_name, \
         CAST(m.name AS nvarchar(128)) AS member_name \
         FROM {db}.sys.database_role_members rm \
         JOIN {db}.sys.database_principals r ON r.principal_id = rm.role_principal_id \
         JOIN {db}.sys.database_principals m ON m.principal_id = rm.member_principal_id \
         ORDER BY r.name, m.name"
    )
}

fn database_principals_sql(database: &str) -> String {
    let db = quote_identifier(database);
    format!(
        "SELECT CAST(p.name AS nvarchar(128)) AS name, \
         CAST(p.type_desc AS nvarchar(60)) AS type_desc, \
         CAST(ISNULL(p.default_schema_name, N'') AS nvarchar(128)) AS default_schema, \
         CAST(ISNULL(o.name, N'') AS nvarchar(128)) AS owner_name, \
         CAST(ISNULL(p.is_fixed_role, 0) AS int) AS is_fixed_role \
         FROM {db}.sys.database_principals p \
         LEFT JOIN {db}.sys.database_principals o ON o.principal_id = p.owning_principal_id \
         ORDER BY p.name"
    )
}

fn int_col(row: &Row, column: &str) -> Result<i32, String> {
    row.try_get::<i32, _>(column)
        .map_err(|error| format!("column {column}: {error}"))?
        .ok_or_else(|| format!("column {column} is null"))
}

fn flag_col(row: &Row, column: &str) -> Result<bool, String> {
    row.try_get::<i32, _>(column)
        .map_err(|error| format!("column {column}: {error}"))
        .map(|value| value.unwrap_or(0) != 0)
}

fn parse_config_rows(rows: &[Row]) -> Result<Vec<ConfigRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(ConfigRow {
                name: text(row, "name")?.unwrap_or_default(),
                value: row
                    .try_get::<i64, _>("value")
                    .map_err(|error| format!("column value: {error}"))?,
                value_in_use: row
                    .try_get::<i64, _>("value_in_use")
                    .map_err(|error| format!("column value_in_use: {error}"))?,
                is_dynamic: flag_col(row, "is_dynamic")?,
                is_advanced: flag_col(row, "is_advanced")?,
            })
        })
        .collect()
}

fn parse_permission_rows(rows: &[Row]) -> Result<Vec<PermissionRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(PermissionRow {
                grantee: text(row, "grantee")?.unwrap_or_default(),
                class: text(row, "class_desc")?.unwrap_or_default(),
                permission: text(row, "permission_name")?.unwrap_or_default(),
                state: text(row, "state_desc")?.unwrap_or_default(),
                grantor: text(row, "grantor")?,
                major_id: int_col(row, "major_id")?,
                minor_id: int_col(row, "minor_id")?,
                schema: text(row, "schema_name")?,
                object: text(row, "object_name")?,
                column: text(row, "column_name")?,
            })
        })
        .collect()
}

fn parse_role_rows(rows: &[Row]) -> Result<Vec<RoleMemberRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(RoleMemberRow {
                role: text(row, "role_name")?.unwrap_or_default(),
                member: text(row, "member_name")?.unwrap_or_default(),
            })
        })
        .collect()
}

fn parse_login_rows(rows: &[Row]) -> Result<Vec<LoginRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(LoginRow {
                name: text(row, "name")?.unwrap_or_default(),
                login_type: text(row, "type_desc")?.unwrap_or_default(),
                disabled: flag_col(row, "is_disabled")?,
                default_database: text(row, "default_database")?.unwrap_or_default(),
            })
        })
        .collect()
}

fn parse_database_rows(rows: &[Row]) -> Result<Vec<(DatabaseRow, i32)>, String> {
    rows.iter()
        .map(|row| {
            Ok((
                DatabaseRow {
                    name: text(row, "name")?.unwrap_or_default(),
                    state: text(row, "state_desc")?.unwrap_or_default(),
                    trustworthy: flag_col(row, "trustworthy")?,
                    db_chaining: flag_col(row, "db_chaining")?,
                    auto_close: flag_col(row, "auto_close")?,
                    recovery: text(row, "recovery")?.unwrap_or_default(),
                    owner: text(row, "owner_name")?.unwrap_or_default(),
                    read_only: flag_col(row, "read_only")?,
                },
                int_col(row, "state_id")?,
            ))
        })
        .collect()
}

fn parse_principal_rows(rows: &[Row]) -> Result<Vec<DatabasePrincipalRow>, String> {
    rows.iter()
        .map(|row| {
            Ok(DatabasePrincipalRow {
                name: text(row, "name")?.unwrap_or_default(),
                principal_type: text(row, "type_desc")?.unwrap_or_default(),
                default_schema: text(row, "default_schema")?.unwrap_or_default(),
                owner: text(row, "owner_name")?.unwrap_or_default(),
                is_fixed_role: flag_col(row, "is_fixed_role")?,
            })
        })
        .collect()
}

fn group(
    section: &str,
    database_name: &str,
    items: Result<Vec<BaselineItem>, BaselineError>,
) -> Result<BaselineGroup, String> {
    Ok(BaselineGroup {
        section: section.to_owned(),
        database_name: database_name.to_owned(),
        items: items.map_err(|error| error.to_string())?,
    })
}

async fn read_snapshot(
    client: &mut Client<Compat<TcpStream>>,
) -> Result<Vec<BaselineGroup>, String> {
    let mut groups = Vec::new();

    let rows = run_query(client, Query::new(SERVER_CONFIG_SQL)).await?;
    let configs = parse_config_rows(&rows)?;
    groups.push(group(
        SECTION_SERVER_CONFIG,
        "",
        server_config_items(&configs),
    )?);

    let rows = run_query(client, Query::new(SERVER_PERMISSIONS_SQL)).await?;
    let permissions = parse_permission_rows(&rows)?;
    groups.push(group(
        SECTION_SERVER_PERMISSIONS,
        "",
        permission_items(&permissions),
    )?);

    let rows = run_query(client, Query::new(SERVER_ROLES_SQL)).await?;
    let roles = parse_role_rows(&rows)?;
    groups.push(group(SECTION_SERVER_ROLES, "", role_items(&roles))?);

    let rows = run_query(client, Query::new(LOGINS_SQL)).await?;
    let logins = parse_login_rows(&rows)?;
    groups.push(group(SECTION_LOGINS, "", login_items(&logins))?);

    let rows = run_query(client, Query::new(DATABASES_SQL)).await?;
    let databases = parse_database_rows(&rows)?;
    let db_rows: Vec<DatabaseRow> = databases.iter().map(|(row, _)| row.clone()).collect();
    groups.push(group(SECTION_DATABASES, "", database_items(&db_rows))?);

    for (database, state_id) in &databases {
        if *state_id != 0 {
            continue;
        }
        let rows = run_query(client, Query::new(database_permissions_sql(&database.name))).await?;
        let permissions = parse_permission_rows(&rows)?;
        groups.push(group(
            SECTION_DB_PERMISSIONS,
            &database.name,
            permission_items(&permissions),
        )?);

        let rows = run_query(client, Query::new(database_roles_sql(&database.name))).await?;
        let roles = parse_role_rows(&rows)?;
        groups.push(group(SECTION_DB_ROLES, &database.name, role_items(&roles))?);

        let rows = run_query(client, Query::new(database_principals_sql(&database.name))).await?;
        let principals = parse_principal_rows(&rows)?;
        groups.push(group(
            SECTION_DB_PRINCIPALS,
            &database.name,
            database_principal_items(&principals),
        )?);
    }
    Ok(groups)
}

/// Connects read-only to SQL Server and reads the complete baseline snapshot. Any
/// query failure aborts the snapshot.
pub(crate) async fn read_baseline_snapshot(
    conn: &SqlConnection,
) -> Result<Vec<BaselineGroup>, String> {
    let tds = conn.tds().map_err(|error| error.to_string())?;
    let mut client = tokio::time::timeout(BASELINE_TIMEOUT, open(&tds))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|error| conn.redact(&error))?;
    read_snapshot(&mut client)
        .await
        .map_err(|error| conn.redact(&error))
}
