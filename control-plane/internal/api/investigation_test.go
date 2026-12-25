package api_test

import (
	"context"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func investigationEvent(t *testing.T, st *store.Store, id, instance, database, object, action, principal string, at time.Time, seq uint64) {
	t.Helper()
	db := database
	obj := object
	var host *string
	if principal == "alice" {
		h := "1.2.3.4"
		host = &h
	}
	if err := st.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, DatabaseName: &db,
		Engine: "sql_server", Category: "dml", Action: action, Principal: principal, ClientHost: host,
		ObjectName: &obj, Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: `{}`,
	}); err != nil {
		t.Fatalf("insert %s: %v", id, err)
	}
}

func TestClassifiedCondition(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC().Truncate(time.Millisecond)
	at := now.Add(-2 * time.Minute)
	invAt := now.Add(-time.Hour)
	tables := []store.InventoryTable{
		{SchemaName: "dbo", TableName: "Clientes", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
			{Name: "email", Ordinal: 2, DataType: "nvarchar", SensitivityLabel: "Confidential"},
		}},
		{SchemaName: "dbo", TableName: "Pedidos", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}},
		{SchemaName: "dbo", TableName: "Labeled", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}},
	}
	if err := st.ReplaceInventory(ctx, "inst1", "db1", tables, invAt); err != nil {
		t.Fatal(err)
	}
	if err := st.ReplaceInventory(ctx, "inst2", "db1", []store.InventoryTable{
		{SchemaName: "dbo", TableName: "Clientes", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}},
	}, invAt); err != nil {
		t.Fatal(err)
	}
	if _, err := st.UpsertFollowedTable(ctx, store.FollowedTable{
		InstanceID: "inst1", DatabaseName: "db1", SchemaName: "dbo", TableName: "Labeled",
		ObjectType: store.FollowedObjectTable, Label: "PII", CreatedAt: invAt, UpdatedAt: invAt,
	}); err != nil {
		t.Fatal(err)
	}

	events := []struct{ id, instance, database, object, action string }{
		{"e1", "inst1", "db1", "dbo.Clientes", "SELECT"},
		{"e2", "inst1", "db1", "dbo.Clientes", "UPDATE"},
		{"e3", "inst1", "db1", "dbo.Labeled", "SELECT"},
		{"e4", "inst1", "db1", "dbo.Pedidos", "SELECT"},
		{"e5", "inst1", "db1", "dbo.Missing", "SELECT"},
		{"e6", "inst2", "db1", "dbo.Clientes", "SELECT"},
		{"e7", "inst1", "db2", "dbo.Clientes", "SELECT"},
		{"e8", "inst3", "db1", "dbo.Any", "SELECT"},
		{"e9", "inst1", "db1", "DBO.CLIENTES", "SELECT"},
	}
	for i, e := range events {
		investigationEvent(t, st, e.id, e.instance, e.database, e.object, e.action, "alice", at.Add(time.Duration(i)*time.Second), uint64(i+1))
	}

	preview := func(extra string) int64 {
		t.Helper()
		body := `{"filter":{"category":"dml","success":true},"group_by":["principal","instance_id"],"threshold":1,"window_seconds":3600` + extra + `}`
		w := alarmReq(h, "POST", "/api/alarm-rules/preview", body)
		if w.Code != http.StatusOK {
			t.Fatalf("preview %s = %d %s", extra, w.Code, w.Body)
		}
		return decode[struct{ Matched int64 }](t, w).Matched
	}
	if got := preview(`,"classified":true`); got != 4 {
		t.Errorf("classified=true matched %d, want 4", got)
	}
	if got := preview(`,"classified":false`); got != 9 {
		t.Errorf("classified=false matched %d, want 9", got)
	}
	if got := preview(""); got != 9 {
		t.Errorf("absent classified matched %d, want 9", got)
	}
	w := alarmReq(h, "POST", "/api/alarm-rules/preview",
		`{"filter":{"category":"dml","success":true,"instance":"inst3"},"group_by":["principal"],"threshold":1,"window_seconds":3600,"classified":true}`)
	if got := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || got.Matched != 0 {
		t.Errorf("no inventory matched %d, status %d %s", got.Matched, w.Code, w.Body)
	}

	const base = `"filter":{"category":"dml","success":true},"group_by":["principal","instance_id"],"threshold":1,"window_seconds":3600`
	w = alarmReq(h, "POST", "/api/alarm-rules", `{"name":"classified","channel_ids":[],`+base+`,"classified":true}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("create = %d %s", w.Code, w.Body)
	}
	type rule struct {
		ID         string `json:"id"`
		Classified *bool  `json:"classified"`
	}
	created := decode[rule](t, w)
	if created.ID == "" || created.Classified == nil || !*created.Classified {
		t.Fatalf("created = %s", w.Body)
	}
	w = alarmReq(h, "GET", "/api/alarm-rules/"+created.ID+"/preview", "")
	if got := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || got.Matched != 4 {
		t.Errorf("saved preview = %d %s", w.Code, w.Body)
	}
	put := func(extra string) rule {
		t.Helper()
		w := alarmReq(h, "PUT", "/api/alarm-rules/"+created.ID, `{"name":"edited","channel_ids":[],`+base+extra+`}`)
		if w.Code != http.StatusOK {
			t.Fatalf("PUT %s = %d %s", extra, w.Code, w.Body)
		}
		return decode[rule](t, w)
	}
	if got := put(""); got.Classified == nil || !*got.Classified {
		t.Errorf("PUT absent erased classified: %+v", got)
	}
	if got := put(`,"classified":false`); got.Classified == nil || *got.Classified {
		t.Errorf("PUT false = %+v", got)
	}
	if got := put(`,"classified":null`); got.Classified != nil {
		t.Errorf("PUT null did not remove: %+v", got)
	}
	if got := put(""); got.Classified != nil {
		t.Errorf("PUT absent after null restored: %+v", got)
	}
	if w := alarmReq(h, "PUT", "/api/alarm-rules/"+created.ID, `{"name":"bad","channel_ids":[],`+base+`,"classified":"yes"}`); w.Code != http.StatusBadRequest {
		t.Errorf("bad classified PUT = %d %s", w.Code, w.Body)
	}
	if stored, _ := st.GetRule(ctx, created.ID); stored.Enabled && stored.Name != "edited" {
		t.Errorf("rejected PUT changed rule: %+v", stored)
	}
}

func TestClassifiedTemplate(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	for id, cats := range map[string]string{"all": "", "partial": "login"} {
		if err := st.CreateInstance(ctx, store.InstanceRecord{ID: id, Name: id, Engine: "sql_server", Categories: cats}); err != nil {
			t.Fatal(err)
		}
	}
	now := time.Now().UTC()
	invAt := now.Add(-time.Hour)
	if err := st.ReplaceInventory(ctx, "all", "db1", []store.InventoryTable{
		{SchemaName: "dbo", TableName: "Secret", Columns: []store.InventoryColumn{
			{Name: "email", Ordinal: 1, DataType: "nvarchar", SensitivityLabel: "Confidential"},
		}},
		{SchemaName: "dbo", TableName: "Public", Columns: []store.InventoryColumn{
			{Name: "id", Ordinal: 1, DataType: "int"},
		}},
	}, invAt); err != nil {
		t.Fatal(err)
	}
	investigationEvent(t, st, "s1", "all", "db1", "dbo.Secret", "SELECT", "alice", now.Add(-time.Minute), 1)
	investigationEvent(t, st, "s2", "all", "db1", "dbo.Public", "SELECT", "alice", now.Add(-time.Minute), 2)

	type gap struct {
		InstanceID        string   `json:"instance_id"`
		MissingCategories []string `json:"missing_categories"`
	}
	type tpl struct {
		Key           string                  `json:"key"`
		Name          struct{ ES, EN string } `json:"name"`
		Severity      string                  `json:"severity"`
		Categories    []string                `json:"categories"`
		Filter        map[string]any          `json:"filter"`
		GroupBy       []string                `json:"group_by"`
		Threshold     int                     `json:"threshold"`
		WindowSeconds int                     `json:"window_seconds"`
		Classified    *bool                   `json:"classified"`
		Inputs        []struct {
			Name string `json:"name"`
		} `json:"inputs"`
		CoverageGaps []gap `json:"coverage_gaps"`
	}
	w := alarmReq(h, "GET", "/api/alarm-templates", "")
	if w.Code != http.StatusOK {
		t.Fatalf("templates = %d %s", w.Code, w.Body)
	}
	var list []tpl
	list = decode[[]tpl](t, w)
	if len(list) != 23 {
		t.Fatalf("templates = %d, want 23", len(list))
	}
	var got *tpl
	for i := range list {
		if list[i].Key == "classified" {
			got = &list[i]
		}
	}
	if got == nil {
		t.Fatal("classified template missing")
	}
	if got.Name.ES != "Acceso a datos clasificados" || got.Name.EN == "" || got.Severity != "high" ||
		!slices.Equal(got.Categories, []string{"dml"}) || got.Filter["category"] != "dml" ||
		got.Filter["success"] != true || got.Classified == nil || !*got.Classified ||
		!slices.Equal(got.GroupBy, []string{"principal", "object_name", "instance_id"}) ||
		got.Threshold != 1 || got.WindowSeconds != 3600 || len(got.Inputs) != 0 {
		t.Errorf("classified template = %+v", got)
	}
	if len(got.CoverageGaps) != 1 || got.CoverageGaps[0].InstanceID != "partial" ||
		!slices.Equal(got.CoverageGaps[0].MissingCategories, []string{"dml"}) {
		t.Errorf("classified gaps = %+v", got.CoverageGaps)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/classified/preview", `{"range":"1h"}`)
	if p := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || p.Matched != 1 {
		t.Errorf("classified preview = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/classified/activate", `{}`)
	if w.Code != http.StatusCreated {
		t.Fatalf("activate = %d %s", w.Code, w.Body)
	}
	rule := decode[struct {
		TemplateKey string   `json:"template_key"`
		Classified  *bool    `json:"classified"`
		GroupBy     []string `json:"group_by"`
		Threshold   int      `json:"threshold"`
	}](t, w)
	if rule.TemplateKey != "classified" || rule.Classified == nil || !*rule.Classified ||
		!slices.Equal(rule.GroupBy, []string{"principal", "object_name", "instance_id"}) || rule.Threshold != 1 {
		t.Errorf("activated = %s", w.Body)
	}
}

func TestTimelineEndpoint(t *testing.T) {
	h, st := newTestHandler(t)
	now := time.Now().UTC().Truncate(time.Second)
	base := now.Add(-30 * time.Minute)
	insert := func(id, instance, principal, host string, at time.Time, seq uint64) {
		t.Helper()
		var hp *string
		if host != "" {
			hp = &host
		}
		db, obj := "db1", "dbo.t"
		if err := st.Insert(context.Background(), store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: instance, DatabaseName: &db,
			Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: principal, ClientHost: hp,
			ObjectName: &obj, Success: true, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: `{}`,
		}); err != nil {
			t.Fatal(err)
		}
	}
	insert("a1", "inst1", "alice", "1.1.1.1", base, 1)
	insert("a2", "inst2", "alice", "2.2.2.2", base.Add(time.Minute), 1)
	insert("a3", "inst1", "alice", "1.1.1.1", base.Add(time.Minute), 2)
	insert("b1", "inst1", "bob", "3.3.3.3", base.Add(2*time.Minute), 3)
	insert("old", "inst1", "alice", "1.1.1.1", now.Add(-48*time.Hour), 4)

	get := func(query url.Values) *struct {
		Items     []map[string]any `json:"items"`
		Total     int              `json:"total"`
		Truncated bool             `json:"truncated"`
	} {
		t.Helper()
		w := alarmReq(h, "GET", "/api/timeline?"+query.Encode(), "")
		if w.Code != http.StatusOK {
			t.Fatalf("timeline %s = %d %s", query.Encode(), w.Code, w.Body)
		}
		body := decode[struct {
			Items     []map[string]any `json:"items"`
			Total     int              `json:"total"`
			Truncated bool             `json:"truncated"`
		}](t, w)
		return &body
	}
	ids := func(items []map[string]any) []string {
		out := make([]string, len(items))
		for i, x := range items {
			out[i], _ = x["id"].(string)
		}
		return out
	}
	page := get(url.Values{"principal": {"alice"}})
	if !slices.Equal(ids(page.Items), []string{"a1", "a2", "a3"}) || page.Total != 3 || page.Truncated {
		t.Fatalf("principal alice = %+v", page)
	}
	for _, k := range []string{"id", "occurred_at", "received_at", "instance_id", "database_name", "category",
		"action", "principal", "client_host", "application_name", "object_name", "success", "severity",
		"session_id", "sequence_no", "statement", "raw", "split_part"} {
		if _, ok := page.Items[0][k]; !ok {
			t.Errorf("timeline item missing %q: %v", k, page.Items[0])
		}
	}
	page = get(url.Values{"client_host": {"3.3.3.3"}})
	if !slices.Equal(ids(page.Items), []string{"b1"}) || page.Total != 1 || page.Truncated {
		t.Errorf("client_host = %+v", page)
	}
	page = get(url.Values{"principal": {"alice"}, "instance": {"inst1"}})
	if !slices.Equal(ids(page.Items), []string{"a1", "a3"}) || page.Total != 2 {
		t.Errorf("instance = %+v", page)
	}
	page = get(url.Values{"principal": {"alice"}, "range": {"all"}})
	if !slices.Equal(ids(page.Items), []string{"old", "a1", "a2", "a3"}) || page.Total != 4 {
		t.Errorf("range all = %+v", page)
	}
	page = get(url.Values{
		"principal": {"alice"},
		"from":      {base.Add(30 * time.Second).Format(time.RFC3339)},
		"to":        {base.Add(90 * time.Second).Format(time.RFC3339)},
	})
	if !slices.Equal(ids(page.Items), []string{"a2", "a3"}) || page.Total != 2 {
		t.Errorf("from/to = %+v", page)
	}
	page = get(url.Values{"principal": {"alice"}, "limit": {"1"}})
	if !slices.Equal(ids(page.Items), []string{"a1"}) || page.Total != 3 || !page.Truncated {
		t.Errorf("limit 1 = %+v", page)
	}
	page = get(url.Values{"principal": {"alice"}, "limit": {"1"}, "offset": {"2"}})
	if !slices.Equal(ids(page.Items), []string{"a3"}) || page.Total != 3 || page.Truncated {
		t.Errorf("offset = %+v", page)
	}
	page = get(url.Values{"principal": {"nobody"}})
	if len(page.Items) != 0 || page.Items == nil || page.Total != 0 || page.Truncated {
		t.Errorf("empty = %+v", page)
	}
	for i := range 205 {
		insert("many"+string(rune('a'+i%26))+"-"+string(rune('a'+(i/26)%26)), "inst3", "carol", "9.9.9.9", base.Add(time.Duration(i)*time.Second), uint64(i+1))
	}
	page = get(url.Values{"principal": {"carol"}})
	if len(page.Items) != 200 || page.Total != 205 || !page.Truncated {
		t.Errorf("default limit = len %d total %d truncated %v", len(page.Items), page.Total, page.Truncated)
	}
	for _, q := range []url.Values{
		{},
		{"principal": {""}, "client_host": {""}},
		{"principal": {"alice"}, "range": {"2h"}},
		{"principal": {"alice"}, "from": {"nope"}},
		{"principal": {"alice"}, "to": {"nope"}},
		{"principal": {"alice"}, "limit": {"0"}},
		{"principal": {"alice"}, "offset": {"-1"}},
	} {
		w := alarmReq(h, "GET", "/api/timeline?"+q.Encode(), "")
		if w.Code != http.StatusBadRequest {
			t.Errorf("timeline bad %v = %d %s, want 400", q, w.Code, w.Body)
		}
	}
}

func TestExclusionsOverview(t *testing.T) {
	h, st := newTestHandler(t)
	ctx := context.Background()
	now := time.Now().UTC()
	exAddInstance(t, st, "i1")
	exAddInstance(t, st, "i2")
	events := []struct{ id, instance, principal string }{
		{"e1", "i1", "svc_a"},
		{"e2", "i1", "alice"},
		{"e3", "i2", "svc_b"},
		{"e4", "i2", "bob"},
	}
	for i, e := range events {
		if err := st.Insert(ctx, store.Event{
			ID: e.id, OccurredAt: now.Add(-2 * time.Minute), ReceivedAt: now,
			InstanceID: e.instance, Engine: "sql_server", Category: "dml", Action: "SELECT",
			Principal: e.principal, Success: true, Severity: "info", SessionID: "s",
			SequenceNo: uint64(i + 1), Raw: "{}",
		}); err != nil {
			t.Fatal(err)
		}
	}
	for _, body := range []string{
		`{"scope":"global","field":"principal","pattern":"svc_*"}`,
		`{"scope":"global","field":"action","pattern":"SELECT"}`,
		`{"scope":"instance","instance_id":"i1","field":"principal","pattern":"alice"}`,
		`{"scope":"instance","instance_id":"i2","field":"principal","pattern":"bob"}`,
		`{"scope":"global","field":"principal","pattern":"*","enabled":false}`,
	} {
		if w := exReq(h, "POST", "/api/exclusions", body); w.Code != http.StatusCreated {
			t.Fatalf("create exclusion %s = %d %s", body, w.Code, w.Body)
		}
	}
	rule := func(name, filter, extra string) {
		t.Helper()
		body := `{"name":"` + name + `","channel_ids":[],"filter":` + filter + `,"group_by":["principal"],"threshold":1,"window_seconds":3600` + extra + `}`
		if w := alarmReq(h, "POST", "/api/alarm-rules", body); w.Code != http.StatusCreated {
			t.Fatalf("create alarm rule %s = %d %s", name, w.Code, w.Body)
		}
	}
	rule("any", `{}`, "")
	rule("svc", `{"principal":{"prefix":"svc_"}}`, "")
	rule("rows", `{}`, `,"rows_over":10`)
	rule("nobody", `{"principal":"nobody"}`, "")
	rule("disabled", `{}`, "")
	var rules []struct{ ID, Name string }
	w := alarmReq(h, "GET", "/api/alarm-rules", "")
	rules = decode[[]struct{ ID, Name string }](t, w)
	for _, r := range rules {
		if r.Name == "disabled" {
			if w := alarmReq(h, "PATCH", "/api/alarm-rules/"+r.ID, `{"enabled":false}`); w.Code != http.StatusOK {
				t.Fatalf("disable alarm rule = %d %s", w.Code, w.Body)
			}
		}
	}

	type overview struct {
		Range          string `json:"range"`
		ActiveRules    int    `json:"active_rules"`
		HiddenEvents   int64  `json:"hidden_events"`
		AffectedAlarms int    `json:"affected_alarms"`
		Partial        bool   `json:"partial"`
		CoveredFrom    string `json:"covered_from"`
	}
	check := func(query string, want overview) {
		t.Helper()
		w := alarmReq(h, "GET", "/api/exclusions/overview"+query, "")
		if w.Code != http.StatusOK {
			t.Fatalf("overview %s = %d %s", query, w.Code, w.Body)
		}
		got := decode[overview](t, w)
		if got.Range != want.Range || got.ActiveRules != want.ActiveRules ||
			got.HiddenEvents != want.HiddenEvents || got.AffectedAlarms != want.AffectedAlarms ||
			got.Partial != want.Partial || got.CoveredFrom == "" {
			t.Errorf("overview %s = %+v, want %+v", query, got, want)
		}
	}
	check("", overview{Range: "24h", ActiveRules: 4, HiddenEvents: 4, AffectedAlarms: 2})
	check("?instance_id=i1&range=24h", overview{Range: "24h", ActiveRules: 3, HiddenEvents: 2, AffectedAlarms: 2})
	check("?range=all", overview{Range: "all", ActiveRules: 4, HiddenEvents: 4, AffectedAlarms: 2})
	if w := alarmReq(h, "GET", "/api/exclusions/overview?range=1h", ""); w.Code != http.StatusBadRequest {
		t.Errorf("bad range = %d %s", w.Code, w.Body)
	}

	emptyH, _ := newTestHandler(t)
	w = alarmReq(emptyH, "GET", "/api/exclusions/overview", "")
	if w.Code != http.StatusOK {
		t.Fatalf("empty overview = %d %s", w.Code, w.Body)
	}
	if got := decode[overview](t, w); got.Range != "24h" || got.ActiveRules != 0 || got.HiddenEvents != 0 ||
		got.AffectedAlarms != 0 || got.Partial || got.CoveredFrom == "" {
		t.Errorf("empty overview = %+v", got)
	}
	if strings.Contains(w.Body.String(), "null") {
		t.Errorf("empty overview has null: %s", w.Body)
	}
}
