use agent_core::pb::InventoryTable;
use agent_core::{
    batch_inventory, map_inventory, ClassificationRow, InventoryColumnRow, INVENTORY_BATCH_TABLES,
};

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

#[test]
fn batches_tables_at_the_limit_with_complete_only_on_the_final_batch() {
    let tables: Vec<InventoryTable> = (0..5).map(|i| table(&format!("t{i}"))).collect();
    let batches = batch_inventory("inst-1", "orders", &tables, 2);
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
    let exact = batch_inventory("inst-1", "orders", &tables, 2);
    assert_eq!(exact.len(), 2);
    assert_eq!(
        exact.iter().map(|b| b.complete).collect::<Vec<_>>(),
        [false, true]
    );
    assert!(exact.iter().all(|b| b.tables.len() == 2));

    let single = batch_inventory("inst-1", "orders", &tables[..1], INVENTORY_BATCH_TABLES);
    assert_eq!(single.len(), 1);
    assert!(single[0].complete);
    assert_eq!(single[0].tables.len(), 1);

    let empty = batch_inventory("inst-1", "empty", &[], INVENTORY_BATCH_TABLES);
    assert_eq!(empty.len(), 1);
    assert!(empty[0].complete);
    assert!(empty[0].tables.is_empty());
    assert_eq!(INVENTORY_BATCH_TABLES, 500);
}
