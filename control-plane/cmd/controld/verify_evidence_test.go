package main

import (
	"archive/zip"
	"bytes"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

func evidenceCLIFixture(t *testing.T) (zipPath, pubPath string, key *archive.Key) {
	t.Helper()
	key, err := archive.EnsureKey(t.TempDir(), bytes.Repeat([]byte{6}, 32))
	if err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 3, 2, 12, 0, 0, 0, time.UTC)
	pkg, _, err := archive.BuildEvidence(archive.EvidenceParams{
		Key: key, Version: "test", Now: at, Kind: "range",
		Events: []store.Event{
			{ID: "e1", OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "login",
				Action: "LOGIN_FAILED", Principal: "alice", Success: false, Severity: "high", SessionID: "s", SequenceNo: 1, Raw: `{"n":1}`},
			{ID: "e2", OccurredAt: at.Add(time.Second), ReceivedAt: at.Add(time.Second), InstanceID: "i1", Engine: "sql_server", Category: "ddl",
				Action: "CREATE_TABLE", Principal: "bob", Success: true, Severity: "info", SessionID: "s", SequenceNo: 2, Raw: `{"n":2}`},
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	zipPath = filepath.Join(dir, "evidence.zip")
	if err := os.WriteFile(zipPath, pkg, 0o600); err != nil {
		t.Fatal(err)
	}
	pubPath = filepath.Join(dir, "public.pem")
	if err := os.WriteFile(pubPath, key.PublicPEM(), 0o600); err != nil {
		t.Fatal(err)
	}
	return zipPath, pubPath, key
}

func rewriteZipEntry(t *testing.T, zipPath, entry string, change func([]byte) []byte) {
	t.Helper()
	data, err := os.ReadFile(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatal(err)
	}
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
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
		if f.Name == entry {
			b = change(b)
		}
		w, err := zw.Create(f.Name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(b); err != nil {
			t.Fatal(err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(zipPath, buf.Bytes(), 0o600); err != nil {
		t.Fatal(err)
	}
}

func TestVerifyEvidenceCommandSucceeds(t *testing.T) {
	zipPath, pubPath, _ := evidenceCLIFixture(t)
	for _, args := range [][]string{{zipPath, "--public-key", pubPath}, {"--public-key", pubPath, zipPath}} {
		var out bytes.Buffer
		if err := verifyEvidenceCommand(args, &out); err != nil {
			t.Fatalf("verify %v: %v\n%s", args, err, out.String())
		}
		got := out.String()
		if !strings.Contains(got, "evidence ok: 2 events") || !strings.Contains(got, "e1") || !strings.Contains(got, "e2") {
			t.Fatalf("output = %q", got)
		}
	}
}

func TestVerifyEvidenceCommandFailsOnTamperingWrongKeyAndUsage(t *testing.T) {
	for _, entry := range []string{"events.jsonl", "manifest.json", "manifest.sig"} {
		t.Run(entry, func(t *testing.T) {
			zipPath, pubPath, _ := evidenceCLIFixture(t)
			rewriteZipEntry(t, zipPath, entry, func(b []byte) []byte {
				if len(b) == 0 {
					return []byte{1}
				}
				b[len(b)/2] ^= 0xff
				return b
			})
			var out bytes.Buffer
			if err := verifyEvidenceCommand([]string{zipPath, "--public-key", pubPath}, &out); err == nil {
				t.Fatalf("tampered %s verified: %s", entry, out.String())
			}
			if strings.TrimSpace(out.String()) == "" {
				t.Fatal("failure produced no diagnostic output")
			}
		})
	}
	t.Run("wrong key", func(t *testing.T) {
		zipPath, _, _ := evidenceCLIFixture(t)
		other, err := archive.EnsureKey(t.TempDir(), bytes.Repeat([]byte{7}, 32))
		if err != nil {
			t.Fatal(err)
		}
		pub := filepath.Join(t.TempDir(), "other.pem")
		if err := os.WriteFile(pub, other.PublicPEM(), 0o600); err != nil {
			t.Fatal(err)
		}
		var out bytes.Buffer
		if err := verifyEvidenceCommand([]string{zipPath, "--public-key", pub}, &out); err == nil {
			t.Fatalf("wrong key verified: %s", out.String())
		}
	})
	zipPath, pubPath, _ := evidenceCLIFixture(t)
	badPEM := filepath.Join(t.TempDir(), "bad.pem")
	if err := os.WriteFile(badPEM, []byte("nope"), 0o600); err != nil {
		t.Fatal(err)
	}
	for name, args := range map[string][]string{
		"no args":     {},
		"no key":      {zipPath},
		"no package":  {"--public-key", pubPath},
		"missing zip": {filepath.Join(t.TempDir(), "none.zip"), "--public-key", pubPath},
		"missing pem": {zipPath, "--public-key", filepath.Join(t.TempDir(), "none.pem")},
		"garbage pem": {zipPath, "--public-key", badPEM},
		"extra":       {zipPath, "extra", "--public-key", pubPath},
	} {
		t.Run(name, func(t *testing.T) {
			var out bytes.Buffer
			if err := verifyEvidenceCommand(args, &out); err == nil {
				t.Fatalf("usage %v accepted", args)
			}
		})
	}
}
