package store

import (
	"context"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

func openInventoryTestStore(t *testing.T) *Store {
	t.Helper()
	st, err := Open(filepath.Join(t.TempDir(), "inventory.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st
}

func inventoryTable(schema, table string, columns ...InventoryColumn) InventoryTable {
	return InventoryTable{SchemaName: schema, TableName: table, Columns: columns}
}

func TestReplaceInventorySnapshotCountsAndReplacement(t *testing.T) {
	ctx := context.Background()
	st := openInventoryTestStore(t)
	at := time.Date(2026, 7, 8, 9, 10, 11, 0, time.UTC)

	counts := func(instanceID, database string) (int, int) {
		t.Helper()
		tables, columns, err := st.InventoryCounts(ctx, instanceID, database)
		if err != nil {
			t.Fatal(err)
		}
		return tables, columns
	}
	list := func(instanceID, database string) []InventoryTable {
		t.Helper()
		got, err := st.InventoryTables(ctx, instanceID, database)
		if err != nil {
			t.Fatal(err)
		}
		return got
	}

	if tables, columns := counts("inst1", "orders"); tables != 0 || columns != 0 {
		t.Fatalf("empty store counts = %d/%d, want 0/0", tables, columns)
	}
	if got := list("inst1", "orders"); len(got) != 0 {
		t.Fatalf("empty store tables = %+v, want none", got)
	}

	t.Run("stores tables columns and classifications", func(t *testing.T) {
		snapshot := []InventoryTable{
			inventoryTable("sales", "items",
				InventoryColumn{Name: "sku", Ordinal: 1, DataType: "nvarchar", Nullable: false}),
			inventoryTable("dbo", "orders",
				InventoryColumn{
					Name: "id", Ordinal: 1, DataType: "int", Nullable: false,
				},
				InventoryColumn{
					Name: "total", Ordinal: 2, DataType: "money", Nullable: true, IsComputed: true,
					SensitivityLabel: "Confidential", SensitivityInformationType: "Financial", SensitivityRank: "5",
				}),
		}
		if err := st.ReplaceInventory(ctx, "inst1", "orders", snapshot, at); err != nil {
			t.Fatal(err)
		}
		if tables, columns := counts("inst1", "orders"); tables != 2 || columns != 3 {
			t.Fatalf("counts = %d/%d, want 2/3", tables, columns)
		}
		want := []InventoryTable{
			inventoryTable("dbo", "orders",
				InventoryColumn{
					Name: "id", Ordinal: 1, DataType: "int", Nullable: false,
				},
				InventoryColumn{
					Name: "total", Ordinal: 2, DataType: "money", Nullable: true, IsComputed: true,
					SensitivityLabel: "Confidential", SensitivityInformationType: "Financial", SensitivityRank: "5",
				}),
			inventoryTable("sales", "items",
				InventoryColumn{Name: "sku", Ordinal: 1, DataType: "nvarchar", Nullable: false}),
		}
		if got := list("inst1", "orders"); !reflect.DeepEqual(got, want) {
			t.Fatalf("tables = %+v, want %+v", got, want)
		}
		rows, err := st.db.QueryContext(ctx, `SELECT updated_at FROM inventory_tables
			WHERE instance_id = ? AND database_name = ?`, "inst1", "orders")
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		for rows.Next() {
			var got string
			if err := rows.Scan(&got); err != nil {
				t.Fatal(err)
			}
			if got != at.Format(timeLayout) {
				t.Fatalf("updated_at = %q, want %q", got, at.Format(timeLayout))
			}
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
	})

	t.Run("second snapshot replaces old tables", func(t *testing.T) {
		next := []InventoryTable{
			inventoryTable("dbo", "customers",
				InventoryColumn{Name: "email", Ordinal: 1, DataType: "nvarchar", Nullable: false}),
		}
		if err := st.ReplaceInventory(ctx, "inst1", "orders", next, at.Add(time.Hour)); err != nil {
			t.Fatal(err)
		}
		if tables, columns := counts("inst1", "orders"); tables != 1 || columns != 1 {
			t.Fatalf("counts = %d/%d, want 1/1", tables, columns)
		}
		if got := list("inst1", "orders"); !reflect.DeepEqual(got, next) {
			t.Fatalf("tables = %+v, want %+v", got, next)
		}
	})

	t.Run("empty snapshot clears the database", func(t *testing.T) {
		if err := st.ReplaceInventory(ctx, "inst1", "orders", nil, at.Add(2*time.Hour)); err != nil {
			t.Fatal(err)
		}
		if tables, columns := counts("inst1", "orders"); tables != 0 || columns != 0 {
			t.Fatalf("counts = %d/%d, want 0/0", tables, columns)
		}
		if got := list("inst1", "orders"); len(got) != 0 {
			t.Fatalf("tables = %+v, want none", got)
		}
	})

	t.Run("isolates databases and instances", func(t *testing.T) {
		orders := []InventoryTable{inventoryTable("dbo", "orders",
			InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}
		sales := []InventoryTable{inventoryTable("dbo", "sales",
			InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}
		other := []InventoryTable{inventoryTable("dbo", "other",
			InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}
		for _, seed := range []struct {
			instance, database string
			tables             []InventoryTable
		}{
			{"inst1", "orders", orders},
			{"inst1", "sales", sales},
			{"inst2", "orders", other},
		} {
			if err := st.ReplaceInventory(ctx, seed.instance, seed.database, seed.tables, at); err != nil {
				t.Fatal(err)
			}
		}
		replacement := []InventoryTable{inventoryTable("dbo", "returns",
			InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}
		if err := st.ReplaceInventory(ctx, "inst1", "orders", replacement, at.Add(time.Hour)); err != nil {
			t.Fatal(err)
		}
		if got := list("inst1", "orders"); !reflect.DeepEqual(got, replacement) {
			t.Fatalf("replaced tables = %+v, want %+v", got, replacement)
		}
		if got := list("inst1", "sales"); !reflect.DeepEqual(got, sales) {
			t.Fatalf("other database changed: %+v, want %+v", got, sales)
		}
		if got := list("inst2", "orders"); !reflect.DeepEqual(got, other) {
			t.Fatalf("other instance changed: %+v, want %+v", got, other)
		}
	})

	t.Run("lists database summaries and checks table existence", func(t *testing.T) {
		summaryStore := openInventoryTestStore(t)
		at1 := time.Date(2026, 7, 8, 10, 0, 0, 0, time.UTC)
		at2 := at1.Add(time.Hour)
		empty, err := summaryStore.ListInventoryDatabases(ctx)
		if err != nil {
			t.Fatal(err)
		}
		if len(empty) != 0 {
			t.Fatalf("empty summaries = %+v, want none", empty)
		}
		seeds := []struct {
			instance, database string
			at                 time.Time
			tables             []InventoryTable
		}{
			{"inst2", "db1", at2, []InventoryTable{inventoryTable("dbo", "t",
				InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}},
			{"inst1", "orders", at1, []InventoryTable{
				inventoryTable("dbo", "orders",
					InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"},
					InventoryColumn{Name: "total", Ordinal: 2, DataType: "money"}),
				inventoryTable("sales", "items",
					InventoryColumn{Name: "sku", Ordinal: 1, DataType: "nvarchar"}),
			}},
			{"inst1", "sales", at2, []InventoryTable{inventoryTable("dbo", "invoices",
				InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}},
		}
		for _, seed := range seeds {
			if err := summaryStore.ReplaceInventory(ctx, seed.instance, seed.database, seed.tables, seed.at); err != nil {
				t.Fatal(err)
			}
		}
		got, err := summaryStore.ListInventoryDatabases(ctx)
		if err != nil {
			t.Fatal(err)
		}
		want := []InventoryDatabase{
			{InstanceID: "inst1", DatabaseName: "orders", Tables: 2, Columns: 3, UpdatedAt: at1, Status: DatabaseUnknown},
			{InstanceID: "inst1", DatabaseName: "sales", Tables: 1, Columns: 1, UpdatedAt: at2, Status: DatabaseUnknown},
			{InstanceID: "inst2", DatabaseName: "db1", Tables: 1, Columns: 1, UpdatedAt: at2, Status: DatabaseUnknown},
		}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("summaries = %+v, want %+v", got, want)
		}
		existsCases := []struct {
			instance, database, schema, table string
			want                              bool
		}{
			{"inst1", "orders", "dbo", "orders", true},
			{"inst1", "orders", "sales", "items", true},
			{"inst1", "orders", "dbo", "items", false},
			{"inst2", "orders", "dbo", "orders", false},
			{"inst1", "missing", "dbo", "orders", false},
		}
		for _, tc := range existsCases {
			got, err := summaryStore.InventoryTableExists(ctx, tc.instance, tc.database, tc.schema, tc.table)
			if err != nil {
				t.Fatal(err)
			}
			if got != tc.want {
				t.Errorf("exists %s/%s/%s.%s = %v, want %v", tc.instance, tc.database, tc.schema, tc.table, got, tc.want)
			}
		}
	})

	t.Run("failed replacement leaves previous snapshot intact", func(t *testing.T) {
		previous := []InventoryTable{inventoryTable("dbo", "keep",
			InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"})}
		if err := st.ReplaceInventory(ctx, "inst1", "orders", previous, at); err != nil {
			t.Fatal(err)
		}
		duplicate := []InventoryTable{
			inventoryTable("dbo", "dup", InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"}),
			inventoryTable("dbo", "dup", InventoryColumn{Name: "id", Ordinal: 1, DataType: "int"}),
		}
		if err := st.ReplaceInventory(ctx, "inst1", "orders", duplicate, at.Add(time.Hour)); err == nil {
			t.Fatal("duplicate table keys accepted")
		}
		if got := list("inst1", "orders"); !reflect.DeepEqual(got, previous) {
			t.Fatalf("failed replace changed snapshot: %+v, want %+v", got, previous)
		}
		if tables, columns := counts("inst1", "orders"); tables != 1 || columns != 1 {
			t.Fatalf("counts after rollback = %d/%d, want 1/1", tables, columns)
		}
	})
}
