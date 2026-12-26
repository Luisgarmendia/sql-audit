package store

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"path/filepath"
	"testing"
	"time"
)

func openTest(t *testing.T) *Store {
	t.Helper()
	st, err := Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st
}

func TestSessionsLifecycle(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	mk := func(hash string, exp time.Time) Session {
		return Session{TokenHash: hash, Username: "alice", DisplayName: "Alice A", Role: "viewer", CreatedAt: now, ExpiresAt: exp, LastSeenAt: now}
	}
	if err := st.CreateSession(ctx, mk("live", now.Add(time.Hour))); err != nil {
		t.Fatal(err)
	}
	if err := st.CreateSession(ctx, mk("dead", now.Add(-time.Minute))); err != nil {
		t.Fatal(err)
	}
	got, err := st.SessionByHash(ctx, "live")
	if err != nil || got.Username != "alice" || got.Role != "viewer" || !got.ExpiresAt.Equal(now.Add(time.Hour)) {
		t.Fatalf("session = %+v, %v", got, err)
	}
	if err := st.TouchSession(ctx, "live", now.Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if got, _ = st.SessionByHash(ctx, "live"); !got.LastSeenAt.Equal(now.Add(time.Minute)) {
		t.Fatalf("last_seen = %v", got.LastSeenAt)
	}
	if n, err := st.PurgeExpiredSessions(ctx, now); err != nil || n != 1 {
		t.Fatalf("purge = %d, %v; want 1", n, err)
	}
	if _, err := st.SessionByHash(ctx, "dead"); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("dead session err = %v", err)
	}
	if err := st.DeleteSession(ctx, "live"); err != nil {
		t.Fatal(err)
	}
	if _, err := st.SessionByHash(ctx, "live"); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("revoked session err = %v", err)
	}
}

func TestSessionListAndDeleteByID(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	one := Session{TokenHash: "hash-one", Username: "alice", DisplayName: "Alice A", Role: "admin",
		CreatedAt: base, ExpiresAt: base.Add(time.Hour), LastSeenAt: base}
	two := Session{TokenHash: "hash-two", Username: "bob", DisplayName: "Bob B", Role: "viewer",
		CreatedAt: base.Add(time.Minute), ExpiresAt: base.Add(2 * time.Hour), LastSeenAt: base.Add(time.Minute)}
	for _, sess := range []Session{one, two} {
		if err := st.CreateSession(ctx, sess); err != nil {
			t.Fatal(err)
		}
	}
	list, err := st.ListSessions(ctx)
	if err != nil || len(list) != 2 || list[0] != two || list[1] != one {
		t.Fatalf("list = %+v, %v; want newest created first", list, err)
	}
	sum := sha256.Sum256([]byte("hash-one"))
	wantID := hex.EncodeToString(sum[:])[:16]
	if got := SessionID("hash-one"); got != wantID || len(got) != 16 {
		t.Fatalf("SessionID = %q, want %q", got, wantID)
	}
	deleted, err := st.DeleteSessionByID(ctx, wantID)
	if err != nil || !deleted {
		t.Fatalf("delete by id = %v, %v; want true", deleted, err)
	}
	if _, err := st.SessionByHash(ctx, "hash-one"); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("deleted session err = %v, want ErrSessionNotFound", err)
	}
	if _, err := st.SessionByHash(ctx, "hash-two"); err != nil {
		t.Fatalf("unrelated session deleted: %v", err)
	}
	if deleted, err := st.DeleteSessionByID(ctx, wantID); err != nil || deleted {
		t.Fatalf("second delete = %v, %v; want false", deleted, err)
	}
	if deleted, err := st.DeleteSessionByID(ctx, SessionID("missing")); err != nil || deleted {
		t.Fatalf("delete missing = %v, %v; want false", deleted, err)
	}
}

func TestSessionRevocationCascadesToUser(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	mk := func(hash, username string) Session {
		return Session{TokenHash: hash, Username: username, DisplayName: username, Role: "viewer",
			CreatedAt: base, ExpiresAt: base.Add(time.Hour), LastSeenAt: base}
	}
	for _, sess := range []Session{mk("alice-1", "alice"), mk("bob-1", "bob"), mk("bob-2", "bob"), mk("carol-1", "carol")} {
		if err := st.CreateSession(ctx, sess); err != nil {
			t.Fatal(err)
		}
	}
	deleted, err := st.DeleteSessionByID(ctx, SessionID("bob-1"))
	if err != nil || !deleted {
		t.Fatalf("delete by id = %v, %v; want true", deleted, err)
	}
	for _, hash := range []string{"bob-1", "bob-2"} {
		if _, err := st.SessionByHash(ctx, hash); !errors.Is(err, ErrSessionNotFound) {
			t.Fatalf("bob session %s err = %v, want ErrSessionNotFound", hash, err)
		}
	}
	for _, hash := range []string{"alice-1", "carol-1"} {
		if _, err := st.SessionByHash(ctx, hash); err != nil {
			t.Fatalf("unrelated session %s deleted: %v", hash, err)
		}
	}
	if deleted, err := st.DeleteSessionByID(ctx, SessionID("bob-1")); err != nil || deleted {
		t.Fatalf("second delete = %v, %v; want false", deleted, err)
	}

	if n, err := st.DeleteSessionsByUsername(ctx, "  ALICE "); err != nil || n != 1 {
		t.Fatalf("delete sessions for alice = %d, %v; want 1", n, err)
	}
	if _, err := st.SessionByHash(ctx, "alice-1"); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("alice session after delete by username err = %v", err)
	}
	if _, err := st.SessionByHash(ctx, "carol-1"); err != nil {
		t.Fatalf("carol session deleted by alice cleanup: %v", err)
	}
	if n, err := st.DeleteSessionsByUsername(ctx, "missing"); err != nil || n != 0 {
		t.Fatalf("delete sessions missing = %d, %v; want 0", n, err)
	}
}

func TestPurgeExpiredSessionsHonorsHardMaximum(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	if err := st.CreateSession(ctx, Session{TokenHash: "long", Username: "alice", DisplayName: "Alice", Role: "viewer",
		CreatedAt: base, ExpiresAt: base.Add(720 * time.Hour), LastSeenAt: base}); err != nil {
		t.Fatal(err)
	}
	if n, err := st.PurgeExpiredSessions(ctx, base.Add(167*time.Hour)); err != nil || n != 0 {
		t.Fatalf("purge before hard maximum = %d, %v; want 0", n, err)
	}
	if n, err := st.PurgeExpiredSessions(ctx, base.Add(168*time.Hour)); err != nil || n != 1 {
		t.Fatalf("purge at hard maximum = %d, %v; want 1", n, err)
	}
	if _, err := st.SessionByHash(ctx, "long"); !errors.Is(err, ErrSessionNotFound) {
		t.Fatalf("long session err = %v, want ErrSessionNotFound", err)
	}
}

func TestLDAPSettingsSealBindPassword(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	key := bytes.Repeat([]byte{3}, 32)
	if _, ok, err := st.LoadLDAP(ctx, key); ok || err != nil {
		t.Fatalf("empty load = %v, %v", ok, err)
	}
	in := LDAPSettings{Enabled: true, URL: "ldaps://dc:636", StartTLS: true, InsecureSkipVerify: true, CAPEM: "pem", BindDN: "cn=svc",
		BindPassword: "s3cret", BaseDN: "dc=x", UserFilter: "(u={username})", AdminGroupDN: "cn=a", ViewerGroupDN: "cn=v", SessionHours: 4}
	if err := st.SaveLDAP(ctx, key, in); err != nil {
		t.Fatal(err)
	}
	got, ok, err := st.LoadLDAP(ctx, key)
	if err != nil || !ok || got != in {
		t.Fatalf("load = %+v, %v, %v", got, ok, err)
	}
	var raw string
	if err := st.db.QueryRow(`SELECT value FROM settings WHERE key = ?`, ldapPasswordKey).Scan(&raw); err != nil || raw == "" || raw == "s3cret" {
		t.Fatalf("stored password must be sealed, got %q (%v)", raw, err)
	}
	if _, _, err := st.LoadLDAP(ctx, bytes.Repeat([]byte{4}, 32)); !errors.Is(err, ErrOpenSecret) {
		t.Fatalf("wrong key err = %v, want ErrOpenSecret", err)
	}
}
