//! Read-only SQL Server table inventory: pure row mapping/batching plus the
//! queries that enumerate databases, tables, columns and native sensitivity
//! classifications.

use crate::orders::{empty_inventory_state, failed_read_state, listed_state};
use crate::pb::{DatabaseState, InventoryBatch, InventoryColumn, InventoryTable};
use crate::sqlserver::{decode_utf16, open, run_query, SqlConnection};
use prost::Message;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tiberius::{Client, ColumnData, FromSql, Query, Row};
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
// DATABASE was revoked from it). Names are read as bounded UTF-16 bytes and
// decoded leniently: a name with an invalid code unit must not fail the query.
const DATABASES_SQL: &str = "SELECT CAST(CAST(name AS nvarchar(128)) AS varbinary(256)) AS name, \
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
         CAST(CAST(s.name AS nvarchar(256)) AS varbinary(512)) AS schema_name, \
         CAST(CAST(t.name AS nvarchar(256)) AS varbinary(512)) AS table_name, \
         CAST(CAST(c.name AS nvarchar(256)) AS varbinary(512)) AS column_name, \
         CAST(c.column_id AS int) AS column_id, \
         CAST(CAST(ty.name AS nvarchar(256)) AS varbinary(512)) AS data_type, \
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
         CAST(CAST([label] AS nvarchar(256)) AS varbinary(512)) AS sensitivity_label, \
         CAST(CAST([information_type] AS nvarchar(256)) AS varbinary(512)) AS information_type, \
         CAST(CAST([rank] AS nvarchar(16)) AS varbinary(256)) AS sensitivity_rank \
         FROM {db}.sys.sensitivity_classifications WHERE [class] = 1"
    )
}

fn row_cell<'a>(row: &'a Row) -> impl Fn(&str) -> Option<&'a ColumnData<'static>> + 'a {
    move |column| {
        row.cells()
            .find(|(name, _)| name.name() == column)
            .map(|(_, data)| data)
    }
}

fn wide_cell<'a>(
    cell: &impl Fn(&str) -> Option<&'a ColumnData<'static>>,
    column: &str,
) -> Result<Option<String>, String> {
    let data = cell(column).ok_or_else(|| format!("column {column} is missing"))?;
    <&[u8]>::from_sql(data)
        .map(|value| value.map(|bytes| decode_utf16(bytes).0))
        .map_err(|error| format!("column {column}: {error}"))
}

fn int_cell<'a>(
    cell: &impl Fn(&str) -> Option<&'a ColumnData<'static>>,
    column: &str,
) -> Result<i32, String> {
    let data = cell(column).ok_or_else(|| format!("column {column} is missing"))?;
    <i32>::from_sql(data)
        .map_err(|error| format!("column {column}: {error}"))?
        .ok_or_else(|| format!("column {column} is null"))
}

fn bool_cell<'a>(
    cell: &impl Fn(&str) -> Option<&'a ColumnData<'static>>,
    column: &str,
) -> Result<bool, String> {
    let data = cell(column).ok_or_else(|| format!("column {column} is missing"))?;
    <bool>::from_sql(data)
        .map(|value| value.unwrap_or(false))
        .map_err(|error| format!("column {column}: {error}"))
}

fn read_column_row<'a>(
    cell: impl Fn(&str) -> Option<&'a ColumnData<'static>>,
) -> Result<InventoryColumnRow, String> {
    Ok(InventoryColumnRow {
        object_id: int_cell(&cell, "object_id")?,
        schema_name: wide_cell(&cell, "schema_name")?.unwrap_or_default(),
        table_name: wide_cell(&cell, "table_name")?.unwrap_or_default(),
        column_name: wide_cell(&cell, "column_name")?.unwrap_or_default(),
        column_id: int_cell(&cell, "column_id")?,
        data_type: wide_cell(&cell, "data_type")?.unwrap_or_default(),
        nullable: bool_cell(&cell, "is_nullable")?,
        is_computed: bool_cell(&cell, "is_computed")?,
    })
}

fn read_classification_row<'a>(
    cell: impl Fn(&str) -> Option<&'a ColumnData<'static>>,
) -> Result<ClassificationRow, String> {
    Ok(ClassificationRow {
        object_id: int_cell(&cell, "object_id")?,
        column_id: int_cell(&cell, "column_id")?,
        label: wide_cell(&cell, "sensitivity_label")?,
        information_type: wide_cell(&cell, "information_type")?,
        rank: wide_cell(&cell, "sensitivity_rank")?,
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
        .map(|row| read_column_row(row_cell(row)))
        .collect::<Result<Vec<_>, _>>()?;
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    let classifications = match run_query(client, Query::new(classifications_sql(database))).await {
        Ok(rows) => match rows
            .iter()
            .map(|row| read_classification_row(row_cell(row)))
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

struct DatabaseRow {
    name: String,
    listed: Option<DatabaseState>,
    can_view: bool,
}

fn read_database_row<'a>(
    cell: impl Fn(&str) -> Option<&'a ColumnData<'static>>,
) -> Result<DatabaseRow, (String, String)> {
    let name = match wide_cell(&cell, "name") {
        Ok(name) => name.unwrap_or_default(),
        Err(error) => return Err((String::new(), error)),
    };
    let listed = (|| {
        Ok(listed_state(
            int_cell(&cell, "database_id")?,
            int_cell(&cell, "state")?,
            int_cell(&cell, "has_access")? == 1,
        ))
    })();
    let listed = match listed {
        Ok(listed) => listed,
        Err(error) => return Err((name, error)),
    };
    let can_view = match int_cell(&cell, "can_view") {
        Ok(value) => value == 1,
        Err(error) => return Err((name, error)),
    };
    Ok(DatabaseRow {
        name,
        listed,
        can_view,
    })
}

/// Connects read-only to SQL Server, lists every database and reads the
/// inventory of each readable one. A database that cannot be read or parsed
/// carries its state so the others are still processed.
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
        let database_row = match read_database_row(row_cell(row)) {
            Ok(database_row) => database_row,
            Err((database, error)) => {
                tracing::warn!(
                    instance_id = %instance_id,
                    database = %database,
                    error = %conn.redact(&error),
                    "inventory database row unreadable; skipping database"
                );
                out.push(DatabaseInventory {
                    database_name: database,
                    tables: Err(DatabaseState::Error),
                });
                continue;
            }
        };
        let database = database_row.name;
        let tables = match database_row.listed {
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
                    match empty_inventory_state(database_row.can_view) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(units: &[u16]) -> ColumnData<'static> {
        ColumnData::Binary(Some(
            units
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect::<Vec<u8>>()
                .into(),
        ))
    }

    fn wide_str(value: &str) -> ColumnData<'static> {
        wide(&value.encode_utf16().collect::<Vec<_>>())
    }

    fn cell_of<'a>(
        cells: &'a [(&'static str, ColumnData<'static>)],
    ) -> impl Fn(&str) -> Option<&'a ColumnData<'static>> + 'a {
        move |column| {
            cells
                .iter()
                .find(|(name, _)| *name == column)
                .map(|(_, data)| data)
        }
    }

    fn database_cells(
        name: ColumnData<'static>,
        database_id: i32,
    ) -> Vec<(&'static str, ColumnData<'static>)> {
        vec![
            ("name", name),
            ("database_id", ColumnData::I32(Some(database_id))),
            ("state", ColumnData::I32(Some(0))),
            ("has_access", ColumnData::I32(Some(1))),
            ("can_view", ColumnData::I32(Some(1))),
        ]
    }

    #[test]
    fn inventory_queries_read_names_as_bounded_varbinary() {
        assert!(
            DATABASES_SQL.contains("CAST(CAST(name AS nvarchar(128)) AS varbinary(256)) AS name"),
            "{DATABASES_SQL}"
        );
        let columns = columns_sql("db");
        for name in ["schema_name", "table_name", "column_name", "data_type"] {
            assert!(
                columns.contains(&format!("AS varbinary(512)) AS {name}")),
                "{name}: {columns}"
            );
            assert!(
                !columns.contains(&format!("AS nvarchar(256)) AS {name}")),
                "{columns}"
            );
        }
        let classifications = classifications_sql("db");
        for name in ["sensitivity_label", "information_type"] {
            assert!(
                classifications.contains(&format!("AS varbinary(512)) AS {name}")),
                "{name}: {classifications}"
            );
            assert!(
                !classifications.contains(&format!("AS nvarchar(256)) AS {name}")),
                "{classifications}"
            );
        }
        assert!(
            classifications.contains("AS varbinary(256)) AS sensitivity_rank"),
            "{classifications}"
        );
        assert!(
            !classifications.contains("AS nvarchar(16)) AS sensitivity_rank"),
            "{classifications}"
        );
        for sql in [
            DATABASES_SQL.to_string(),
            columns_sql("db"),
            classifications_sql("db"),
        ] {
            assert!(!sql.contains("varbinary(max)"), "{sql}");
        }
    }

    #[test]
    fn invalid_utf16_names_decode_leniently_to_replacement() {
        let broken = [u16::from(b'a'), 0xD83D, u16::from(b'b')];
        let expected = "a\u{FFFD}b";

        let database = database_cells(wide(&broken), 5);
        let row = read_database_row(cell_of(&database)).unwrap();
        assert_eq!(row.name, expected);
        assert_eq!(row.listed, None);
        assert!(row.can_view);

        let columns = vec![
            ("object_id", ColumnData::I32(Some(10))),
            ("schema_name", wide(&broken)),
            ("table_name", wide(&broken)),
            ("column_name", wide(&broken)),
            ("column_id", ColumnData::I32(Some(2))),
            ("data_type", wide(&broken)),
            ("is_nullable", ColumnData::Bit(Some(true))),
            ("is_computed", ColumnData::Bit(Some(false))),
        ];
        let row = read_column_row(cell_of(&columns)).unwrap();
        assert_eq!(row.schema_name, expected);
        assert_eq!(row.table_name, expected);
        assert_eq!(row.column_name, expected);
        assert_eq!(row.data_type, expected);
        assert!(row.nullable);
        assert!(!row.is_computed);

        let classifications = vec![
            ("object_id", ColumnData::I32(Some(10))),
            ("column_id", ColumnData::I32(Some(2))),
            ("sensitivity_label", wide(&broken)),
            ("information_type", wide(&broken)),
            ("sensitivity_rank", wide(&broken)),
        ];
        let row = read_classification_row(cell_of(&classifications)).unwrap();
        assert_eq!(row.label.as_deref(), Some(expected));
        assert_eq!(row.information_type.as_deref(), Some(expected));
        assert_eq!(row.rank.as_deref(), Some(expected));
    }

    #[test]
    fn a_bad_database_row_is_isolated_and_the_next_rows_still_parse() {
        let bad = database_cells(ColumnData::I32(Some(7)), 5);
        let good = database_cells(wide_str("sales"), 6);
        let system = database_cells(wide_str("master"), 1);
        let rows = [&bad, &good, &system];
        let parsed: Vec<_> = rows
            .into_iter()
            .map(|cells| read_database_row(cell_of(cells)))
            .collect();
        assert!(matches!(&parsed[0], Err((name, _)) if name.is_empty()));
        let good = parsed[1].as_ref().unwrap();
        assert_eq!(good.name, "sales");
        assert_eq!(good.listed, None);
        let system = parsed[2].as_ref().unwrap();
        assert_eq!(system.name, "master");
        assert_eq!(system.listed, Some(DatabaseState::System));
    }
}
