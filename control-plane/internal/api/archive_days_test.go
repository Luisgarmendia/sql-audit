package api_test

import (
	"context"
	"encoding/json"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

type archClock struct {
	mu sync.Mutex
	t  time.Time
}

func (c *archClock) Now() time.Time { c.mu.Lock(); defer c.mu.Unlock(); return c.t }
func (c *archClock) Add(d time.Duration) {
	c.mu.Lock()
	c.t = c.t.Add(d)
	c.mu.Unlock()
}

type archEnv struct {
	h       http.Handler
	st      *store.Store
	dataDir string
	dest    string
	key     *archive.Key
	clk     *archClock
}

func newArchEnv(t *testing.T) archEnv {
	t.Helper()
	dataDir := t.TempDir()
	clk := &archClock{t: time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)}
	h, st := newStorageEnv(t, dataDir, api.WithSMTPSettings(nil, archiveMasterKey), api.WithClock(clk.Now))
	key, err := archive.EnsureKey(dataDir, archiveMasterKey)
	if err != nil {
		t.Fatal(err)
	}
	return archEnv{h: h, st: st, dataDir: dataDir, dest: t.TempDir(), key: key, clk: clk}
}

func archEvent(id, principal, category, action string, at time.Time, seq uint64) store.Event {
	obj := "dbo." + id
	return store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver", Category: category, Action: action,
		Principal: principal, ObjectName: &obj, Success: seq%2 == 0, Severity: "info", SessionID: "s", SequenceNo: seq, Raw: "{}"}
}

// archiveUnit stores evs in the main database, exports them as the day (seq 0)
// or late segment seq and records the unit with status.
func (e archEnv) archiveUnit(t *testing.T, day string, seq int, status string, evs []store.Event) {
	t.Helper()
	ctx := context.Background()
	if _, _, _, err := e.st.InsertBatch(ctx, evs); err != nil {
		t.Fatal(err)
	}
	res, err := archive.WriteDay(ctx, archive.DayParams{Dest: e.dest, Day: day, Segment: seq, Key: e.key, Version: "t", Now: e.clk.Now(),
		Stream: func(_ context.Context, emit func(store.Event) error) error {
			for _, ev := range evs {
				if err := emit(ev); err != nil {
					return err
				}
			}
			return nil
		}})
	if err != nil {
		t.Fatal(err)
	}
	u := store.ArchivedSegment{Seq: seq, ArchivedDay: store.ArchivedDay{Day: day, Rows: res.Manifest.RowCount, Bytes: res.Bytes,
		SHA256: res.Manifest.SHA256, Path: res.Path, VerifiedAt: e.clk.Now().Add(-48 * time.Hour), Status: status}}
	if err := e.st.PutArchivedUnit(ctx, u); err != nil {
		t.Fatal(err)
	}
}

func (e archEnv) twoDays(t *testing.T) {
	t.Helper()
	d1 := time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC)
	d2 := time.Date(2026, 3, 3, 8, 0, 0, 0, time.UTC)
	e.archiveUnit(t, "2026-03-02", 0, store.ArchiveStatusArchived, []store.Event{
		archEvent("a1", "alice", "dml", "SELECT", d1, 1), archEvent("a2", "bob", "ddl", "DROP", d1.Add(time.Minute), 2)})
	e.archiveUnit(t, "2026-03-03", 0, store.ArchiveStatusArchived, []store.Event{
		archEvent("b1", "alice", "ddl", "CREATE", d2, 3), archEvent("b2", "alice", "dml", "UPDATE", d2.Add(time.Minute), 4), archEvent("b3", "carol", "login", "LOGIN", d2.Add(2*time.Minute), 5)})
}

type unitJSON struct {
	Day        string  `json:"day"`
	Segment    int     `json:"segment"`
	Rows       int64   `json:"rows"`
	Bytes      int64   `json:"bytes"`
	Status     string  `json:"status"`
	Reason     string  `json:"reason"`
	VerifiedAt *string `json:"verified_at"`
	Path       string  `json:"path"`
}

type unitsPage struct {
	Items  []unitJSON `json:"items"`
	Total  int        `json:"total"`
	Limit  int        `json:"limit"`
	Offset int        `json:"offset"`
}

func listUnits(t *testing.T, e archEnv, query string) unitsPage {
	t.Helper()
	w := storageReq(e.h, "GET", "/api/archive/days"+query, "")
	if w.Code != http.StatusOK {
		t.Fatalf("list = %d %s", w.Code, w.Body)
	}
	var p unitsPage
	if err := json.Unmarshal(w.Body.Bytes(), &p); err != nil {
		t.Fatal(err)
	}
	return p
}

func TestArchiveDaysListOrderPagingAndStatuses(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	late := []store.Event{archEvent("l1", "alice", "dml", "SELECT", time.Date(2026, 3, 2, 22, 0, 0, 0, time.UTC), 9)}
	e.archiveUnit(t, "2026-03-02", 1, store.ArchiveStatusVerified, late)
	if err := e.st.PutArchivedDay(context.Background(), store.ArchivedDay{Day: "2026-03-04", Status: store.ArchiveStatusFailed, Reason: "share unreachable"}); err != nil {
		t.Fatal(err)
	}
	p := listUnits(t, e, "")
	if p.Total != 4 || len(p.Items) != 4 || p.Limit != store.DefaultEventLimit || p.Offset != 0 {
		t.Fatalf("page = %+v", p)
	}
	want := []struct {
		day    string
		seg    int
		status string
	}{{"2026-03-04", 0, "failed"}, {"2026-03-03", 0, "archived"}, {"2026-03-02", 1, "verified"}, {"2026-03-02", 0, "archived"}}
	for i, w := range want {
		if p.Items[i].Day != w.day || p.Items[i].Segment != w.seg || p.Items[i].Status != w.status {
			t.Fatalf("item %d = %+v, want %+v", i, p.Items[i], w)
		}
	}
	f := p.Items[0]
	if f.Reason != "share unreachable" || f.VerifiedAt != nil || f.Rows != 0 {
		t.Fatalf("failed item = %+v; want reason kept and verified_at null", f)
	}
	d := p.Items[1]
	if d.Rows != 3 || d.Bytes <= 0 || d.Path != filepath.Join(e.dest, "2026", "2026-03-03.jsonl.gz") || d.VerifiedAt == nil || *d.VerifiedAt != "2026-03-30T12:00:00Z" {
		t.Fatalf("day item = %+v", d)
	}
	page := listUnits(t, e, "?limit=2&offset=1")
	if page.Total != 4 || page.Limit != 2 || page.Offset != 1 || len(page.Items) != 2 || page.Items[0].Day != "2026-03-03" || page.Items[1].Segment != 1 {
		t.Fatalf("paged = %+v", page)
	}
	for _, q := range []string{"?limit=0", "?limit=x", "?offset=-1"} {
		if w := storageReq(e.h, "GET", "/api/archive/days"+q, ""); w.Code != http.StatusBadRequest {
			t.Errorf("%s = %d, want 400", q, w.Code)
		}
	}
	if w := storageReq(e.h, "POST", "/api/archive/days", ""); w.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST list = %d", w.Code)
	}
}

type verifyJSON struct {
	Day   string `json:"day"`
	OK    bool   `json:"ok"`
	Files []struct {
		Segment    int     `json:"segment"`
		Path       string  `json:"path"`
		OK         bool    `json:"ok"`
		Error      string  `json:"error"`
		Skipped    string  `json:"skipped"`
		Rows       int64   `json:"rows"`
		Status     string  `json:"status"`
		VerifiedAt *string `json:"verified_at"`
	} `json:"files"`
}

func verifyDay(t *testing.T, e archEnv, day string) verifyJSON {
	t.Helper()
	w := storageReq(e.h, "POST", "/api/archive/days/"+day+"/verify", "")
	if w.Code != http.StatusOK {
		t.Fatalf("verify %s = %d %s", day, w.Code, w.Body)
	}
	var v verifyJSON
	if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
		t.Fatal(err)
	}
	return v
}

func TestArchiveVerifyOKUpdatesVerifiedAtAndCoversLateSegments(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	e.archiveUnit(t, "2026-03-02", 1, store.ArchiveStatusArchived, []store.Event{archEvent("l1", "alice", "dml", "SELECT", time.Date(2026, 3, 2, 22, 0, 0, 0, time.UTC), 9)})
	v := verifyDay(t, e, "2026-03-02")
	if !v.OK || v.Day != "2026-03-02" || len(v.Files) != 2 || v.Files[0].Segment != 0 || v.Files[1].Segment != 1 {
		t.Fatalf("verify = %+v", v)
	}
	for _, f := range v.Files {
		if !f.OK || f.Error != "" || f.Status != "archived" || f.VerifiedAt == nil || *f.VerifiedAt != "2026-04-01T12:00:00Z" {
			t.Fatalf("file = %+v", f)
		}
	}
	for _, it := range listUnits(t, e, "").Items {
		wantAt := "2026-03-30T12:00:00Z"
		if it.Day == "2026-03-02" {
			wantAt = "2026-04-01T12:00:00Z"
		}
		if it.VerifiedAt == nil || *it.VerifiedAt != wantAt {
			t.Fatalf("verified_at of %s/%d = %v, want %s", it.Day, it.Segment, it.VerifiedAt, wantAt)
		}
	}
}

func TestArchiveVerifyDetectsTamperingBadSignatureAndWrongKey(t *testing.T) {
	flip := func(t *testing.T, path string) {
		t.Helper()
		b, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		b[len(b)/2] ^= 0xff
		if err := os.WriteFile(path, b, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	dir := func(e archEnv) string { return filepath.Join(e.dest, "2026") }
	cases := []struct {
		name    string
		mutate  func(t *testing.T, e archEnv)
		wantErr string
	}{
		{"flipped byte", func(t *testing.T, e archEnv) { flip(t, filepath.Join(dir(e), "2026-03-02.jsonl.gz")) }, ""},
		{"bad signature", func(t *testing.T, e archEnv) { flip(t, filepath.Join(dir(e), "2026-03-02.manifest.sig")) }, "signature"},
		{"missing file", func(t *testing.T, e archEnv) {
			if err := os.Rename(filepath.Join(dir(e), "2026-03-02.jsonl.gz"), filepath.Join(t.TempDir(), "x")); err != nil {
				t.Fatal(err)
			}
		}, ""},
		{"wrong key", func(t *testing.T, e archEnv) {
			other, err := archive.EnsureKey(t.TempDir(), archiveMasterKey)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := archive.WriteDay(context.Background(), archive.DayParams{Dest: e.dest, Day: "2026-03-02", Key: other, Version: "t", Now: e.clk.Now(),
				Stream: func(_ context.Context, emit func(store.Event) error) error {
					return emit(archEvent("a1", "alice", "dml", "SELECT", time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC), 1))
				}}); err != nil {
				t.Fatal(err)
			}
		}, "signature"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			e := newArchEnv(t)
			e.twoDays(t)
			tc.mutate(t, e)
			v := verifyDay(t, e, "2026-03-02")
			if v.OK || len(v.Files) != 1 || v.Files[0].OK || v.Files[0].Error == "" || !strings.Contains(v.Files[0].Error, tc.wantErr) {
				t.Fatalf("verify = %+v, want one failed file mentioning %q", v, tc.wantErr)
			}
			if v.Files[0].Status != "failed" {
				t.Fatalf("status = %q, want failed", v.Files[0].Status)
			}
			// The other day is untouched.
			if o := verifyDay(t, e, "2026-03-03"); !o.OK || o.Files[0].Status != "archived" {
				t.Fatalf("other day = %+v", o)
			}
			u, ok, err := e.st.GetArchivedDay(context.Background(), "2026-03-02")
			if err != nil || !ok || u.Status != store.ArchiveStatusFailed || u.Rows != 2 || u.Reason == "" || u.SHA256 == "" {
				t.Fatalf("stored day = %+v %v %v; want failed with the reason and recorded rows/hash kept", u, ok, err)
			}
		})
	}
}

func TestArchiveVerifyRecoversAfterRestoringFilesAndRejectsBadInput(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	gz := filepath.Join(e.dest, "2026", "2026-03-02.jsonl.gz")
	orig, _ := os.ReadFile(gz)
	bad := append([]byte(nil), orig...)
	bad[len(bad)/2] ^= 0xff
	if err := os.WriteFile(gz, bad, 0o600); err != nil {
		t.Fatal(err)
	}
	if v := verifyDay(t, e, "2026-03-02"); v.OK {
		t.Fatal("tampered day verified")
	}
	if err := os.WriteFile(gz, orig, 0o600); err != nil {
		t.Fatal(err)
	}
	v := verifyDay(t, e, "2026-03-02")
	if !v.OK || v.Files[0].Status != "verified" || v.Files[0].VerifiedAt == nil {
		t.Fatalf("after restore = %+v; want ok and status verified (retention finishes it)", v)
	}
	cases := []struct {
		method, path string
		want         int
	}{
		{"POST", "/api/archive/days/2026-13-45/verify", 400},
		{"POST", "/api/archive/days/nope/verify", 400},
		{"POST", "/api/archive/days/2026-05-05/verify", 404},
		{"GET", "/api/archive/days/2026-03-02/verify", 405},
		{"POST", "/api/archive/days/2026-03-02", 404},
		{"POST", "/api/archive/days/2026-03-02/other", 404},
	}
	for _, c := range cases {
		if w := storageReq(e.h, c.method, c.path, ""); w.Code != c.want {
			t.Errorf("%s %s = %d %s, want %d", c.method, c.path, w.Code, w.Body, c.want)
		}
	}
}

func TestArchiveVerifySkipsNeverExportedUnits(t *testing.T) {
	e := newArchEnv(t)
	ctx := context.Background()
	if err := e.st.PutArchivedDay(ctx, store.ArchivedDay{Day: "2026-03-04", Status: store.ArchiveStatusFailed, Reason: "share unreachable"}); err != nil {
		t.Fatal(err)
	}
	v := verifyDay(t, e, "2026-03-04")
	if !v.OK || len(v.Files) != 1 || v.Files[0].OK || v.Files[0].Skipped != "not exported" || v.Files[0].Error != "" || v.Files[0].Status != "failed" {
		t.Fatalf("verify = %+v; want one skipped 'not exported' file and no verification failure", v)
	}
	u, ok, err := e.st.GetArchivedDay(ctx, "2026-03-04")
	if err != nil || !ok || u.Status != store.ArchiveStatusFailed || u.Reason != "share unreachable" || !u.VerifiedAt.IsZero() {
		t.Fatalf("stored = %+v %v %v; want the original reason and no verified_at", u, ok, err)
	}
}

func TestArchiveVerifyTamperedVerifiedUnitKeepsEventsInMainDatabase(t *testing.T) {
	e := newArchEnv(t)
	at := time.Date(2026, 3, 5, 8, 0, 0, 0, time.UTC)
	e.archiveUnit(t, "2026-03-05", 0, store.ArchiveStatusVerified, []store.Event{archEvent("v1", "alice", "dml", "SELECT", at, 11)})
	gz := filepath.Join(e.dest, "2026", "2026-03-05.jsonl.gz")
	b, _ := os.ReadFile(gz)
	b[len(b)/2] ^= 0xff
	if err := os.WriteFile(gz, b, 0o600); err != nil {
		t.Fatal(err)
	}
	if v := verifyDay(t, e, "2026-03-05"); v.OK || v.Files[0].Status != "failed" {
		t.Fatalf("verify = %+v", v)
	}
	if _, err := e.st.EventByID(context.Background(), "v1"); err != nil {
		t.Fatalf("event gone from the main database after a failed verify: %v", err)
	}
}

func TestArchiveIDsWithTraversalAreNotFound(t *testing.T) {
	e := newArchEnv(t)
	e.twoDays(t)
	for _, c := range [][2]string{
		{"GET", "/api/archive/consult/..%2f..%2fcontrold.db/events"},
		{"DELETE", "/api/archive/consult/..%2fx"},
		{"GET", "/api/archive/consult/%2e%2e/events"},
	} {
		if w := storageReq(e.h, c[0], c[1], ""); w.Code != http.StatusNotFound {
			t.Errorf("%s %s = %d %s, want 404", c[0], c[1], w.Code, w.Body)
		}
	}
	for _, p := range []string{"/api/archive/days/..%2f2026/verify", "/api/archive/days/%2e%2e/verify"} {
		if w := storageReq(e.h, "POST", p, ""); w.Code < 400 || w.Code >= 500 {
			t.Errorf("POST %s = %d %s, want a 4xx", p, w.Code, w.Body)
		}
	}
}
