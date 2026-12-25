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
	if row.ObjectType != FollowedObjectTable {
		t.Fatalf("object_type = %q, want %q", row.ObjectType, FollowedObjectTable)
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

	for _, bad := range [][]string{{"SELECT", "TRUNCATE"}, {""}} {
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

	// Omitting actions keeps the stored ones: the column is kept for old rows.
	kept, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers",
		Label: "pii", CreatedAt: t1, UpdatedAt: t1,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(kept.Actions, []string{"DELETE"}) || kept.Label != "pii" || kept.ObjectType != FollowedObjectTable {
		t.Fatalf("upsert without actions = %+v, want previous actions and kind preserved", kept)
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

func TestFollowedProcedureAndOptionalActions(t *testing.T) {
	ctx := context.Background()
	st := openInventoryTestStore(t)
	t0 := time.Date(2026, 8, 1, 10, 0, 0, 0, time.UTC)

	// A procedure is followed by kind only; no inventory row is required.
	proc, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "sp_orders",
		ObjectType: FollowedObjectProcedure, Label: "execs", CreatedAt: t0, UpdatedAt: t0,
	})
	if err != nil {
		t.Fatal(err)
	}
	if proc.ObjectType != FollowedObjectProcedure || proc.Actions == nil || len(proc.Actions) != 0 ||
		proc.Status != FollowedStatusPending || proc.EventsSinceFollowed != 0 {
		t.Fatalf("procedure follow = %+v, want procedure kind with empty actions and pending coverage", proc)
	}

	// A table follow without actions is accepted and stores an empty list.
	tbl, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "orders",
		CreatedAt: t0, UpdatedAt: t0,
	})
	if err != nil {
		t.Fatal(err)
	}
	if tbl.ObjectType != FollowedObjectTable || tbl.Actions == nil || len(tbl.Actions) != 0 {
		t.Fatalf("table follow without actions = %+v, want table kind with empty actions", tbl)
	}

	// Unknown kinds are rejected and leave the stored rows unchanged.
	if _, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "sp_orders",
		ObjectType: "view", Label: "broken", CreatedAt: t0, UpdatedAt: t0,
	}); !errors.Is(err, ErrInvalidFollowedObjectType) {
		t.Fatalf("invalid kind err = %v, want ErrInvalidFollowedObjectType", err)
	}
	beforeEvents, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatal(err)
	}
	if len(beforeEvents) != 2 || beforeEvents[0].ObjectType != FollowedObjectTable || beforeEvents[0].Label != "" ||
		beforeEvents[1].ObjectType != FollowedObjectProcedure || beforeEvents[1].Label != "execs" {
		t.Fatalf("rejected upsert changed stored rows: %+v", beforeEvents)
	}

	insertCoverageEvent(t, st, "pre", "inst1", "orders", "dbo.sp_orders", "EXECUTE", "old", t0.Add(-time.Second), 1)
	insertCoverageEvent(t, st, "exec1", "inst1", "orders", "dbo.sp_orders", "EXECUTE", "sa", t0, 2)
	insertCoverageEvent(t, st, "exec2", "inst1", "orders", "dbo.SP_ORDERS", "EXECUTE", "sa", t0.Add(time.Second), 3)
	insertCoverageEvent(t, st, "alter", "inst1", "orders", "dbo.sp_orders", "ALTER_PROCEDURE", "ddl", t0.Add(2*time.Second), 4)
	insertCoverageEvent(t, st, "other", "inst1", "orders", "dbo.sp_orders_v2", "EXECUTE", "sa", t0.Add(3*time.Second), 5)
	insertCoverageEvent(t, st, "table", "inst1", "orders", "dbo.orders", "SELECT", "sa", t0, 6)

	rows, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatal(err)
	}
	if len(rows) != 2 {
		t.Fatalf("rows = %+v", rows)
	}
	if rows[0].ObjectType != FollowedObjectTable || rows[0].Status != FollowedStatusCovered || rows[0].EventsSinceFollowed != 1 {
		t.Fatalf("table coverage = %+v", rows[0])
	}
	if rows[1].ObjectType != FollowedObjectProcedure || rows[1].Status != FollowedStatusCovered ||
		rows[1].EventsSinceFollowed != 3 || !rows[1].LastEventAt.Equal(t0.Add(2*time.Second)) {
		t.Fatalf("procedure coverage = %+v, want covered by EXECUTE/ALTER events since follow", rows[1])
	}

	summary, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "sp_orders", "1h", t0.Add(time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	if summary.Events != 4 || !summary.LastEventAt.Equal(t0.Add(2*time.Second)) {
		t.Fatalf("procedure summary = %+v, want 4 events (pre + 2 EXECUTE + ALTER_PROCEDURE)", summary)
	}
	wantActions := []TableActionCount{{"EXECUTE", 3}, {"ALTER_PROCEDURE", 1}}
	if !reflect.DeepEqual(summary.ByAction, wantActions) {
		t.Fatalf("by_action = %+v, want %+v", summary.ByAction, wantActions)
	}
	wantPrincipals := []TablePrincipalCount{{"sa", 2}, {"ddl", 1}, {"old", 1}}
	if !reflect.DeepEqual(summary.ByPrincipal, wantPrincipals) {
		t.Fatalf("by_principal = %+v, want %+v", summary.ByPrincipal, wantPrincipals)
	}
}
