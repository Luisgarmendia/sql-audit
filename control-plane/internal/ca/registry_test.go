package ca

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

// memRec is an in-memory Recorder.
type memRec struct {
	certs []store.IssuedCert
	err   error
}

func (m *memRec) RecordCertificate(_ context.Context, c store.IssuedCert) error {
	if m.err != nil {
		return m.err
	}
	m.certs = append(m.certs, c)
	return nil
}

func TestIssueRecordsEveryCertificate(t *testing.T) {
	c := newCA(t)
	ctx := context.Background()
	rec := &memRec{}

	clientPEM, _, err := c.IssueClientCert(ctx, rec, "agent-01")
	if err != nil {
		t.Fatal(err)
	}
	serverPEM, _, err := c.IssueServerCert(ctx, rec, []string{"a.example", "10.0.0.1"})
	if err != nil {
		t.Fatal(err)
	}
	if len(rec.certs) != 2 {
		t.Fatalf("recorded %d certificates, want 2", len(rec.certs))
	}
	for i, want := range []struct {
		raw            []byte
		kind, identity string
	}{
		{clientPEM, store.CertKindClient, "agent-01"},
		{serverPEM, store.CertKindServer, "a.example,10.0.0.1"},
	} {
		got, leaf := rec.certs[i], parse(t, want.raw)
		if got.Serial != SerialHex(leaf) || got.Kind != want.kind || got.Identity != want.identity {
			t.Errorf("entry %d = %+v, want serial %s kind %s identity %s", i, got, SerialHex(leaf), want.kind, want.identity)
		}
		if !got.NotBefore.Equal(leaf.NotBefore) || !got.NotAfter.Equal(leaf.NotAfter) || got.IssuedAt.IsZero() {
			t.Errorf("entry %d validity/issued_at wrong: %+v", i, got)
		}
	}
}

func TestIssueRecordsFromWriteAgentFilesAndEnsureServerCert(t *testing.T) {
	c := newCA(t)
	ctx := context.Background()
	rec := &memRec{}
	if err := c.WriteAgentFiles(ctx, rec, "demo", filepath.Join(t.TempDir(), "o")); err != nil {
		t.Fatal(err)
	}
	if err := c.EnsureServerCert(ctx, rec, t.TempDir(), []string{"localhost"}); err != nil {
		t.Fatal(err)
	}
	if len(rec.certs) != 2 || rec.certs[0].Kind != store.CertKindClient || rec.certs[1].Kind != store.CertKindServer {
		t.Fatalf("recorded %+v, want client then server", rec.certs)
	}
}

func TestIssueFailsWithoutRecorderOrWhenRecordingFails(t *testing.T) {
	c := newCA(t)
	ctx := context.Background()
	if cert, key, err := c.IssueClientCert(ctx, nil, "agent-01"); err == nil || cert != nil || key != nil {
		t.Fatalf("nil recorder: cert %v key %v err %v, want error and no material", cert, key, err)
	}
	if _, _, err := c.IssueServerCert(ctx, nil, []string{"localhost"}); err == nil {
		t.Fatal("nil recorder accepted for server cert")
	}
	rec := &memRec{err: errors.New("disk full")}
	if cert, key, err := c.IssueClientCert(ctx, rec, "agent-01"); err == nil || cert != nil || key != nil {
		t.Fatalf("failing recorder: cert %v key %v err %v, want error and no material", cert, key, err)
	}
	out := filepath.Join(t.TempDir(), "o")
	if err := c.WriteAgentFiles(ctx, rec, "demo", out); err == nil {
		t.Fatal("WriteAgentFiles succeeded although recording failed")
	}
	if _, err := os.Stat(filepath.Join(out, "client.key")); err == nil {
		t.Fatal("client.key written although recording failed")
	}
}

func TestWriteAgentFilesRecordsOnlyWhenFilesAreWritten(t *testing.T) {
	c := newCA(t)
	ctx := context.Background()

	// Output location that cannot be created: nothing may be recorded.
	blocker := filepath.Join(t.TempDir(), "file")
	if err := os.WriteFile(blocker, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	rec := &memRec{}
	if err := c.WriteAgentFiles(ctx, rec, "demo", filepath.Join(blocker, "out")); err == nil {
		t.Fatal("WriteAgentFiles succeeded into an uncreatable directory")
	}
	if len(rec.certs) != 0 {
		t.Fatalf("recorded %+v although no files were delivered", rec.certs)
	}

	// Recording failure: no key, certificate or temp file is left behind.
	out := filepath.Join(t.TempDir(), "o")
	if err := c.WriteAgentFiles(ctx, &memRec{err: errors.New("disk full")}, "demo", out); err == nil {
		t.Fatal("WriteAgentFiles succeeded although recording failed")
	}
	if left, _ := os.ReadDir(out); len(left) != 0 {
		t.Fatalf("files left after a recording failure: %v", left)
	}
}

// failRenameAt makes the n-th (1-based) rename fail and returns a restore func.
func failRenameAt(t *testing.T, n int) {
	t.Helper()
	orig, calls := renameFile, 0
	renameFile = func(from, to string) error {
		calls++
		if calls == n {
			return errors.New("injected rename failure")
		}
		return orig(from, to)
	}
	t.Cleanup(func() { renameFile = orig })
}

func TestWriteAgentFilesIsAllOrNothingOnRenameFailure(t *testing.T) {
	for _, n := range []int{1, 2, 3} {
		t.Run(string(rune('0'+n)), func(t *testing.T) {
			c := newCA(t)
			ctx := context.Background()
			out := filepath.Join(t.TempDir(), "o")
			rec := &memRec{}
			failRenameAt(t, n)
			if err := c.WriteAgentFiles(ctx, rec, "demo", out); err == nil {
				t.Fatal("WriteAgentFiles succeeded although a rename failed")
			}
			if len(rec.certs) != 0 {
				t.Fatalf("recorded %+v although files were not installed", rec.certs)
			}
			if left, _ := os.ReadDir(out); len(left) != 0 {
				t.Fatalf("files left after rename failure: %v", left)
			}
			// Retry (rename restored) is not blocked by the pre-check.
			renameFile = os.Rename
			if err := c.WriteAgentFiles(ctx, rec, "demo", out); err != nil {
				t.Fatalf("retry after rolled-back failure: %v", err)
			}
			if len(rec.certs) != 1 {
				t.Fatalf("recorded %d certificates after retry, want 1", len(rec.certs))
			}
		})
	}
}

func TestWriteAgentFilesRollsBackWhenRecordingFailsAfterInstall(t *testing.T) {
	c := newCA(t)
	out := filepath.Join(t.TempDir(), "o")
	var sawFiles bool
	rec := recorderFunc(func(context.Context, store.IssuedCert) error {
		left, _ := os.ReadDir(out)
		sawFiles = len(left) == 3
		return errors.New("disk full")
	})
	if err := c.WriteAgentFiles(context.Background(), rec, "demo", out); err == nil {
		t.Fatal("WriteAgentFiles succeeded although recording failed")
	}
	if !sawFiles {
		t.Fatal("recording ran before the files were installed")
	}
	if left, _ := os.ReadDir(out); len(left) != 0 {
		t.Fatalf("files left after recording failure: %v", left)
	}
	if err := c.WriteAgentFiles(context.Background(), &memRec{}, "demo", out); err != nil {
		t.Fatalf("retry after rollback: %v", err)
	}
}
