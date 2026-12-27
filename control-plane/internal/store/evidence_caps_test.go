package store

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	sqlite "modernc.org/sqlite"
)

func TestQueryEventsForEvidenceBounded(t *testing.T) {
	ctx := context.Background()
	s := openPerfStore(t)
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	events := []Event{
		{ID: "cap-b", OccurredAt: base.Add(time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 2, Raw: `{}`},
		{ID: "cap-a", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 1, Raw: `{}`},
		{ID: "cap-c", OccurredAt: base.Add(2 * time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 3, Raw: `{}`},
	}
	if accepted, duplicates, rejected, err := s.InsertBatch(ctx, events); err != nil || accepted != 3 || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed = %d/%d/%d err=%v", accepted, duplicates, rejected, err)
	}
	filter := EventFilter{From: base.Add(-time.Minute), To: base.Add(time.Hour)}
	got, err := s.QueryEventsForEvidenceBounded(ctx, filter, 3)
	if err != nil || len(got) != 3 || got[0].ID != "cap-a" || got[1].ID != "cap-b" || got[2].ID != "cap-c" {
		t.Fatalf("bounded at cap = %v len=%d err=%v, want chronological cap-a,cap-b,cap-c", eventIDs(got), len(got), err)
	}
	got, err = s.QueryEventsForEvidenceBounded(ctx, filter, 2)
	if !errors.Is(err, ErrEvidenceTooManyEvents) || len(got) != 0 {
		t.Fatalf("bounded over cap = len %d err=%v, want ErrEvidenceTooManyEvents", len(got), err)
	}
}

type queryRecorder struct {
	mu      sync.Mutex
	queries []string
}

func (r *queryRecorder) record(q string) {
	r.mu.Lock()
	r.queries = append(r.queries, q)
	r.mu.Unlock()
}

func (r *queryRecorder) list() []string {
	r.mu.Lock()
	defer r.mu.Unlock()
	return append([]string(nil), r.queries...)
}

type recordingSQLDriver struct {
	inner driver.Driver
	rec   *queryRecorder
}

func (d *recordingSQLDriver) Open(name string) (driver.Conn, error) {
	c, err := d.inner.Open(name)
	if err != nil {
		return nil, err
	}
	return &recordingConn{Conn: c, rec: d.rec}, nil
}

type recordingConn struct {
	driver.Conn
	rec *queryRecorder
}

func (c *recordingConn) QueryContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Rows, error) {
	c.rec.record(query)
	q, ok := c.Conn.(driver.QueryerContext)
	if !ok {
		return nil, errors.New("recording conn: underlying driver lacks QueryerContext")
	}
	return q.QueryContext(ctx, query, args)
}

func (c *recordingConn) ExecContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Result, error) {
	c.rec.record(query)
	e, ok := c.Conn.(driver.ExecerContext)
	if !ok {
		return nil, errors.New("recording conn: underlying driver lacks ExecerContext")
	}
	return e.ExecContext(ctx, query, args)
}

func (c *recordingConn) Prepare(query string) (driver.Stmt, error) {
	c.rec.record(query)
	return c.Conn.Prepare(query)
}

func (c *recordingConn) Begin() (driver.Tx, error) { return c.Conn.Begin() }

func instrumentStoreQueries(t *testing.T, path string, s *Store) *queryRecorder {
	t.Helper()
	fts := s.ftsAvailable
	if err := s.Close(); err != nil {
		t.Fatalf("close store before instrumentation: %v", err)
	}
	rec := &queryRecorder{}
	sql.Register(fmt.Sprintf("sqlite-rec-%p", rec), &recordingSQLDriver{inner: &sqlite.Driver{}, rec: rec})
	dsn := path + "?_pragma=busy_timeout(15000)&_pragma=journal_mode(WAL)&_pragma=synchronous(NORMAL)&_pragma=foreign_keys(1)&_txlock=immediate"
	db, err := sql.Open(fmt.Sprintf("sqlite-rec-%p", rec), dsn)
	if err != nil {
		t.Fatalf("open recording db: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	s.db = db
	s.ftsAvailable = fts
	return rec
}

func TestIncidentEvidenceRowsOverRejectsBeforeLoadingLinkedRows(t *testing.T) {
	ctx := context.Background()
	path := filepath.Join(t.TempDir(), "rows_over_caps.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	base := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	if err := s.CreateInstance(ctx, InstanceRecord{ID: "i1", Name: "one", Engine: "sqlserver", Categories: "dml,admin"}); err != nil {
		t.Fatal(err)
	}
	rowsOver := 2
	rule, err := s.CreateRule(ctx, AlarmRule{
		Name: "rows over", Filter: AlarmFilter{}, GroupBy: []string{"principal"},
		Threshold: 1, WindowSeconds: 600, RowsOver: &rowsOver, NotifyChannel: "log", Enabled: true,
	}, base.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := GroupKey(rule.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, rule.ID, key, 1, base, base)
	if err != nil {
		t.Fatal(err)
	}
	insertLinkTestEvent(t, s, "b1", "admin", "BATCH_COMPLETED", "App",
		linkTestRaw("c1", "F1", 100, 1, "", 3, 3, 10), base, 1)
	for i := 0; i < 3; i++ {
		insertLinkTestEvent(t, s, fmt.Sprintf("a%d", i+1), "dml", "SELECT", "dbo.T",
			linkTestRaw("c1", "F1", 100, 1, "", 0, 0, 0), base.Add(-time.Duration(3-i)*time.Millisecond), uint64(i+2))
	}
	rec := instrumentStoreQueries(t, path, s)
	sc := IncidentScope{Rule: rule, IncidentID: inc.ID, GroupKey: key, From: base.Add(-10 * time.Minute), To: base.Add(10 * time.Minute)}
	got, err := s.IncidentEvidenceEventsBounded(ctx, sc, 2)
	if !errors.Is(err, ErrEvidenceTooManyEvents) || len(got) != 0 {
		t.Fatalf("over-cap rows_over incident = %v len=%d err=%v, want ErrEvidenceTooManyEvents", eventIDs(got), len(got), err)
	}
	for _, q := range rec.list() {
		if strings.HasPrefix(strings.TrimSpace(q), "SELECT "+eventColumns) && strings.Contains(q, "category = 'dml'") {
			t.Fatalf("over-cap rows_over evidence loaded linked access rows: %s", q)
		}
	}
	got, err = s.IncidentEvidenceEventsBounded(ctx, sc, 3)
	if err != nil || len(got) != 3 || got[0].ID != "a1" || got[1].ID != "a2" || got[2].ID != "a3" {
		t.Fatalf("at-cap rows_over incident = %v len=%d err=%v, want linked access events a1,a2,a3", eventIDs(got), len(got), err)
	}
}

func TestIncidentEvidenceEventsBounded(t *testing.T) {
	ctx := context.Background()
	s := openPerfStore(t)
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	rule, err := s.CreateRule(ctx, AlarmRule{
		Name: "cap rule", Filter: AlarmFilter{Category: "login"}, GroupBy: []string{"principal"},
		Threshold: 3, WindowSeconds: 600, NotifyChannel: "log", Enabled: true,
	}, base.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	key, err := GroupKey(rule.GroupBy, []string{"alice"})
	if err != nil {
		t.Fatal(err)
	}
	inc, err := s.OpenIncident(ctx, rule.ID, key, 3, base, base)
	if err != nil {
		t.Fatal(err)
	}
	events := []Event{
		{ID: "inc-a", OccurredAt: base, ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 1, Raw: `{}`},
		{ID: "inc-b", OccurredAt: base.Add(time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 2, Raw: `{}`},
		{ID: "inc-c", OccurredAt: base.Add(2 * time.Minute), ReceivedAt: base, InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice", SequenceNo: 3, Raw: `{}`},
	}
	if accepted, duplicates, rejected, err := s.InsertBatch(ctx, events); err != nil || accepted != 3 || duplicates != 0 || rejected != 0 {
		t.Fatalf("seed = %d/%d/%d err=%v", accepted, duplicates, rejected, err)
	}
	sc := IncidentScope{Rule: rule, IncidentID: inc.ID, GroupKey: key, From: base.Add(-10 * time.Minute), To: base.Add(10 * time.Minute)}
	got, err := s.IncidentEvidenceEventsBounded(ctx, sc, 3)
	if err != nil || len(got) != 3 || got[0].ID != "inc-a" || got[1].ID != "inc-b" || got[2].ID != "inc-c" {
		t.Fatalf("bounded incident at cap = %v len=%d err=%v", eventIDs(got), len(got), err)
	}
	got, err = s.IncidentEvidenceEventsBounded(ctx, sc, 2)
	if !errors.Is(err, ErrEvidenceTooManyEvents) || len(got) != 0 {
		t.Fatalf("bounded incident over cap = len %d err=%v, want ErrEvidenceTooManyEvents", len(got), err)
	}
}
