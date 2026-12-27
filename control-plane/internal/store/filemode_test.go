package store

import (
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

func TestSQLiteFilesArePrivate(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "audit.db")
	// A pre-existing database with loose permissions must be tightened on open.
	if err := os.WriteFile(path, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	st, err := Open(path)
	if err != nil {
		t.Fatalf("open: %v", err)
	}
	t.Cleanup(func() { _ = st.Close() })
	for _, p := range []string{path, path + "-wal", path + "-shm"} {
		if _, err := os.Stat(p); err != nil {
			t.Fatalf("%s missing after open: %v", filepath.Base(p), err)
		}
	}
	if runtime.GOOS == "windows" {
		t.Skip("Unix permission bits are not observable on Windows; files inherit the data-directory ACL")
	}
	for _, p := range []string{path, path + "-wal", path + "-shm"} {
		info, err := os.Stat(p)
		if err != nil {
			t.Fatal(err)
		}
		if info.Mode().Perm() != 0o600 {
			t.Errorf("%s mode = %v, want 0600", filepath.Base(p), info.Mode().Perm())
		}
	}
}
