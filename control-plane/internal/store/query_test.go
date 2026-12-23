package store_test

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func filterEvent(id, instance string, db *string, category, action string, seq uint64) store.Event {
	return store.Event{
		ID:           id,
		OccurredAt:   time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC).Add(time.Duration(seq) * time.Second),
		ReceivedAt:   time.Date(2026, 2, 1, 10, 5, 0, 0, time.UTC),
		InstanceID:   instance,
		DatabaseName: db,
		Engine:       "sql_server",
		Category:     category,
		Action:       action,
		Principal:    "alice",
		ClientHost:   strPtr("10.0.0.5"),
		Success:      true,
		Severity:     "info",
		SessionID:    "sess",
		SequenceNo:   seq,
		Raw:          `{}`,
	}
}

func seedFilterEvents(t *testing.T) *store.Store {
	t.Helper()
	s, _ := openTemp(t)
	ctx := context.Background()
	events := []store.Event{
		filterEvent("e3", "i1", nil, "login", "LOGIN_SUCCESS", 3),
		filterEvent("e1", "i1", strPtr("db1"), "login", "LOGIN_FAILED", 1),
		filterEvent("e5", "i2", strPtr("db1"), "admin", "ADD_LOGIN", 5),
		filterEvent("e2", "i1", strPtr("db2"), "ddl", "CREATE_TABLE", 2),
		filterEvent("e4", "i2", strPtr("db1"), "login", "LOGIN_FAILED", 4),
	}
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	return s
}

func idsOf(events []store.Event) []string {
	ids := make([]string, len(events))
	for i, e := range events {
		ids[i] = e.ID
	}
	return ids
}

func equalStrings(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

func TestAuditEventIndexUsage(t *testing.T) {
	_, path := openTemp(t)
	t0 := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	t1 := t0.Add(24 * time.Hour)
	layout := "2006-01-02T15:04:05.000000000Z"
	from, to := t0.Format(layout), t1.Format(layout)
	tests := []struct {
		name      string
		query     string
		args      []any
		wantIndex string
	}{
		{
			name:      "events pagination uses occurred index without temp sort",
			query:     `SELECT * FROM audit_events ORDER BY occurred_at DESC, sequence_no DESC LIMIT ? OFFSET ?`,
			args:      []any{50, 0},
			wantIndex: "idx_audit_events_occurred",
		},
		{
			name:      "instance list uses instance occurred index without temp sort",
			query:     `SELECT id FROM audit_events WHERE instance_id = ? ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`,
			args:      []any{"i1", 50},
			wantIndex: "idx_audit_events_instance_occurred",
		},
		{
			name:      "category range list uses category occurred index",
			query:     `SELECT id FROM audit_events WHERE category = ? AND occurred_at >= ? AND occurred_at < ? ORDER BY occurred_at DESC, sequence_no DESC LIMIT ?`,
			args:      []any{"login", from, to, 50},
			wantIndex: "idx_audit_events_category_occurred",
		},
		{
			name:      "failed aggregation uses partial failed index",
			query:     `SELECT principal, COUNT(*) FROM audit_events WHERE success = 0 AND occurred_at >= ? AND occurred_at < ? GROUP BY principal`,
			args:      []any{from, to},
			wantIndex: "idx_audit_events_failed",
		},
		{
			name:      "instance count uses instance occurred index",
			query:     `SELECT COUNT(*) FROM audit_events WHERE instance_id = ? AND occurred_at >= ? AND occurred_at < ?`,
			args:      []any{"i1", from, to},
			wantIndex: "idx_audit_events_instance_occurred",
		},
		{
			name:      "category count uses category occurred index",
			query:     `SELECT COUNT(*) FROM audit_events WHERE category = ? AND occurred_at >= ? AND occurred_at < ?`,
			args:      []any{"login", from, to},
			wantIndex: "idx_audit_events_category_occurred",
		},
		{
			name:      "time range count uses occurred index",
			query:     `SELECT COUNT(*) FROM audit_events WHERE occurred_at >= ? AND occurred_at < ?`,
			args:      []any{from, to},
			wantIndex: "idx_audit_events_occurred",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			plan := explainQueryPlan(t, path, tt.query, tt.args...)
			t.Logf("plan: %s", plan)
			if !strings.Contains(plan, tt.wantIndex) {
				t.Fatalf("plan %q does not use %s", plan, tt.wantIndex)
			}
			if strings.Contains(plan, "USE TEMP B-TREE FOR ORDER BY") {
				t.Fatalf("plan uses a full temporary sort: %q", plan)
			}
		})
	}
}

func TestQueryEventsFiltersAndOrdering(t *testing.T) {
	s := seedFilterEvents(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	tests := []struct {
		name   string
		filter store.EventFilter
		want   []string
	}{
		{"no filters newest first", store.EventFilter{}, []string{"e5", "e4", "e3", "e2", "e1"}},
		{"instance", store.EventFilter{InstanceID: "i1"}, []string{"e3", "e2", "e1"}},
		{"database", store.EventFilter{DatabaseName: "db1"}, []string{"e5", "e4", "e1"}},
		{"category", store.EventFilter{Category: "login"}, []string{"e4", "e3", "e1"}},
		{"action", store.EventFilter{Action: "LOGIN_FAILED"}, []string{"e4", "e1"}},
		{"instance+database", store.EventFilter{InstanceID: "i2", DatabaseName: "db1"}, []string{"e5", "e4"}},
		{"instance+database+category", store.EventFilter{InstanceID: "i2", DatabaseName: "db1", Category: "login"}, []string{"e4"}},
		{"category+action", store.EventFilter{Category: "login", Action: "LOGIN_FAILED"}, []string{"e4", "e1"}},
		{"from inclusive", store.EventFilter{From: base.Add(3 * time.Second)}, []string{"e5", "e4", "e3"}},
		{"to exclusive", store.EventFilter{To: base.Add(4 * time.Second)}, []string{"e3", "e2", "e1"}},
		{"from inclusive to exclusive window", store.EventFilter{From: base.Add(2 * time.Second), To: base.Add(4 * time.Second)}, []string{"e3", "e2"}},
		{"empty window", store.EventFilter{From: base.Add(3 * time.Second), To: base.Add(3 * time.Second)}, nil},
		{"unknown instance", store.EventFilter{InstanceID: "nope"}, nil},
		{"unknown category", store.EventFilter{Category: "nope"}, nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, total, err := s.QueryEvents(ctx, tt.filter)
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			if total != len(tt.want) {
				t.Fatalf("total = %d, want %d", total, len(tt.want))
			}
			got := idsOf(evs)
			if len(got) != len(tt.want) || !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}
}

func TestQueryEventsSuccessFilter(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	ok := filterEvent("ok", "i1", strPtr("db1"), "login", "LOGIN_SUCCESS", 1)
	ok.Success = true
	failed := filterEvent("failed", "i1", strPtr("db1"), "login", "LOGIN_FAILED", 2)
	failed.Success = false
	for _, e := range []store.Event{ok, failed} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	yes, no := true, false
	tests := []struct {
		name    string
		success *bool
		want    []string
	}{
		{"true", &yes, []string{"ok"}},
		{"false", &no, []string{"failed"}},
		{"unset", nil, []string{"failed", "ok"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, total, err := s.QueryEvents(ctx, store.EventFilter{Success: tt.success})
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			if total != len(tt.want) {
				t.Fatalf("total = %d, want %d", total, len(tt.want))
			}
			if got := idsOf(evs); !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}
}

func TestQueryEventsQuerySubstringAndEscaping(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	// Substring semantics belong to the LIKE search used when the FTS index is not ready.
	if err := s.MarkSearchIndexUnavailable(ctx); err != nil {
		t.Fatal(err)
	}
	events := []store.Event{
		filterEvent("pct", "i1", strPtr("db1"), "login", "LOGIN", 1),
		filterEvent("x", "i1", strPtr("db2"), "login", "LOGOUT", 2),
		filterEvent("underscore", "i1", strPtr("sales_db"), "ddl", "CREATE_TABLE", 3),
	}
	events[0].Principal = "100%_user"
	events[0].ClientHost = strPtr("Host-A")
	events[0].ObjectName = strPtr("dbo.orders")
	events[1].Principal = "100X-user"
	events[1].ClientHost = strPtr("host-b")
	events[1].ObjectName = strPtr("dbo.other")
	events[2].Principal = "under_score"
	events[2].ClientHost = strPtr("10.0.0.9")
	events[2].ObjectName = strPtr("dbo.sales_table")
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	tests := []struct {
		name  string
		query string
		want  []string
	}{
		{"principal case-insensitive", "100%_USER", []string{"pct"}},
		{"action substring", "LOGOUT", []string{"x"}},
		{"client host case-insensitive", "host-a", []string{"pct"}},
		{"object name substring", "ord", []string{"pct"}},
		{"database name substring", "DB2", []string{"x"}},
		{"literal percent wildcard escaped", "%", []string{"pct"}},
		{"literal underscore wildcard escaped", "_", []string{"underscore", "pct"}},
		{"combined wildcards escaped", "100%_", []string{"pct"}},
		{"escaped underscore in term", "UNDER_SCORE", []string{"underscore"}},
		{"no match", "nobody", nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, total, err := s.QueryEvents(ctx, store.EventFilter{Query: tt.query})
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			if total != len(tt.want) {
				t.Fatalf("total = %d, want %d", total, len(tt.want))
			}
			if got := idsOf(evs); !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}
}

func TestQueryEventsObjectExactCaseInsensitiveWithScope(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	// The substring query case below is LIKE semantics (FTS index not ready).
	if err := s.MarkSearchIndexUnavailable(ctx); err != nil {
		t.Fatal(err)
	}
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	makeEvent := func(id, instance, database, object string, seq uint64) store.Event {
		e := filterEvent(id, instance, strPtr(database), "dml", "SELECT", seq)
		e.OccurredAt = base.Add(time.Duration(seq) * time.Second)
		e.ObjectName = strPtr(object)
		return e
	}
	events := []store.Event{
		makeEvent("ev1", "i1", "db1", "dbo.Clientes", 1),
		makeEvent("ev2", "i1", "db1", "DBO.CLIENTES", 2),
		makeEvent("ev3", "i1", "db2", "dbo.Clientes", 3),
		makeEvent("ev4", "i2", "db1", "dbo.Clientes", 4),
		makeEvent("ev5", "i1", "db1", "dbo.ClientesHist", 5),
		makeEvent("area1", "i1", "db1", "dbo.Áreas", 7),
		makeEvent("area2", "i1", "db1", "DBO.ÁREAS", 8),
		makeEvent("area3", "i1", "db1", "dbo.áreas", 9),
		makeEvent("other-db", "i1", "db2", "dbo.Áreas", 10),
		makeEvent("other-instance", "i2", "db1", "dbo.áreas", 11),
		makeEvent("other-schema", "i1", "db1", "sales.Áreas", 12),
		makeEvent("longer", "i1", "db1", "dbo.ÁreasHist", 13),
		makeEvent("unaccented", "i1", "db1", "dbo.Areas", 14),
	}
	nilObject := makeEvent("ev6", "i1", "db1", "dbo.Clientes", 6)
	nilObject.ObjectName = nil
	events = append(events, nilObject)
	for _, e := range events {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	tests := []struct {
		name   string
		filter store.EventFilter
		want   []string
	}{
		{"exact case-insensitive", store.EventFilter{Object: "dbo.clientes"}, []string{"ev4", "ev3", "ev2", "ev1"}},
		{"uppercase query", store.EventFilter{Object: "DBO.CLIENTES"}, []string{"ev4", "ev3", "ev2", "ev1"}},
		{"instance combined", store.EventFilter{Object: "dbo.clientes", InstanceID: "i1"}, []string{"ev3", "ev2", "ev1"}},
		{"database combined", store.EventFilter{Object: "dbo.clientes", DatabaseName: "db1"}, []string{"ev4", "ev2", "ev1"}},
		{"instance and database combined", store.EventFilter{Object: "dbo.clientes", InstanceID: "i1", DatabaseName: "db1"}, []string{"ev2", "ev1"}},
		{"partial does not match", store.EventFilter{Object: "dbo.cliente"}, nil},
		{"longer exact match", store.EventFilter{Object: "DBO.CLIENTESHIST"}, []string{"ev5"}},
		{"unknown instance", store.EventFilter{Object: "dbo.clientes", InstanceID: "nope"}, nil},
		{"Unicode exact", store.EventFilter{Object: "dbo.Áreas", InstanceID: "i1", DatabaseName: "db1"}, []string{"area3", "area2", "area1"}},
		{"Unicode uppercase", store.EventFilter{Object: "DBO.ÁREAS", InstanceID: "i1", DatabaseName: "db1"}, []string{"area3", "area2", "area1"}},
		{"Unicode lowercase", store.EventFilter{Object: "dbo.áreas", InstanceID: "i1", DatabaseName: "db1"}, []string{"area3", "area2", "area1"}},
		{"substring query remains distinct", store.EventFilter{Query: "REAS", InstanceID: "i1", DatabaseName: "db1"}, []string{"unaccented", "longer", "other-schema", "area3", "area2", "area1"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, total, err := s.QueryEvents(ctx, tt.filter)
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			if total != len(tt.want) {
				t.Fatalf("total = %d, want %d", total, len(tt.want))
			}
			if got := idsOf(evs); !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}
}

func TestQueryEventsLabelFilter(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	col := func(name string, ordinal int, label string) store.InventoryColumn {
		return store.InventoryColumn{Name: name, Ordinal: ordinal, DataType: "nvarchar", SensitivityLabel: label}
	}
	invAt := base.Add(-time.Hour)
	tables := []store.InventoryTable{
		{SchemaName: "dbo", TableName: "Clientes", Columns: []store.InventoryColumn{
			col("id", 1, ""), col("email", 2, "Confidential"), col("phone", 3, "Confidential"),
		}},
		{SchemaName: "dbo", TableName: "Pedidos", Columns: []store.InventoryColumn{
			col("total", 1, "Secreto"), col("nota", 2, "secreto"),
		}},
		{SchemaName: "dbo", TableName: "Áreas", Columns: []store.InventoryColumn{
			col("nombre", 1, "Confidencial Área"),
		}},
		{SchemaName: "ventas", TableName: "Órdenes", Columns: []store.InventoryColumn{
			col("monto", 1, "Dato Sensible"),
		}},
		{SchemaName: "dbo", TableName: "SoloSeguida", Columns: []store.InventoryColumn{col("id", 1, "")}},
		{SchemaName: "dbo", TableName: "Cambiante", Columns: []store.InventoryColumn{col("id", 1, "")}},
	}
	if err := s.ReplaceInventory(ctx, "inst1", "orders", tables, invAt); err != nil {
		t.Fatalf("replace inventory: %v", err)
	}
	follows := []store.FollowedTable{
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "Clientes",
			Actions: []string{"SELECT"}, Label: "PII Cliente", CreatedAt: invAt, UpdatedAt: invAt},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "Áreas",
			Actions: []string{"SELECT"}, Label: "Dato Ágil", CreatedAt: invAt, UpdatedAt: invAt},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "ventas", TableName: "Órdenes",
			Actions: []string{"SELECT"}, Label: "Finanzas", CreatedAt: invAt, UpdatedAt: invAt},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "SoloSeguida",
			Actions: []string{"SELECT"}, Label: "Solo Bare", CreatedAt: invAt, UpdatedAt: invAt},
		{InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "Cambiante",
			Actions: []string{"SELECT"}, Label: "Antes", CreatedAt: invAt, UpdatedAt: invAt},
	}
	for _, ft := range follows {
		if _, err := s.UpsertFollowedTable(ctx, ft); err != nil {
			t.Fatalf("upsert followed %+v: %v", ft, err)
		}
	}
	obj := func(s string) *string { return &s }
	insert := func(id, instance, database string, object *string, action string, offset time.Duration, seq uint64) {
		t.Helper()
		e := filterEvent(id, instance, strPtr(database), "dml", action, seq)
		e.OccurredAt = base.Add(offset)
		e.ObjectName = object
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", id, err)
		}
	}
	insert("c1", "inst1", "orders", obj("dbo.Clientes"), "SELECT", time.Second, 1)
	insert("c2", "inst1", "orders", obj("DBO.CLIENTES"), "UPDATE", 2*time.Second, 2)
	insert("p1", "inst1", "orders", obj("dbo.Pedidos"), "SELECT", 3*time.Second, 3)
	insert("ar1", "inst1", "orders", obj("DBO.ÁREAS"), "SELECT", 4*time.Second, 4)
	insert("ar2", "inst1", "orders", obj("dbo.áreas"), "UPDATE", 5*time.Second, 5)
	insert("ord1", "inst1", "orders", obj("ventas.órdenes"), "SELECT", 6*time.Second, 6)
	insert("bare1", "inst1", "orders", obj("Clientes"), "SELECT", 7*time.Second, 7)
	insert("bareSolo", "inst1", "orders", obj("SoloSeguida"), "SELECT", 8*time.Second, 8)
	insert("otherSchema", "inst1", "orders", obj("sales.Clientes"), "SELECT", 9*time.Second, 9)
	insert("otherDB", "inst1", "db2", obj("dbo.Clientes"), "SELECT", 10*time.Second, 10)
	insert("otherInst", "inst2", "orders", obj("dbo.Clientes"), "SELECT", 11*time.Second, 11)
	insert("similar", "inst1", "orders", obj("dbo.ClientesHist"), "SELECT", 12*time.Second, 12)
	insert("noObj", "inst1", "orders", nil, "SELECT", 13*time.Second, 13)
	insert("camb1", "inst1", "orders", obj("dbo.Cambiante"), "SELECT", 14*time.Second, 14)
	insert("unlabeled", "inst1", "orders", obj("dbo.Otros"), "SELECT", 15*time.Second, 15)

	allIDs := []string{"unlabeled", "camb1", "noObj", "similar", "otherInst", "otherDB",
		"otherSchema", "bareSolo", "bare1", "ord1", "ar2", "ar1", "p1", "c2", "c1"}
	tests := []struct {
		name   string
		filter store.EventFilter
		want   []string
	}{
		{"followed label exact case-insensitive", store.EventFilter{Label: "PII Cliente"}, []string{"c2", "c1"}},
		{"followed label lowercase", store.EventFilter{Label: "pii cliente"}, []string{"c2", "c1"}},
		{"native label shared by columns once", store.EventFilter{Label: "CONFIDENTIAL"}, []string{"c2", "c1"}},
		{"native label multiple columns once", store.EventFilter{Label: "SECRETO"}, []string{"p1"}},
		{"Unicode native label and object", store.EventFilter{Label: "confidencial área"}, []string{"ar2", "ar1"}},
		{"Unicode followed label", store.EventFilter{Label: "dato ágil"}, []string{"ar2", "ar1"}},
		{"Unicode schema and table resolution", store.EventFilter{Label: "finanzas"}, []string{"ord1"}},
		{"bare object with matching followed label excluded", store.EventFilter{Label: "Solo Bare"}, nil},
		{"empty label no filter", store.EventFilter{Label: ""}, allIDs},
		{"whitespace label no filter", store.EventFilter{Label: "   "}, allIDs},
		{"trimmed label", store.EventFilter{Label: "  pii cliente  "}, []string{"c2", "c1"}},
		{"combined object instance database range", store.EventFilter{
			Label: "pii cliente", Object: "dbo.clientes", InstanceID: "inst1", DatabaseName: "orders",
			From: base.Add(2 * time.Second), To: base.Add(3 * time.Second),
		}, []string{"c2"}},
		{"combined action", store.EventFilter{Label: "PII Cliente", Action: "SELECT"}, []string{"c1"}},
		{"unknown label", store.EventFilter{Label: "nope"}, nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			evs, total, err := s.QueryEvents(ctx, tt.filter)
			if err != nil {
				t.Fatalf("query: %v", err)
			}
			if total != len(tt.want) {
				t.Fatalf("total = %d, want %d", total, len(tt.want))
			}
			if got := idsOf(evs); !equalStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
		})
	}

	t.Run("pagination keeps total", func(t *testing.T) {
		for _, tc := range []struct {
			name   string
			offset int
			want   []string
		}{
			{"first page", 0, []string{"c2"}},
			{"second page", 1, []string{"c1"}},
			{"past end", 2, nil},
		} {
			t.Run(tc.name, func(t *testing.T) {
				evs, total, err := s.QueryEvents(ctx, store.EventFilter{Label: "PII Cliente", Limit: 1, Offset: tc.offset})
				if err != nil {
					t.Fatalf("query: %v", err)
				}
				if total != 2 {
					t.Fatalf("total = %d, want 2", total)
				}
				if got := idsOf(evs); !equalStrings(got, tc.want) {
					t.Fatalf("got ids %v, want %v", got, tc.want)
				}
			})
		}
	})

	t.Run("current followed label update", func(t *testing.T) {
		if _, err := s.UpsertFollowedTable(ctx, store.FollowedTable{
			InstanceID: "inst1", DatabaseName: "orders", SchemaName: "dbo", TableName: "Cambiante",
			Actions: []string{"SELECT"}, Label: "Después", CreatedAt: invAt, UpdatedAt: base,
		}); err != nil {
			t.Fatalf("update followed: %v", err)
		}
		for _, tc := range []struct {
			label string
			want  []string
		}{
			{"Antes", nil},
			{"Después", []string{"camb1"}},
			{"después", []string{"camb1"}},
		} {
			evs, total, err := s.QueryEvents(ctx, store.EventFilter{Label: tc.label})
			if err != nil {
				t.Fatalf("query %q: %v", tc.label, err)
			}
			if total != len(tc.want) || !equalStrings(idsOf(evs), tc.want) {
				t.Fatalf("label %q = ids %v total %d, want %v", tc.label, idsOf(evs), total, tc.want)
			}
		}
	})

	t.Run("current native label update", func(t *testing.T) {
		updated := []store.InventoryTable{
			{SchemaName: "dbo", TableName: "Pedidos", Columns: []store.InventoryColumn{
				col("total", 1, "Reservado"),
			}},
		}
		if err := s.ReplaceInventory(ctx, "inst1", "orders", updated, base); err != nil {
			t.Fatalf("replace inventory: %v", err)
		}
		for _, tc := range []struct {
			label string
			want  []string
		}{
			{"Secreto", nil},
			{"reservado", []string{"p1"}},
		} {
			evs, total, err := s.QueryEvents(ctx, store.EventFilter{Label: tc.label})
			if err != nil {
				t.Fatalf("query %q: %v", tc.label, err)
			}
			if total != len(tc.want) || !equalStrings(idsOf(evs), tc.want) {
				t.Fatalf("label %q = ids %v total %d, want %v", tc.label, idsOf(evs), total, tc.want)
			}
		}
	})
}

func TestQueryEventsLimitDefaultAndMax(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	total := store.MaxEventLimit + 5
	for i := 1; i <= total; i++ {
		e := filterEvent(fmt.Sprintf("e%04d", i), "i1", strPtr("db1"), "login", "LOGIN_FAILED", uint64(i))
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %d: %v", i, err)
		}
	}
	newest := fmt.Sprintf("e%04d", total)

	t.Run("default limit", func(t *testing.T) {
		evs, gotTotal, err := s.QueryEvents(ctx, store.EventFilter{})
		if err != nil {
			t.Fatal(err)
		}
		if gotTotal != total {
			t.Fatalf("total = %d, want %d", gotTotal, total)
		}
		if len(evs) != store.DefaultEventLimit {
			t.Fatalf("got %d events, want default %d", len(evs), store.DefaultEventLimit)
		}
		if evs[0].ID != newest {
			t.Fatalf("newest first: got %s, want %s", evs[0].ID, newest)
		}
		oldestWanted := fmt.Sprintf("e%04d", total-store.DefaultEventLimit+1)
		if evs[len(evs)-1].ID != oldestWanted {
			t.Fatalf("oldest kept: got %s, want %s", evs[len(evs)-1].ID, oldestWanted)
		}
	})

	t.Run("explicit limit", func(t *testing.T) {
		evs, gotTotal, err := s.QueryEvents(ctx, store.EventFilter{Limit: 3})
		if err != nil {
			t.Fatal(err)
		}
		if gotTotal != total {
			t.Fatalf("total = %d, want %d", gotTotal, total)
		}
		want := []string{newest, fmt.Sprintf("e%04d", total-1), fmt.Sprintf("e%04d", total-2)}
		if got := idsOf(evs); !equalStrings(got, want) {
			t.Fatalf("got %v, want %v", got, want)
		}
	})

	t.Run("offset pagination keeps total", func(t *testing.T) {
		evs, gotTotal, err := s.QueryEvents(ctx, store.EventFilter{Limit: 3, Offset: 2})
		if err != nil {
			t.Fatal(err)
		}
		if gotTotal != total {
			t.Fatalf("total = %d, want %d", gotTotal, total)
		}
		want := []string{fmt.Sprintf("e%04d", total-2), fmt.Sprintf("e%04d", total-3), fmt.Sprintf("e%04d", total-4)}
		if got := idsOf(evs); !equalStrings(got, want) {
			t.Fatalf("got %v, want %v", got, want)
		}
	})

	t.Run("offset past end keeps total", func(t *testing.T) {
		evs, gotTotal, err := s.QueryEvents(ctx, store.EventFilter{Limit: 10, Offset: total + 10})
		if err != nil {
			t.Fatal(err)
		}
		if gotTotal != total {
			t.Fatalf("total = %d, want %d", gotTotal, total)
		}
		if len(evs) != 0 {
			t.Fatalf("got %d events, want 0", len(evs))
		}
	})

	t.Run("limit clamped to max", func(t *testing.T) {
		evs, gotTotal, err := s.QueryEvents(ctx, store.EventFilter{Limit: store.MaxEventLimit + 100})
		if err != nil {
			t.Fatal(err)
		}
		if gotTotal != total {
			t.Fatalf("total = %d, want %d", gotTotal, total)
		}
		if len(evs) != store.MaxEventLimit {
			t.Fatalf("got %d events, want max %d", len(evs), store.MaxEventLimit)
		}
		if evs[0].ID != newest {
			t.Fatalf("newest first: got %s, want %s", evs[0].ID, newest)
		}
	})

	t.Run("negative offset rejected", func(t *testing.T) {
		if _, _, err := s.QueryEvents(ctx, store.EventFilter{Offset: -1}); err == nil {
			t.Fatal("want error for negative offset")
		}
	})
}

func TestQueryEventsQueryMatchesApplicationName(t *testing.T) {
	s := seedFilterEvents(t)
	e := filterEvent("app", "i9", nil, "login", "LOGIN", 99)
	e.ApplicationName = strPtr("Power BI Gateway")
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	got, total, err := s.QueryEvents(context.Background(), store.EventFilter{Query: "power bi"})
	if err != nil || total != 1 || len(got) != 1 || got[0].ID != "app" ||
		got[0].ApplicationName == nil || *got[0].ApplicationName != "Power BI Gateway" {
		t.Fatalf("got %v total %d err %v", got, total, err)
	}
	byID, err := s.EventByID(context.Background(), "app")
	if err != nil || byID.ApplicationName == nil || *byID.ApplicationName != "Power BI Gateway" {
		t.Fatalf("EventByID = %+v, %v", byID, err)
	}
}

func TestEventByID(t *testing.T) {
	s := seedFilterEvents(t)
	ctx := context.Background()
	got, err := s.EventByID(ctx, "e2")
	if err != nil {
		t.Fatalf("event by id: %v", err)
	}
	if got.ID != "e2" || got.InstanceID != "i1" || got.DatabaseName == nil || *got.DatabaseName != "db2" ||
		got.Category != "ddl" || got.Action != "CREATE_TABLE" || got.SequenceNo != 2 ||
		!got.OccurredAt.Equal(time.Date(2026, 2, 1, 10, 0, 2, 0, time.UTC)) {
		t.Fatalf("unexpected event: %+v", got)
	}
	if _, err := s.EventByID(ctx, "missing"); !errors.Is(err, store.ErrEventNotFound) {
		t.Fatalf("missing event error = %v, want ErrEventNotFound", err)
	}
}

func TestOverviewScoped(t *testing.T) {
	// Regression: Overview ignores EventFilter.Label like Object because it
	// only scopes by instance, database and time range.
	s := seedFilterEvents(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	tests := []struct {
		name      string
		filter    store.EventFilter
		wantTotal int64
		wantByCat map[string]int64
		wantLast  time.Time
		hasLast   bool
	}{
		{"all", store.EventFilter{}, 5, map[string]int64{"login": 3, "ddl": 1, "admin": 1}, base.Add(5 * time.Second), true},
		{"instance i1", store.EventFilter{InstanceID: "i1"}, 3, map[string]int64{"login": 2, "ddl": 1}, base.Add(3 * time.Second), true},
		{"object does not narrow overview", store.EventFilter{InstanceID: "i1", Object: "dbo.Áreas"}, 3, map[string]int64{"login": 2, "ddl": 1}, base.Add(3 * time.Second), true},
		{"label does not narrow overview", store.EventFilter{InstanceID: "i1", Label: "pii"}, 3, map[string]int64{"login": 2, "ddl": 1}, base.Add(3 * time.Second), true},
		{"database db1", store.EventFilter{DatabaseName: "db1"}, 3, map[string]int64{"login": 2, "admin": 1}, base.Add(5 * time.Second), true},
		{"instance i1 database db1", store.EventFilter{InstanceID: "i1", DatabaseName: "db1"}, 1, map[string]int64{"login": 1}, base.Add(time.Second), true},
		{"from inclusive", store.EventFilter{From: base.Add(3 * time.Second)}, 3, map[string]int64{"login": 2, "admin": 1}, base.Add(5 * time.Second), true},
		{"to exclusive", store.EventFilter{To: base.Add(4 * time.Second)}, 3, map[string]int64{"login": 2, "ddl": 1}, base.Add(3 * time.Second), true},
		{"from and to window", store.EventFilter{From: base.Add(2 * time.Second), To: base.Add(4 * time.Second)}, 2, map[string]int64{"login": 1, "ddl": 1}, base.Add(3 * time.Second), true},
		{"unknown instance", store.EventFilter{InstanceID: "nope"}, 0, map[string]int64{}, time.Time{}, false},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			total, byCategory, last, err := s.Overview(ctx, tt.filter)
			if err != nil {
				t.Fatalf("overview: %v", err)
			}
			if total != tt.wantTotal {
				t.Fatalf("total = %d, want %d", total, tt.wantTotal)
			}
			if len(byCategory) != len(tt.wantByCat) {
				t.Fatalf("byCategory = %v, want %v", byCategory, tt.wantByCat)
			}
			var sum int64
			for k, v := range tt.wantByCat {
				if byCategory[k] != v {
					t.Fatalf("byCategory[%s] = %d, want %d (all %v)", k, byCategory[k], v, byCategory)
				}
				sum += byCategory[k]
			}
			if sum != total {
				t.Fatalf("sum(byCategory) = %d, total = %d", sum, total)
			}
			if !tt.hasLast {
				if last != nil {
					t.Fatalf("last = %v, want nil", *last)
				}
			} else if last == nil || !last.Equal(tt.wantLast) {
				t.Fatalf("last = %v, want %v", last, tt.wantLast)
			}
			// The overview totals must agree with the same scope's event query.
			evs, qTotal, err := s.QueryEvents(ctx, store.EventFilter{
				InstanceID: tt.filter.InstanceID, DatabaseName: tt.filter.DatabaseName,
				From: tt.filter.From, To: tt.filter.To, Limit: store.MaxEventLimit,
			})
			if err != nil {
				t.Fatalf("query events: %v", err)
			}
			if int64(qTotal) != total || int64(len(evs)) != total {
				t.Fatalf("query events total = %d (len %d), overview total = %d", qTotal, len(evs), total)
			}
		})
	}
}

func TestListInstancesWithEventCounts(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	t0 := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	created := t0.Add(-time.Hour)
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst-a", Name: "Prod A", Engine: "sqlserver", Host: "db-a.example",
		Port: 1433, Environment: "prod", Categories: "login,ddl",
		CreatedAt: created, UpdatedAt: created,
	}); err != nil {
		t.Fatalf("save inst-a: %v", err)
	}
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst-b", Name: "B", Engine: "sqlserver", Host: "db-b",
		Port: 1433, Environment: "stage", Categories: "login",
		CreatedAt: created, UpdatedAt: created,
	}); err != nil {
		t.Fatalf("save inst-b: %v", err)
	}
	if err := s.SaveInstance(ctx, store.InstanceRecord{
		ID: "inst-noagent", Name: "No Agent", Engine: "sqlserver", Host: "db-n",
		Port: 1434, Environment: "dev", Categories: "",
		CreatedAt: created, UpdatedAt: created,
	}); err != nil {
		t.Fatalf("save inst-noagent: %v", err)
	}
	for _, a := range []struct {
		agent, instance string
		seen            time.Time
	}{
		{"ag-a", "inst-a", t0},
		{"ag-b", "inst-b", t0.Add(time.Minute)},
	} {
		if err := s.UpsertAgent(ctx, a.agent, a.instance, "1.0.0", a.seen); err != nil {
			t.Fatalf("upsert %s: %v", a.agent, err)
		}
	}
	base := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	for _, e := range []store.Event{
		filterEvent("a1", "inst-a", strPtr("db1"), "login", "LOGIN_FAILED", 1),
		filterEvent("a2", "inst-a", strPtr("db1"), "ddl", "CREATE_TABLE", 2),
		filterEvent("b1", "inst-b", nil, "admin", "ADD_LOGIN", 1),
		filterEvent("g1", "inst-ghost", strPtr("db1"), "login", "LOGIN_FAILED", 1),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	got, err := s.ListInstances(ctx)
	if err != nil {
		t.Fatalf("list instances: %v", err)
	}
	type wantInstance struct {
		store.Instance
		lastEvent time.Time
		hasLast   bool
		lastSeen  time.Time
		hasSeen   bool
	}
	want := []wantInstance{
		{Instance: store.Instance{
			ID: "inst-a", Name: "Prod A", Engine: "sqlserver", Host: "db-a.example",
			Port: 1433, Environment: "prod", Categories: "login,ddl", EventCount: 2,
			AgentStatus: store.AgentStatusOnline,
		}, lastEvent: base.Add(2 * time.Second), hasLast: true, lastSeen: t0, hasSeen: true},
		{Instance: store.Instance{
			ID: "inst-b", Name: "B", Engine: "sqlserver", Host: "db-b",
			Port: 1433, Environment: "stage", Categories: "login", EventCount: 1,
			AgentStatus: store.AgentStatusOnline,
		}, lastEvent: base.Add(time.Second), hasLast: true, lastSeen: t0.Add(time.Minute), hasSeen: true},
		{Instance: store.Instance{
			ID: "inst-noagent", Name: "No Agent", Engine: "sqlserver", Host: "db-n",
			Port: 1434, Environment: "dev", Categories: "", EventCount: 0,
		}},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %d instances", got, len(want))
	}
	for i, w := range want {
		g := got[i]
		if g.ID != w.ID || g.Name != w.Name || g.Engine != w.Engine || g.Host != w.Host ||
			g.Port != w.Port || g.Environment != w.Environment || g.Categories != w.Categories ||
			g.EventCount != w.EventCount || g.AgentStatus != w.AgentStatus {
			t.Fatalf("row %d: got %+v, want %+v", i, g, w.Instance)
		}
		if w.hasLast {
			if !g.LastEventAt.Equal(w.lastEvent) {
				t.Fatalf("row %d last_event_at = %v, want %v", i, g.LastEventAt, w.lastEvent)
			}
		} else if !g.LastEventAt.IsZero() {
			t.Fatalf("row %d last_event_at = %v, want zero", i, g.LastEventAt)
		}
		if w.hasSeen {
			if !g.AgentLastSeenAt.Equal(w.lastSeen) {
				t.Fatalf("row %d agent_last_seen_at = %v, want %v", i, g.AgentLastSeenAt, w.lastSeen)
			}
		} else if !g.AgentLastSeenAt.IsZero() {
			t.Fatalf("row %d agent_last_seen_at = %v, want zero", i, g.AgentLastSeenAt)
		}
	}
}

func TestListDatabases(t *testing.T) {
	s := seedFilterEvents(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 10, 0, 0, 0, time.UTC)
	got, err := s.ListDatabases(ctx, "")
	if err != nil {
		t.Fatalf("list databases: %v", err)
	}
	want := []store.Database{
		{InstanceID: "i1", DatabaseName: "db1", EventCount: 1, LastEventAt: base.Add(time.Second)},
		{InstanceID: "i1", DatabaseName: "db2", EventCount: 1, LastEventAt: base.Add(2 * time.Second)},
		{InstanceID: "i2", DatabaseName: "db1", EventCount: 2, LastEventAt: base.Add(5 * time.Second)},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i].InstanceID != want[i].InstanceID || got[i].DatabaseName != want[i].DatabaseName ||
			got[i].EventCount != want[i].EventCount || !got[i].LastEventAt.Equal(want[i].LastEventAt) {
			t.Fatalf("row %d: got %+v, want %+v", i, got[i], want[i])
		}
	}

	t.Run("filtered by instance", func(t *testing.T) {
		filtered, err := s.ListDatabases(ctx, "i1")
		if err != nil {
			t.Fatalf("list databases i1: %v", err)
		}
		if len(filtered) != 2 || filtered[0].InstanceID != "i1" || filtered[1].InstanceID != "i1" {
			t.Fatalf("got %+v, want two i1 rows", filtered)
		}
	})
	t.Run("unknown instance", func(t *testing.T) {
		filtered, err := s.ListDatabases(ctx, "nope")
		if err != nil {
			t.Fatalf("list databases nope: %v", err)
		}
		if len(filtered) != 0 {
			t.Fatalf("got %+v, want none", filtered)
		}
	})
}

func TestListAgents(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	t0 := time.Date(2026, 2, 1, 9, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Minute)
	if err := s.UpsertAgent(ctx, "ag-b", "inst-b", "1.2.3", t0); err != nil {
		t.Fatal(err)
	}
	if err := s.UpsertAgent(ctx, "ag-a", "inst-a", "1.0.0", t1); err != nil {
		t.Fatal(err)
	}
	got, err := s.ListAgents(ctx)
	if err != nil {
		t.Fatalf("list agents: %v", err)
	}
	want := []store.Agent{
		{ID: "ag-a", InstanceID: "inst-a", Version: "1.0.0", Status: store.AgentStatusOnline, LastSeenAt: t1},
		{ID: "ag-b", InstanceID: "inst-b", Version: "1.2.3", Status: store.AgentStatusOnline, LastSeenAt: t0},
	}
	if len(got) != len(want) {
		t.Fatalf("got %+v, want %+v", got, want)
	}
	for i := range want {
		if got[i].ID != want[i].ID || got[i].InstanceID != want[i].InstanceID ||
			got[i].Version != want[i].Version || got[i].Status != want[i].Status ||
			!got[i].LastSeenAt.Equal(want[i].LastSeenAt) {
			t.Fatalf("row %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestEventStats(t *testing.T) {
	s := seedFilterEvents(t)
	total, byCategory, err := s.EventStats(context.Background())
	if err != nil {
		t.Fatalf("event stats: %v", err)
	}
	if total != 5 {
		t.Fatalf("total = %d, want 5", total)
	}
	want := map[string]int64{"login": 3, "ddl": 1, "admin": 1}
	if len(byCategory) != len(want) {
		t.Fatalf("by category = %v, want %v", byCategory, want)
	}
	for k, v := range want {
		if byCategory[k] != v {
			t.Fatalf("by category = %v, want %v", byCategory, want)
		}
	}
}

func TestQueryEventsStatementExactCaseInsensitive(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	base := time.Date(2026, 2, 1, 12, 0, 0, 0, time.UTC)
	makeEvent := func(id, statement string, seq uint64) store.Event {
		e := filterEvent(id, "i1", nil, "ddl", "DROP_TABLE", seq)
		e.OccurredAt = base.Add(time.Duration(seq) * time.Second)
		if statement != "" {
			e.Statement = strPtr(statement)
		}
		return e
	}
	for _, e := range []store.Event{
		makeEvent("ev1", "DROP TABLE dbo.Clientes", 1),
		makeEvent("ev2", "drop table DBO.clientes", 2),
		makeEvent("ev3", "SELECT 1", 3),
		makeEvent("ev4", "", 4),
	} {
		if err := s.Insert(ctx, e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
	evs, total, err := s.QueryEvents(ctx, store.EventFilter{Statement: "Drop Table dbo.CLIENTES"})
	if err != nil {
		t.Fatal(err)
	}
	if total != 2 || !equalStrings(idsOf(evs), []string{"ev2", "ev1"}) {
		t.Fatalf("got %v total %d", idsOf(evs), total)
	}
	if evs, total, err := s.QueryEvents(ctx, store.EventFilter{Statement: "drop"}); err != nil || total != 0 || len(evs) != 0 {
		t.Fatalf("partial statement matched: %v %d %v", idsOf(evs), total, err)
	}
}
