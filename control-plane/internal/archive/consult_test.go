package archive_test

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

type clock struct {
	mu sync.Mutex
	t  time.Time
}

func (c *clock) Now() time.Time { c.mu.Lock(); defer c.mu.Unlock(); return c.t }
func (c *clock) Add(d time.Duration) {
	c.mu.Lock()
	c.t = c.t.Add(d)
	c.mu.Unlock()
}

func dayParams(day string, key *archive.Key, dest string, n int, base time.Time) archive.DayParams {
	return archive.DayParams{
		Dest: dest, Day: day, Key: key, Version: "t", Now: base,
		Stream: func(_ context.Context, emit func(store.Event) error) error {
			for i := 0; i < n; i++ {
				at := base.Add(time.Duration(i) * time.Second)
				if err := emit(store.Event{ID: day + "-" + string(rune('a'+i)), OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
					Category: "dml", Action: "SELECT", Principal: "carol", Success: true, Severity: "info", SessionID: "s", SequenceNo: uint64(base.Day()*100 + i), Raw: "{}"}); err != nil {
					return err
				}
			}
			return nil
		},
	}
}

func dbFiles(dir string) int {
	entries, _ := os.ReadDir(dir)
	n := 0
	for _, en := range entries {
		if strings.HasSuffix(en.Name(), ".db") {
			n++
		}
	}
	return n
}

func TestVerifyManifestFile(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	other, _ := archive.EnsureKey(t.TempDir(), masterKey)
	dest := t.TempDir()
	base := time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC)
	if _, err := archive.WriteDay(context.Background(), dayParams("2026-03-02", key, dest, 2, base)); err != nil {
		t.Fatal(err)
	}
	man := filepath.Join(dest, "2026", "2026-03-02.manifest.json")
	m, err := archive.VerifyManifestFile(man, key.Public())
	if err != nil || m.Day != "2026-03-02" || m.RowCount != 2 {
		t.Fatalf("verify = %+v, %v", m, err)
	}
	if _, err := archive.VerifyManifestFile(man, other.Public()); err == nil {
		t.Fatal("wrong key verified")
	}
	// The same files under another day name must not verify.
	renamed := filepath.Join(dest, "2026", "2026-03-09")
	for _, ext := range []string{".manifest.json", ".manifest.sig", ".jsonl.gz"} {
		b, _ := os.ReadFile(filepath.Join(dest, "2026", "2026-03-02"+ext))
		if err := os.WriteFile(renamed+ext, b, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := archive.VerifyManifestFile(renamed+".manifest.json", key.Public()); err == nil {
		t.Fatal("renamed day verified")
	}
}

func TestParsePublicKeyPEM(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	pub, err := archive.ParsePublicKeyPEM(key.PublicPEM())
	if err != nil || archive.KeyID(pub) != key.ID {
		t.Fatalf("parse = %v, %v", pub, err)
	}
	if _, err := archive.ParsePublicKeyPEM([]byte("not pem")); err == nil {
		t.Fatal("garbage parsed")
	}
}

type consultEnv struct {
	m    *archive.Manager
	clk  *clock
	dir  string
	dest string
	key  *archive.Key
}

func newConsultEnv(t *testing.T, opt archive.ManagerOptions) consultEnv {
	t.Helper()
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	clk := &clock{t: time.Date(2026, 4, 1, 0, 0, 0, 0, time.UTC)}
	opt.Now = clk.Now
	dir := filepath.Join(t.TempDir(), "consult")
	m, err := archive.NewManager(dir, opt)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(m.CloseAll)
	dest := t.TempDir()
	for i, d := range []string{"2026-03-02", "2026-03-03"} {
		if _, err := archive.WriteDay(context.Background(), dayParams(d, key, dest, 2+i, time.Date(2026, 3, 2+i, 8, 0, 0, 0, time.UTC))); err != nil {
			t.Fatal(err)
		}
	}
	return consultEnv{m: m, clk: clk, dir: dir, dest: dest, key: key}
}

func (e consultEnv) params() archive.CreateParams {
	return archive.CreateParams{From: "2026-03-02", To: "2026-03-03", Pub: e.key.Public(), Units: []archive.Source{
		{Dest: e.dest, Day: "2026-03-02"}, {Dest: e.dest, Day: "2026-03-03"}}}
}

func TestManagerLoadsDaysReadOnlyIntoSeparateFile(t *testing.T) {
	e := newConsultEnv(t, archive.ManagerOptions{})
	sess, err := e.m.Create(context.Background(), e.params())
	if err != nil {
		t.Fatal(err)
	}
	if sess.Rows != 5 || len(sess.Units) != 2 || sess.ID == "" || !sess.ExpiresAt.Equal(e.clk.Now().Add(archive.DefaultIdleTimeout)) {
		t.Fatalf("session = %+v", sess)
	}
	var total int
	if err := e.m.Use(sess.ID, func(st *store.Store) error {
		var err error
		_, total, err = st.QueryEvents(context.Background(), store.EventFilter{Principal: "carol"})
		return err
	}); err != nil || total != 5 {
		t.Fatalf("query = %d, %v", total, err)
	}
	if entries, _ := os.ReadDir(e.dir); len(entries) == 0 {
		t.Fatal("no temporary database file in the consult folder")
	}
	if err := e.m.Delete(sess.ID); err != nil {
		t.Fatal(err)
	}
	if err := e.m.Use(sess.ID, func(*store.Store) error { return nil }); !errors.Is(err, archive.ErrSessionNotFound) {
		t.Fatalf("use after delete = %v", err)
	}
	if entries, _ := os.ReadDir(e.dir); len(entries) != 0 {
		t.Fatalf("delete left files: %v", entries)
	}
	if err := e.m.Delete(sess.ID); !errors.Is(err, archive.ErrSessionNotFound) {
		t.Fatalf("second delete = %v", err)
	}
}

func TestManagerLimitsExpiryAndStartupCleanup(t *testing.T) {
	e := newConsultEnv(t, archive.ManagerOptions{MaxSessions: 2})
	ctx := context.Background()
	s1, err := e.m.Create(ctx, e.params())
	if err != nil {
		t.Fatal(err)
	}
	e.clk.Add(10 * time.Minute)
	s2, err := e.m.Create(ctx, e.params())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := e.m.Create(ctx, e.params()); !errors.Is(err, archive.ErrTooManySessions) {
		t.Fatalf("third create = %v, want ErrTooManySessions", err)
	}
	if n := dbFiles(e.dir); n != 2 {
		t.Fatalf("%d database files after a refused create, want 2", n)
	}
	// Using s2 keeps it alive; s1 expires 30 minutes after its last use.
	e.clk.Add(21 * time.Minute) // s1 idle 31 min, s2 idle 21 min
	if err := e.m.Use(s2.ID, func(*store.Store) error { return nil }); err != nil {
		t.Fatalf("use s2: %v", err)
	}
	if err := e.m.Use(s1.ID, func(*store.Store) error { return nil }); !errors.Is(err, archive.ErrSessionNotFound) {
		t.Fatalf("expired session use = %v", err)
	}
	e.clk.Add(29 * time.Minute) // s2 idle 29 min since the touch
	if err := e.m.Use(s2.ID, func(*store.Store) error { return nil }); err != nil {
		t.Fatalf("idle reset by use: %v", err)
	}
	if _, err := e.m.Create(ctx, e.params()); err != nil {
		t.Fatalf("slot freed by expiry: %v", err)
	}

	// A new manager over the same folder removes leftovers of a previous run.
	stale := filepath.Join(e.dir, "consult-stale.db")
	if err := os.WriteFile(stale, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	e.m.CloseAll()
	if _, err := archive.NewManager(e.dir, archive.ManagerOptions{}); err != nil {
		t.Fatal(err)
	}
	if entries, _ := os.ReadDir(e.dir); len(entries) != 0 {
		t.Fatalf("startup left files: %v", entries)
	}
}

func TestManagerRefusesUnverifiableAndOversized(t *testing.T) {
	e := newConsultEnv(t, archive.ManagerOptions{MaxRows: 4})
	ctx := context.Background()
	if _, err := e.m.Create(ctx, e.params()); !errors.Is(err, archive.ErrTooLarge) {
		t.Fatalf("5 rows over MaxRows 4 = %v, want ErrTooLarge", err)
	}
	p := e.params()
	p.Units = p.Units[:1]
	if _, err := e.m.Create(ctx, p); err != nil {
		t.Fatalf("2 rows: %v", err)
	}
	gz := filepath.Join(e.dest, "2026", "2026-03-03.jsonl.gz")
	b, _ := os.ReadFile(gz)
	b[len(b)/2] ^= 0xff
	if err := os.WriteFile(gz, b, 0o600); err != nil {
		t.Fatal(err)
	}
	p = e.params()
	p.Units = p.Units[1:]
	_, err := e.m.Create(ctx, p)
	var ve *archive.VerifyError
	if !errors.As(err, &ve) || ve.Day != "2026-03-03" || !strings.Contains(err.Error(), "2026-03-03") {
		t.Fatalf("tampered create = %v, want *VerifyError naming the day", err)
	}
	other, _ := archive.EnsureKey(t.TempDir(), masterKey)
	p = e.params()
	p.Units = p.Units[:1]
	p.Pub = other.Public()
	if _, err := e.m.Create(ctx, p); !errors.As(err, &ve) {
		t.Fatalf("wrong key create = %v", err)
	}
	if n := dbFiles(e.dir); n != 1 {
		t.Fatalf("%d database files after refused creates, want only the one good session", n)
	}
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

func TestManagerRunExpiresIdleSessionsAndClosesAllOnShutdown(t *testing.T) {
	e := newConsultEnv(t, archive.ManagerOptions{})
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	go func() { e.m.Run(ctx, 5*time.Millisecond); close(done) }()
	idle, err := e.m.Create(ctx, e.params())
	if err != nil {
		t.Fatal(err)
	}
	if dbFiles(e.dir) != 1 {
		t.Fatalf("db files = %d, want 1", dbFiles(e.dir))
	}
	e.clk.Add(31 * time.Minute)
	waitFor(t, "ticker to remove the idle session files", func() bool { return dbFiles(e.dir) == 0 })
	if err := e.m.Use(idle.ID, func(*store.Store) error { return nil }); !errors.Is(err, archive.ErrSessionNotFound) {
		t.Fatalf("expired session use = %v", err)
	}
	if _, err := e.m.Create(ctx, e.params()); err != nil {
		t.Fatal(err)
	}
	cancel()
	<-done
	if n := dbFiles(e.dir); n != 0 {
		t.Fatalf("%d database files left after shutdown", n)
	}
}
