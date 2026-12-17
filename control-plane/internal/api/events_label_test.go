package api_test

import (
	"net/http"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestEventsEndpointLabelFilter(t *testing.T) {
	e := newTablesEnv(t)
	e.seedInstance(t, "inst1", "SQL 01")
	e.seedInstance(t, "inst2", "SQL 02")
	invAt := time.Date(2026, 8, 1, 8, 0, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", invAt,
		store.InventoryTable{SchemaName: "dbo", TableName: "Clientes", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
			{Name: "email", Ordinal: 2, DataType: "nvarchar", SensitivityLabel: "Confidential"},
			{Name: "phone", Ordinal: 3, DataType: "nvarchar", SensitivityLabel: "Confidential"},
		}},
		store.InventoryTable{SchemaName: "dbo", TableName: "Pedidos", Columns: []store.InventoryColumn{
			{Name: "total", Ordinal: 1, DataType: "money", SensitivityLabel: "Secreto"},
			{Name: "note", Ordinal: 2, DataType: "nvarchar", SensitivityLabel: "Secreto"},
		}},
		store.InventoryTable{SchemaName: "dbo", TableName: "Áreas", Columns: []store.InventoryColumn{
			{Name: "nombre", Ordinal: 1, DataType: "nvarchar", SensitivityLabel: "Confidencial Área"},
		}},
	)
	for _, body := range []string{
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Clientes","actions":["SELECT"],"label":"  pii  "}`,
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Áreas","actions":["SELECT"],"label":"Dato Ágil"}`,
	} {
		if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
			t.Fatalf("follow %s = %d %s", body, w.Code, w.Body)
		}
	}
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	seed := func(id, instance, database, object, action string, offset time.Duration, seq uint64) {
		t.Helper()
		e.seedEvent(t, id, instance, database, object, action, "alice", at.Add(offset), seq)
	}
	seed("c1", "inst1", "orders", "dbo.Clientes", "SELECT", time.Second, 1)
	seed("c2", "inst1", "orders", "DBO.CLIENTES", "UPDATE", 2*time.Second, 2)
	seed("c3", "inst1", "orders", "dbo.Clientes", "SELECT", 3*time.Second, 3)
	seed("p1", "inst1", "orders", "dbo.Pedidos", "SELECT", 4*time.Second, 4)
	seed("a1", "inst1", "orders", "DBO.ÁREAS", "SELECT", 5*time.Second, 5)
	seed("a2", "inst1", "orders", "dbo.áreas", "UPDATE", 6*time.Second, 6)
	seed("bare", "inst1", "orders", "Clientes", "SELECT", 7*time.Second, 7)
	seed("bare-areas", "inst1", "orders", "Áreas", "SELECT", 8*time.Second, 8)
	seed("other-schema", "inst1", "orders", "sales.Clientes", "SELECT", 9*time.Second, 9)
	seed("other-db", "inst1", "db2", "dbo.Clientes", "SELECT", 10*time.Second, 10)
	seed("other-instance", "inst2", "orders", "dbo.Clientes", "SELECT", 11*time.Second, 11)
	seed("unlabeled", "inst1", "orders", "dbo.Otros", "SELECT", 12*time.Second, 12)

	allIDs := []string{"unlabeled", "other-instance", "other-db", "other-schema", "bare-areas",
		"bare", "a2", "a1", "p1", "c3", "c2", "c1"}
	tests := []struct {
		name      string
		query     url.Values
		want      []string
		wantTotal int
	}{
		{"followed label exact case-insensitive", url.Values{"label": {"PII"}}, []string{"c3", "c2", "c1"}, 3},
		{"native label multi-column once", url.Values{"label": {"SECRETO"}}, []string{"p1"}, 1},
		{"native label shared columns once", url.Values{"label": {"confidential"}}, []string{"c3", "c2", "c1"}, 3},
		{"Unicode native label", url.Values{"label": {"confidencial área"}}, []string{"a2", "a1"}, 2},
		{"Unicode followed label", url.Values{"label": {"dato ágil"}}, []string{"a2", "a1"}, 2},
		{"trimmed label", url.Values{"label": {"  PII  "}}, []string{"c3", "c2", "c1"}, 3},
		{"empty label no filter", url.Values{"label": {""}}, allIDs, 12},
		{"whitespace label no filter", url.Values{"label": {"   "}}, allIDs, 12},
		{"unknown label no match", url.Values{"label": {"nope"}}, []string{}, 0},
		{"combined with object instance database range", url.Values{
			"label":    {"pii"},
			"object":   {"dbo.clientes"},
			"instance": {"inst1"},
			"database": {"orders"},
			"from":     {at.Add(2 * time.Second).Format(time.RFC3339)},
			"to":       {at.Add(3 * time.Second).Format(time.RFC3339)},
		}, []string{"c2"}, 1},
		{"combined with action", url.Values{"label": {"PII"}, "action": {"UPDATE"}, "instance": {"inst1"}}, []string{"c2"}, 1},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			target := "/api/events?" + tt.query.Encode()
			w := e.do("GET", target, "")
			if w.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", w.Code, w.Body)
			}
			if ct := w.Header().Get("Content-Type"); !strings.HasPrefix(ct, "application/json") {
				t.Fatalf("content-type = %q", ct)
			}
			body := w.Body.String()
			if strings.Contains(body, `"items":null`) {
				t.Fatalf("items must never be null: %s", body)
			}
			page := decodePage(t, w.Body.Bytes())
			if got := eventIDs(page.Items); !sameStrings(got, tt.want) {
				t.Fatalf("got ids %v, want %v", got, tt.want)
			}
			if page.Total != tt.wantTotal {
				t.Fatalf("total = %d, want %d", page.Total, tt.wantTotal)
			}
			if len(tt.want) == 0 && !strings.Contains(body, `"items":[]`) {
				t.Fatalf("empty items must be [], got %s", body)
			}
		})
	}

	t.Run("pagination totals", func(t *testing.T) {
		for _, tc := range []struct {
			name       string
			query      string
			want       []string
			wantTotal  int
			wantLimit  int
			wantOffset int
		}{
			{"first page", "label=pii&limit=1", []string{"c3"}, 3, 1, 0},
			{"second page", "label=pii&limit=1&offset=1", []string{"c2"}, 3, 1, 1},
			{"past end", "label=pii&limit=1&offset=3", []string{}, 3, 1, 3},
		} {
			t.Run(tc.name, func(t *testing.T) {
				w := e.do("GET", "/api/events?"+tc.query, "")
				if w.Code != http.StatusOK {
					t.Fatalf("status = %d, body %s", w.Code, w.Body)
				}
				body := w.Body.String()
				if strings.Contains(body, `"items":null`) {
					t.Fatalf("items must never be null: %s", body)
				}
				page := decodePage(t, w.Body.Bytes())
				if got := eventIDs(page.Items); !sameStrings(got, tc.want) {
					t.Fatalf("got ids %v, want %v", got, tc.want)
				}
				if page.Total != tc.wantTotal || page.Limit != tc.wantLimit || page.Offset != tc.wantOffset {
					t.Fatalf("page meta = total %d limit %d offset %d, want %d/%d/%d",
						page.Total, page.Limit, page.Offset, tc.wantTotal, tc.wantLimit, tc.wantOffset)
				}
				if len(tc.want) == 0 && !strings.Contains(body, `"items":[]`) {
					t.Fatalf("empty items must be [], got %s", body)
				}
			})
		}
	})

	t.Run("current followed label update", func(t *testing.T) {
		w := e.do("POST", "/api/followed-tables",
			`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Clientes","actions":["SELECT"],"label":" Cliente VIP "}`)
		if w.Code != http.StatusOK {
			t.Fatalf("update follow = %d %s", w.Code, w.Body)
		}
		if row := decodeJSON[followedRowJSON](t, w.Body.Bytes()); row.Label != "Cliente VIP" {
			t.Fatalf("stored label = %q, want trimmed Cliente VIP", row.Label)
		}
		w = e.do("GET", "/api/events?label=pii", "")
		if w.Code != http.StatusOK {
			t.Fatalf("old label = %d %s", w.Code, w.Body)
		}
		body := w.Body.String()
		page := decodePage(t, w.Body.Bytes())
		if page.Total != 0 || len(page.Items) != 0 || !strings.Contains(body, `"items":[]`) {
			t.Fatalf("old label must not match: %s", body)
		}
		w = e.do("GET", "/api/events?"+url.Values{"label": {"cliente vip"}}.Encode(), "")
		if w.Code != http.StatusOK {
			t.Fatalf("new label = %d %s", w.Code, w.Body)
		}
		page = decodePage(t, w.Body.Bytes())
		if got, want := eventIDs(page.Items), []string{"c3", "c2", "c1"}; !sameStrings(got, want) || page.Total != 3 {
			t.Fatalf("new label = ids %v total %d, want %v/3", got, page.Total, want)
		}
	})
}
