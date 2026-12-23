package api_test

import (
	"context"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

type newRuleJSON struct {
	ID        string                `json:"id"`
	FirstSeen *store.AlarmFirstSeen `json:"first_seen"`
	RowsOver  *int                  `json:"rows_over"`
}

func TestAlarmNewhostAndMassread(t *testing.T) {
	st, h := conditionHandler(t)
	ctx := context.Background()
	for _, id := range []string{"counts", "silent", "nodml"} {
		cats := ""
		if id == "nodml" {
			cats = "login"
		}
		if err := st.CreateInstance(ctx, store.InstanceRecord{ID: id, Name: id, Engine: "sql_server", Categories: cats}); err != nil {
			t.Fatal(err)
		}
	}
	at := time.Now().UTC().Add(-time.Minute)
	for i, c := range []struct{ instance, raw string }{
		{"counts", `{"response_rows":5}`}, {"silent", `{"affected_rows":0}`}, {"silent", `{}`},
	} {
		if err := st.Insert(ctx, store.Event{ID: "m" + c.instance + string(rune('0'+i)), OccurredAt: at, ReceivedAt: at,
			InstanceID: c.instance, Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: "bob", Success: true,
			Severity: "info", SessionID: "s", SequenceNo: uint64(i + 1), Raw: c.raw}); err != nil {
			t.Fatal(err)
		}
	}

	type gap struct {
		InstanceID        string   `json:"instance_id"`
		MissingCategories []string `json:"missing_categories"`
		MissingData       []string `json:"missing_data"`
	}
	type tpl struct {
		Key          string                `json:"key"`
		FirstSeen    *store.AlarmFirstSeen `json:"first_seen"`
		RowsOver     *int                  `json:"rows_over"`
		CoverageGaps []gap                 `json:"coverage_gaps"`
		Inputs       []struct {
			Name string `json:"name"`
		} `json:"inputs"`
	}
	w := alarmReq(h, "GET", "/api/alarm-templates", "")
	got := map[string]tpl{}
	for _, x := range decode[[]tpl](t, w) {
		got[x.Key] = x
	}
	nh, mr := got["newhost"], got["massread"]
	if nh.FirstSeen == nil || nh.FirstSeen.LearningDays != 7 || nh.RowsOver != nil || nh.Inputs[4].Name != "first_seen" {
		t.Errorf("newhost = %+v", nh)
	}
	if mr.RowsOver == nil || *mr.RowsOver != 10000 || mr.FirstSeen != nil || mr.Inputs[4].Name != "rows_over" {
		t.Errorf("massread = %+v", mr)
	}
	var gaps []string
	for _, g := range mr.CoverageGaps {
		if g.MissingCategories == nil {
			t.Errorf("missing_categories is null: %+v", g)
		}
		gaps = append(gaps, g.InstanceID+":"+strings.Join(g.MissingCategories, ",")+":"+strings.Join(g.MissingData, ","))
	}
	if s := strings.Join(gaps, " "); s != "nodml:admin,dml:row_counts silent::row_counts" {
		t.Errorf("massread gaps = %q", s)
	}
	for _, g := range got["drop"].CoverageGaps {
		if g.MissingData != nil {
			t.Errorf("drop gaps = %+v", g)
		}
	}

	w = alarmReq(h, "POST", "/api/alarm-templates/massread/preview", `{"rows_over":4}`)
	if p := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || p.Matched != 1 {
		t.Errorf("massread preview = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "POST", "/api/alarm-templates/newhost/preview", `{}`)
	if w.Code != http.StatusOK {
		t.Errorf("newhost preview = %d %s", w.Code, w.Body)
	}
	const base = `"filter":{},"group_by":["principal"],"threshold":1,"window_seconds":3600`
	w = alarmReq(h, "POST", "/api/alarm-rules/preview", `{`+base+`,"rows_over":5}`)
	if p := decode[struct{ Matched int64 }](t, w); w.Code != http.StatusOK || p.Matched != 0 {
		t.Errorf("rows_over preview = %d %s", w.Code, w.Body)
	}
	for _, c := range []struct{ path, body, msg string }{
		{"/api/alarm-templates/massread/activate", `{"rows_over":0}`, "rows_over"},
		{"/api/alarm-templates/newhost/activate", `{"first_seen":{"learning_days":0}}`, "learning_days"},
		{"/api/alarm-rules", `{"name":"x","channel_ids":[],` + base + `,"first_seen":{"learning_days":1,"x":1}}`, "invalid JSON body"},
	} {
		if w := alarmReq(h, "POST", c.path, c.body); w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), c.msg) {
			t.Errorf("%s %s = %d %s", c.path, c.body, w.Code, w.Body)
		}
	}
	if rs, _ := st.ListRules(ctx); len(rs) != 0 {
		t.Fatalf("rules = %+v", rs)
	}

	for _, c := range []struct{ template, field, value string }{
		{"newhost", "first_seen", `{"learning_days":3}`}, {"massread", "rows_over", `50`},
	} {
		w := alarmReq(h, "POST", "/api/alarm-templates/"+c.template+"/activate", `{"`+c.field+`":`+c.value+`}`)
		rule := decode[newRuleJSON](t, w)
		if w.Code != http.StatusCreated {
			t.Fatalf("activate %s = %d %s", c.template, w.Code, w.Body)
		}
		has := func(r newRuleJSON) bool {
			if c.template == "newhost" {
				return r.FirstSeen != nil && r.FirstSeen.LearningDays == 3
			}
			return r.RowsOver != nil && *r.RowsOver == 50
		}
		if !has(rule) {
			t.Errorf("activated = %s", w.Body)
		}
		put := func(extra string) newRuleJSON {
			w := alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, `{"name":"e",`+base+extra+`}`)
			if w.Code != http.StatusOK {
				t.Fatalf("put %s = %d %s", extra, w.Code, w.Body)
			}
			return decode[newRuleJSON](t, w)
		}
		if got := put(""); !has(got) {
			t.Errorf("old client erased %s: %+v", c.field, got)
		}
		if got := put(`,"` + c.field + `":null`); got.FirstSeen != nil || got.RowsOver != nil {
			t.Errorf("null did not remove %s: %+v", c.field, got)
		}
	}
}

// massread is offered only once some instance sends row counts.
func TestMassreadOfferedOnlyWithRowCounts(t *testing.T) {
	st, h := conditionHandler(t)
	ctx := context.Background()
	if err := st.CreateInstance(ctx, store.InstanceRecord{ID: "i1", Name: "i1", Engine: "sql_server"}); err != nil {
		t.Fatal(err)
	}
	at := time.Now().UTC().Add(-time.Minute)
	insert := func(seq int, raw string) {
		if err := st.Insert(ctx, store.Event{ID: "z" + string(rune('0'+seq)), OccurredAt: at, ReceivedAt: at, InstanceID: "i1",
			Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: "bob", Success: true, Severity: "info",
			SessionID: "s", SequenceNo: uint64(seq), Raw: raw}); err != nil {
			t.Fatal(err)
		}
	}
	// what SQL Server 2022 sends for object access
	insert(1, `{"affected_rows":0,"response_rows":0}`)
	if _, ok := listTemplates(t, h)["massread"]; ok {
		t.Error("massread offered without row counts")
	}
	for _, path := range []string{"/api/alarm-templates/massread/preview", "/api/alarm-templates/massread/activate"} {
		if w := alarmReq(h, "POST", path, `{}`); w.Code != http.StatusNotFound || !strings.Contains(w.Body.String(), "alarm template not found") {
			t.Errorf("%s = %d %s", path, w.Code, w.Body)
		}
	}
	if rs, _ := st.ListRules(ctx); len(rs) != 0 {
		t.Fatalf("rules = %+v", rs)
	}

	insert(2, `{"affected_rows":20000,"response_rows":20000}`)
	mr, ok := listTemplates(t, h)["massread"]
	if !ok || strings.Join(mr.Categories, ",") != "admin,dml" || !strings.Contains(mr.Explanation.EN, "BATCH_COMPLETED_GROUP") ||
		!strings.Contains(mr.Explanation.ES, "BATCH_COMPLETED_GROUP") {
		t.Errorf("massread = %+v", mr)
	}
	if w := alarmReq(h, "POST", "/api/alarm-templates/massread/activate", `{}`); w.Code != http.StatusCreated {
		t.Errorf("activate = %d %s", w.Code, w.Body)
	}
}

// An active massread rule stays listed even if no instance sends counts now.
func TestMassreadListedWhileActive(t *testing.T) {
	st, h := conditionHandler(t)
	over := 10
	if _, err := st.CreateRule(context.Background(), store.AlarmRule{Name: "m", GroupBy: []string{"principal"}, Threshold: 1,
		WindowSeconds: 3600, RowsOver: &over, TemplateID: "massread", Enabled: true}, time.Now()); err != nil {
		t.Fatal(err)
	}
	if got := listTemplates(t, h)["massread"]; !got.Active {
		t.Errorf("massread = %+v", got)
	}
}
