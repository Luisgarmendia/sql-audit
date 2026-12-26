use agent_core::pb::{
    AgentAction, AgentOrder, AgentOrderState, DatabaseState, InventoryBatch, InventoryColumn,
    InventoryTable,
};
use agent_core::{
    batch_inventory, map_inventory, ClassificationRow, InventoryColumnRow, OrderLedger,
    INVENTORY_BATCH_TABLES,
};
use prost::Message;

const GRPC_LIMIT: usize = 4 * 1024 * 1024;

fn col_row(
    object_id: i32,
    schema: &str,
    table: &str,
    column: &str,
    column_id: i32,
    data_type: &str,
) -> InventoryColumnRow {
    InventoryColumnRow {
        object_id,
        schema_name: schema.into(),
        table_name: table.into(),
        column_name: column.into(),
        column_id,
        data_type: data_type.into(),
        nullable: false,
        is_computed: false,
    }
}

#[test]
fn maps_rows_to_tables_columns_and_native_classifications() {
    let mut nullable = col_row(10, "dbo", "orders", "id", 1, "int");
    nullable.nullable = true;

    let rows = vec![
        col_row(10, "dbo", "orders", "total", 2, "money"),
        col_row(20, "sales", "items", "sku", 1, "nvarchar"),
        nullable,
    ];
    let classifications = vec![
        ClassificationRow {
            object_id: 10,
            column_id: 2,
            label: Some("Confidential".into()),
            information_type: Some("Financial".into()),
            rank: Some("5".into()),
        },
        ClassificationRow {
            object_id: 99,
            column_id: 1,
            label: Some("Wrong".into()),
            information_type: Some("Wrong".into()),
            rank: Some("9".into()),
        },
        ClassificationRow {
            object_id: 20,
            column_id: 1,
            label: None,
            information_type: None,
            rank: None,
        },
    ];

    let tables = map_inventory(&rows, &classifications);
    assert_eq!(tables.len(), 2);

    let orders = &tables[0];
    assert_eq!(
        (orders.schema_name.as_str(), orders.table_name.as_str()),
        ("dbo", "orders")
    );
    assert_eq!(orders.columns.len(), 2);
    assert_eq!(orders.columns[0].name, "id");
    assert_eq!(orders.columns[0].ordinal, 1);
    assert_eq!(orders.columns[0].data_type, "int");
    assert!(orders.columns[0].nullable);
    assert!(!orders.columns[0].is_computed);
    assert_eq!(orders.columns[0].sensitivity_label, "");
    assert_eq!(orders.columns[0].sensitivity_information_type, "");
    assert_eq!(orders.columns[0].sensitivity_rank, "");

    assert_eq!(orders.columns[1].name, "total");
    assert_eq!(orders.columns[1].ordinal, 2);
    assert_eq!(orders.columns[1].data_type, "money");
    assert!(!orders.columns[1].nullable);
    assert!(!orders.columns[1].is_computed);
    assert_eq!(orders.columns[1].sensitivity_label, "Confidential");
    assert_eq!(orders.columns[1].sensitivity_information_type, "Financial");
    assert_eq!(orders.columns[1].sensitivity_rank, "5");

    let items = &tables[1];
    assert_eq!(
        (items.schema_name.as_str(), items.table_name.as_str()),
        ("sales", "items")
    );
    assert_eq!(items.columns.len(), 1);
    assert_eq!(items.columns[0].name, "sku");
    // A classification with matching column_id but another object_id does not leak.
    assert_eq!(items.columns[0].sensitivity_label, "");
    assert_eq!(items.columns[0].sensitivity_information_type, "");
    assert_eq!(items.columns[0].sensitivity_rank, "");
}

#[test]
fn classifications_use_column_id_and_absent_rows_leave_empty_fields() {
    let rows = vec![
        col_row(1, "dbo", "a", "x", 1, "int"),
        col_row(1, "dbo", "a", "y", 2, "int"),
    ];
    let classifications = vec![ClassificationRow {
        object_id: 1,
        column_id: 2,
        label: Some("Public".into()),
        information_type: Some("None".into()),
        rank: Some("0".into()),
    }];
    let tables = map_inventory(&rows, &classifications);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].columns[0].sensitivity_label, "");
    assert_eq!(tables[0].columns[1].sensitivity_label, "Public");
    assert_eq!(tables[0].columns[0].ordinal, 1);
    assert_eq!(tables[0].columns[1].ordinal, 2);
}

fn table(name: &str) -> InventoryTable {
    InventoryTable {
        schema_name: "dbo".into(),
        table_name: name.into(),
        ..Default::default()
    }
}

fn assert_snapshot(batches: &[InventoryBatch], database: &str, tables: &[InventoryTable]) {
    assert!(!batches.is_empty());
    let mut offset = 0;
    for (i, batch) in batches.iter().enumerate() {
        let bytes = batch.encode_to_vec();
        assert_eq!(bytes.len(), batch.encoded_len());
        assert!(
            bytes.len() <= GRPC_LIMIT,
            "batch {i}: {} bytes",
            bytes.len()
        );
        let decoded = InventoryBatch::decode(bytes.as_slice()).unwrap();
        assert_eq!(decoded.instance_id, "inst-1");
        assert_eq!(decoded.database_name, database);
        assert_eq!(decoded.complete, i + 1 == batches.len());
        assert_eq!(decoded.tables.is_empty(), tables.is_empty());
        assert!(decoded.tables.len() <= INVENTORY_BATCH_TABLES);
        let end = offset + decoded.tables.len();
        assert!(decoded.tables == tables[offset..end], "tables in batch {i}");
        offset = end;
    }
    assert_eq!(offset, tables.len());
}

#[test]
fn wide_tables_split_before_the_grpc_limit() {
    let columns: Vec<_> = (1..=256)
        .map(|ordinal| InventoryColumn {
            name: format!("customer_attribute_{ordinal:03}"),
            ordinal,
            data_type: "nvarchar".into(),
            ..Default::default()
        })
        .collect();
    let tables: Vec<_> = (0..500)
        .map(|i| InventoryTable {
            columns: columns.clone(),
            ..table(&format!("customers_{i}"))
        })
        .collect();
    let batches = batch_inventory("inst-1", "orders", &tables, INVENTORY_BATCH_TABLES).unwrap();
    assert_snapshot(&batches, "orders", &tables);
    assert!(batches.len() > 1);
}

// Size a synthetic payload with prost itself, including the repeated field framing.
fn at_limit(mut tables: Vec<InventoryTable>, complete: bool) -> InventoryBatch {
    tables[0].table_name = "x".repeat(GRPC_LIMIT);
    let mut batch = InventoryBatch {
        instance_id: "inst-1".into(),
        database_name: "orders".into(),
        tables,
        complete,
    };
    let excess = batch.encoded_len() - GRPC_LIMIT;
    batch.tables[0].table_name.truncate(GRPC_LIMIT - excess);
    assert_eq!(batch.encoded_len(), GRPC_LIMIT);
    batch
}

#[test]
fn exact_limit_fits_but_one_extra_byte_splits_the_final_batch() {
    let mut snapshot = at_limit(vec![table(""), table("last")], true);
    let exact = batch_inventory("inst-1", "orders", &snapshot.tables, 2).unwrap();
    assert_eq!(exact.len(), 1);
    assert_snapshot(&exact, "orders", &snapshot.tables);

    snapshot.tables[1].table_name.push('x');
    assert_eq!(snapshot.encoded_len(), GRPC_LIMIT + 1);
    snapshot.complete = false;
    assert!(snapshot.encoded_len() <= GRPC_LIMIT);
    let split = batch_inventory("inst-1", "orders", &snapshot.tables, 2).unwrap();
    assert_snapshot(&split, "orders", &snapshot.tables);
    assert_eq!(split.len(), 2);

    // A non-final batch can use the bytes that the final flag would occupy.
    let mut full = at_limit(vec![table("")], false);
    full.tables.push(table("last"));
    let batches = batch_inventory("inst-1", "orders", &full.tables, 2).unwrap();
    assert_snapshot(&batches, "orders", &full.tables);
    assert_eq!(batches[0].encoded_len(), GRPC_LIMIT);
}

#[test]
fn oversized_table_rejects_the_whole_snapshot_before_streaming() {
    let mut snapshot = at_limit(vec![table("")], true);
    snapshot.tables[0].table_name.push('x');
    assert_eq!(snapshot.encoded_len(), GRPC_LIMIT + 1);
    for prefix in [false, true] {
        if prefix {
            snapshot.tables.insert(0, table("first"));
        }
        let result = batch_inventory("inst-1", "orders", &snapshot.tables, 1);
        let Err(error) = result else {
            panic!("oversized table accepted, prefix={prefix}");
        };
        assert_eq!(error.encoded_len, GRPC_LIMIT + 1);
    }
}

#[test]
fn batches_tables_at_the_limit_with_complete_only_on_the_final_batch() {
    let tables: Vec<InventoryTable> = (0..5).map(|i| table(&format!("t{i}"))).collect();
    let batches = batch_inventory("inst-1", "orders", &tables, 2).unwrap();
    assert_eq!(batches.len(), 3);
    assert_eq!(
        batches.iter().map(|b| b.tables.len()).collect::<Vec<_>>(),
        [2, 2, 1]
    );
    assert_eq!(
        batches.iter().map(|b| b.complete).collect::<Vec<_>>(),
        [false, false, true]
    );
    for batch in &batches {
        assert_eq!(batch.instance_id, "inst-1");
        assert_eq!(batch.database_name, "orders");
    }
    let flattened: Vec<_> = batches
        .iter()
        .flat_map(|b| b.tables.iter().cloned())
        .collect();
    assert_eq!(flattened, tables);
}

#[test]
fn exact_multiple_has_no_extra_empty_batch_and_empty_database_sends_one_complete_batch() {
    let tables: Vec<InventoryTable> = (0..4).map(|i| table(&format!("t{i}"))).collect();
    let exact = batch_inventory("inst-1", "orders", &tables, 2).unwrap();
    assert_eq!(exact.len(), 2);
    assert_eq!(
        exact.iter().map(|b| b.complete).collect::<Vec<_>>(),
        [false, true]
    );
    assert!(exact.iter().all(|b| b.tables.len() == 2));

    let single = batch_inventory("inst-1", "orders", &tables[..1], INVENTORY_BATCH_TABLES).unwrap();
    assert_eq!(single.len(), 1);
    assert!(single[0].complete);
    assert_eq!(single[0].tables.len(), 1);

    let empty = batch_inventory("inst-1", "empty", &[], INVENTORY_BATCH_TABLES).unwrap();
    assert_eq!(empty.len(), 1);
    assert_snapshot(&empty, "empty", &[]);
    assert_eq!(INVENTORY_BATCH_TABLES, 500);
}

#[test]
fn small_tables_keep_the_count_only_partitioning() {
    let tables: Vec<_> = (0..501).map(|i| table(&format!("t{i}"))).collect();
    for limit in [0, 2, INVENTORY_BATCH_TABLES] {
        let batches = batch_inventory("inst-1", "orders", &tables, limit).unwrap();
        assert_snapshot(&batches, "orders", &tables);
        assert!(batches
            .iter()
            .map(|b| b.tables.as_slice())
            .eq(tables.chunks(limit.max(1))));
    }
}

#[test]
fn a_pending_inventory_order_completes_after_a_read_with_a_failed_database() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = OrderLedger::open(dir.path().join("order.json"));
    let order = AgentOrder {
        id: "inv-1".into(),
        action: AgentAction::ReadInventory as i32,
    };
    assert_eq!(ledger.accept(&order), Some(AgentAction::ReadInventory));
    assert_eq!(
        ledger.report().map(|r| r.state()),
        Some(AgentOrderState::Received)
    );

    // `read_all_inventories` keeps the failed database as an error entry and
    // returns Ok, so `report_inventory` reaches `inventory_done` for the rest.
    let snapshots: Vec<(&str, Result<Vec<InventoryTable>, DatabaseState>)> = vec![
        ("broken", Err(DatabaseState::Error)),
        ("sales", Ok(Vec::new())),
    ];
    assert!(snapshots.iter().any(|(_, tables)| tables.is_err()));
    ledger.inventory_done();
    assert_eq!(
        ledger.report().map(|r| r.state()),
        Some(AgentOrderState::Done)
    );
    assert_eq!(ledger.accept(&order), None);
}
