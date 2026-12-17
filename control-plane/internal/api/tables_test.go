package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

type tablesEnv struct {
	h     http.Handler
	st    *store.Store
	clock time.Time
}

func newTablesEnv(t *testing.T) *tablesEnv {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	e := &tablesEnv{st: st, clock: time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)}
	h := api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken,
		api.WithClock(func() time.Time { return e.clock }))
	e.h = withToken(h)
	return e
}

func (e *tablesEnv) do(method, target, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "localhost:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

func (e *tablesEnv) doAs(token, method, target, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "localhost:8080"
	r.Header.Set("Authorization", "Bearer "+token)
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

func (e *tablesEnv) seedInstance(t *testing.T, id, name string) {
	t.Helper()
	if err := e.st.CreateInstance(context.Background(), store.InstanceRecord{
		ID: id, Name: name, Engine: "sqlserver", Host: "db", Port: 1433,
	}); err != nil {
		t.Fatal(err)
	}
}

func (e *tablesEnv) seedInventory(t *testing.T, instance, database string, at time.Time, tables ...store.InventoryTable) {
	t.Helper()
	if err := e.st.ReplaceInventory(context.Background(), instance, database, tables, at); err != nil {
		t.Fatal(err)
	}
}

func (e *tablesEnv) sessionToken(t *testing.T, role string) string {
	t.Helper()
	token := "sess-" + role + "-" + strings.ReplaceAll(t.Name(), "/", "-")
	now := e.clock.UTC()
	if err := e.st.CreateSession(context.Background(), store.Session{
		TokenHash: auth.HashToken(token), Username: role, DisplayName: role, Role: role,
		CreatedAt: now, ExpiresAt: now.Add(24 * time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	return token
}

func decodeJSON[T any](t *testing.T, body []byte) T {
	t.Helper()
	var v T
	if err := json.Unmarshal(body, &v); err != nil {
		t.Fatalf("decode %q: %v", body, err)
	}
	return v
}

func errorMessage(t *testing.T, body []byte) string {
	t.Helper()
	return decodeJSON[map[string]string](t, body)["error"]
}

type followedRowJSON struct {
	InstanceID   string   `json:"instance_id"`
	DatabaseName string   `json:"database_name"`
	SchemaName   string   `json:"schema_name"`
	TableName    string   `json:"table_name"`
	Actions      []string `json:"actions"`
	Label        string   `json:"label"`
	CreatedAt    string   `json:"created_at"`
	UpdatedAt    string   `json:"updated_at"`
}

type followedListJSON struct {
	Items []followedRowJSON `json:"items"`
}

func TestInventoryEndpoints(t *testing.T) {
	e := newTablesEnv(t)
	w := e.do("GET", "/api/inventories/databases", "")
	if w.Code != http.StatusOK || !strings.Contains(w.Body.String(), `"items":[]`) {
		t.Fatalf("empty databases = %d %s", w.Code, w.Body)
	}

	at := time.Date(2026, 8, 1, 9, 30, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "orders", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int", Nullable: false},
			{Name: "total", Ordinal: 2, DataType: "money", Nullable: true, IsComputed: true,
				SensitivityLabel: "Confidential", SensitivityInformationType: "Financial", SensitivityRank: "5"},
		}},
		store.InventoryTable{SchemaName: "sales", TableName: "items", Columns: []store.InventoryColumn{
			{Name: "sku", Ordinal: 1, DataType: "nvarchar", Nullable: false},
		}},
	)
	e.seedInventory(t, "inst1", "sales", at.Add(time.Hour),
		store.InventoryTable{SchemaName: "dbo", TableName: "invoices", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}})
	e.seedInventory(t, "inst2", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "other", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}})

	t.Run("database summaries sorted", func(t *testing.T) {
		w := e.do("GET", "/api/inventories/databases", "")
		if w.Code != http.StatusOK || !strings.HasPrefix(w.Header().Get("Content-Type"), "application/json") {
			t.Fatalf("status = %d ct=%q body=%s", w.Code, w.Header().Get("Content-Type"), w.Body)
		}
		got := decodeJSON[struct {
			Items []struct {
				InstanceID   string `json:"instance_id"`
				DatabaseName string `json:"database_name"`
				Tables       int    `json:"tables"`
				Columns      int    `json:"columns"`
				UpdatedAt    string `json:"updated_at"`
			} `json:"items"`
		}](t, w.Body.Bytes())
		if len(got.Items) != 3 {
			t.Fatalf("items = %+v", got.Items)
		}
		want := []struct {
			instance, database string
			tables, columns    int
			updatedAt          string
		}{
			{"inst1", "orders", 2, 3, at.UTC().Format(time.RFC3339Nano)},
			{"inst1", "sales", 1, 1, at.Add(time.Hour).UTC().Format(time.RFC3339Nano)},
			{"inst2", "orders", 1, 1, at.UTC().Format(time.RFC3339Nano)},
		}
		for i, w := range want {
			got := got.Items[i]
			if got.InstanceID != w.instance || got.DatabaseName != w.database || got.Tables != w.tables ||
				got.Columns != w.columns || got.UpdatedAt != w.updatedAt {
				t.Errorf("item %d = %+v, want %+v", i, got, w)
			}
		}
	})

	t.Run("tables with columns ordered", func(t *testing.T) {
		q := url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}}
		w := e.do("GET", "/api/inventories/tables?"+q.Encode(), "")
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		if strings.Contains(w.Body.String(), `"columns":null`) || strings.Contains(w.Body.String(), `"items":null`) {
			t.Fatalf("json arrays must not be null: %s", w.Body)
		}
		got := decodeJSON[struct {
			Items []struct {
				SchemaName string `json:"schema_name"`
				TableName  string `json:"table_name"`
				Columns    []struct {
					Name                       string `json:"name"`
					Ordinal                    int    `json:"ordinal"`
					DataType                   string `json:"data_type"`
					Nullable                   bool   `json:"nullable"`
					IsComputed                 bool   `json:"is_computed"`
					SensitivityLabel           string `json:"sensitivity_label"`
					SensitivityInformationType string `json:"sensitivity_information_type"`
					SensitivityRank            string `json:"sensitivity_rank"`
				} `json:"columns"`
				Followed *struct {
					Actions   []string `json:"actions"`
					Label     string   `json:"label"`
					UpdatedAt string   `json:"updated_at"`
				} `json:"followed"`
			} `json:"items"`
			Total int `json:"total"`
		}](t, w.Body.Bytes())
		if got.Total != 2 || len(got.Items) != 2 {
			t.Fatalf("tables = %+v", got)
		}
		if got.Items[0].SchemaName != "dbo" || got.Items[0].TableName != "orders" ||
			got.Items[1].SchemaName != "sales" || got.Items[1].TableName != "items" {
			t.Fatalf("table order = %+v", got.Items)
		}
		if len(got.Items[0].Columns) != 2 || got.Items[0].Columns[0].Name != "id" ||
			got.Items[0].Columns[0].Ordinal != 1 || got.Items[0].Columns[0].DataType != "int" ||
			got.Items[0].Columns[0].Nullable || got.Items[0].Columns[0].IsComputed {
			t.Fatalf("column 0 = %+v", got.Items[0].Columns)
		}
		total := got.Items[0].Columns[1]
		if total.Name != "total" || total.Ordinal != 2 || total.DataType != "money" || !total.Nullable ||
			!total.IsComputed || total.SensitivityLabel != "Confidential" ||
			total.SensitivityInformationType != "Financial" || total.SensitivityRank != "5" {
			t.Fatalf("column 1 = %+v", total)
		}
		if got.Items[0].Followed != nil || got.Items[1].Followed != nil {
			t.Fatalf("followed must be null before following: %+v", got.Items)
		}
	})

	t.Run("followed attached to tables", func(t *testing.T) {
		body := `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"orders","actions":["SELECT","UPDATE"],"label":"core"}`
		if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
			t.Fatalf("follow = %d %s", w.Code, w.Body)
		}
		q := url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}}
		w := e.do("GET", "/api/inventories/tables?"+q.Encode(), "")
		if w.Code != http.StatusOK {
			t.Fatalf("status = %d body=%s", w.Code, w.Body)
		}
		got := decodeJSON[struct {
			Items []struct {
				TableName string `json:"table_name"`
				Followed  *struct {
					Actions   []string `json:"actions"`
					Label     string   `json:"label"`
					UpdatedAt string   `json:"updated_at"`
				} `json:"followed"`
			} `json:"items"`
		}](t, w.Body.Bytes())
		f := got.Items[0].Followed
		if f == nil || !reflect.DeepEqual(f.Actions, []string{"SELECT", "UPDATE"}) || f.Label != "core" ||
			f.UpdatedAt != e.clock.UTC().Format(time.RFC3339Nano) {
			t.Fatalf("followed = %+v", f)
		}
		if got.Items[1].Followed != nil {
			t.Fatalf("unfollowed table has followed: %+v", got.Items[1].Followed)
		}
	})

	t.Run("missing params and unknown database", func(t *testing.T) {
		for _, target := range []string{
			"/api/inventories/tables",
			"/api/inventories/tables?instance_id=inst1",
			"/api/inventories/tables?database_name=orders",
		} {
			w := e.do("GET", target, "")
			if w.Code != http.StatusBadRequest || errorMessage(t, w.Body.Bytes()) == "" {
				t.Errorf("%s = %d %s, want 400", target, w.Code, w.Body)
			}
		}
		w := e.do("GET", "/api/inventories/tables?instance_id=inst1&database_name=nope", "")
		if w.Code != http.StatusOK || !strings.Contains(w.Body.String(), `"items":[]`) ||
			!strings.Contains(w.Body.String(), `"total":0`) {
			t.Fatalf("unknown database = %d %s", w.Code, w.Body)
		}
	})
}

func TestFollowedTablesCRUDAndValidation(t *testing.T) {
	e := newTablesEnv(t)
	e.seedInstance(t, "inst1", "SQL 01")
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "alpha"},
		store.InventoryTable{SchemaName: "dbo", TableName: "customers"},
		store.InventoryTable{SchemaName: "dbo", TableName: "orders"},
		store.InventoryTable{SchemaName: "sales", TableName: "zeta"},
	)

	createdAt := "2026-08-01T09:00:00Z"
	body := `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["update","SELECT","select"],"label":"  VIP  "}`
	w := e.do("POST", "/api/followed-tables", body)
	if w.Code != http.StatusOK {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	row := decodeJSON[followedRowJSON](t, w.Body.Bytes())
	if row.InstanceID != "inst1" || row.DatabaseName != "orders" || row.SchemaName != "dbo" ||
		row.TableName != "customers" || !reflect.DeepEqual(row.Actions, []string{"SELECT", "UPDATE"}) ||
		row.Label != "VIP" || row.CreatedAt != createdAt || row.UpdatedAt != createdAt {
		t.Fatalf("created row = %+v", row)
	}

	e.clock = e.clock.Add(time.Minute)
	w = e.do("POST", "/api/followed-tables",
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["delete"],"label":""}`)
	if w.Code != http.StatusOK {
		t.Fatalf("upsert = %d %s", w.Code, w.Body)
	}
	row = decodeJSON[followedRowJSON](t, w.Body.Bytes())
	if row.CreatedAt != createdAt || row.UpdatedAt != "2026-08-01T09:01:00Z" ||
		!reflect.DeepEqual(row.Actions, []string{"DELETE"}) || row.Label != "" {
		t.Fatalf("updated row = %+v", row)
	}

	for _, spec := range []struct{ schema, table string }{
		{"sales", "zeta"}, {"dbo", "alpha"}, {"dbo", "orders"},
	} {
		body := fmt.Sprintf(`{"instance_id":"inst1","database_name":"orders","schema_name":%q,"table_name":%q,"actions":["insert"],"label":""}`,
			spec.schema, spec.table)
		if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
			t.Fatalf("follow %s.%s = %d %s", spec.schema, spec.table, w.Code, w.Body)
		}
	}
	w = e.do("GET", "/api/followed-tables", "")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	list := decodeJSON[followedListJSON](t, w.Body.Bytes())
	var keys []string
	for _, r := range list.Items {
		keys = append(keys, r.SchemaName+"."+r.TableName+":"+strings.Join(r.Actions, ","))
	}
	wantKeys := []string{
		"dbo.alpha:INSERT",
		"dbo.customers:DELETE",
		"dbo.orders:INSERT",
		"sales.zeta:INSERT",
	}
	if !reflect.DeepEqual(keys, wantKeys) {
		t.Fatalf("list = %v, want %v", keys, wantKeys)
	}

	w = e.do("POST", "/api/followed-tables",
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["select"],"label":"keep"}`)
	if w.Code != http.StatusOK {
		t.Fatalf("set baseline = %d %s", w.Code, w.Body)
	}
	baseline := decodeJSON[followedRowJSON](t, w.Body.Bytes())

	longLabel := strings.Repeat("é", 65)
	validLabel := strings.Repeat("é", 64)
	invalid := []struct {
		name, body, errMsg string
		code               int
	}{
		{"unknown field", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"alpha","actions":["SELECT"],"extra":true}`, "", 400},
		{"empty actions", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":[],"label":""}`, "invalid action", 400},
		{"missing actions field", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","label":""}`, "invalid action", 400},
		{"unknown action", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["SELECT","TRUNCATE"],"label":""}`, "invalid action", 400},
		{"empty action", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":[""],"label":""}`, "invalid action", 400},
		{"label too long", fmt.Sprintf(`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["SELECT"],"label":%q}`, longLabel), "label must be at most 64 characters", 400},
		{"missing table in inventory", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"ghost","actions":["SELECT"],"label":""}`, "table not found in inventory", 404},
		{"missing table field", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","actions":["SELECT"],"label":""}`, "", 400},
	}
	for _, c := range invalid {
		t.Run(c.name, func(t *testing.T) {
			w := e.do("POST", "/api/followed-tables", c.body)
			if w.Code != c.code {
				t.Fatalf("status = %d, want %d; body=%s", w.Code, c.code, w.Body)
			}
			if c.errMsg != "" && errorMessage(t, w.Body.Bytes()) != c.errMsg {
				t.Fatalf("error = %q, want %q", errorMessage(t, w.Body.Bytes()), c.errMsg)
			} else if c.errMsg == "" && errorMessage(t, w.Body.Bytes()) == "" {
				t.Fatalf("expected error body, got %s", w.Body)
			}
		})
	}
	w = e.do("GET", "/api/followed-tables", "")
	afterInvalid := decodeJSON[followedListJSON](t, w.Body.Bytes())
	if len(afterInvalid.Items) != 4 {
		t.Fatalf("rejected requests changed rows: %+v", afterInvalid.Items)
	}
	for _, r := range afterInvalid.Items {
		if r.SchemaName == "dbo" && r.TableName == "customers" &&
			(r.Label != baseline.Label || !reflect.DeepEqual(r.Actions, baseline.Actions) || r.UpdatedAt != baseline.UpdatedAt) {
			t.Fatalf("rejected request changed followed row: got %+v want %+v", r, baseline)
		}
	}

	w = e.do("POST", "/api/followed-tables",
		fmt.Sprintf(`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"alpha","actions":["SELECT"],"label":%q}`, validLabel))
	if w.Code != http.StatusOK || decodeJSON[followedRowJSON](t, w.Body.Bytes()).Label != validLabel {
		t.Fatalf("64-rune label = %d %s", w.Code, w.Body)
	}

	t.Run("delete", func(t *testing.T) {
		for _, target := range []string{
			"/api/followed-tables",
			"/api/followed-tables?instance_id=inst1",
			"/api/followed-tables?instance_id=inst1&database_name=orders&schema_name=dbo",
		} {
			if w := e.do("DELETE", target, ""); w.Code != http.StatusBadRequest {
				t.Errorf("DELETE %s = %d %s, want 400", target, w.Code, w.Body)
			}
		}
		q := url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}, "schema_name": {"dbo"}, "table_name": {"alpha"}}
		w := e.do("DELETE", "/api/followed-tables?"+q.Encode(), "")
		if w.Code != http.StatusOK || strings.TrimSpace(w.Body.String()) != `{"deleted":true}` {
			t.Fatalf("delete = %d %s", w.Code, w.Body)
		}
		w = e.do("DELETE", "/api/followed-tables?"+q.Encode(), "")
		if w.Code != http.StatusNotFound || errorMessage(t, w.Body.Bytes()) != "followed table not found" {
			t.Fatalf("second delete = %d %s", w.Code, w.Body)
		}
		q.Set("table_name", "never")
		w = e.do("DELETE", "/api/followed-tables?"+q.Encode(), "")
		if w.Code != http.StatusNotFound || errorMessage(t, w.Body.Bytes()) != "followed table not found" {
			t.Fatalf("missing delete = %d %s", w.Code, w.Body)
		}
	})
}

func TestFollowedTablesAndInventoryViewerAccess(t *testing.T) {
	e := newTablesEnv(t)
	e.seedInstance(t, "inst1", "SQL 01")
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "customers", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}})
	body := `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["SELECT"],"label":"pii"}`
	if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
		t.Fatalf("seed followed = %d %s", w.Code, w.Body)
	}
	viewer := e.sessionToken(t, auth.RoleViewer)

	for _, target := range []string{
		"/api/inventories/databases",
		"/api/inventories/tables?instance_id=inst1&database_name=orders",
		"/api/followed-tables",
	} {
		w := e.doAs(viewer, "GET", target, "")
		if w.Code != http.StatusOK {
			t.Errorf("viewer GET %s = %d %s, want 200", target, w.Code, w.Body)
		}
	}
	forbidden := []struct{ method, target, body string }{
		{"POST", "/api/followed-tables", `{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"customers","actions":["DELETE"],"label":"x"}`},
		{"DELETE", "/api/followed-tables?" + url.Values{"instance_id": {"inst1"}, "database_name": {"orders"}, "schema_name": {"dbo"}, "table_name": {"customers"}}.Encode(), ""},
		{"GET", "/api/followed-tables/script?instance_id=inst1&database_name=orders", ""},
	}
	for _, c := range forbidden {
		w := e.doAs(viewer, c.method, c.target, c.body)
		if w.Code != http.StatusForbidden || strings.TrimSpace(w.Body.String()) != `{"error":"forbidden"}` {
			t.Errorf("viewer %s %s = %d %q, want 403 forbidden", c.method, c.target, w.Code, w.Body)
		}
	}
	w := e.do("GET", "/api/followed-tables", "")
	list := decodeJSON[followedListJSON](t, w.Body.Bytes())
	if len(list.Items) != 1 || list.Items[0].Label != "pii" || !reflect.DeepEqual(list.Items[0].Actions, []string{"SELECT"}) {
		t.Fatalf("viewer requests changed followed tables: %+v", list.Items)
	}
}

func TestFollowedTableScript(t *testing.T) {
	e := newTablesEnv(t)
	e.seedInstance(t, "inst1", "SQL 01")
	at := time.Date(2026, 8, 1, 9, 0, 0, 0, time.UTC)
	e.seedInventory(t, "inst1", "orders", at,
		store.InventoryTable{SchemaName: "dbo", TableName: "Clientes"},
		store.InventoryTable{SchemaName: "dbo", TableName: "Cuentas"},
		store.InventoryTable{SchemaName: "sales", TableName: "Pedidos"},
		store.InventoryTable{SchemaName: "dbo", TableName: "Secretos"},
	)
	follows := []string{
		`{"instance_id":"inst1","database_name":"orders","schema_name":"sales","table_name":"Pedidos","actions":["delete","insert","select"],"label":""}`,
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Cuentas","actions":["insert"],"label":""}`,
		`{"instance_id":"inst1","database_name":"orders","schema_name":"dbo","table_name":"Clientes","actions":["update","SELECT"],"label":"pii"}`,
	}
	for _, body := range follows {
		if w := e.do("POST", "/api/followed-tables", body); w.Code != http.StatusOK {
			t.Fatalf("follow = %d %s", w.Code, w.Body)
		}
	}

	target := "/api/followed-tables/script?instance_id=inst1&database_name=orders"
	w := e.do("GET", target, "")
	if w.Code != http.StatusOK {
		t.Fatalf("script = %d %s", w.Code, w.Body)
	}
	if ct := w.Header().Get("Content-Type"); ct != "text/plain; charset=utf-8" {
		t.Fatalf("content-type = %q", ct)
	}
	body := w.Body.String()
	for _, want := range []string{
		"inst1", "SQL 01", "2026-08-01T09:00:00Z", "SET NOCOUNT ON;",
		"USE [orders];",
		"SELECT audit_guid FROM sys.server_audits WHERE name = N'SqlAuditPlatform'",
		"FROM sys.database_audit_specifications WHERE audit_guid = @audit_guid",
		"IF @spec_id IS NULL",
		"CREATE DATABASE AUDIT SPECIFICATION [sqlaudit_tables]",
		"FOR SERVER AUDIT [SqlAuditPlatform]",
		"ADD (SELECT, UPDATE ON [dbo].[Clientes] BY public)",
		"ADD (INSERT ON [dbo].[Cuentas] BY public)",
		"ADD (DELETE, INSERT, SELECT ON [sales].[Pedidos] BY public)",
		"N'ALTER DATABASE AUDIT SPECIFICATION ' + QUOTENAME(@spec_name)",
		"WITH (STATE = ON)",
	} {
		if !strings.Contains(body, want) {
			t.Errorf("script missing %q\n%s", want, body)
		}
	}
	if strings.Contains(body, "Secretos") {
		t.Errorf("script includes an unfollowed table:\n%s", body)
	}
	iClientes := strings.Index(body, "[dbo].[Clientes]")
	iCuentas := strings.Index(body, "[dbo].[Cuentas]")
	iPedidos := strings.Index(body, "[sales].[Pedidos]")
	if iClientes < 0 || iCuentas < 0 || iPedidos < 0 || !(iClientes < iCuentas && iCuentas < iPedidos) {
		t.Errorf("script table order is not deterministic:\n%s", body)
	}
	w2 := e.do("GET", target, "")
	if w2.Code != http.StatusOK || w2.Body.String() != body {
		t.Fatalf("script is not deterministic: first=%q second=%q", body, w2.Body)
	}

	w = e.do("GET", "/api/followed-tables/script?instance_id=inst1&database_name=other", "")
	if w.Code != http.StatusNotFound || errorMessage(t, w.Body.Bytes()) != "no followed tables" {
		t.Fatalf("empty script = %d %s", w.Code, w.Body)
	}
	for _, target := range []string{
		"/api/followed-tables/script",
		"/api/followed-tables/script?instance_id=inst1",
		"/api/followed-tables/script?database_name=orders",
	} {
		w := e.do("GET", target, "")
		if w.Code != http.StatusBadRequest || errorMessage(t, w.Body.Bytes()) == "" {
			t.Errorf("GET %s = %d %s, want 400", target, w.Code, w.Body)
		}
	}
}
