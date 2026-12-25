package archive_test

import (
	"archive/zip"
	"bytes"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
)

func rezipWithDuplicate(t *testing.T, base map[string][]byte, dup string) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for name, body := range base {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(body); err != nil {
			t.Fatal(err)
		}
		if name == dup {
			w2, err := zw.Create(name)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := w2.Write(body); err != nil {
				t.Fatal(err)
			}
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func TestEvidenceVerifyRejectsExtraIncidentAndDuplicateEntries(t *testing.T) {
	key, _ := evidenceTestKey(t, 8)
	pkg, _, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: "v", Now: time.Unix(0, 0).UTC(), Kind: "range", Events: evidenceTestEvents(),
	})
	if err != nil {
		t.Fatal(err)
	}
	base := zipEntries(t, pkg)
	clone := func() map[string][]byte {
		out := map[string][]byte{}
		for k, v := range base {
			out[k] = append([]byte(nil), v...)
		}
		return out
	}
	t.Run("extra.txt", func(t *testing.T) {
		entries := clone()
		entries["extra.txt"] = []byte("unsigned extra")
		_, err := archive.VerifyEvidenceBytes(rezip(t, entries), key.Public())
		if err == nil || !strings.Contains(err.Error(), "unexpected entry") {
			t.Fatalf("extra.txt verify err = %v", err)
		}
	})
	t.Run("incident.json in range package", func(t *testing.T) {
		entries := clone()
		entries["incident.json"] = []byte("{}")
		_, err := archive.VerifyEvidenceBytes(rezip(t, entries), key.Public())
		if err == nil || !strings.Contains(err.Error(), "incident.json") {
			t.Fatalf("range incident.json verify err = %v", err)
		}
	})
	t.Run("duplicate entry", func(t *testing.T) {
		_, err := archive.VerifyEvidenceBytes(rezipWithDuplicate(t, base, "events.jsonl"), key.Public())
		if err == nil || !strings.Contains(err.Error(), "duplicate") {
			t.Fatalf("duplicate verify err = %v", err)
		}
	})
}
