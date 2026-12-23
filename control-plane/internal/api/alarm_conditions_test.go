package api_test

import (
	"context"
	"io"
	"log/slog"
	"net/http"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

type conditionRuleJSON struct {
	ID              string               `json:"id"`
	AfterFailures   *store.AlarmFailures `json:"after_failures"`
	OutsideSchedule *store.AlarmSchedule `json:"outside_schedule"`
}

func conditionHandler(t *testing.T) (*store.Store, http.Handler) {
	t.Helper()
	st := mustStore(t)
	return st, api.NewHandler(st, slog.New(slog.NewTextHandler(io.Discard, nil)), testAdminToken)
}

func insertLogin(t *testing.T, st *store.Store, seq int, ok bool, at time.Time) {
	t.Helper()
	action, host := "LOGIN_FAILED", "h"
	if ok {
		action = "LOGIN_SUCCEEDED"
	}
	if err := st.Insert(context.Background(), store.Event{ID: "l" + strconv.Itoa(seq), OccurredAt: at, ReceivedAt: at,
		InstanceID: "i1", Engine: "sql_server", Category: "login", Action: action, Principal: "alice", ClientHost: &host,
		Success: ok, Severity: "info", SessionID: "s", SequenceNo: uint64(seq), Raw: "{}"}); err != nil {
		t.Fatal(err)
	}
}

func TestAlarmTemplatesWithConditions(t *testing.T) {
	_, h := conditionHandler(t)
	w := alarmReq(h, "GET", "/api/alarm-templates", "")
	type tpl struct {
		Key             string               `json:"key"`
		Categories      []string             `json:"categories"`
		WindowSeconds   int                  `json:"window_seconds"`
		AfterFailures   *store.AlarmFailures `json:"after_failures"`
		OutsideSchedule *store.AlarmSchedule `json:"outside_schedule"`
		Inputs          []struct {
			Name string `json:"name"`
		} `json:"inputs"`
	}
	got := map[string]tpl{}
	for _, x := range decode[[]tpl](t, w) {
		got[x.Key] = x
	}
	inputs := func(x tpl) string {
		var out []string
		for _, in := range x.Inputs {
			out = append(out, in.Name)
		}
		return strings.Join(out, ",")
	}
	bf, off := got["bfok"], got["offhours"]
	if bf.WindowSeconds != 3600 || bf.AfterFailures == nil || *bf.AfterFailures != (store.AlarmFailures{Count: 5, WindowSeconds: 300}) ||
		bf.OutsideSchedule != nil || strings.Join(bf.Categories, ",") != "login" ||
		inputs(bf) != "threshold,window_seconds,silence_minutes,channel_ids,after_failures,exclude_principals" {
		t.Errorf("bfok = %+v", bf)
	}
	if off.WindowSeconds != 3600 || off.OutsideSchedule == nil || off.OutsideSchedule.From != "08:00" || off.AfterFailures != nil ||
		strings.Join(off.Categories, ",") != "permission" ||
		inputs(off) != "threshold,window_seconds,silence_minutes,channel_ids,outside_schedule,exclude_principals" {
		t.Errorf("offhours = %+v", off)
	}
}

func TestAlarmRuleConditions(t *testing.T) {
	st, h := conditionHandler(t)
	ctx := context.Background()
	at := time.Now().UTC().Add(-2 * time.Minute)
	for i := range 3 {
		insertLogin(t, st, i+1, false, at.Add(time.Duration(i)*time.Second))
	}
	insertLogin(t, st, 4, true, at.Add(10*time.Second))
	insertLogin(t, st, 5, true, at.Add(20*time.Second))

	type preview struct {
		Matched         int64 `json:"matched"`
		BreachingGroups int   `json:"breaching_groups"`
	}
	check := func(method, path, body string, want preview) {
		t.Helper()
		w := alarmReq(h, method, path, body)
		if w.Code != http.StatusOK {
			t.Fatalf("%s %s = %d %s", method, path, w.Code, w.Body)
		}
		if got := decode[preview](t, w); got != want {
			t.Errorf("%s %s = %+v, want %+v", path, body, got, want)
		}
	}
	const base = `"filter":{"action":"LOGIN_SUCCEEDED"},"group_by":["principal","client_host"],"threshold":1,"window_seconds":3600`
	check("POST", "/api/alarm-rules/preview", `{`+base+`}`, preview{2, 1})
	check("POST", "/api/alarm-rules/preview", `{`+base+`,"after_failures":{"count":3,"window_seconds":300}}`, preview{1, 1})
	check("POST", "/api/alarm-templates/bfok/preview", `{}`, preview{0, 0})
	check("POST", "/api/alarm-templates/bfok/preview", `{"range":"all","after_failures":{"count":3,"window_seconds":300}}`, preview{1, 1})

	// a schedule that never covers now, and one that always does
	today := strings.ToLower(at.Weekday().String()[:3])
	var others []string
	for _, d := range []string{"mon", "tue", "wed", "thu", "fri", "sat", "sun"} {
		// the platform zone is behind UTC: yesterday may be "now" there
		if d != today && d != strings.ToLower(at.AddDate(0, 0, -1).Weekday().String()[:3]) {
			others = append(others, `"`+d+`"`)
		}
	}
	check("POST", "/api/alarm-rules/preview",
		`{`+base+`,"outside_schedule":{"days":[`+strings.Join(others, ",")+`],"from":"00:00","to":"24:00"}}`, preview{2, 1})
	check("POST", "/api/alarm-rules/preview",
		`{`+base+`,"outside_schedule":{"days":["mon","tue","wed","thu","fri","sat","sun"],"from":"00:00","to":"24:00"}}`, preview{0, 0})

	for _, c := range []struct{ method, path, body, msg string }{
		{"POST", "/api/alarm-rules", `{"name":"x","channel_ids":[],` + base + `,"after_failures":{"count":0,"window_seconds":1}}`, "after_failures count"},
		{"POST", "/api/alarm-rules", `{"name":"x","channel_ids":[],` + base + `,"after_failures":{"count":1,"window_seconds":1,"x":1}}`, "invalid JSON body"},
		{"POST", "/api/alarm-rules/preview", `{` + base + `,"outside_schedule":{"days":[],"from":"00:00","to":"01:00"}}`, "outside_schedule days"},
		{"POST", "/api/alarm-templates/bfok/activate", `{"after_failures":{"count":-1,"window_seconds":1}}`, "after_failures count"},
	} {
		w := alarmReq(h, c.method, c.path, c.body)
		if w.Code != http.StatusBadRequest || !strings.Contains(w.Body.String(), c.msg) {
			t.Errorf("%s %s = %d %s, want 400 %q", c.path, c.body, w.Code, w.Body, c.msg)
		}
	}
	if rs, _ := st.ListRules(ctx); len(rs) != 0 {
		t.Fatalf("rules = %+v, want none", rs)
	}

	w := alarmReq(h, "POST", "/api/alarm-templates/bfok/activate", `{"after_failures":{"count":3,"window_seconds":300}}`)
	rule := decode[conditionRuleJSON](t, w)
	three := store.AlarmFailures{Count: 3, WindowSeconds: 300}
	if w.Code != http.StatusCreated || rule.AfterFailures == nil || *rule.AfterFailures != three {
		t.Fatalf("activate = %d %s", w.Code, w.Body)
	}
	check("GET", "/api/alarm-rules/"+rule.ID+"/preview", "", preview{1, 1})

	// incident detail, events and breakdown apply the same condition
	if err := rules.NewEngine(st, nil).Evaluate(ctx, time.Now()); err != nil {
		t.Fatal(err)
	}
	incs, err := st.ListIncidents(ctx, rule.ID)
	if err != nil || len(incs) != 1 {
		t.Fatalf("incidents = %+v, %v", incs, err)
	}
	w = alarmReq(h, "GET", "/api/incidents/"+incs[0].ID+"/events", "")
	events := decode[struct {
		Total int
		Items []struct{ ID string }
	}](t, w)
	if events.Total != 1 || len(events.Items) != 1 || events.Items[0].ID != "l4" {
		t.Errorf("events = %s", w.Body)
	}
	w = alarmReq(h, "GET", "/api/incidents/"+incs[0].ID+"/breakdown", "")
	if got := decode[struct{ Total int }](t, w); got.Total != 1 {
		t.Errorf("breakdown = %d %s", w.Code, w.Body)
	}
	w = alarmReq(h, "GET", "/api/incidents/"+incs[0].ID, "")
	detail := decode[struct{ Rule conditionRuleJSON }](t, w)
	if detail.Rule.AfterFailures == nil || *detail.Rule.AfterFailures != three {
		t.Errorf("detail = %d %s", w.Code, w.Body)
	}

	// PUT: an older client omits the fields, null removes them, a value replaces
	put := func(extra string) conditionRuleJSON {
		t.Helper()
		w := alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, `{"name":"edited",`+base+extra+`}`)
		if w.Code != http.StatusOK {
			t.Fatalf("put %s = %d %s", extra, w.Code, w.Body)
		}
		return decode[conditionRuleJSON](t, w)
	}
	if got := put(""); got.AfterFailures == nil || *got.AfterFailures != three {
		t.Errorf("old client erased after_failures: %+v", got)
	}
	got := put(`,"outside_schedule":{"days":["sat"],"from":"22:00","to":"06:00"}`)
	if got.OutsideSchedule == nil || got.OutsideSchedule.From != "22:00" || got.AfterFailures == nil {
		t.Errorf("set schedule = %+v", got)
	}
	if got = put(""); got.OutsideSchedule == nil || got.AfterFailures == nil {
		t.Errorf("old client erased the fields: %+v", got)
	}
	w = alarmReq(h, "PUT", "/api/alarm-rules/"+rule.ID, `{"name":"bad",`+base+`,"after_failures":{"count":0,"window_seconds":1}}`)
	if stored, _ := st.GetRule(ctx, rule.ID); w.Code != http.StatusBadRequest || stored.Name != "edited" || stored.AfterFailures.Count != 3 {
		t.Errorf("rejected PUT = %d, stored %+v", w.Code, stored)
	}
	if got = put(`,"after_failures":null,"outside_schedule":null`); got.AfterFailures != nil || got.OutsideSchedule != nil {
		t.Errorf("null did not remove: %+v", got)
	}
	// a rule without conditions has neither field
	w = alarmReq(h, "POST", "/api/alarm-rules", s5Rule)
	fields := rawFields(t, w)
	_, a := fields["after_failures"]
	_, o := fields["outside_schedule"]
	if a || o || w.Code != http.StatusCreated {
		t.Errorf("plain rule = %d %s", w.Code, w.Body)
	}
}
