package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

type consultJSON struct {
	Session  string `json:"session"`
	Archived bool   `json:"archived"`
	FromDay  string `json:"from_day"`
	ToDay    string `json:"to_day"`
	Rows     int64  `json:"rows"`
	Units    []struct {
		Day     string `json:"day"`
		Segment int    `json:"segment"`
		Rows    int64  `json:"rows"`
	} `json:"units"`
	ExpiresAt string `json:"expires_at"`
}

func createConsult(t *testing.T, e archEnv, from, to string) (*consultJSON, int, string) {
	t.Helper()
	body, _ := json.Marshal(map[string]string{"from_day": from, "to_day": to})
	w := storageReq(e.h, "POST", "/api/archive/consult", string(body))
	if w.Code != http.StatusCreated {
		return nil, w.Code, w.Body.String()
	}
	var c consultJSON
	if err := json.Unmarshal(w.Body.Bytes(), &c); err != nil {
		t.Fatal(err)
	}
	// Release the temporary database before the test folders are removed.
	t.Cleanup(func() { storageReq(e.h, "DELETE", "/api/archive/consult/"+c.Session, "") })
	return &c, w.Code, ""
}

type evPage struct {
	Items []struct {
		ID string `json:"id"`
	} `json:"items"`
	Total    int  `json:"total"`
	Limit    int  `json:"limit"`
	Offset   int  `json:"offset"`
	Archived bool `json:"archived"`
}

func (p evPage) ids() []string {
	out := []string{}
	for _, it := range p.Items {
		out = append(out, it.ID)
	}
	return out
}

func getEvents(t *testing.T, h http.Handler, path string) (evPage, string) {
	t.Helper()
	w := storageReq(h, "GET", path, "")
	if w.Code != http.StatusOK {
		t.Fatalf("GET %s = %d %s", path, w.Code, w.Body)
	}
	var p evPage
	if err := json.Unmarshal(w.Body.Bytes(), &p); err != nil {
		t.Fatal(err)
	}
	return p, w.Header().Get("X-Archived-Data")
}

func TestArchiveConsultEventsMatchOriginalData(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	c, _, msg := createConsult(t, e, "2026-03-02", "2026-03-03")
	if c == nil {
		t.Fatal(msg)
	}
	if !c.Archived || c.Session == "" || c.Rows != 5 || len(c.Units) != 2 || c.FromDay != "2026-03-02" || c.ExpiresAt != "2026-04-01T12:30:00Z" {
		t.Fatalf("create = %+v", c)
	}
	base := "/api/archive/consult/" + c.Session + "/events"
	// The main database holds the same events; every filter must agree with /api/events.
	for _, q := range []string{"", "?q=alice", "?q=ALI", "?category=ddl", "?principal=alice", "?action=drop", "?success=true", "?object=dbo.b2",
		"?limit=2", "?limit=2&offset=2", "?limit=2&offset=4", "?q=alice&category=dml", "?from=2026-03-03T00:00:00Z", "?to=2026-03-03T00:00:00Z"} {
		got, hdr := getEvents(t, e.h, base+q)
		want, _ := getEvents(t, e.h, "/api/events"+q)
		if !got.Archived || hdr != "true" {
			t.Errorf("%q: not labelled as archived (archived=%v header=%q)", q, got.Archived, hdr)
		}
		if !reflect.DeepEqual(got.ids(), want.ids()) || got.Total != want.Total || got.Limit != want.Limit || got.Offset != want.Offset {
			t.Errorf("%q: consult = %v total %d limit %d offset %d; main = %v total %d limit %d offset %d", q, got.ids(), got.Total, got.Limit, got.Offset, want.ids(), want.Total, want.Limit, want.Offset)
		}
	}
	if got, _ := getEvents(t, e.h, base+"?q=alice"); got.Total != 3 {
		t.Fatalf("q=alice total = %d, want 3", got.Total)
	}
	for _, q := range []string{"?category=bogus", "?limit=0", "?from=x", "?success=maybe", "?offset=-1"} {
		if w := storageReq(e.h, "GET", base+q, ""); w.Code != http.StatusBadRequest {
			t.Errorf("%q = %d, want 400 like /api/events", q, w.Code)
		}
	}
	if w := storageReq(e.h, "POST", base, ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST events = %d", w.Code)
	}
	// The main database is not touched by the consult.
	if _, total, _ := e.st.QueryEvents(context.Background(), store.EventFilter{}); total != 5 {
		t.Fatalf("main database holds %d events, want 5", total)
	}

	consultDir := filepath.Join(e.dataDir, archive.ConsultDirName)
	dbName := "consult-" + c.Session + ".db"
	if _, err := os.Stat(filepath.Join(consultDir, dbName)); err != nil {
		t.Fatalf("session database missing while open: %v", err)
	}
	if w := storageReq(e.h, "DELETE", "/api/archive/consult/"+c.Session, ""); w.Code != http.StatusNoContent {
		t.Fatalf("delete = %d %s", w.Code, w.Body)
	}
	for _, m := range [][2]string{{"GET", base}, {"DELETE", "/api/archive/consult/" + c.Session}} {
		if w := storageReq(e.h, m[0], m[1], ""); w.Code != http.StatusNotFound {
			t.Errorf("%s after delete = %d, want 404", m[0], w.Code)
		}
	}
	for _, suffix := range []string{"", "-wal", "-shm"} {
		if _, err := os.Stat(filepath.Join(consultDir, dbName+suffix)); !os.IsNotExist(err) {
			t.Errorf("%s survived DELETE: %v", dbName+suffix, err)
		}
	}
}

func TestArchiveConsultBackgroundContextDropsSessionsOnShutdown(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	dataDir := t.TempDir()
	h, st := newStorageEnv(t, dataDir, api.WithSMTPSettings(nil, archiveMasterKey), api.WithBackgroundContext(ctx))
	key, err := archive.EnsureKey(dataDir, archiveMasterKey)
	if err != nil {
		t.Fatal(err)
	}
	e := archEnv{h: h, st: st, dataDir: dataDir, dest: t.TempDir(), key: key, clk: &archClock{t: time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)}}
	e.twoDays(t)
	if c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-02"); c == nil {
		t.Fatalf("create = %d %s", code, msg)
	}
	dir := filepath.Join(dataDir, archive.ConsultDirName)
	cancel()
	waitFor(t, "shutdown to remove consult files", func() bool {
		entries, _ := os.ReadDir(dir)
		return len(entries) == 0
	})
}

func waitFor(t *testing.T, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for !cond() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(5 * time.Millisecond)
	}
}

func TestArchiveConsultRangeValidation(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	cases := []struct {
		name, body string
		want       int
		msg        string
	}{
		{"missing", `{}`, 400, "from_day"},
		{"bad day", `{"from_day":"2026-3-2","to_day":"2026-03-03"}`, 400, "YYYY-MM-DD"},
		{"reversed", `{"from_day":"2026-03-03","to_day":"2026-03-02"}`, 400, "before"},
		{"32 days", `{"from_day":"2026-03-01","to_day":"2026-04-01"}`, 400, "31 days"},
		{"unknown field", `{"from_day":"2026-03-02","to_day":"2026-03-02","x":1}`, 400, ""},
		{"nothing archived", `{"from_day":"2026-01-01","to_day":"2026-01-02"}`, 404, "no archived"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			w := storageReq(e.h, "POST", "/api/archive/consult", tc.body)
			if w.Code != tc.want || !strings.Contains(w.Body.String(), tc.msg) {
				t.Fatalf("= %d %s, want %d containing %q", w.Code, w.Body, tc.want, tc.msg)
			}
		})
	}
	if c, code, msg := createConsult(t, e, "2026-03-01", "2026-03-31"); c == nil {
		t.Fatalf("31 days inclusive = %d %s, want 201", code, msg)
	}
	if w := storageReq(e.h, "GET", "/api/archive/consult", ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("GET consult = %d", w.Code)
	}
}

func TestArchiveConsultRefusesUnverifiableFiles(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	gz := filepath.Join(e.dest, "2026", "2026-03-03.jsonl.gz")
	b, _ := os.ReadFile(gz)
	b[len(b)/2] ^= 0xff
	if err := os.WriteFile(gz, b, 0o600); err != nil {
		t.Fatal(err)
	}
	c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-03")
	if c != nil || code != http.StatusUnprocessableEntity || !strings.Contains(msg, "2026-03-03") {
		t.Fatalf("tampered = %v %d %s, want 422 naming the day", c, code, msg)
	}
	if entries, _ := os.ReadDir(filepath.Join(e.dataDir, archive.ConsultDirName)); len(entries) != 0 {
		t.Fatalf("refusal left files: %v", entries)
	}
	// The untampered day alone still works: no session was consumed.
	if c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-02"); c == nil {
		t.Fatalf("good day = %d %s", code, msg)
	}
}

func TestArchiveConsultSessionLimitAndIdleExpiry(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	var ids []string
	for i := 0; i < archive.DefaultMaxSessions; i++ {
		c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-02")
		if c == nil {
			t.Fatalf("session %d = %d %s", i, code, msg)
		}
		ids = append(ids, c.Session)
	}
	if c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-02"); c != nil || code != http.StatusTooManyRequests || !strings.Contains(msg, "too many") {
		t.Fatalf("over limit = %v %d %s", c, code, msg)
	}
	e.clk.Add(20 * time.Minute)
	getEvents(t, e.h, "/api/archive/consult/"+ids[0]+"/events") // touch: idle resets
	e.clk.Add(15 * time.Minute)
	if w := storageReq(e.h, "GET", "/api/archive/consult/"+ids[1]+"/events", ""); w.Code != http.StatusNotFound {
		t.Fatalf("idle 35 min session = %d, want 404 expired", w.Code)
	}
	getEvents(t, e.h, "/api/archive/consult/"+ids[0]+"/events")
	if c, code, msg := createConsult(t, e, "2026-03-02", "2026-03-02"); c == nil {
		t.Fatalf("slot freed by expiry = %d %s", code, msg)
	}
}

func TestArchiveConsultFoldersAreCleanedOnStartup(t *testing.T) {
	dataDir := t.TempDir()
	dir := filepath.Join(dataDir, archive.ConsultDirName)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	stale := filepath.Join(dir, "consult-deadbeef.db")
	if err := os.WriteFile(stale, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	newStorageEnv(t, dataDir, api.WithSMTPSettings(nil, archiveMasterKey))
	if _, err := os.Stat(stale); !os.IsNotExist(err) {
		t.Fatalf("stale consult database survived startup: %v", err)
	}
}
