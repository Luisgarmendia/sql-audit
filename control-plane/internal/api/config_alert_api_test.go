package api_test

import (
	"context"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

func newDiscardLogger() *slog.Logger {
	return slog.New(slog.NewTextHandler(io.Discard, nil))
}

func insertConfigEvent(t *testing.T, st *store.Store, id, category, action, object, statement, raw string, seq uint64, at time.Time) {
	t.Helper()
	var obj, stmt *string
	if object != "" {
		obj = strPtr(object)
	}
	if statement != "" {
		stmt = strPtr(statement)
	}
	if err := st.Insert(context.Background(), store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
		Category: category, Action: action, Principal: "sa", ObjectName: obj, Statement: stmt,
		Success: true, Severity: "info", SessionID: "s1", SequenceNo: seq, Raw: raw,
	}); err != nil {
		t.Fatal(err)
	}
}

func TestConfigIncidentDetailChangesFromBaseline(t *testing.T) {
	ctx := context.Background()
	st := mustStore(t)
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	log := newDiscardLogger()
	h := withToken(api.NewHandler(st, log, testAdminToken, api.WithClock(func() time.Time { return now })))
	tpl, ok := rules.FindTemplate("config")
	if !ok {
		t.Fatal("config template missing")
	}
	r, err := tpl.Rule(rules.TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.ReplaceBaseline(ctx, "i1", []store.BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":0,"is_advanced":true}`},
	}, now.Add(-2*time.Hour)); err != nil {
		t.Fatal(err)
	}
	insertConfigEvent(t, st, "cfg1", "admin", "ALTER_SETTINGS", "",
		"EXEC sp_configure 'xp_cmdshell', 1; RECONFIGURE", `{"session_id":"52"}`, 1, now.Add(-30*time.Second))
	if _, err := st.CreateRule(ctx, r, now); err != nil {
		t.Fatal(err)
	}
	if err := rules.NewEngine(st, nil).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, err := st.ListIncidents(ctx, "")
	if err != nil || len(incs) != 1 {
		t.Fatalf("incidents = %+v, %v", incs, err)
	}
	w := alarmReq(h, "GET", "/api/incidents/"+incs[0].ID, "")
	if w.Code != 200 {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	detail := decode[struct {
		Changes []struct {
			Key      string  `json:"key"`
			Section  string  `json:"section"`
			Before   *string `json:"before"`
			After    *string `json:"after"`
			Rollback *string `json:"rollback"`
		} `json:"changes"`
	}](t, w)
	if len(detail.Changes) != 1 {
		t.Fatalf("changes = %+v", detail.Changes)
	}
	c := detail.Changes[0]
	if c.Key != "xp_cmdshell" || c.Section != "server_config" || c.Before == nil || *c.Before != "0" ||
		c.After == nil || *c.After != "1" || c.Rollback == nil ||
		!strings.Contains(*c.Rollback, "EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;") ||
		!strings.Contains(*c.Rollback, "show advanced options") {
		t.Fatalf("change = %+v", c)
	}
}

func TestConfigIncidentDetailNoOptionNoInventedValues(t *testing.T) {
	ctx := context.Background()
	st := mustStore(t)
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	h := withToken(api.NewHandler(st, newDiscardLogger(), testAdminToken, api.WithClock(func() time.Time { return now })))
	tpl, ok := rules.FindTemplate("config")
	if !ok {
		t.Fatal("config template missing")
	}
	r, err := tpl.Rule(rules.TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	insertConfigEvent(t, st, "cfg-r", "admin", "ALTER_SETTINGS", "", "RECONFIGURE", `{"session_id":"99"}`, 1, now.Add(-30*time.Second))
	if _, err := st.CreateRule(ctx, r, now); err != nil {
		t.Fatal(err)
	}
	if err := rules.NewEngine(st, nil).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, _ := st.ListIncidents(ctx, "")
	if len(incs) != 1 {
		t.Fatalf("incidents = %+v", incs)
	}
	w := alarmReq(h, "GET", "/api/incidents/"+incs[0].ID, "")
	detail := decode[struct {
		Changes []struct {
			Key      string  `json:"key"`
			Before   *string `json:"before"`
			After    *string `json:"after"`
			Rollback *string `json:"rollback"`
		} `json:"changes"`
	}](t, w)
	if len(detail.Changes) != 1 || detail.Changes[0].Key != "configuración" ||
		detail.Changes[0].Before != nil || detail.Changes[0].After != nil || detail.Changes[0].Rollback != nil {
		t.Fatalf("changes = %+v", detail.Changes)
	}
}

func TestConfigIncidentCompanionEventDetail(t *testing.T) {
	ctx := context.Background()
	st := mustStore(t)
	now := time.Date(2026, 3, 1, 12, 0, 0, 0, time.UTC)
	h := withToken(api.NewHandler(st, newDiscardLogger(), testAdminToken, api.WithClock(func() time.Time { return now })))
	if _, err := st.ReplaceBaseline(ctx, "i1", []store.BaselineItem{
		{Section: "server_config", Key: "xp_cmdshell", Value: `{"value":0,"is_advanced":false}`},
	}, now.Add(-time.Hour)); err != nil {
		t.Fatal(err)
	}
	insertConfigEvent(t, st, "cfg-c", "dml", "EXECUTE", "sys.sp_configure",
		"EXEC sp_configure N'xp_cmdshell', 1", `{"session_id":"77"}`, 1, now.Add(-31*time.Second))
	insertConfigEvent(t, st, "cfg-p", "admin", "ALTER_SETTINGS", "", "RECONFIGURE", `{"session_id":"77"}`, 2, now.Add(-30*time.Second))
	tpl, ok := rules.FindTemplate("config")
	if !ok {
		t.Fatal("config template missing")
	}
	r, err := tpl.Rule(rules.TemplateInputs{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := st.CreateRule(ctx, r, now); err != nil {
		t.Fatal(err)
	}
	if err := rules.NewEngine(st, nil).Evaluate(ctx, now); err != nil {
		t.Fatal(err)
	}
	incs, _ := st.ListIncidents(ctx, "")
	if len(incs) != 1 {
		t.Fatalf("incidents = %+v", incs)
	}
	w := alarmReq(h, "GET", "/api/incidents/"+incs[0].ID, "")
	detail := decode[struct {
		Changes []struct {
			Key      string  `json:"key"`
			Before   *string `json:"before"`
			After    *string `json:"after"`
			Rollback *string `json:"rollback"`
		} `json:"changes"`
	}](t, w)
	if len(detail.Changes) != 1 || detail.Changes[0].Key != "xp_cmdshell" || detail.Changes[0].Before == nil ||
		*detail.Changes[0].Before != "0" || detail.Changes[0].After == nil || *detail.Changes[0].After != "1" ||
		detail.Changes[0].Rollback == nil || !strings.Contains(*detail.Changes[0].Rollback, "sp_configure") {
		t.Fatalf("changes = %+v", detail.Changes)
	}
}
