package store

import (
	"context"
	"reflect"
	"testing"
	"time"
)

func insertCoverageEvent(t *testing.T, st *Store, id, instance, database, object, action, principal string, at time.Time, seq uint64) {
	t.Helper()
	db := database
	obj := object
	if err := st.Insert(context.Background(), Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance,
		DatabaseName: &db, Engine: "sqlserver", Category: "dml", Action: action,
		Principal: principal, ObjectName: &obj, Success: true, Severity: "info",
		SessionID: "sess", SequenceNo: seq, Raw: `{}`,
	}); err != nil {
		t.Fatalf("insert event %s: %v", id, err)
	}
}

func TestFollowedTableCoverageStatusTransitionsAndIsolation(t *testing.T) {
	ctx := context.Background()
	st := openInventoryTestStore(t)
	t0 := time.Date(2026, 8, 1, 10, 0, 0, 0, time.UTC)

	follows := []FollowedTable{
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers", Actions: []string{"SELECT"}, CreatedAt: t0, UpdatedAt: t0},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "orders", Actions: []string{"INSERT"}, CreatedAt: t0, UpdatedAt: t0},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "sales", TableName: "customers", Actions: []string{"SELECT"}, CreatedAt: t0, UpdatedAt: t0},
		{InstanceID: "inst1", DatabaseName: "sales", SchemaName: "dbo", TableName: "customers", Actions: []string{"SELECT"}, CreatedAt: t0, UpdatedAt: t0},
		{InstanceID: "inst2", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers", Actions: []string{"SELECT"}, CreatedAt: t0, UpdatedAt: t0},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "late", Actions: []string{"SELECT"}, CreatedAt: t0, UpdatedAt: t0},
	}
	for _, ft := range follows {
		if _, err := st.UpsertFollowedTable(ctx, ft); err != nil {
			t.Fatalf("upsert %+v: %v", ft, err)
		}
	}

	// Events before followed_at must never cover a table.
	insertCoverageEvent(t, st, "pre-customers", "inst1", "orders", "dbo.customers", "SELECT", "old", t0.Add(-time.Second), 1)
	insertCoverageEvent(t, st, "pre-late", "inst1", "orders", "dbo.late", "SELECT", "old", t0.Add(-time.Second), 2)

	byKey := func(rows []FollowedTable) map[string]FollowedTable {
		t.Helper()
		out := make(map[string]FollowedTable, len(rows))
		for _, row := range rows {
			out[row.InstanceID+"/"+row.DatabaseName+"/"+row.SchemaName+"."+row.TableName] = row
		}
		return out
	}
	assertPending := func(t *testing.T, rows []FollowedTable) {
		t.Helper()
		for _, row := range rows {
			if row.Status != FollowedStatusPending || row.EventsSinceFollowed != 0 || !row.LastEventAt.IsZero() {
				t.Errorf("%s/%s/%s.%s coverage = status %q events %d last %v, want pending/0/zero",
					row.InstanceID, row.DatabaseName, row.SchemaName, row.TableName,
					row.Status, row.EventsSinceFollowed, row.LastEventAt)
			}
		}
	}

	initial, err := st.ListFollowedTables(ctx)
	if err != nil {
		t.Fatalf("list initial: %v", err)
	}
	if len(initial) != len(follows) {
		t.Fatalf("initial rows = %d, want %d", len(initial), len(follows))
	}
	assertPending(t, initial)
	initialOrders, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatalf("list initial database: %v", err)
	}
	assertPending(t, initialOrders)

	// Post-follow events. The isolation rows match other instances, databases
	// or schemas but must not leak into the inst1/orders/dbo.customers coverage.
	insertCoverageEvent(t, st, "cust-boundary", "inst1", "orders", "DBO.CUSTOMERS", "UPDATE", "bob", t0, 3)
	insertCoverageEvent(t, st, "orders-hit", "inst1", "orders", "dbo.orders", "INSERT", "sa", t0.Add(time.Second), 4)
	insertCoverageEvent(t, st, "cust-latest", "inst1", "orders", "dbo.customers", "SELECT", "sa", t0.Add(2*time.Second), 5)
	insertCoverageEvent(t, st, "other-schema", "inst1", "orders", "sales.customers", "SELECT", "x", t0.Add(3*time.Second), 6)
	insertCoverageEvent(t, st, "other-db", "inst1", "sales", "dbo.customers", "SELECT", "x", t0.Add(4*time.Second), 7)
	insertCoverageEvent(t, st, "other-instance", "inst2", "orders", "dbo.customers", "SELECT", "x", t0.Add(5*time.Second), 1)
	insertCoverageEvent(t, st, "similar-name", "inst1", "orders", "dbo.customers_archive", "SELECT", "x", t0.Add(6*time.Second), 8)

	rows, err := st.ListFollowedTables(ctx)
	if err != nil {
		t.Fatalf("list covered: %v", err)
	}
	got := byKey(rows)
	type wantCoverage struct {
		status string
		events int64
		last   time.Time
	}
	wants := map[string]wantCoverage{
		"inst1/orders/dbo.customers":   {FollowedStatusCovered, 2, t0.Add(2 * time.Second)},
		"inst1/orders/dbo.orders":      {FollowedStatusCovered, 1, t0.Add(time.Second)},
		"inst1/orders/sales.customers": {FollowedStatusCovered, 1, t0.Add(3 * time.Second)},
		"inst1/sales/dbo.customers":    {FollowedStatusCovered, 1, t0.Add(4 * time.Second)},
		"inst2/orders/dbo.customers":   {FollowedStatusCovered, 1, t0.Add(5 * time.Second)},
		"inst1/orders/dbo.late":        {FollowedStatusPending, 0, time.Time{}},
	}
	for key, want := range wants {
		row, ok := got[key]
		if !ok {
			t.Fatalf("missing followed row %s", key)
		}
		if row.Status != want.status || row.EventsSinceFollowed != want.events || !row.LastEventAt.Equal(want.last) {
			t.Errorf("%s = status %q events %d last %v, want %s/%d/%v",
				key, row.Status, row.EventsSinceFollowed, row.LastEventAt, want.status, want.events, want.last)
		}
	}

	ordersRows, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatalf("list covered database: %v", err)
	}
	ordersGot := byKey(ordersRows)
	if len(ordersRows) != 4 {
		t.Fatalf("inst1/orders rows = %d, want 4", len(ordersRows))
	}
	for _, key := range []string{"inst1/orders/dbo.customers", "inst1/orders/dbo.late", "inst1/orders/dbo.orders", "inst1/orders/sales.customers"} {
		want := wants[key]
		row, ok := ordersGot[key]
		if !ok {
			t.Fatalf("database list missing %s", key)
		}
		if row.Status != want.status || row.EventsSinceFollowed != want.events || !row.LastEventAt.Equal(want.last) {
			t.Errorf("database list %s = status %q events %d last %v, want %s/%d/%v",
				key, row.Status, row.EventsSinceFollowed, row.LastEventAt, want.status, want.events, want.last)
		}
	}

	// Updating actions/label preserves created_at, so coverage stays based on
	// the original follow time.
	updated, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "customers",
		Actions: []string{"DELETE"}, Label: "updated", CreatedAt: t0.Add(time.Hour), UpdatedAt: t0.Add(time.Hour),
	})
	if err != nil {
		t.Fatalf("update followed: %v", err)
	}
	if !updated.CreatedAt.Equal(t0) || updated.Status != FollowedStatusCovered ||
		updated.EventsSinceFollowed != 2 || !updated.LastEventAt.Equal(t0.Add(2*time.Second)) {
		t.Fatalf("updated coverage = %+v", updated)
	}

	// Following a new table now only counts events from now on.
	t1 := t0.Add(10 * time.Second)
	if _, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "fresh",
		Actions: []string{"SELECT"}, CreatedAt: t1, UpdatedAt: t1,
	}); err != nil {
		t.Fatalf("follow fresh: %v", err)
	}
	insertCoverageEvent(t, st, "fresh-before", "inst1", "orders", "dbo.fresh", "SELECT", "sa", t1.Add(-time.Second), 9)
	freshRows, err := st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatalf("list fresh: %v", err)
	}
	for _, row := range freshRows {
		if row.TableName == "fresh" {
			if row.Status != FollowedStatusPending || row.EventsSinceFollowed != 0 || !row.LastEventAt.IsZero() {
				t.Fatalf("fresh coverage = %+v, want pending", row)
			}
		}
	}
	insertCoverageEvent(t, st, "fresh-after", "inst1", "orders", "dbo.fresh", "SELECT", "sa", t1, 10)
	freshRows, err = st.ListFollowedTablesForDatabase(ctx, "inst1", "orders")
	if err != nil {
		t.Fatalf("list fresh after: %v", err)
	}
	found := false
	for _, row := range freshRows {
		if row.TableName == "fresh" {
			found = true
			if row.Status != FollowedStatusCovered || row.EventsSinceFollowed != 1 || !row.LastEventAt.Equal(t1) {
				t.Fatalf("fresh coverage after event = %+v", row)
			}
		}
	}
	if !found {
		t.Fatal("fresh followed table not listed")
	}
}

func TestUnicodeTableCoverageAndSummary(t *testing.T) {
	ctx := t.Context()
	st := openInventoryTestStore(t)
	at := time.Date(2026, 8, 1, 10, 0, 0, 0, time.UTC)
	if _, err := st.UpsertFollowedTable(ctx, FollowedTable{
		InstanceID: "i1", DatabaseName: "db1", SchemaName: "dbo", TableName: "Órdenes",
		Actions: []string{"SELECT"}, CreatedAt: at, UpdatedAt: at,
	}); err != nil {
		t.Fatal(err)
	}

	insertCoverageEvent(t, st, "before", "i1", "db1", "dbo.Órdenes", "SELECT", "ana", at.Add(-time.Second), 1)
	insertCoverageEvent(t, st, "boundary", "i1", "db1", "DBO.ÓRDENES", "SELECT", "ana", at, 2)
	last := at.Add(time.Second)
	insertCoverageEvent(t, st, "latest", "i1", "db1", "dbo.órdenes", "UPDATE", "bob", last, 3)
	now := last.Add(time.Minute)
	insertCoverageEvent(t, st, "schema", "i1", "db1", "sales.Órdenes", "SELECT", "x", now, 4)
	insertCoverageEvent(t, st, "database", "i1", "db2", "dbo.órdenes", "SELECT", "x", now, 5)
	insertCoverageEvent(t, st, "instance", "i2", "db1", "dbo.Órdenes", "SELECT", "x", now, 1)
	insertCoverageEvent(t, st, "accent", "i1", "db1", "dbo.Ordenes", "SELECT", "x", now, 6)

	rows, err := st.ListFollowedTablesForDatabase(ctx, "i1", "db1")
	if err != nil {
		t.Fatal(err)
	}
	if len(rows) != 1 || rows[0].Status != FollowedStatusCovered || rows[0].EventsSinceFollowed != 2 || !rows[0].LastEventAt.Equal(last) {
		t.Errorf("coverage = %+v, want the two events since follow, latest %v", rows, last)
	}

	// Unlike coverage the summary includes the in-range event before the follow.
	want := TableEventSummary{
		Range: "1h", Events: 3, LastEventAt: last,
		ByAction:    []TableActionCount{{"SELECT", 2}, {"UPDATE", 1}},
		ByPrincipal: []TablePrincipalCount{{"ana", 2}, {"bob", 1}},
	}
	for _, name := range []string{"Órdenes", "órdenes"} {
		t.Run(name, func(t *testing.T) {
			got, err := st.TableSummary(ctx, "i1", "db1", "dbo", name, "1h", now)
			if err != nil || !reflect.DeepEqual(got, want) {
				t.Fatalf("summary = %+v, %v; want %+v", got, err, want)
			}
		})
	}
}

func TestTableSummaryRangesGroupingOrderingAndTop10(t *testing.T) {
	ctx := context.Background()
	st := openInventoryTestStore(t)
	now := time.Date(2026, 8, 1, 12, 0, 0, 0, time.UTC)
	seq := uint64(0)
	add := func(id, instance, database, object, action, principal string, at time.Time) {
		seq++
		insertCoverageEvent(t, st, id, instance, database, object, action, principal, at, seq)
	}

	add("e1", "inst1", "orders", "dbo.Clientes", "SELECT", "sa", now.Add(-2*time.Hour))
	add("e2", "inst1", "orders", "dbo.Clientes", "SELECT", "sa", now.Add(-time.Hour))
	add("e3", "inst1", "orders", "dbo.Clientes", "UPDATE", "bob", now.Add(-30*time.Minute))
	add("e4", "inst1", "orders", "dbo.Clientes", "DELETE", "sa", now.Add(-10*time.Minute))
	add("e5", "inst1", "orders", "dbo.Clientes", "INSERT", "carol", now.Add(-7*24*time.Hour))
	add("e6", "inst1", "orders", "dbo.Clientes", "SELECT", "old", now.Add(-7*24*time.Hour-time.Second))
	add("e7", "inst1", "orders", "dbo.Clientes", "SELECT", "ancient", now.Add(-31*24*time.Hour))
	add("e8", "inst1", "orders", "dbo.Clientes", "UPDATE", "zed", now)
	// Same object name but other database, schema, instance or longer name.
	add("i1", "inst1", "other", "dbo.Clientes", "SELECT", "isol1", now.Add(-5*time.Minute))
	add("i2", "inst1", "orders", "sales.Clientes", "SELECT", "isol2", now.Add(-5*time.Minute))
	add("i3", "inst2", "orders", "dbo.Clientes", "SELECT", "isol3", now.Add(-5*time.Minute))
	add("i4", "inst1", "orders", "dbo.ClientesExtra", "SELECT", "isol4", now.Add(-5*time.Minute))

	type countPair struct {
		key   string
		count int64
	}
	tests := []struct {
		name        string
		rng         string
		wantEvents  int64
		wantActions []countPair
		wantPrins   []countPair
	}{
		{
			name: "1h boundary includes exact cutoff and now", rng: "1h", wantEvents: 4,
			wantActions: []countPair{{"UPDATE", 2}, {"DELETE", 1}, {"SELECT", 1}},
			wantPrins:   []countPair{{"sa", 2}, {"bob", 1}, {"zed", 1}},
		},
		{
			name: "24h", rng: "24h", wantEvents: 5,
			wantActions: []countPair{{"SELECT", 2}, {"UPDATE", 2}, {"DELETE", 1}},
			wantPrins:   []countPair{{"sa", 3}, {"bob", 1}, {"zed", 1}},
		},
		{
			name: "7d boundary includes exact cutoff", rng: "7d", wantEvents: 6,
			wantActions: []countPair{{"SELECT", 2}, {"UPDATE", 2}, {"DELETE", 1}, {"INSERT", 1}},
			wantPrins:   []countPair{{"sa", 3}, {"bob", 1}, {"carol", 1}, {"zed", 1}},
		},
		{
			name: "30d", rng: "30d", wantEvents: 7,
			wantActions: []countPair{{"SELECT", 3}, {"UPDATE", 2}, {"DELETE", 1}, {"INSERT", 1}},
			wantPrins:   []countPair{{"sa", 3}, {"bob", 1}, {"carol", 1}, {"old", 1}, {"zed", 1}},
		},
		{
			name: "all", rng: "all", wantEvents: 8,
			wantActions: []countPair{{"SELECT", 4}, {"UPDATE", 2}, {"DELETE", 1}, {"INSERT", 1}},
			wantPrins:   []countPair{{"sa", 3}, {"ancient", 1}, {"bob", 1}, {"carol", 1}, {"old", 1}, {"zed", 1}},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			summary, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "Clientes", tt.rng, now)
			if err != nil {
				t.Fatalf("summary: %v", err)
			}
			if summary.Range != tt.rng || summary.Events != tt.wantEvents {
				t.Fatalf("summary range/events = %q/%d, want %q/%d", summary.Range, summary.Events, tt.rng, tt.wantEvents)
			}
			if !summary.LastEventAt.Equal(now) {
				t.Fatalf("last_event_at = %v, want %v", summary.LastEventAt, now)
			}
			var gotActions []countPair
			for _, a := range summary.ByAction {
				gotActions = append(gotActions, countPair{a.Action, a.Count})
			}
			if !reflect.DeepEqual(gotActions, tt.wantActions) {
				t.Fatalf("by_action = %+v, want %+v", gotActions, tt.wantActions)
			}
			var gotPrins []countPair
			for _, p := range summary.ByPrincipal {
				gotPrins = append(gotPrins, countPair{p.Principal, p.Count})
			}
			if !reflect.DeepEqual(gotPrins, tt.wantPrins) {
				t.Fatalf("by_principal = %+v, want %+v", gotPrins, tt.wantPrins)
			}
		})
	}

	t.Run("default range is 24h", func(t *testing.T) {
		summary, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "Clientes", "", now)
		if err != nil {
			t.Fatalf("summary: %v", err)
		}
		if summary.Range != "24h" || summary.Events != 5 {
			t.Fatalf("default summary = range %q events %d, want 24h/5", summary.Range, summary.Events)
		}
	})

	t.Run("invalid range rejected", func(t *testing.T) {
		if _, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "Clientes", "2h", now); err == nil {
			t.Fatal("invalid range accepted")
		}
		if ValidTableSummaryRange("2h") || !ValidTableSummaryRange("1h") || !ValidTableSummaryRange("all") {
			t.Fatal("ValidTableSummaryRange mismatch")
		}
	})

	t.Run("unfollowed empty table yields zero summary and non-nil slices", func(t *testing.T) {
		summary, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "Nunca", "24h", now)
		if err != nil {
			t.Fatalf("summary: %v", err)
		}
		if summary.Events != 0 || !summary.LastEventAt.IsZero() {
			t.Fatalf("empty summary = %+v", summary)
		}
		if summary.ByAction == nil || len(summary.ByAction) != 0 || summary.ByPrincipal == nil || len(summary.ByPrincipal) != 0 {
			t.Fatalf("empty summary slices = %+v, want non-nil empty", summary)
		}
	})

	t.Run("top 10 principals ordered by count desc then principal asc", func(t *testing.T) {
		for i := 0; i < 3; i++ {
			add("topa"+string(rune('0'+i)), "inst1", "orders", "dbo.Top", "SELECT", "topA", now.Add(-time.Minute))
		}
		for i := 0; i < 2; i++ {
			add("topb"+string(rune('0'+i)), "inst1", "orders", "dbo.Top", "SELECT", "topB", now.Add(-time.Minute))
		}
		for i := 1; i <= 12; i++ {
			name := "p" + string([]byte{'0' + byte(i/10), '0' + byte(i%10)})
			add("topp"+name, "inst1", "orders", "dbo.Top", "SELECT", name, now.Add(-time.Minute))
		}
		summary, err := st.TableSummary(ctx, "inst1", "orders", "dbo", "Top", "1h", now)
		if err != nil {
			t.Fatalf("top summary: %v", err)
		}
		if summary.Events != 17 {
			t.Fatalf("top events = %d, want 17", summary.Events)
		}
		want := []string{"topA", "topB", "p01", "p02", "p03", "p04", "p05", "p06", "p07", "p08"}
		got := make([]string, 0, len(summary.ByPrincipal))
		for _, p := range summary.ByPrincipal {
			got = append(got, p.Principal)
		}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("top principals = %v, want %v", got, want)
		}
		if summary.ByPrincipal[0].Count != 3 || summary.ByPrincipal[1].Count != 2 || summary.ByPrincipal[2].Count != 1 {
			t.Fatalf("top counts = %+v", summary.ByPrincipal)
		}
	})
}
