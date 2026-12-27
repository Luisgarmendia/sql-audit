package api_test

import (
	"context"
	"encoding/csv"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

func withClock(now time.Time) api.Option {
	return api.WithClock(func() time.Time { return now })
}

var triageT0 = time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)

type triageFixture struct {
	h        http.Handler
	st       *store.Store
	rule     store.AlarmRule
	incident store.Incident
	from, to time.Time
	inGroup  []string // ids of the events the engine counts for the incident, newest first
}

func triageEvent(t *testing.T, st *store.Store, seq int, at time.Time, category, action, principal, host, object, db string, raw ...string) string {
	t.Helper()
	id := "ev" + strconv.Itoa(seq)
	e := store.Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
		Category: category, Action: action, Principal: principal, Severity: "info",
		SessionID: "s", SequenceNo: uint64(seq), Raw: "{}", Success: false,
	}
	if len(raw) > 0 {
		e.Raw = raw[0]
	}
	if host != "" {
		e.ClientHost = strPtr(host)
	}
	if object != "" {
		e.ObjectName = strPtr(object)
	}
	if db != "" {
		e.DatabaseName = strPtr(db)
	}
	if err := st.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	return id
}

// newTriageFixture stores a resolved incident of a rule grouped by principal
// and client_host, with events inside and outside the group and the range.
func newTriageFixture(t *testing.T, opts ...func(*store.AlarmRule)) triageFixture {
	t.Helper()
	h, st := newTestHandler(t)
	ctx := context.Background()
	rule := store.AlarmRule{
		Name: "failed logins", Filter: store.AlarmFilter{Category: "login", Action: "LOGIN_FAILED"},
		GroupBy: []string{"principal", "client_host"}, Threshold: 3, WindowSeconds: 600,
		SilenceMinutes: 15, NotifyChannel: "log", Enabled: true,
	}
	for _, o := range opts {
		o(&rule)
	}
	rule, err := st.CreateRule(ctx, rule, triageT0.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := store.GroupKey(rule.GroupBy, []string{`EXAMPLE\x`, "172.16.1.9"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, key, 5, triageT0, triageT0.Add(3*time.Minute))
	if err != nil {
		t.Fatal(err)
	}
	closed := triageT0.Add(5 * time.Minute)
	if err := st.ResolveIncident(ctx, inc.ID, closed); err != nil {
		t.Fatal(err)
	}
	inc, err = st.GetIncident(ctx, inc.ID)
	if err != nil {
		t.Fatal(err)
	}
	f := triageFixture{h: h, st: st, rule: rule, incident: inc,
		from: triageT0.Add(-10 * time.Minute), to: closed}

	seq := 0
	add := func(at time.Time, category, action, principal, host, object, db string) string {
		seq++
		return triageEvent(t, st, seq, at, category, action, principal, host, object, db)
	}
	p, host := `EXAMPLE\x`, "172.16.1.9"
	// inside the group and range (the range start is inclusive)
	a := add(f.from, "login", "LOGIN_FAILED", p, host, "", "master")
	b := add(triageT0.Add(-5*time.Minute), "login", "LOGIN_FAILED", p, host, "dbo.A", "master")
	c := add(triageT0, "login", "LOGIN_FAILED", p, host, "dbo.A", "sales")
	d := add(triageT0.Add(2*time.Minute), "login", "LOGIN_FAILED", p, host, "dbo.B", "sales")
	e := add(triageT0.Add(4*time.Minute), "login", "LOGIN_FAILED", p, host, "dbo.A", "sales")
	f.inGroup = []string{e, d, c, b, a}
	// outside: other principal, other host, filter mismatch (action, category),
	// before the range, and at the exclusive range end
	add(triageT0, "login", "LOGIN_FAILED", "other", host, "", "master")
	add(triageT0, "login", "LOGIN_FAILED", p, "10.0.0.1", "", "master")
	add(triageT0, "login", "LOGIN_FAILED", p, "", "", "master")
	add(triageT0, "login", "LOGIN_OK", p, host, "", "master")
	add(triageT0, "ddl", "LOGIN_FAILED", p, host, "", "master")
	add(f.from.Add(-time.Nanosecond), "login", "LOGIN_FAILED", p, host, "", "master")
	add(closed, "login", "LOGIN_FAILED", p, host, "", "master")
	return f
}

type incidentDetailJSON struct {
	ID                 string `json:"id"`
	RuleID             string `json:"rule_id"`
	RuleName           string `json:"rule_name"`
	Status             string `json:"status"`
	GroupKey           string `json:"group_key"`
	EventCount         int    `json:"event_count"`
	DistinctStatements int    `json:"distinct_statements"`
	Rule               struct {
		Name           string          `json:"name"`
		Filter         json.RawMessage `json:"filter"`
		GroupBy        []string        `json:"group_by"`
		Threshold      int             `json:"threshold"`
		WindowSeconds  int             `json:"window_seconds"`
		SilenceMinutes int             `json:"silence_minutes"`
		NotifyChannel  string          `json:"notify_channel"`
	} `json:"rule"`
	Group map[string]string `json:"group"`
	Range struct {
		From string `json:"from"`
		To   string `json:"to"`
	} `json:"range"`
	NotifiedAt *string           `json:"notified_at"`
	Activity   []json.RawMessage `json:"activity"`
	Notes      []json.RawMessage `json:"notes"`
}

func TestIncidentDetail(t *testing.T) {
	f := newTriageFixture(t)
	w := alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID, "")
	if w.Code != 200 {
		t.Fatalf("detail = %d %s", w.Code, w.Body)
	}
	got := decode[incidentDetailJSON](t, w)
	if got.ID != f.incident.ID || got.RuleID != f.rule.ID || got.RuleName != "failed logins" || got.Status != "resolved" ||
		got.GroupKey != f.incident.GroupKey {
		t.Fatalf("incident fields = %+v", got)
	}
	r := got.Rule
	if r.Name != "failed logins" || strings.Join(r.GroupBy, ",") != "principal,client_host" || r.Threshold != 3 ||
		r.WindowSeconds != 600 || r.SilenceMinutes != 15 || r.NotifyChannel != "log" ||
		string(r.Filter) != `{"action":"LOGIN_FAILED","category":"login"}` {
		t.Fatalf("rule snapshot = %+v filter %s", r, r.Filter)
	}
	if len(got.Group) != 2 || got.Group["principal"] != `EXAMPLE\x` || got.Group["client_host"] != "172.16.1.9" {
		t.Fatalf("group = %v", got.Group)
	}
	if got.Range.From != "2026-03-01T09:50:00Z" || got.Range.To != "2026-03-01T10:05:00Z" {
		t.Fatalf("range = %+v", got.Range)
	}
	if got.NotifiedAt != nil {
		t.Fatalf("notified_at = %v, want null", *got.NotifiedAt)
	}
	// The fixture resolves through the actor-less store call: opened and
	// resolved events exist, the resolver is unknown, and there are no notes.
	if len(got.Activity) != 2 || got.Notes == nil || len(got.Notes) != 0 {
		t.Fatalf("activity/notes = %s / %s", got.Activity, got.Notes)
	}
	if !strings.Contains(w.Body.String(), `"notes":[]`) {
		t.Fatalf("body %s lacks the empty notes array", w.Body)
	}
}

func TestIncidentDetailOpenUsesClockAndNotified(t *testing.T) {
	now := triageT0.Add(30 * time.Minute)
	h, st := newTestHandler(t, withClock(now))
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "r", Filter: store.AlarmFilter{}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 300, NotifyChannel: "log", Enabled: true}, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"x"}`, 1, triageT0, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	got := decode[incidentDetailJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, ""))
	if got.Range.From != "2026-03-01T09:55:00Z" || got.Range.To != "2026-03-01T10:30:00Z" || got.Status != "open" {
		t.Fatalf("open detail = %+v", got)
	}
}

func TestIncidentDetailErrorsAndAuth(t *testing.T) {
	f := newTriageFixture(t)
	for _, p := range []string{"", "/events", "/breakdown"} {
		if w := alarmReq(f.h, "GET", "/api/incidents/nope"+p, ""); w.Code != 404 {
			t.Errorf("unknown incident%s = %d, want 404", p, w.Code)
		}
		r := httptest.NewRequest("GET", "/api/incidents/"+f.incident.ID+p, nil)
		r.Host = "127.0.0.1:8080"
		r.Header.Set("Authorization", "Bearer wrong")
		w := httptest.NewRecorder()
		f.h.ServeHTTP(w, r)
		if w.Code != 401 {
			t.Errorf("bad token%s = %d, want 401", p, w.Code)
		}
		if w := alarmReq(f.h, "POST", "/api/incidents/"+f.incident.ID+p, ""); w.Code != 405 && w.Code != 404 {
			t.Errorf("POST %s = %d, want 404/405", p, w.Code)
		}
	}
}

type pageJSON struct {
	Items []struct {
		ID         string  `json:"id"`
		Principal  string  `json:"principal"`
		ClientHost *string `json:"client_host"`
		SplitPart  bool    `json:"split_part"`
	} `json:"items"`
	Total  int `json:"total"`
	Limit  int `json:"limit"`
	Offset int `json:"offset"`
}

func (p pageJSON) ids() []string {
	out := []string{}
	for _, it := range p.Items {
		out = append(out, it.ID)
	}
	return out
}

func TestIncidentEventsEqualEngineCount(t *testing.T) {
	f := newTriageFixture(t)
	w := alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/events", "")
	if w.Code != 200 {
		t.Fatalf("events = %d %s", w.Code, w.Body)
	}
	got := decode[pageJSON](t, w)
	if strings.Join(got.ids(), ",") != strings.Join(f.inGroup, ",") || got.Total != 5 || got.Limit != 50 || got.Offset != 0 {
		t.Fatalf("events = %v total %d limit %d offset %d, want %v", got.ids(), got.Total, got.Limit, got.Offset, f.inGroup)
	}
	// the same rule, group and range counted by the engine
	groups, err := f.st.CountGroups(context.Background(), f.rule, f.from, f.to)
	if err != nil {
		t.Fatal(err)
	}
	var engine int
	for _, g := range groups {
		if g.Key == f.incident.GroupKey {
			engine = g.Count
		}
	}
	if engine != got.Total {
		t.Fatalf("engine counts %d for the group, related events total %d", engine, got.Total)
	}
}

func TestIncidentEventsWithEmptyGroupValueMatchNull(t *testing.T) {
	f := newTriageFixture(t)
	ctx := context.Background()
	key, _ := store.GroupKey(f.rule.GroupBy, []string{`EXAMPLE\x`, ""})
	inc, err := f.st.OpenIncident(ctx, f.rule.ID, key, 1, triageT0.Add(time.Hour), triageT0.Add(time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	at := triageT0.Add(time.Hour)
	id := triageEvent(t, f.st, 900, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "", "", "master")
	got := decode[pageJSON](t, alarmReq(f.h, "GET", "/api/incidents/"+inc.ID+"/events", ""))
	if strings.Join(got.ids(), ",") != id || got.Total != 1 {
		t.Fatalf("null client_host group events = %v total %d, want %s", got.ids(), got.Total, id)
	}
}

func TestIncidentEventsPagination(t *testing.T) {
	f := newTriageFixture(t)
	base := "/api/incidents/" + f.incident.ID + "/events"
	p1 := decode[pageJSON](t, alarmReq(f.h, "GET", base+"?limit=2", ""))
	p2 := decode[pageJSON](t, alarmReq(f.h, "GET", base+"?limit=2&offset=2", ""))
	p3 := decode[pageJSON](t, alarmReq(f.h, "GET", base+"?limit=2&offset=4", ""))
	if strings.Join(p1.ids(), ",") != strings.Join(f.inGroup[0:2], ",") || p1.Total != 5 || p1.Limit != 2 ||
		strings.Join(p2.ids(), ",") != strings.Join(f.inGroup[2:4], ",") || p2.Offset != 2 ||
		strings.Join(p3.ids(), ",") != f.inGroup[4] || p3.Total != 5 {
		t.Fatalf("pages = %v %v %v", p1.ids(), p2.ids(), p3.ids())
	}
	for _, q := range []string{"?limit=0", "?limit=x", "?offset=-1", "?offset=x", "?format=xml"} {
		if w := alarmReq(f.h, "GET", base+q, ""); w.Code != 400 {
			t.Errorf("%s = %d, want 400", q, w.Code)
		}
	}
	if big := decode[pageJSON](t, alarmReq(f.h, "GET", base+"?limit=100000", "")); big.Limit != store.MaxEventLimit {
		t.Errorf("limit clamp = %d, want %d", big.Limit, store.MaxEventLimit)
	}
}

func TestIncidentEventsCSV(t *testing.T) {
	f := newTriageFixture(t)
	w := alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/events?format=csv&limit=3", "")
	if w.Code != 200 || !strings.HasPrefix(w.Header().Get("Content-Type"), "text/csv") ||
		!strings.Contains(w.Header().Get("Content-Disposition"), "attachment") {
		t.Fatalf("csv = %d %v", w.Code, w.Header())
	}
	if got := w.Header().Get("Cache-Control"); got != "no-store" {
		t.Fatalf("csv Cache-Control = %q, want no-store", got)
	}
	rows, err := csv.NewReader(w.Body).ReadAll()
	if err != nil {
		t.Fatal(err)
	}
	wantHead := "id,occurred_at,instance_id,database_name,category,action,principal,client_host,object_name,success,severity,application_name,statement"
	if len(rows) != 4 || strings.Join(rows[0], ",") != wantHead {
		t.Fatalf("csv rows = %v", rows)
	}
	for i, id := range f.inGroup[:3] {
		if rows[i+1][0] != id || rows[i+1][6] != `EXAMPLE\x` || rows[i+1][7] != "172.16.1.9" || rows[i+1][9] != "false" {
			t.Errorf("row %d = %v, want event %s", i+1, rows[i+1], id)
		}
	}
	// csv without limit exports every related event
	all, _ := csv.NewReader(alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/events?format=csv", "").Body).ReadAll()
	if len(all) != 6 {
		t.Errorf("csv default rows = %d, want 6", len(all))
	}
}

type breakdownJSON struct {
	Total              int `json:"total"`
	DistinctStatements int `json:"distinct_statements"`
	Tops               map[string][]struct {
		Value string `json:"value"`
		Count int    `json:"count"`
	} `json:"tops"`
	Series struct {
		BucketSeconds int `json:"bucket_seconds"`
		Threshold     int `json:"threshold"`
		Points        []struct {
			At    string `json:"at"`
			Count int    `json:"count"`
		} `json:"points"`
	} `json:"series"`
}

func TestIncidentBreakdown(t *testing.T) {
	f := newTriageFixture(t)
	w := alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/breakdown", "")
	if w.Code != 200 {
		t.Fatalf("breakdown = %d %s", w.Code, w.Body)
	}
	got := decode[breakdownJSON](t, w)
	if got.Total != 5 {
		t.Fatalf("total = %d", got.Total)
	}
	flat := func(k string) string {
		var parts []string
		for _, v := range got.Tops[k] {
			parts = append(parts, v.Value+"="+strconv.Itoa(v.Count))
		}
		return strings.Join(parts, ",")
	}
	for k, want := range map[string]string{
		"actions":      "LOGIN_FAILED=5",
		"objects":      "dbo.A=3,dbo.B=1", // events without an object are not ranked
		"databases":    "sales=3,master=2",
		"client_hosts": "172.16.1.9=5",
		"principals":   `EXAMPLE\x=5`,
	} {
		if g := flat(k); g != want {
			t.Errorf("tops[%s] = %q, want %q", k, g, want)
		}
	}
	s := got.Series
	if s.BucketSeconds != 60 || s.Threshold != 3 || len(s.Points) != 15 {
		t.Fatalf("series = bucket %d threshold %d points %d", s.BucketSeconds, s.Threshold, len(s.Points))
	}
	if s.Points[0].At != "2026-03-01T09:50:00Z" || s.Points[0].Count != 1 || s.Points[5].Count != 1 ||
		s.Points[10].Count != 1 || s.Points[12].Count != 1 || s.Points[14].Count != 1 || s.Points[1].Count != 0 {
		t.Fatalf("points = %+v", s.Points)
	}
	sum := 0
	for _, p := range s.Points {
		sum += p.Count
	}
	if sum != 5 {
		t.Fatalf("series sum = %d, want 5", sum)
	}
}

func TestIncidentBreakdownTopsAreLimitedToFive(t *testing.T) {
	f := newTriageFixture(t, func(r *store.AlarmRule) { r.GroupBy = []string{"client_host"} })
	ctx := context.Background()
	key, _ := store.GroupKey(f.rule.GroupBy, []string{"172.16.1.9"})
	inc, err := f.st.OpenIncident(ctx, f.rule.ID, key, 1, triageT0.Add(2*time.Hour), triageT0.Add(2*time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 7; i++ {
		triageEvent(t, f.st, 1000+i, triageT0.Add(2*time.Hour), "login", "LOGIN_FAILED", "user"+strconv.Itoa(i), "172.16.1.9", "", "master")
	}
	got := decode[breakdownJSON](t, alarmReq(f.h, "GET", "/api/incidents/"+inc.ID+"/breakdown", ""))
	if n := len(got.Tops["principals"]); n != 5 {
		t.Fatalf("principals = %d, want 5", n)
	}
}

func TestIncidentBreakdownSeriesIsBounded(t *testing.T) {
	now := triageT0.Add(30 * 24 * time.Hour)
	h, st := newTestHandler(t, withClock(now))
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "r", Filter: store.AlarmFilter{}, GroupBy: []string{"principal"},
		Threshold: 2, WindowSeconds: 3600, NotifyChannel: "log", Enabled: true}, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"u"}`, 2, triageT0, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	// the incident stays open for 30 days: 43200 minutes of range
	triageEvent(t, st, 1, triageT0, "login", "A", "u", "", "", "")
	triageEvent(t, st, 2, now.Add(-time.Minute), "login", "A", "u", "", "", "")
	got := decode[breakdownJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID+"/breakdown", ""))
	s := got.Series
	if len(s.Points) == 0 || len(s.Points) > 240 || s.BucketSeconds < 60 || s.BucketSeconds%60 != 0 || s.Threshold != 2 {
		t.Fatalf("series bucket %d points %d threshold %d", s.BucketSeconds, len(s.Points), s.Threshold)
	}
	sum := 0
	for _, p := range s.Points {
		sum += p.Count
	}
	if sum != 2 || got.Total != 2 {
		t.Fatalf("series sum %d total %d, want 2", sum, got.Total)
	}
}

func TestEventsPrincipalAndClientHostExactFilters(t *testing.T) {
	h, st := newTestHandler(t)
	at := triageT0
	triageEvent(t, st, 1, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.9", "", "master")
	triageEvent(t, st, 2, at.Add(time.Second), "login", "LOGIN_FAILED", `EXAMPLE\xy`, "172.16.1.9", "", "master")
	triageEvent(t, st, 3, at.Add(2*time.Second), "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.99", "", "master")
	triageEvent(t, st, 4, at.Add(3*time.Second), "login", "LOGIN_OK", `EXAMPLE\x`, "172.16.1.9", "", "master")
	ids := func(q string) string {
		w := alarmReq(h, "GET", "/api/events?"+q, "")
		if w.Code != 200 {
			t.Fatalf("%s = %d %s", q, w.Code, w.Body)
		}
		return strings.Join(decode[pageJSON](t, w).ids(), ",")
	}
	// URL-encoded backslash
	p := "principal=EXAMPLE%5Cx"
	for q, want := range map[string]string{
		p:                             "ev4,ev3,ev1",
		"client_host=172.16.1.9":      "ev4,ev2,ev1",
		p + "&client_host=172.16.1.9": "ev4,ev1",
		p + "&client_host=172.16.1.9&action=LOGIN_FAILED": "ev1",
		"principal=EXAMPLE":                              "", // exact, not a prefix
		"client_host=172.16.1":                            "",
		"":                                                "ev4,ev3,ev2,ev1", // existing behaviour without the new params
		"action=LOGIN_OK&category=login":                  "ev4",
		"q=example":                                      "ev4,ev3,ev2,ev1",
	} {
		if got := ids(q); got != want {
			t.Errorf("events?%s = %q, want %q", q, got, want)
		}
	}
	if got := decode[pageJSON](t, alarmReq(h, "GET", "/api/events?"+p, "")); got.Total != 3 {
		t.Errorf("total = %d, want 3", got.Total)
	}
}

type activityJSON struct {
	Type string  `json:"type"`
	By   *string `json:"by"`
	At   string  `json:"at"`
}

type noteJSON struct {
	ID        string `json:"id"`
	Author    string `json:"author"`
	Text      string `json:"text"`
	CreatedAt string `json:"created_at"`
}

type triageActivityJSON struct {
	Activity []activityJSON `json:"activity"`
	Notes    []noteJSON     `json:"notes"`
}

func bearerReq(h http.Handler, method, target, body, token string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "127.0.0.1:8080"
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	r.Header.Set("Authorization", "Bearer "+token)
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func sessionToken(t *testing.T, st *store.Store, role, display string, now time.Time) string {
	t.Helper()
	token := role + "-" + display
	if err := st.CreateSession(context.Background(), store.Session{
		TokenHash: auth.HashToken(token), Username: role + "1", DisplayName: display, Role: role,
		CreatedAt: now, ExpiresAt: now.Add(time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	return token
}

// openIncident stores a rule and one open incident for the activity tests.
func openIncident(t *testing.T, st *store.Store) store.Incident {
	t.Helper()
	ctx := context.Background()
	rule, err := st.CreateRule(ctx, store.AlarmRule{Name: "r", Filter: store.AlarmFilter{}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 300, NotifyChannel: "log", Enabled: true}, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	inc, err := st.OpenIncident(ctx, rule.ID, `{"principal":"x"}`, 1, triageT0, triageT0)
	if err != nil {
		t.Fatal(err)
	}
	return inc
}

func TestIncidentAckResolveRecordActor(t *testing.T) {
	now := triageT0.Add(30 * time.Minute)
	h, st := newTestHandler(t, withClock(now))
	inc := openIncident(t, st)
	ana := sessionToken(t, st, auth.RoleAdmin, "Ana Pérez", now)

	type attributed struct {
		AcknowledgedBy *string `json:"acknowledged_by"`
		AcknowledgedAt *string `json:"acknowledged_at"`
		ResolvedBy     *string `json:"resolved_by"`
		ResolvedAt     *string `json:"resolved_at"`
	}
	listed := func() attributed {
		l := decode[[]attributed](t, alarmReq(h, "GET", "/api/incidents?status=all", ""))
		if len(l) != 1 {
			t.Fatalf("list = %+v", l)
		}
		return l[0]
	}
	if l := listed(); l.AcknowledgedBy != nil || l.AcknowledgedAt != nil || l.ResolvedBy != nil || l.ResolvedAt != nil {
		t.Fatalf("fresh incident attribution = %+v, want all null", l)
	}
	if w := bearerReq(h, "POST", "/api/incidents/"+inc.ID+"/ack", "", ana); w.Code != 200 {
		t.Fatalf("ack = %d %s", w.Code, w.Body)
	}
	l := listed()
	if l.AcknowledgedBy == nil || *l.AcknowledgedBy != "Ana Pérez" || l.AcknowledgedAt == nil || *l.AcknowledgedAt != "2026-03-01T10:30:00Z" ||
		l.ResolvedBy != nil || l.ResolvedAt != nil {
		t.Fatalf("after ack = %+v", l)
	}
	if w := alarmReq(h, "POST", "/api/incidents/"+inc.ID+"/resolve", ""); w.Code != 200 {
		t.Fatalf("resolve = %d %s", w.Code, w.Body)
	}
	l = listed()
	if l.ResolvedBy == nil || *l.ResolvedBy != "token de administrador" || l.ResolvedAt == nil || *l.ResolvedAt != "2026-03-01T10:30:00Z" ||
		*l.AcknowledgedBy != "Ana Pérez" {
		t.Fatalf("after resolve = %+v", l)
	}

	d := decode[triageActivityJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, ""))
	by := func(v string) *string { return &v }
	want := []activityJSON{
		{Type: "opened", By: by("sistema"), At: "2026-03-01T10:00:00Z"},
		{Type: "acknowledged", By: by("Ana Pérez"), At: "2026-03-01T10:30:00Z"},
		{Type: "resolved", By: by("token de administrador"), At: "2026-03-01T10:30:00Z"},
	}
	if len(d.Activity) != len(want) {
		t.Fatalf("activity = %+v, want %+v", d.Activity, want)
	}
	for i := range want {
		if d.Activity[i].Type != want[i].Type || *d.Activity[i].By != *want[i].By || d.Activity[i].At != want[i].At {
			t.Fatalf("activity[%d] = %+v, want %+v", i, d.Activity[i], want[i])
		}
	}
}

func TestIncidentActivityOfEngineResolvedAndLegacyIncidents(t *testing.T) {
	h, st := newTestHandler(t, withClock(triageT0.Add(time.Hour)))
	inc := openIncident(t, st)
	if err := st.ResolveIncidentBy(context.Background(), inc.ID, store.IncidentActorSystem, triageT0.Add(5*time.Minute)); err != nil {
		t.Fatal(err)
	}
	d := decode[triageActivityJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, ""))
	if len(d.Activity) != 2 || d.Activity[1].Type != "resolved" || d.Activity[1].By == nil || *d.Activity[1].By != "sistema" ||
		d.Activity[1].At != "2026-03-01T10:05:00Z" {
		t.Fatalf("activity = %+v", d.Activity)
	}
	// an incident resolved before attribution existed shows the event without an actor
	legacy := openIncident(t, st)
	if err := st.ResolveIncident(context.Background(), legacy.ID, triageT0.Add(7*time.Minute)); err != nil {
		t.Fatal(err)
	}
	d = decode[triageActivityJSON](t, alarmReq(h, "GET", "/api/incidents/"+legacy.ID, ""))
	if len(d.Activity) != 2 || d.Activity[1].Type != "resolved" || d.Activity[1].By != nil || d.Activity[1].At != "2026-03-01T10:07:00Z" {
		t.Fatalf("legacy activity = %+v", d.Activity)
	}
}

func TestIncidentNotes(t *testing.T) {
	now := triageT0.Add(30 * time.Minute)
	h, st := newTestHandler(t, withClock(now))
	inc := openIncident(t, st)
	ana := sessionToken(t, st, auth.RoleAdmin, "Ana Pérez", now)
	post := func(token, body string) *httptest.ResponseRecorder {
		return bearerReq(h, "POST", "/api/incidents/"+inc.ID+"/notes", body, token)
	}
	noteCount := func() int {
		return len(decode[triageActivityJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, "")).Notes)
	}

	w := post(ana, `{"text":"  looking into it \n"}`)
	n := decode[noteJSON](t, w)
	if w.Code != 201 || n.ID == "" || n.Author != "Ana Pérez" || n.Text != "looking into it" || n.CreatedAt != "2026-03-01T10:30:00Z" {
		t.Fatalf("add note = %d %s", w.Code, w.Body)
	}
	if w := post(testAdminToken, `{"text":"`+strings.Repeat("x", 2000)+`"}`); w.Code != 201 {
		t.Fatalf("2000 chars = %d %s", w.Code, w.Body)
	}
	if got := noteCount(); got != 2 {
		t.Fatalf("notes = %d, want 2", got)
	}

	for name, body := range map[string]string{
		"empty":       `{"text":""}`,
		"blank":       `{"text":"  \t\n "}`,
		"missing":     `{}`,
		"too long":    `{"text":"` + strings.Repeat("x", 2001) + `"}`,
		"padded 2001": `{"text":" ` + strings.Repeat("x", 2001) + ` "}`,
	} {
		w := post(ana, body)
		if w.Code != 400 || !strings.Contains(w.Body.String(), "text must be 1 to 2000 characters") {
			t.Errorf("%s = %d %s, want 400 with message", name, w.Code, w.Body)
		}
	}
	// multi-byte characters count as one each
	if w := post(ana, `{"text":"`+strings.Repeat("ñ", 2000)+`"}`); w.Code != 201 {
		t.Errorf("2000 multibyte chars = %d %s", w.Code, w.Body)
	}
	if got := noteCount(); got != 3 {
		t.Fatalf("notes after rejected input = %d, want 3", got)
	}

	if w := bearerReq(h, "POST", "/api/incidents/nope/notes", `{"text":"x"}`, ana); w.Code != 404 {
		t.Errorf("unknown incident = %d %s, want 404", w.Code, w.Body)
	}
	viewer := sessionToken(t, st, auth.RoleViewer, "Vera", now)
	if w := post(viewer, `{"text":"x"}`); w.Code != 403 {
		t.Errorf("viewer POST = %d, want 403", w.Code)
	}
	if w := bearerReq(h, "GET", "/api/incidents/"+inc.ID, "", viewer); w.Code != 200 {
		t.Errorf("viewer detail = %d, want 200", w.Code)
	}
	if w := post("wrong", `{"text":"x"}`); w.Code != 401 {
		t.Errorf("bad token POST = %d, want 401", w.Code)
	}
	if w := bearerReq(h, "GET", "/api/incidents/"+inc.ID+"/notes", "", ana); w.Code != 405 {
		t.Errorf("GET notes = %d, want 405", w.Code)
	}
	if got := noteCount(); got != 3 {
		t.Fatalf("notes after denied requests = %d, want 3", got)
	}
}

func TestIncidentDetailNotesOrder(t *testing.T) {
	h, st := newTestHandler(t, withClock(triageT0.Add(time.Hour)))
	inc := openIncident(t, st)
	ctx := context.Background()
	if _, err := st.AddIncidentNote(ctx, inc.ID, "Bob", "second", triageT0.Add(2*time.Minute)); err != nil {
		t.Fatal(err)
	}
	if _, err := st.AddIncidentNote(ctx, inc.ID, "Ana", "first", triageT0.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	d := decode[triageActivityJSON](t, alarmReq(h, "GET", "/api/incidents/"+inc.ID, ""))
	if len(d.Notes) != 2 || d.Notes[0].Text != "first" || d.Notes[0].Author != "Ana" || d.Notes[0].CreatedAt != "2026-03-01T10:01:00Z" ||
		d.Notes[1].Text != "second" {
		t.Fatalf("notes = %+v, want oldest first", d.Notes)
	}
}

func TestIncidentDetailDistinctStatements(t *testing.T) {
	f := newTriageFixture(t)
	// Two events of one statement: they add one distinct statement key but
	// keep the stored incident event_count untouched.
	at := triageT0.Add(3 * time.Minute)
	triageEvent(t, f.st, 100, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.9", "", "master", `{"sequence_group_id":"0a","sequence_number":1}`)
	triageEvent(t, f.st, 101, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.9", "", "master", `{"sequence_group_id":"0a","sequence_number":2}`)

	got := decode[incidentDetailJSON](t, alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID, ""))
	// five keys of the fixture plus the shared key of the two added events
	if got.DistinctStatements != 6 {
		t.Fatalf("distinct_statements = %d, want 6", got.DistinctStatements)
	}
	if got.EventCount != 5 {
		t.Fatalf("event_count = %d, want the stored 5", got.EventCount)
	}
	b := decode[breakdownJSON](t, alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/breakdown", ""))
	if b.Total != 7 || b.DistinctStatements != 6 {
		t.Fatalf("breakdown total %d distinct %d, want 7 and 6", b.Total, b.DistinctStatements)
	}
}

func TestIncidentEventsSplitPartMarker(t *testing.T) {
	f := newTriageFixture(t)
	at := triageT0.Add(3 * time.Minute)
	first := triageEvent(t, f.st, 100, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.9", "", "master", `{"sequence_group_id":"0a","sequence_number":1}`)
	second := triageEvent(t, f.st, 101, at, "login", "LOGIN_FAILED", `EXAMPLE\x`, "172.16.1.9", "", "master", `{"sequence_group_id":"0a","sequence_number":2}`)
	page := decode[pageJSON](t, alarmReq(f.h, "GET", "/api/incidents/"+f.incident.ID+"/events", ""))
	marks := map[string]bool{}
	for _, item := range page.Items {
		marks[item.ID] = item.SplitPart
	}
	if !marks[first] || !marks[second] {
		t.Fatalf("split markers = %v, want the two events of %s at %s", marks, first, at)
	}
	if marks[f.inGroup[1]] {
		t.Fatalf("event %s with its own occurred_at is marked as a split part", f.inGroup[1])
	}
}
