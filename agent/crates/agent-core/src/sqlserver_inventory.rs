//! Read-only SQL Server table inventory: pure row mapping/batching plus the
//! queries that enumerate online user databases, tables, columns and native
//! sensitivity classifications.

use crate::pb::{InventoryBatch, InventoryColumn, InventoryTable};
use crate::sqlserver::{open, run_query, text, SqlConnection};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tiberius::{Client, Query, Row};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

/// How often the agent sends a full inventory snapshot per database.
pub const INVENTORY_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Upper bound of tables in one `InventoryBatch` message.
pub const INVENTORY_BATCH_TABLES: usize = 500;
/// Bound for the inventory SQL connection and inventory RPC calls.
pub const INVENTORY_TIMEOUT: Duration = Duration::from_secs(30);

const USER_DATABASES_SQL: &str = "SELECT CAST(name AS nvarchar(128)) AS name \
    FROM sys.databases WHERE database_id > 4 AND state = 0 ORDER BY name";

/// One row of the column inventory query for one database.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InventoryColumnRow {
    pub object_id: i32,
    pub schema_name: String,
    pub table_name: String,
    pub column_name: String,
    pub column_id: i32,
    pub data_type: String,
    pub nullable: bool,
    pub is_computed: bool,
}

/// One row of `sys.sensitivity_classifications` for one column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassificationRow {
    pub object_id: i32,
    pub column_id: i32,
    pub label: Option<String>,
    pub information_type: Option<String>,
    pub rank: Option<String>,
}

fn clean_opt(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// Maps inventory rows and native classifications (joined by object_id and
/// column_id) into tables ordered by schema/table with columns by ordinal.
pub fn map_inventory(
    rows: &[InventoryColumnRow],
    classifications: &[ClassificationRow],
) -> Vec<InventoryTable> {
    let mut by_column: HashMap<(i32, i32), &ClassificationRow> = HashMap::new();
    for classification in classifications {
        by_column.insert(
            (classification.object_id, classification.column_id),
            classification,
        );
    }
    let mut grouped: BTreeMap<(String, String), Vec<InventoryColumn>> = BTreeMap::new();
    for row in rows {
        let classification = by_column.get(&(row.object_id, row.column_id)).copied();
        let column = InventoryColumn {
            name: row.column_name.clone(),
            ordinal: row.column_id,
            data_type: row.data_type.clone(),
            nullable: row.nullable,
            is_computed: row.is_computed,
            sensitivity_label: clean_opt(classification.and_then(|c| c.label.as_deref())),
            sensitivity_information_type: clean_opt(
                classification.and_then(|c| c.information_type.as_deref()),
            ),
            sensitivity_rank: clean_opt(classification.and_then(|c| c.rank.as_deref())),
        };
        grouped
            .entry((row.schema_name.clone(), row.table_name.clone()))
            .or_default()
            .push(column);
    }
    grouped
        .into_iter()
        .map(|((schema_name, table_name), mut columns)| {
            columns.sort_by(|a, b| a.ordinal.cmp(&b.ordinal).then_with(|| a.name.cmp(&b.name)));
            InventoryTable {
                schema_name,
                table_name,
                columns,
            }
        })
        .collect()
}

/// Splits one database snapshot into messages of at most `max_tables` tables;
/// only the final message has `complete = true`. An empty database still sends
/// one complete, empty batch so the stored snapshot is replaced.
pub fn batch_inventory(
    instance_id: &str,
    database_name: &str,
    tables: &[InventoryTable],
    max_tables: usize,
) -> Vec<InventoryBatch> {
    let max_tables = max_tables.max(1);
    if tables.is_empty() {
        return vec![InventoryBatch {
            instance_id: instance_id.to_string(),
            database_name: database_name.to_string(),
            tables: Vec::new(),
            complete: true,
        }];
    }
    let chunks: Vec<&[InventoryTable]> = tables.chunks(max_tables).collect();
    let last = chunks.len().saturating_sub(1);
    chunks
        .into_iter()
        .enumerate()
        .map(|(i, chunk)| InventoryBatch {
            instance_id: instance_id.to_string(),
            database_name: database_name.to_string(),
            tables: chunk.to_vec(),
            complete: i == last,
        })
        .collect()
}

fn quote_identifier(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn columns_sql(database: &str) -> String {
    let db = quote_identifier(database);
    format!(
        "SELECT CAST(t.object_id AS int) AS object_id, \
         CAST(s.name AS nvarchar(256)) AS schema_name, \
         CAST(t.name AS nvarchar(256)) AS table_name, \
         CAST(c.name AS nvarchar(256)) AS column_name, \
         CAST(c.column_id AS int) AS column_id, \
         CAST(ty.name AS nvarchar(256)) AS data_type, \
         CAST(c.is_nullable AS bit) AS is_nullable, \
         CAST(c.is_computed AS bit) AS is_computed \
         FROM {db}.sys.tables t \
         JOIN {db}.sys.schemas s ON s.schema_id = t.schema_id \
         JOIN {db}.sys.columns c ON c.object_id = t.object_id \
         JOIN {db}.sys.types ty ON ty.user_type_id = c.user_type_id \
         ORDER BY s.name, t.name, c.column_id"
    )
}

fn classifications_sql(database: &str) -> String {
    let db = quote_identifier(database);
    format!(
        "SELECT CAST(major_id AS int) AS object_id, \
         CAST(minor_id AS int) AS column_id, \
         CAST([label] AS nvarchar(256)) AS sensitivity_label, \
         CAST([information_type] AS nvarchar(256)) AS information_type, \
         CAST([rank] AS nvarchar(16)) AS sensitivity_rank \
         FROM {db}.sys.sensitivity_classifications WHERE [class] = 1"
    )
}

fn read_column_row(row: &Row) -> Result<InventoryColumnRow, String> {
    let err = |column: &str, error: tiberius::error::Error| format!("column {column}: {error}");
    Ok(InventoryColumnRow {
        object_id: row
            .try_get("object_id")
            .map_err(|e| err("object_id", e))?
            .ok_or("object_id is null")?,
        schema_name: text(row, "schema_name")?.unwrap_or_default(),
        table_name: text(row, "table_name")?.unwrap_or_default(),
        column_name: text(row, "column_name")?.unwrap_or_default(),
        column_id: row
            .try_get("column_id")
            .map_err(|e| err("column_id", e))?
            .ok_or("column_id is null")?,
        data_type: text(row, "data_type")?.unwrap_or_default(),
        nullable: row
            .try_get("is_nullable")
            .map_err(|e| err("is_nullable", e))?
            .unwrap_or(false),
        is_computed: row
            .try_get("is_computed")
            .map_err(|e| err("is_computed", e))?
            .unwrap_or(false),
    })
}

fn read_classification_row(row: &Row) -> Result<ClassificationRow, String> {
    let err = |column: &str, error: tiberius::error::Error| format!("column {column}: {error}");
    Ok(ClassificationRow {
        object_id: row
            .try_get("object_id")
            .map_err(|e| err("object_id", e))?
            .ok_or("object_id is null")?,
        column_id: row
            .try_get("column_id")
            .map_err(|e| err("column_id", e))?
            .ok_or("column_id is null")?,
        label: text(row, "sensitivity_label")?,
        information_type: text(row, "information_type")?,
        rank: text(row, "sensitivity_rank")?,
    })
}

fn warn_classification_once(logged: &AtomicBool, instance_id: &str, database: &str, error: &str) {
    if !logged.swap(true, Ordering::SeqCst) {
        tracing::warn!(
            instance_id = %instance_id,
            database = %database,
            error = %error,
            "sensitivity classification query failed; sending empty classification fields"
        );
    }
}

async fn read_database_tables(
    client: &mut Client<Compat<TcpStream>>,
    database: &str,
    instance_id: &str,
    classification_warned: &AtomicBool,
) -> Result<Vec<InventoryTable>, String> {
    let rows = run_query(client, Query::new(columns_sql(database))).await?;
    let columns = rows
        .iter()
        .map(read_column_row)
        .collect::<Result<Vec<_>, _>>()?;
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    let classifications = match run_query(client, Query::new(classifications_sql(database))).await {
        Ok(rows) => match rows
            .iter()
            .map(read_classification_row)
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(parsed) => parsed,
            Err(error) => {
                warn_classification_once(classification_warned, instance_id, database, &error);
                Vec::new()
            }
        },
        Err(error) => {
            warn_classification_once(classification_warned, instance_id, database, &error);
            Vec::new()
        }
    };
    Ok(map_inventory(&columns, &classifications))
}

/// Result of reading one online user database during an inventory cycle.
pub(crate) struct DatabaseInventory {
    pub database_name: String,
    pub tables: Result<Vec<InventoryTable>, String>,
}

/// Connects read-only to SQL Server and reads the inventory of every online
/// user database. A database query failure is returned per database so the
/// caller can log it and keep processing the others.
pub(crate) async fn read_all_inventories(
    conn: &SqlConnection,
    instance_id: &str,
    classification_warned: &AtomicBool,
) -> Result<Vec<DatabaseInventory>, String> {
    let tds = conn.tds().map_err(|error| error.to_string())?;
    let mut client = tokio::time::timeout(INVENTORY_TIMEOUT, open(&tds))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|error| conn.redact(&error))?;
    let rows = run_query(&mut client, Query::new(USER_DATABASES_SQL))
        .await
        .map_err(|error| conn.redact(&error))?;
    let databases = rows
        .iter()
        .map(|row| text(row, "name").map(|name| name.unwrap_or_default()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| conn.redact(&error))?;
    let mut out = Vec::with_capacity(databases.len());
    for database in databases {
        let tables =
            read_database_tables(&mut client, &database, instance_id, classification_warned)
                .await
                .map_err(|error| conn.redact(&error));
        out.push(DatabaseInventory {
            database_name: database,
            tables,
        });
    }
    Ok(out)
}
