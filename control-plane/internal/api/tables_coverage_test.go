package api_test

import (
	"context"
	"net/http"
	"net/url"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

func (e *tablesEnv) seedEvent(t *testing.T, id, instance, database, object, action, principal string, at time.Time, seq uint64) {
	t.Helper()
	db := database
	obj := object
	if err := e.st.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance,
		DatabaseName: &db, Engine: "sqlserver", Category: "dml", Action: action,
		Principal: principal, ObjectName: &obj, Success: true, Severity: "info",
		SessionID: "sess", SequenceNo: seq, Raw: `{}`,
	}); err != nil {
		t.Fatalf("insert event %s: %v", id, err)
	}
}

type followedCoverageRowJSON struct {
	InstanceID          string   `json:"instance_id"`
	DatabaseName        string   `json:"database_name"`
	SchemaName          string   `json:"schema_name"`
	TableName           string   `json:"table_name"`
	ObjectType          string   `json:"object_type"`
	Actions             []string `json:"actions"`
	Label               string   `json:"label"`
	CreatedAt           string   `json:"created_at"`
	UpdatedAt           string   `json:"updated_at"`
	Status              string   `json:"status"`
	LastEventAt         *string  `json:"last_event_at"`
	EventsSinceFollowed int64    `json:"events_since_followed"`
}

type followedCoverageListJSON struct {
	Items []followedCoverageRowJSON `json:"items"`
}

func TestFollowedTableCoverageAPI(t *testing.T) {
	e := newTablesEnv(t)
	e.seedInstance(t, "inst1", "SQL 01")
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "Clientes"},
		store.InventoryTable{SchemaName: "dbo", TableName: "Pedidos"},
	)

	// An event before followed_at must not cover the table.
	e.seedEvent(t, "pre", "inst1", "orders", "dbo.Clientes", "SELECT", "old", at.Add(-time.Minute), 1)
	body := `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Clientes","actions":["SELECT"],"label":"pii"}`
	if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
		t.Fatalf("follow = %d %s", w.Code, w.Body)
	}

	type inventoryTablesJSON struct {
		Items []struct {
			TableName string `json:"table_name"`
			Followed  *struct {
				ObjectType          string   `json:"object_type"`
				Status              string   `json:"status"`
				LastEventAt         *string  `json:"last_event_at"`
				EventsSinceFollowed int64    `json:"events_since_followed"`
				Actions             []string `json:"actions"`
			} `json:"followed"`
		} `json:"items"`
	}
	invTarget := "/api/inventories/tables?" + url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}}.Encode()

	w := e.do("GET", "/api/followed-tables", "")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	if strings.Contains(w.Body.String(), `"last_event_at":null`) == false {
		t.Fatalf("pending row must carry explicit null last_event_at: %s", w.Body)
	}
	list := decodeJSON[followedCoverageListJSON](t, w.Body.Bytes())
	if len(list.Items) != 1 || list.Items[0].Status != "pending" || list.Items[0].LastEventAt != nil ||
		list.Items[0].EventsSinceFollowed != 0 {
		t.Fatalf("pending list = %+v", list.Items)
	}

	w = e.do("GET", invTarget, "")
	if w.Code != http.StatusOK {
		t.Fatalf("inventory = %d %s", w.Code, w.Body)
	}
	if !strings.Contains(w.Body.String(), `"last_event_at":null`) {
		t.Fatalf("inventory pending followed must carry explicit null last_event_at: %s", w.Body)
	}
	inv := decodeJSON[inventoryTablesJSON](t, w.Body.Bytes())
	if len(inv.Items) != 2 || inv.Items[0].Followed == nil {
		t.Fatalf("inventory pending = %+v", inv)
	}
	f := inv.Items[0].Followed
	if f.Status != "pending" || f.LastEventAt != nil || f.EventsSinceFollowed != 0 {
		t.Fatalf("inventory pending followed = %+v", f)
	}

	// Post-follow matching events: case-insensitive exact schema.table. The
	// other events match similar names or other scopes and must not count.
	e.seedEvent(t, "hit-boundary", "inst1", "orders", "DBO.CLIENTES", "UPDATE", "bob", at, 2)
	e.seedEvent(t, "hit-latest", "inst1", "orders", "dbo.clientes", "SELECT", "sa", at.Add(30*time.Second), 3)
	e.seedEvent(t, "other-schema", "inst1", "orders", "sales.Clientes", "SELECT", "x", at.Add(time.Second), 4)
	e.seedEvent(t, "other-db", "inst1", "sales", "dbo.Clientes", "SELECT", "x", at.Add(time.Second), 5)
	e.seedEvent(t, "other-instance", "inst2", "orders", "dbo.Clientes", "SELECT", "x", at.Add(time.Second), 1)
	e.seedEvent(t, "similar", "inst1", "orders", "dbo.ClientesExtra", "SELECT", "x", at.Add(time.Second), 6)
	e.seedEvent(t, "pre-2", "inst1", "orders", "dbo.Clientes", "SELECT", "old2", at.Add(-time.Second), 7)

	body = `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Pedidos","actions":["INSERT"],"label":""}`
	w = e.do("POST", "/api/followed-tables", body)
	if w.Code != http.StatusOK {
		t.Fatalf("follow Pedidos = %d %s", w.Code, w.Body)
	}
	postRow := decodeJSON[followedCoverageRowJSON](t, w.Body.Bytes())
	if postRow.Status != "pending" || postRow.LastEventAt != nil || postRow.EventsSinceFollowed != 0 ||
		postRow.SchemaName != "dbo" || postRow.TableName != "Pedidos" || postRow.ObjectType != "table" {
		t.Fatalf("post followed row = %+v", postRow)
	}

	w = e.do("GET", "/api/followed-tables", "")
	if w.Code != http.StatusOK {
		t.Fatalf("list covered = %d %s", w.Code, w.Body)
	}
	list = decodeJSON[followedCoverageListJSON](t, w.Body.Bytes())
	if len(list.Items) != 2 {
		t.Fatalf("covered list = %+v", list.Items)
	}
	clientes, pedidos := list.Items[0], list.Items[1]
	wantLast := at.Add(30 * time.Second).UTC().Format(time.RFC3339Nano)
	if clientes.TableName != "Clientes" || clientes.Status != "covered" || clientes.LastEventAt == nil ||
		*clientes.LastEventAt != wantLast || clientes.EventsSinceFollowed != 2 {
		t.Fatalf("covered Clientes = %+v", clientes)
	}
	if pedidos.TableName != "Pedidos" || pedidos.Status != "pending" || pedidos.LastEventAt != nil ||
		pedidos.EventsSinceFollowed != 0 {
		t.Fatalf("pending Pedidos = %+v", pedidos)
	}

	w = e.do("GET", invTarget, "")
	if w.Code != http.StatusOK {
		t.Fatalf("inventory covered = %d %s", w.Code, w.Body)
	}
	inv = decodeJSON[inventoryTablesJSON](t, w.Body.Bytes())
	if len(inv.Items) != 2 || inv.Items[0].Followed == nil || inv.Items[1].Followed == nil {
		t.Fatalf("inventory covered = %+v", inv)
	}
	fc := inv.Items[0].Followed
	if fc.Status != "covered" || fc.LastEventAt == nil || *fc.LastEventAt != wantLast || fc.EventsSinceFollowed != 2 ||
		fc.ObjectType != "table" || len(fc.Actions) != 0 {
		t.Fatalf("inventory covered followed = %+v", fc)
	}
	fp := inv.Items[1].Followed
	if fp.Status != "pending" || fp.LastEventAt != nil || fp.EventsSinceFollowed != 0 {
		t.Fatalf("inventory pending followed = %+v", fp)
	}
}

type tableSummaryJSON struct {
	Range       string  `json:"range"`
	Events      int64   `json:"events"`
	LastEventAt *string `json:"last_event_at"`
	ByAction    []struct {
		Action string `json:"action"`
		Count  int64  `json:"count"`
	} `json:"by_action"`
	ByPrincipal []struct {
		Principal string `json:"principal"`
		Count     int64  `json:"count"`
	} `json:"by_principal"`
}

func TestFollowedTablesSummaryAPI(t *testing.T) {
	e := newTablesEnv(t)
	now := e.clock.UTC()
	e.seedEvent(t, "s1", "inst1", "orders", "dbo.Clientes", "SELECT", "sa", now.Add(-2*time.Hour), 1)
	e.seedEvent(t, "s2", "inst1", "orders", "dbo.Clientes", "SELECT", "sa", now.Add(-time.Hour), 2)
	e.seedEvent(t, "s3", "inst1", "orders", "dbo.Clientes", "UPDATE", "bob", now.Add(-30*time.Minute), 3)
	e.seedEvent(t, "s4", "inst1", "orders", "dbo.Clientes", "DELETE", "sa", now.Add(-10*time.Minute), 4)
	e.seedEvent(t, "s5", "inst1", "orders", "dbo.Clientes", "INSERT", "carol", now.Add(-7*24*time.Hour), 5)
	e.seedEvent(t, "s6", "inst1", "orders", "dbo.Clientes", "SELECT", "old", now.Add(-7*24*time.Hour-time.Second), 6)
	e.seedEvent(t, "s7", "inst1", "orders", "dbo.Clientes", "SELECT", "ancient", now.Add(-31*24*time.Hour), 7)
	// Out-of-scope rows with similar object names or other instances/databases.
	e.seedEvent(t, "iso1", "inst1", "other", "dbo.Clientes", "SELECT", "isol1", now.Add(-5*time.Minute), 8)
	e.seedEvent(t, "iso2", "inst1", "orders", "sales.Clientes", "SELECT", "isol2", now.Add(-5*time.Minute), 9)
	e.seedEvent(t, "iso3", "inst2", "orders", "dbo.Clientes", "SELECT", "isol3", now.Add(-5*time.Minute), 10)
	e.seedEvent(t, "iso4", "inst1", "orders", "dbo.ClientesExtra", "SELECT", "isol4", now.Add(-5*time.Minute), 11)

	base := "/api/followed-tables/summary?" + url.Values{
		"instance_id": {"inst1"}, "database_name": {"orders"},
		"schema_name": {"dbo"}, "table_name": {"Clientes"},
	}.Encode()
	last := now.Add(-10 * time.Minute).UTC().Format(time.RFC3339Nano)

	type pair struct {
		key   string
		count int64
	}
	tests := []struct {
		name        string
		query       string
		wantRange   string
		wantEvents  int64
		wantActions []pair
		wantPrins   []pair
	}{
		{
			name: "default is 24h", query: "", wantRange: "24h", wantEvents: 4,
			wantActions: []pair{{"SELECT", 2}, {"DELETE", 1}, {"UPDATE", 1}},
			wantPrins:   []pair{{"sa", 3}, {"bob", 1}},
		},
		{
			name: "1h boundary", query: "&range=1h", wantRange: "1h", wantEvents: 3,
			wantActions: []pair{{"DELETE", 1}, {"SELECT", 1}, {"UPDATE", 1}},
			wantPrins:   []pair{{"sa", 2}, {"bob", 1}},
		},
		{
			name: "7d boundary", query: "&range=7d", wantRange: "7d", wantEvents: 5,
			wantActions: []pair{{"SELECT", 2}, {"DELETE", 1}, {"INSERT", 1}, {"UPDATE", 1}},
			wantPrins:   []pair{{"sa", 3}, {"bob", 1}, {"carol", 1}},
		},
		{
			name: "30d", query: "&range=30d", wantRange: "30d", wantEvents: 6,
			wantActions: []pair{{"SELECT", 3}, {"DELETE", 1}, {"INSERT", 1}, {"UPDATE", 1}},
			wantPrins:   []pair{{"sa", 3}, {"bob", 1}, {"carol", 1}, {"old", 1}},
		},
		{
			name: "all", query: "&range=all", wantRange: "all", wantEvents: 7,
			wantActions: []pair{{"SELECT", 4}, {"DELETE", 1}, {"INSERT", 1}, {"UPDATE", 1}},
			wantPrins:   []pair{{"sa", 3}, {"ancient", 1}, {"bob", 1}, {"carol", 1}, {"old", 1}},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			w := e.do("GET", base+tt.query, "")
			if w.Code != http.StatusOK {
				t.Fatalf("summary = %d %s", w.Code, w.Body)
			}
			got := decodeJSON[tableSummaryJSON](t, w.Body.Bytes())
			if got.Range != tt.wantRange || got.Events != tt.wantEvents {
				t.Fatalf("range/events = %q/%d, want %q/%d", got.Range, got.Events, tt.wantRange, tt.wantEvents)
			}
			if got.LastEventAt == nil || *got.LastEventAt != last {
				t.Fatalf("last_event_at = %v, want %s", got.LastEventAt, last)
			}
			var actions []pair
			for _, a := range got.ByAction {
				actions = append(actions, pair{a.Action, a.Count})
			}
			if !reflect.DeepEqual(actions, tt.wantActions) {
				t.Fatalf("by_action = %+v, want %+v", actions, tt.wantActions)
			}
			var prins []pair
			for _, p := range got.ByPrincipal {
				prins = append(prins, pair{p.Principal, p.Count})
			}
			if !reflect.DeepEqual(prins, tt.wantPrins) {
				t.Fatalf("by_principal = %+v, want %+v", prins, tt.wantPrins)
			}
		})
	}

	t.Run("works for unfollowed table and empty arrays are not null", func(t *testing.T) {
		target := "/api/followed-tables/summary?" + url.Values{
			"instance_id": {"inst1"}, "database_name": {"orders"},
			"schema_name": {"dbo"}, "table_name": {"NoExiste"},
		}.Encode()
		w := e.do("GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("empty summary = %d %s", w.Code, w.Body)
		}
		raw := w.Body.String()
		for _, want := range []string{`"range":"24h"`, `"events":0`, `"last_event_at":null`, `"by_action":[]`, `"by_principal":[]`} {
			if !strings.Contains(raw, want) {
				t.Errorf("empty summary missing %s: %s", want, raw)
			}
		}
	})

	t.Run("top 10 principals from API", func(t *testing.T) {
		for i := 1; i <= 12; i++ {
			name := "user" + string([]byte{'0' + byte(i/10), '0' + byte(i%10)})
			e.seedEvent(t, "top-"+name, "inst1", "orders", "dbo.Top", "SELECT", name, now.Add(-time.Minute), uint64(100+i))
		}
		target := "/api/followed-tables/summary?" + url.Values{
			"instance_id": {"inst1"}, "database_name": {"orders"},
			"schema_name": {"dbo"}, "table_name": {"Top"}, "range": {"1h"},
		}.Encode()
		w := e.do("GET", target, "")
		if w.Code != http.StatusOK {
			t.Fatalf("top summary = %d %s", w.Code, w.Body)
		}
		got := decodeJSON[tableSummaryJSON](t, w.Body.Bytes())
		if got.Events != 12 || len(got.ByPrincipal) != 10 {
			t.Fatalf("top summary = %+v", got)
		}
		for i, p := range got.ByPrincipal {
			want := "user" + string([]byte{'0' + byte((i+1)/10), '0' + byte((i+1)%10)})
			if p.Principal != want || p.Count != 1 {
				t.Fatalf("principal %d = %+v, want %s/1", i, p, want)
			}
		}
	})

	t.Run("missing params and invalid range", func(t *testing.T) {
		for _, target := range []string{
			"/api/followed-tables/summary",
			"/api/followed-tables/summary?database_name=orders&schema_name=dbo&table_name=Clientes",
			"/api/followed-tables/summary?instance_id=inst1&schema_name=dbo&table_name=Clientes",
			"/api/followed-tables/summary?instance_id=inst1&database_name=orders&table_name=Clientes",
			"/api/followed-tables/summary?instance_id=inst1&database_name=orders&schema_name=dbo",
		} {
			w := e.do("GET", target, "")
			if w.Code != http.StatusBadRequest || errorMessage(t, w.Body.Bytes()) == "" {
				t.Errorf("GET %s = %d %s, want 400", target, w.Code, w.Body)
			}
		}
		w := e.do("GET", base+"&range=2h", "")
		if w.Code != http.StatusBadRequest || errorMessage(t, w.Body.Bytes()) == "" {
			t.Fatalf("invalid range = %d %s, want 400", w.Code, w.Body)
		}
	})

	t.Run("viewer allowed", func(t *testing.T) {
		viewer := e.sessionToken(t, auth.RoleViewer)
		w := e.doAs(viewer, "GET", base, "")
		if w.Code != http.StatusOK {
			t.Fatalf("viewer summary = %d %s, want 200", w.Code, w.Body)
		}
	})
}

func TestFollowedProcedureCoverageAndSummaryAPI(t *testing.T) {
	e := newTablesEnv(t)
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	// The procedure is not in any inventory snapshot: following it only
	// requires valid identifiers.
	e.seedEvent(t, "pre", "inst1", "orders", "dbo.sp_orders", "EXECUTE", "old", at.Add(-time.Minute), 1)
	body := `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"sp_orders","object_type":"procedure","label":"execs"}`
	w := e.do("POST", "/api/followed-tables", body)
	if w.Code != http.StatusOK {
		t.Fatalf("follow procedure = %d %s", w.Code, w.Body)
	}
	postRow := decodeJSON[followedCoverageRowJSON](t, w.Body.Bytes())
	if postRow.ObjectType != "procedure" || postRow.TableName != "sp_orders" || postRow.Status != "pending" ||
		postRow.EventsSinceFollowed != 0 || len(postRow.Actions) != 0 || postRow.Label != "execs" {
		t.Fatalf("followed procedure = %+v", postRow)
	}

	// Rejected kind leaves the stored row unchanged.
	w = e.do("POST", "/api/followed-tables",
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"sp_orders","object_type":"view","label":"broken"}`)
	if w.Code != http.StatusBadRequest || errorMessage(t, w.Body.Bytes()) != "object_type must be table or procedure" {
		t.Fatalf("invalid kind = %d %s", w.Code, w.Body)
	}

	e.seedEvent(t, "exec1", "inst1", "orders", "dbo.sp_orders", "EXECUTE", "sa", at, 2)
	e.seedEvent(t, "exec2", "inst1", "orders", "dbo.SP_ORDERS", "EXECUTE", "sa", at.Add(10*time.Second), 3)
	e.seedEvent(t, "alter", "inst1", "orders", "dbo.sp_orders", "ALTER_PROCEDURE", "ddl", at.Add(20*time.Second), 4)
	e.seedEvent(t, "other", "inst1", "orders", "dbo.sp_orders_v2", "EXECUTE", "sa", at.Add(30*time.Second), 5)

	w = e.do("GET", "/api/followed-tables", "")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	list := decodeJSON[followedCoverageListJSON](t, w.Body.Bytes())
	if len(list.Items) != 1 {
		t.Fatalf("list = %+v", list.Items)
	}
	row := list.Items[0]
	wantLast := at.Add(20 * time.Second).UTC().Format(time.RFC3339Nano)
	if row.ObjectType != "procedure" || row.Label != "execs" || row.Status != "covered" ||
		row.LastEventAt == nil || *row.LastEventAt != wantLast || row.EventsSinceFollowed != 3 {
		t.Fatalf("procedure coverage = %+v, want covered by EXECUTE/ALTER_PROCEDURE events", row)
	}

	e.clock = at.Add(time.Minute)
	target := "/api/followed-tables/summary?" + url.Values{
		"instance_id": {"inst1"}, "database_name": {"orders"},
		"schema_name": {"dbo"}, "table_name": {"sp_orders"}, "range": {"24h"},
	}.Encode()
	w = e.do("GET", target, "")
	if w.Code != http.StatusOK {
		t.Fatalf("summary = %d %s", w.Code, w.Body)
	}
	summary := decodeJSON[tableSummaryJSON](t, w.Body.Bytes())
	if summary.Events != 4 || summary.LastEventAt == nil || *summary.LastEventAt != wantLast {
		t.Fatalf("procedure summary = %+v, want 4 events (pre + 2 EXECUTE + ALTER_PROCEDURE)", summary)
	}
	type pair struct {
		key   string
		count int64
	}
	var actions, prins []pair
	for _, a := range summary.ByAction {
		actions = append(actions, pair{a.Action, a.Count})
	}
	for _, p := range summary.ByPrincipal {
		prins = append(prins, pair{p.Principal, p.Count})
	}
	wantActions := []pair{{"EXECUTE", 3}, {"ALTER_PROCEDURE", 1}}
	wantPrins := []pair{{"sa", 2}, {"ddl", 1}, {"old", 1}}
	if !reflect.DeepEqual(actions, wantActions) || !reflect.DeepEqual(prins, wantPrins) {
		t.Fatalf("summary actions=%+v prins=%+v, want %+v %+v", actions, prins, wantActions, wantPrins)
	}

	q := url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}, "schema_name": {"dbo"}, "table_name": {"sp_orders"}}
	if w := e.do("DELETE", "/api/followed-tables?"+q.Encode(), ""); w.Code != http.StatusOK ||
		strings.TrimSpace(w.Body.String()) != `{"deleted":true}` {
		t.Fatalf("delete procedure = %d %s", w.Code, w.Body)
	}
	w = e.do("GET", "/api/followed-tables", "")
	if list = decodeJSON[followedCoverageListJSON](t, w.Body.Bytes()); len(list.Items) != 0 {
		t.Fatalf("procedure still listed after delete: %+v", list.Items)
	}
}
