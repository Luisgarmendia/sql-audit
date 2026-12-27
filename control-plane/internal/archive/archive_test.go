package archive_test

import (
	"bytes"
	"compress/gzip"
	"context"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"encoding/pem"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

var masterKey = bytes.Repeat([]byte{7}, 32)

func TestEnsureKeyGeneratesOnceAndSealsIt(t *testing.T) {
	dir := t.TempDir()
	k1, err := archive.EnsureKey(dir, masterKey)
	if err != nil {
		t.Fatal(err)
	}
	k2, err := archive.EnsureKey(dir, masterKey)
	if err != nil || k1.ID != k2.ID || !bytes.Equal(k1.PublicPEM(), k2.PublicPEM()) {
		t.Fatalf("second EnsureKey = %v, %v; want same key", k2, err)
	}
	path := filepath.Join(dir, archive.KeyFileName)
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS != "windows" {
		if info, _ := os.Stat(path); info.Mode().Perm() != 0o600 {
			t.Fatalf("key file mode = %v, want 0600", info.Mode().Perm())
		}
	}
	// The private seed must not be readable from the sealed file.
	block, _ := pem.Decode(k1.PublicPEM())
	if block == nil || block.Type != "PUBLIC KEY" {
		t.Fatalf("public key PEM = %q", k1.PublicPEM())
	}
	if bytes.Contains(raw, block.Bytes) || bytes.Contains(raw, []byte("PRIVATE")) {
		t.Fatal("key file is not sealed")
	}
	if _, err := archive.EnsureKey(dir, bytes.Repeat([]byte{9}, 32)); err == nil {
		t.Fatal("EnsureKey with the wrong master key = nil, want error (must not regenerate)")
	}
	after, _ := os.ReadFile(path)
	if !bytes.Equal(raw, after) {
		t.Fatal("wrong master key must leave the key file untouched")
	}
}

func testEvents() []store.Event {
	mk := func(id string, seq uint64, at time.Time, stmt *string) store.Event {
		return store.Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sqlserver",
			Category: "ddl", Action: "DROP", Principal: "sa", Success: true, Severity: "high",
			SessionID: "s", SequenceNo: seq, Raw: `{"a":"<b>"}`, Statement: stmt}
	}
	stmt := "DROP TABLE t -- <x> & y"
	day := time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC)
	return []store.Event{mk("e1", 1, day, &stmt), mk("e2", 2, day.Add(time.Hour), nil)}
}

func params(t *testing.T, dest string, key *archive.Key, evs []store.Event) archive.DayParams {
	return archive.DayParams{
		Dest: dest, Day: "2026-03-02", Key: key, Version: "9.9.9",
		Now: time.Date(2026, 4, 1, 0, 0, 0, 0, time.UTC),
		Stream: func(_ context.Context, emit func(store.Event) error) error {
			for _, e := range evs {
				if err := emit(e); err != nil {
					return err
				}
			}
			return nil
		},
	}
}

func TestWriteDayLayoutManifestSignatureAndCanonicalLines(t *testing.T) {
	key, err := archive.EnsureKey(t.TempDir(), masterKey)
	if err != nil {
		t.Fatal(err)
	}
	dest := t.TempDir()
	res, err := archive.WriteDay(context.Background(), params(t, dest, key, testEvents()))
	if err != nil {
		t.Fatal(err)
	}
	gz := filepath.Join(dest, "2026", "2026-03-02.jsonl.gz")
	man := filepath.Join(dest, "2026", "2026-03-02.manifest.json")
	sig := filepath.Join(dest, "2026", "2026-03-02.manifest.sig")
	if res.Path != gz {
		t.Fatalf("Path = %q, want %q", res.Path, gz)
	}
	entries, _ := os.ReadDir(filepath.Join(dest, "2026"))
	if len(entries) != 3 {
		t.Fatalf("year dir has %d files, want exactly gz+manifest+sig (no temp left): %v", len(entries), entries)
	}
	gzBytes, _ := os.ReadFile(gz)
	sum := sha256.Sum256(gzBytes)
	manBytes, _ := os.ReadFile(man)
	sigBytes, _ := os.ReadFile(sig)
	var m archive.Manifest
	if err := json.Unmarshal(manBytes, &m); err != nil {
		t.Fatal(err)
	}
	want := archive.Manifest{Day: "2026-03-02", RowCount: 2, FirstEventID: "e1", LastEventID: "e2",
		SHA256: hex.EncodeToString(sum[:]), CreatedAt: "2026-04-01T00:00:00Z", ControldVersion: "9.9.9", KeyID: key.ID}
	if m != want || res.Bytes != int64(len(gzBytes)) || res.Manifest != want {
		t.Fatalf("manifest = %+v, result %+v, want %+v", m, res, want)
	}
	block, _ := pem.Decode(key.PublicPEM())
	pubAny, err := x509ParsePKIX(block.Bytes)
	if err != nil || !ed25519.Verify(pubAny, manBytes, sigBytes) {
		t.Fatalf("manifest signature does not verify: %v", err)
	}

	zr, err := gzip.NewReader(bytes.NewReader(gzBytes))
	if err != nil {
		t.Fatal(err)
	}
	text, _ := io.ReadAll(zr)
	lines := strings.Split(strings.TrimSuffix(string(text), "\n"), "\n")
	if len(lines) != 2 {
		t.Fatalf("lines = %d", len(lines))
	}
	wantLine1 := `{"id":"e1","occurred_at":"2026-03-02T08:00:00.000000000Z","received_at":"2026-03-02T08:00:00.000000000Z",` +
		`"instance_id":"i1","database_name":null,"engine":"sqlserver","category":"ddl","action":"DROP","principal":"sa",` +
		`"client_host":null,"object_name":null,"success":true,"severity":"high","session_id":"s","sequence_no":1,` +
		`"raw":"{\"a\":\"<b>\"}","application_name":null,"statement":"DROP TABLE t -- <x> & y"}`
	if lines[0] != wantLine1 {
		t.Fatalf("line 1 =\n%s\nwant\n%s", lines[0], wantLine1)
	}

	got, err := archive.VerifyDay(dest, "2026-03-02", key.Public())
	if err != nil || got != want {
		t.Fatalf("VerifyDay = %+v, %v", got, err)
	}
}

func TestVerifyDayDetectsTampering(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	other, _ := archive.EnsureKey(t.TempDir(), masterKey)
	dest := t.TempDir()
	if _, err := archive.WriteDay(context.Background(), params(t, dest, key, testEvents())); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(dest, "2026")
	if _, err := archive.VerifyDay(dest, "2026-03-02", other.Public()); err == nil {
		t.Fatal("verify with another key = nil")
	}
	for _, name := range []string{"2026-03-02.jsonl.gz", "2026-03-02.manifest.json", "2026-03-02.manifest.sig"} {
		path := filepath.Join(dir, name)
		orig, _ := os.ReadFile(path)
		bad := append([]byte(nil), orig...)
		bad[len(bad)/2] ^= 0xff
		if err := os.WriteFile(path, bad, 0o600); err != nil {
			t.Fatal(err)
		}
		if _, err := archive.VerifyDay(dest, "2026-03-02", key.Public()); err == nil {
			t.Errorf("tampered %s verified", name)
		}
		if err := os.WriteFile(path, orig, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := archive.VerifyDay(dest, "2026-03-02", key.Public()); err != nil {
		t.Fatalf("restored day: %v", err)
	}
}

func TestWriteDayFailureLeavesNoFinalFilesAndOverwritesTemps(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	dest := t.TempDir()
	p := params(t, dest, key, testEvents())
	p.AfterWrite = func(gzTmp string) error {
		return os.WriteFile(gzTmp, []byte("corrupt"), 0o600)
	}
	if _, err := archive.WriteDay(context.Background(), p); err == nil {
		t.Fatal("corrupted write = nil error")
	}
	entries, _ := os.ReadDir(filepath.Join(dest, "2026"))
	if len(entries) != 0 {
		t.Fatalf("failed export left files: %v", entries)
	}
	p.AfterWrite = nil
	if _, err := archive.WriteDay(context.Background(), p); err != nil {
		t.Fatalf("retry: %v", err)
	}
}

func TestWriteDayRejectsEmptyDay(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	if _, err := archive.WriteDay(context.Background(), params(t, t.TempDir(), key, nil)); err == nil {
		t.Fatal("empty day = nil error")
	}
}

func TestWriteDayRestrictiveFileModes(t *testing.T) {
	key, err := archive.EnsureKey(t.TempDir(), masterKey)
	if err != nil {
		t.Fatal(err)
	}
	dest := t.TempDir()
	if _, err := archive.WriteDay(context.Background(), params(t, dest, key, testEvents())); err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS == "windows" {
		t.Skip("Unix permission bits are not observable on Windows; files inherit the data-directory ACL")
	}
	yearDir := filepath.Join(dest, "2026")
	if info, err := os.Stat(yearDir); err != nil || info.Mode().Perm() != 0o700 {
		t.Fatalf("archive directory mode = %v (%v), want 0700", info.Mode().Perm(), err)
	}
	for _, name := range []string{"2026-03-02.jsonl.gz", "2026-03-02.manifest.json", "2026-03-02.manifest.sig"} {
		info, err := os.Stat(filepath.Join(yearDir, name))
		if err != nil {
			t.Fatal(err)
		}
		if info.Mode().Perm() != 0o600 {
			t.Errorf("%s mode = %v, want 0600", name, info.Mode().Perm())
		}
	}
}

func TestProbeDir(t *testing.T) {
	ctx := context.Background()
	ok := t.TempDir()
	if err := archive.ProbeDir(ctx, ok); err != nil {
		t.Fatalf("writable dir: %v", err)
	}
	if entries, _ := os.ReadDir(ok); len(entries) != 0 {
		t.Fatalf("probe left files: %v", entries)
	}
	file := filepath.Join(t.TempDir(), "f")
	_ = os.WriteFile(file, []byte("x"), 0o600)
	for name, dir := range map[string]string{
		"missing":  filepath.Join(t.TempDir(), "nope"),
		"is file":  file,
		"relative": "relative/dir",
		"empty":    "",
	} {
		if err := archive.ProbeDir(ctx, dir); err == nil {
			t.Errorf("%s: probe = nil, want error", name)
		}
	}
}

func TestEnsureKeyIgnoresStaleTempAndLeavesNoTemp(t *testing.T) {
	dir := t.TempDir()
	// A crash while writing leaves only a temp file; the key path never holds a partial key.
	if err := os.WriteFile(filepath.Join(dir, archive.KeyFileName+".tmp-123"), []byte("half"), 0o600); err != nil {
		t.Fatal(err)
	}
	k, err := archive.EnsureKey(dir, masterKey)
	if err != nil {
		t.Fatal(err)
	}
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		if strings.Contains(e.Name(), ".tmp-") && e.Name() != archive.KeyFileName+".tmp-123" {
			t.Fatalf("EnsureKey left its temp file %s", e.Name())
		}
	}
	again, err := archive.EnsureKey(dir, masterKey)
	if err != nil || again.ID != k.ID {
		t.Fatalf("second load = %v, %v", again, err)
	}
}

func TestWriteSegmentUsesLateNamesAndVerifies(t *testing.T) {
	key, _ := archive.EnsureKey(t.TempDir(), masterKey)
	dest := t.TempDir()
	p := params(t, dest, key, testEvents())
	p.Segment = 2
	res, err := archive.WriteDay(context.Background(), p)
	if err != nil {
		t.Fatal(err)
	}
	if want := filepath.Join(dest, "2026", "2026-03-02.late-2.jsonl.gz"); res.Path != want {
		t.Fatalf("Path = %q, want %q", res.Path, want)
	}
	if res.Manifest.Segment != 2 {
		t.Fatalf("manifest segment = %d", res.Manifest.Segment)
	}
	if _, err := archive.VerifySegment(dest, "2026-03-02", 2, key.Public()); err != nil {
		t.Fatal(err)
	}
	if _, err := archive.VerifySegment(dest, "2026-03-02", 1, key.Public()); err == nil {
		t.Fatal("verified a segment that does not exist")
	}
	var ids []string
	if err := archive.ReadIDs(dest, "2026-03-02", 2, func(id string) error { ids = append(ids, id); return nil }); err != nil || strings.Join(ids, ",") != "e1,e2" {
		t.Fatalf("ids = %v, %v", ids, err)
	}
}
