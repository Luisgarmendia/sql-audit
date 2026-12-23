package main

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/store"
)

type verifyArchiveEnv struct {
	dir    string
	pubPEM string
	key    *archive.Key
}

func newVerifyArchiveEnv(t *testing.T) verifyArchiveEnv {
	t.Helper()
	key, err := archive.EnsureKey(t.TempDir(), bytes.Repeat([]byte{5}, 32))
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	for i, spec := range []struct {
		day string
		seg int
	}{{"2026-03-02", 0}, {"2026-03-03", 0}, {"2026-03-03", 1}} {
		at := time.Date(2026, 3, 2+i/2, 8, 0, 0, 0, time.UTC)
		if _, err := archive.WriteDay(context.Background(), archive.DayParams{Dest: dir, Day: spec.day, Segment: spec.seg, Key: key, Version: "t", Now: at,
			Stream: func(_ context.Context, emit func(store.Event) error) error {
				for n := 0; n < 2; n++ {
					if err := emit(store.Event{ID: spec.day + string(rune('a'+spec.seg*2+n)), OccurredAt: at, ReceivedAt: at, InstanceID: "i", Engine: "sqlserver",
						Category: "dml", Action: "SELECT", Principal: "p", Success: true, Severity: "info", SessionID: "s", SequenceNo: uint64(n), Raw: "{}"}); err != nil {
						return err
					}
				}
				return nil
			}}); err != nil {
			t.Fatal(err)
		}
	}
	pub := filepath.Join(t.TempDir(), "archive-public.pem")
	if err := os.WriteFile(pub, key.PublicPEM(), 0o600); err != nil {
		t.Fatal(err)
	}
	return verifyArchiveEnv{dir: dir, pubPEM: pub, key: key}
}

func TestVerifyArchiveReportsEveryFileAndSucceeds(t *testing.T) {
	e := newVerifyArchiveEnv(t)
	for _, args := range [][]string{{e.dir, "--public-key", e.pubPEM}, {"--public-key", e.pubPEM, e.dir}} {
		var out bytes.Buffer
		if err := verifyArchiveCommand(args, &out); err != nil {
			t.Fatalf("verify %v = %v\n%s", args, err, out.String())
		}
		got := out.String()
		for _, want := range []string{"OK", "2026-03-02", "2026-03-03", "late-1", "rows=2", "3 archive file sets checked, 3 ok, 0 failed"} {
			if !strings.Contains(got, want) {
				t.Errorf("report missing %q:\n%s", want, got)
			}
		}
		if strings.Contains(got, "FAIL") {
			t.Errorf("unexpected FAIL:\n%s", got)
		}
	}
}

func TestVerifyArchiveFailsOnTamperingWrongKeyAndOrphans(t *testing.T) {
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
	cases := []struct {
		name   string
		mutate func(t *testing.T, e verifyArchiveEnv) string // returns the substring FAIL line must contain
	}{
		{"flipped data byte", func(t *testing.T, e verifyArchiveEnv) string {
			flip(t, filepath.Join(e.dir, "2026", "2026-03-02.jsonl.gz"))
			return "2026-03-02"
		}},
		{"bad signature", func(t *testing.T, e verifyArchiveEnv) string {
			flip(t, filepath.Join(e.dir, "2026", "2026-03-03.late-1.manifest.sig"))
			return "late-1"
		}},
		{"edited manifest", func(t *testing.T, e verifyArchiveEnv) string {
			flip(t, filepath.Join(e.dir, "2026", "2026-03-03.manifest.json"))
			return "2026-03-03.manifest"
		}},
		{"data file missing", func(t *testing.T, e verifyArchiveEnv) string {
			if err := os.Rename(filepath.Join(e.dir, "2026", "2026-03-02.jsonl.gz"), filepath.Join(t.TempDir(), "x")); err != nil {
				t.Fatal(err)
			}
			return "2026-03-02"
		}},
		{"data without manifest", func(t *testing.T, e verifyArchiveEnv) string {
			if err := os.WriteFile(filepath.Join(e.dir, "2026", "2026-03-09.jsonl.gz"), []byte("x"), 0o600); err != nil {
				t.Fatal(err)
			}
			return "2026-03-09"
		}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			e := newVerifyArchiveEnv(t)
			want := tc.mutate(t, e)
			var out bytes.Buffer
			err := verifyArchiveCommand([]string{e.dir, "--public-key", e.pubPEM}, &out)
			if err == nil {
				t.Fatalf("verify = nil error, want failure\n%s", out.String())
			}
			var failLine string
			for _, l := range strings.Split(out.String(), "\n") {
				if strings.HasPrefix(l, "FAIL") {
					failLine = l
				}
			}
			if failLine == "" || !strings.Contains(failLine, want) {
				t.Fatalf("report has no FAIL line for %q:\n%s", want, out.String())
			}
			if !strings.Contains(out.String(), "1 failed") {
				t.Fatalf("summary does not count one failure:\n%s", out.String())
			}
		})
	}
	t.Run("wrong key", func(t *testing.T) {
		e := newVerifyArchiveEnv(t)
		other, _ := archive.EnsureKey(t.TempDir(), bytes.Repeat([]byte{5}, 32))
		pub := filepath.Join(t.TempDir(), "other.pem")
		if err := os.WriteFile(pub, other.PublicPEM(), 0o600); err != nil {
			t.Fatal(err)
		}
		var out bytes.Buffer
		if err := verifyArchiveCommand([]string{e.dir, "--public-key", pub}, &out); err == nil || !strings.Contains(out.String(), "3 failed") {
			t.Fatalf("wrong key = %v\n%s", err, out.String())
		}
	})
}

func TestVerifyArchiveRejectsBadUsage(t *testing.T) {
	e := newVerifyArchiveEnv(t)
	notPEM := filepath.Join(t.TempDir(), "bad.pem")
	if err := os.WriteFile(notPEM, []byte("nope"), 0o600); err != nil {
		t.Fatal(err)
	}
	for name, args := range map[string][]string{
		"no args":         {},
		"no public key":   {e.dir},
		"no dir":          {"--public-key", e.pubPEM},
		"missing dir":     {filepath.Join(t.TempDir(), "nope"), "--public-key", e.pubPEM},
		"missing pem":     {e.dir, "--public-key", filepath.Join(t.TempDir(), "nope.pem")},
		"garbage pem":     {e.dir, "--public-key", notPEM},
		"empty directory": {t.TempDir(), "--public-key", e.pubPEM},
		"extra argument":  {e.dir, "second", "--public-key", e.pubPEM},
	} {
		t.Run(name, func(t *testing.T) {
			var out bytes.Buffer
			if err := verifyArchiveCommand(args, &out); err == nil {
				t.Fatalf("= nil error\n%s", out.String())
			}
		})
	}
}
