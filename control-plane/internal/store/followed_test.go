package store

import (
	"context"
	"errors"
	"reflect"
	"testing"
	"time"
)

func TestFollowedTablesUpsertListDeleteAndIsolation(t *testing.T) {
	ctx := context.Background()
	st := openInventoryTestStore(t)
	t0 := time.Date(2026, 7, 9, 10, 11, 12, 0, time.UTC)
	t1 := t0.Add(time.Hour)

	row, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers",
		Actions: []string{"select", "UPDATE", "SELECT"}, Label: "vip", CreatedAt: t0, UpdatedAt: t0,
	})
	if err != nil {
		t.Fatal(err)
	}
	if want := []string{"SELECT", "UPDATE"}; !reflect.DeepEqual(row.Actions, want) {
		t.Fatalf("actions = %v, want %v", row.Actions, want)
	}
	if row.Label != "vip" || !row.CreatedAt.Equal(t0) || !row.UpdatedAt.Equal(t0) {
		t.Fatalf("row = %+v", row)
	}
	var rawActions, rawLabel, rawCreated string
	if err := st.db.QueryRowContext(ctx, `SELECT actions, label, created_at FROM followed_tables
		WHERE instance_id = ? AND database_name = ? AND schema_name = ? AND table_name = ?`,
		"inst1", "orders", "dbo", "customers").Scan(&rawActions, &rawLabel, &rawCreated); err != nil {
		t.Fatal(err)
	}
	if rawActions != "SELECT,UPDATE" {
		t.Fatalf("stored actions = %q, want sorted uppercase CSV", rawActions)
	}
	if rawLabel != "vip" || rawCreated != t0.Format(timeLayout) {
		t.Fatalf("stored row = %q %q", rawLabel, rawCreated)
	}

	updated, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers",
		Actions: []string{"delete"}, Label: "pii", CreatedAt: t1, UpdatedAt: t1,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !updated.CreatedAt.Equal(t0) || !updated.UpdatedAt.Equal(t1) {
		t.Fatalf("created/updated = %v/%v, want %v/%v", updated.CreatedAt, updated.UpdatedAt, t0, t1)
	}
	if want := []string{"DELETE"}; !reflect.DeepEqual(updated.Actions, want) || updated.Label != "pii" {
		t.Fatalf("updated = %+v", updated)
	}

	for _, bad := range [][]string{nil, {}, {"SELECT", "TRUNCATE"}, {""}} {
		if _, err := st.UpsertFollowedTable(ctx, FollowedTable{
			InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers",
			Actions: bad, Label: "broken", CreatedAt: t1, UpdatedAt: t1,
		}); !errors.Is(err, ErrInvalidFollowedAction) {
			t.Errorf("actions %v err = %v, want ErrInvalidFollowedAction", bad, err)
		}
	}
	afterBad, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatal(err)
	}
	if len(afterBad) != 1 || afterBad[0].Label != "pii" || !reflect.DeepEqual(afterBad[0].Actions, []string{"DELETE"}) {
		t.Fatalf("rejected upserts changed stored row: %+v", afterBad)
	}

	seeds := []FollowedTable{
		{InstanceID: "inst2", DatabaseName: "orders", SchemaName: "dbo", TableName: "a", Actions: []string{"INSERT"}},
		{InstanceID: "inst1", DatabaseName: "sales", SchemaName: "dbo", TableName: "b", Actions: []string{"SELECT"}},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "sales", TableName: "z", Actions: []string{"UPDATE"}},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "alpha", Actions: []string{"DELETE"}},
	}
	for _, seed := range seeds {
		if _, err := st.UpsertFollowedTable(ctx, seed); err != nil {
			t.Fatal(err)
		}
	}
	all, err := st.ListFollowedTables(ctx)
	if err != nil {
		t.Fatal(err)
	}
	var keys []string
	for _, ft := range all {
		keys = append(keys, ft.InstanceID+"/"+ft.DatabaseName+"/"+ft.SchemaName+"."+ft.TableName)
	}
	wantKeys := []string{
		"inst1/orders/dbo.alpha",
		"inst1/orders/dbo.customers",
		"inst1/orders/sales.z",
		"inst1/sales/dbo.b",
		"inst2/orders/dbo.a",
	}
	if !reflect.DeepEqual(keys, wantKeys) {
		t.Fatalf("list keys = %v, want %v", keys, wantKeys)
	}
	orders, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatal(err)
	}
	if len(orders) != 3 || orders[0].TableName != "alpha" || orders[1].TableName != "customers" || orders[2].TableName != "z" {
		t.Fatalf("inst1/orders = %+v", orders)
	}
	other, err := st.ListFollowedTablesForDatabase(ctx, "inst2", "orders")
	if err != nil {
		t.Fatal(err)
	}
	if len(other) != 1 || other[0].TableName != "a" {
		t.Fatalf("inst2/orders = %+v", other)
	}

	if err := st.DeleteFollowedTable(ctx, "inst1", "orders", "dbo", "customers"); err != nil {
		t.Fatal(err)
	}
	if err := st.DeleteFollowedTable(ctx, "inst1", "orders", "dbo", "customers"); !errors.Is(err, ErrFollowedTableNotFound) {
		t.Fatalf("second delete err = %v, want ErrFollowedTableNotFound", err)
	}
	remaining, err := st.ListFollowedTables(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(remaining) != 4 {
		t.Fatalf("remaining = %d rows, want 4", len(remaining))
	}
	for _, ft := range remaining {
		if ft.InstanceID == "inst1" && ft.DatabaseName == "orders" && ft.TableName == "customers" {
			t.Fatal("deleted row still listed")
		}
	}
}
