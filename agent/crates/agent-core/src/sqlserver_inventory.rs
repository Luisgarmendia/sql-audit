//! Read-only SQL Server table inventory: pure row mapping/batching plus the
//! queries that enumerate databases, tables, columns and native sensitivity
//! classifications.

use crate::orders::{empty_inventory_state, failed_read_state, listed_state};
use crate::pb::{DatabaseState, InventoryBatch, InventoryColumn, InventoryTable};
use crate::sqlserver::{open, run_query, text, SqlConnection};
use prost::Message;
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
// Matches controld's gRPC receive limit for one protobuf message.
const INVENTORY_BATCH_BYTES: usize = 4 * 1024 * 1024;
/// Bound for the inventory SQL connection and inventory RPC calls.
pub const INVENTORY_TIMEOUT: Duration = Duration::from_secs(30);

// Every database the login can see in sys.databases (all of them unless VIEW ANY
// DATABASE was revoked from it).
const DATABASES_SQL: &str = "SELECT CAST(name AS nvarchar(128)) AS name, \
    CAST(database_id AS int) AS database_id, CAST(state AS int) AS state, \
    CAST(ISNULL(HAS_DBACCESS(name), 0) AS int) AS has_access, \
    CAST(ISNULL(HAS_PERMS_BY_NAME(QUOTENAME(name), 'DATABASE', 'VIEW DEFINITION'), 0) AS int) \
    AS can_view FROM sys.databases ORDER BY name";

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

/// The envelope or an individual table cannot fit in a gRPC inventory message.
#[derive(Debug, thiserror::Error)]
#[error("inventory batch of {encoded_len} bytes exceeds the 4 MiB gRPC limit")]
pub struct InventoryBatchTooLarge {
    pub encoded_len: usize,
}

/// Prepares a whole database snapshot before opening the RPC. Each message fits
/// both the table cap and the 4 MiB receive limit; tables are never split. Only
/// the last batch is complete, including the single batch for an empty database.
pub fn batch_inventory(
    instance_id: &str,
    database_name: &str,
    tables: &[InventoryTable],
    max_tables: usize,
) -> Result<Vec<InventoryBatch>, InventoryBatchTooLarge> {
    let max_tables = max_tables.clamp(1, INVENTORY_BATCH_TABLES);
    let new_batch = || InventoryBatch {
        instance_id: instance_id.to_owned(),
        database_name: database_name.to_owned(),
        tables: Vec::new(),
        complete: tables.is_empty(),
    };
    let mut batch = new_batch();
    let envelope_len = batch.encoded_len();
    if envelope_len > INVENTORY_BATCH_BYTES {
        return Err(InventoryBatchTooLarge {
            encoded_len: envelope_len,
        });
    }

    let mut batches = Vec::new();
    let mut batch_len = envelope_len;
    let mut addition = InventoryBatch::default();
    for (i, table) in tables.iter().enumerate() {
        // Protobuf fields are additive. Measure the framed table and, only for
        // the last table, the complete flag, without rescanning earlier tables.
        addition.tables.push(table.clone());
        addition.complete = i + 1 == tables.len();
        let added = addition.encoded_len();
        if envelope_len + added > INVENTORY_BATCH_BYTES {
            return Err(InventoryBatchTooLarge {
                encoded_len: envelope_len + added,
            });
        }
        if batch.tables.len() == max_tables || batch_len + added > INVENTORY_BATCH_BYTES {
            batches.push(batch);
            batch = new_batch();
            batch_len = envelope_len;
        }
        batch.tables.append(&mut addition.tables);
        batch.complete = addition.complete;
        batch_len += added;
    }
    batches.push(batch);
    Ok(batches)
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

/// One database of the instance after an inventory cycle: its tables, or why
/// there are none to send.
pub(crate) struct DatabaseInventory {
    pub database_name: String,
    pub tables: Result<Vec<InventoryTable>, DatabaseState>,
}

fn int(row: &Row, column: &str) -> Result<i32, String> {
    row.try_get::<i32, _>(column)
        .map_err(|e| format!("column {column}: {e}"))?
        .ok_or_else(|| format!("column {column} is null"))
}

/// Connects read-only to SQL Server, lists every database and reads the
/// inventory of each readable one. A database that cannot be read carries its
/// state so the others are still processed.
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
    let rows = run_query(&mut client, Query::new(DATABASES_SQL))
        .await
        .map_err(|error| conn.redact(&error))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let database = text(row, "name")?.unwrap_or_default();
        let listed = listed_state(
            int(row, "database_id")?,
            int(row, "state")?,
            int(row, "has_access")? == 1,
        );
        let tables = match listed {
            Some(state) => Err(state),
            None => match read_database_tables(
                &mut client,
                &database,
                instance_id,
                classification_warned,
            )
            .await
            {
                Ok(tables) if tables.is_empty() => {
                    match empty_inventory_state(int(row, "can_view")? == 1) {
                        DatabaseState::Read => Ok(tables),
                        state => Err(state),
                    }
                }
                Ok(tables) => Ok(tables),
                Err(error) => {
                    tracing::warn!(
                        instance_id = %instance_id,
                        database = %database,
                        error = %conn.redact(&error),
                        "inventory read failed for database; will retry next cycle"
                    );
                    Err(failed_read_state(&error))
                }
            },
        };
        out.push(DatabaseInventory {
            database_name: database,
            tables,
        });
    }
    Ok(out)
}
