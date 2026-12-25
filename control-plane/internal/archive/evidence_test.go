package archive_test

import (
	"archive/zip"
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

func evidenceTestKey(t *testing.T, fill byte) (*archive.Key, string) {
	t.Helper()
	dir := t.TempDir()
	key, err := archive.EnsureKey(dir, bytes.Repeat([]byte{fill}, 32))
	if err != nil {
		t.Fatal(err)
	}
	return key, dir
}

func evidenceTestEvents() []store.Event {
	db1, host, obj := "db1", "10.0.0.1", "dbo.t"
	app, stmt := "sqlcmd", "SELECT 1"
	t0 := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	return []store.Event{
		{ID: "e2", OccurredAt: t0.Add(time.Minute), ReceivedAt: t0.Add(2 * time.Minute),
			InstanceID: "i1", DatabaseName: &db1, Engine: "sql_server", Category: "ddl", Action: "CREATE_TABLE",
			Principal: "bob", ClientHost: &host, ObjectName: &obj, Success: true, Severity: "info",
			SessionID: "s2", SequenceNo: 7, Raw: `{"statement":"select","n":2}`, ApplicationName: &app, Statement: &stmt},
		{ID: "e1", OccurredAt: t0, ReceivedAt: t0.Add(time.Second),
			InstanceID: "i1", Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED",
			Principal: "alice", Success: false, Severity: "high", SessionID: "s1", SequenceNo: 3,
			Raw: `{"n":1}`},
	}
}

func zipEntries(t *testing.T, data []byte) map[string][]byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatal(err)
	}
	out := map[string][]byte{}
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatal(err)
		}
		out[f.Name] = b
	}
	return out
}

func rezip(t *testing.T, entries map[string][]byte) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for name, body := range entries {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(body); err != nil {
			t.Fatal(err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func TestEvidencePackageBuildVerifyAndCanonicalLines(t *testing.T) {
	key, dir := evidenceTestKey(t, 8)
	now := time.Date(2026, 3, 2, 12, 0, 0, 0, time.UTC)
	ai, err := archive.EnsureKey(dir, bytes.Repeat([]byte{8}, 32))
	if err != nil || ai.ID != key.ID {
		t.Fatalf("second key: %v", err)
	}
	pkg, m, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: "1.2.3", Now: now, Kind: "range",
		Filters: map[string]string{"from": "2026-03-01T00:00:00Z", "to": "2026-03-02T00:00:00Z", "instance_id": "i1"},
		Events:  evidenceTestEvents(),
	})
	if err != nil {
		t.Fatal(err)
	}
	entries := zipEntries(t, pkg)
	for _, name := range []string{"events.jsonl", "manifest.json", "manifest.sig"} {
		if _, ok := entries[name]; !ok {
			t.Fatalf("zip missing %s; has %v", name, entries)
		}
	}
	if _, ok := entries["incident.json"]; ok {
		t.Fatal("range package has incident.json")
	}
	if m.Format != "sqlaudit-evidence-v1" || m.Kind != "range" || m.GeneratedAt != "2026-03-02T12:00:00Z" ||
		m.EventCount != 2 || m.FirstEventID != "e1" || m.LastEventID != "e2" || m.KeyID != key.ID ||
		m.ControldVersion != "1.2.3" || m.Filters["instance_id"] != "i1" {
		t.Fatalf("manifest = %+v", m)
	}
	sum := sha256.Sum256(entries["events.jsonl"])
	if m.EventsSHA256 != hex.EncodeToString(sum[:]) {
		t.Fatalf("events_sha256 = %s, want %s", m.EventsSHA256, hex.EncodeToString(sum[:]))
	}
	if !ed25519.Verify(key.Public(), entries["manifest.json"], entries["manifest.sig"]) {
		t.Fatal("manifest signature does not verify")
	}
	var gotM archive.EvidenceManifest
	if err := json.Unmarshal(entries["manifest.json"], &gotM); err != nil || !reflect.DeepEqual(gotM, m) {
		t.Fatalf("manifest entry = %+v vs %+v (%v)", gotM, m, err)
	}
	lines := strings.Split(strings.TrimSuffix(string(entries["events.jsonl"]), "\n"), "\n")
	if len(lines) != 2 {
		t.Fatalf("events lines = %d: %q", len(lines), entries["events.jsonl"])
	}
	var first, second map[string]any
	if err := json.Unmarshal([]byte(lines[0]), &first); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(lines[1]), &second); err != nil {
		t.Fatal(err)
	}
	if first["id"] != "e1" || second["id"] != "e2" {
		t.Fatalf("order = %v, %v", first["id"], second["id"])
	}
	if raw, ok := first["raw"].(map[string]any); !ok || raw["n"] != float64(1) {
		t.Fatalf("raw is not a parsed object: %#v", first["raw"])
	}
	if _, ok := second["statement"]; !ok {
		t.Fatalf("second event lacks statement column: %v", second)
	}
	verified, err := archive.VerifyEvidenceBytes(pkg, key.Public())
	if err != nil || verified.EventCount != 2 || verified.EventsSHA256 != m.EventsSHA256 {
		t.Fatalf("verify = %+v, %v", verified, err)
	}
}

func TestEvidenceIncidentIncludesIncidentJSON(t *testing.T) {
	key, _ := evidenceTestKey(t, 8)
	incident := []byte(`{"id":"inc1","event_ids":[]}`)
	pkg, m, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: "v", Now: time.Unix(0, 0).UTC(), Kind: "incident", IncidentID: "inc1",
		IncidentJSON: incident, Events: nil,
	})
	if err != nil {
		t.Fatal(err)
	}
	entries := zipEntries(t, pkg)
	if !bytes.Equal(entries["incident.json"], incident) {
		t.Fatalf("incident.json = %q", entries["incident.json"])
	}
	if m.IncidentID != "inc1" || m.EventCount != 0 || m.FirstEventID != "" || m.LastEventID != "" {
		t.Fatalf("manifest = %+v", m)
	}
	if _, err := archive.VerifyEvidenceBytes(pkg, key.Public()); err != nil {
		t.Fatalf("verify empty incident: %v", err)
	}
}

func TestEvidenceVerifyFailsOnTamperAndWrongKey(t *testing.T) {
	key, _ := evidenceTestKey(t, 8)
	other, _ := evidenceTestKey(t, 9)
	pkg, _, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: "v", Now: time.Unix(0, 0).UTC(), Kind: "range",
		Events: evidenceTestEvents(),
	})
	if err != nil {
		t.Fatal(err)
	}
	base := zipEntries(t, pkg)
	cases := []struct {
		name   string
		mutate func(map[string][]byte)
	}{
		{"events changed", func(e map[string][]byte) { e["events.jsonl"] = append(e["events.jsonl"], []byte(" ")...) }},
		{"manifest changed", func(e map[string][]byte) { e["manifest.json"] = append(e["manifest.json"], []byte(" ")...) }},
		{"sig changed", func(e map[string][]byte) { e["manifest.sig"][0] ^= 0xff }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			entries := map[string][]byte{}
			for k, v := range base {
				entries[k] = append([]byte(nil), v...)
			}
			tc.mutate(entries)
			if _, err := archive.VerifyEvidenceBytes(rezip(t, entries), key.Public()); err == nil {
				t.Fatal("tampered package verified")
			}
		})
	}
	if _, err := archive.VerifyEvidenceBytes(pkg, other.Public()); err == nil {
		t.Fatal("wrong key verified")
	}
}
