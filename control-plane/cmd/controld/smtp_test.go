package main

import (
	"bytes"
	"context"
	"io"
	"log/slog"
	"path/filepath"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/config"
	"github.com/sqlaudit/control-plane/internal/store"
)

func TestLoadSMTPSettingsSeedAndPrecedence(t *testing.T) {
	ctx := context.Background()
	key := bytes.Repeat([]byte{5}, 32)
	st, err := store.Open(filepath.Join(t.TempDir(), "c.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()

	empty, err := loadSMTPSettings(ctx, st, key, discardLog(), config.Config{})
	if err != nil || empty.Configured() {
		t.Fatalf("empty config = configured %v err %v", empty.Configured(), err)
	}

	flags := config.Config{SMTPHost: "flags.example", SMTPPort: 2525, SMTPUser: "u", SMTPPassword: "pw", SMTPFrom: "f@x.com", SMTPTLS: "none"}
	live, err := loadSMTPSettings(ctx, st, key, discardLog(), flags)
	if err != nil {
		t.Fatal(err)
	}
	if got := live.Get(); got.Host != "flags.example" || got.Port != 2525 || got.Password != "pw" || got.TLS != "none" {
		t.Fatalf("seeded = %+v", got)
	}
	if _, ok, _ := st.LoadSMTP(ctx, key); !ok {
		t.Fatal("seed was not persisted")
	}

	// The database now wins over different flags/env.
	live, err = loadSMTPSettings(ctx, st, key, discardLog(), config.Config{SMTPHost: "other.example", SMTPPort: 25, SMTPTLS: "starttls"})
	if err != nil {
		t.Fatal(err)
	}
	if got := live.Get(); got.Host != "flags.example" {
		t.Fatalf("db did not win: %+v", got)
	}
}

func discardLog() *slog.Logger { return slog.New(slog.NewTextHandler(io.Discard, nil)) }

func TestLoadSMTPSettingsClearedStaysClearedAfterRestart(t *testing.T) {
	ctx := context.Background()
	key := bytes.Repeat([]byte{5}, 32)
	st, err := store.Open(filepath.Join(t.TempDir(), "c.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	flags := config.Config{SMTPHost: "flags.example", SMTPPort: 25, SMTPTLS: "none"}
	live, err := loadSMTPSettings(ctx, st, key, discardLog(), flags)
	if err != nil || live.Get().Host != "flags.example" {
		t.Fatalf("first start = %+v err %v", live.Get(), err)
	}
	if err := st.ClearSMTP(ctx); err != nil {
		t.Fatal(err)
	}
	live, err = loadSMTPSettings(ctx, st, key, discardLog(), flags)
	if err != nil || live.Configured() {
		t.Fatalf("restart after clear = %+v err %v", live.Get(), err)
	}
}

func TestLoadSMTPSettingsCorruptRowDisablesSMTP(t *testing.T) {
	ctx := context.Background()
	key := bytes.Repeat([]byte{5}, 32)
	st, err := store.Open(filepath.Join(t.TempDir(), "c.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	if err := st.SaveSMTP(ctx, key, store.SMTPSettings{Host: "h.example", Port: 25, Password: "pw-SECRETVAL", TLS: "none"}); err != nil {
		t.Fatal(err)
	}
	// A different master key makes the stored password undecryptable.
	var buf bytes.Buffer
	lg := slog.New(slog.NewTextHandler(&buf, nil))
	live, err := loadSMTPSettings(ctx, st, bytes.Repeat([]byte{6}, 32), lg, config.Config{})
	if err != nil {
		t.Fatalf("corrupt row aborted startup: %v", err)
	}
	if live.Configured() {
		t.Fatal("smtp stayed enabled with a corrupt row")
	}
	out := buf.String()
	if !strings.Contains(out, "level=ERROR") || !strings.Contains(out, "smtp.password_enc") || strings.Contains(out, "SECRETVAL") {
		t.Fatalf("log = %s", out)
	}
	// Rows are left untouched: the right key still loads them.
	if got, ok, err := st.LoadSMTP(ctx, key); err != nil || !ok || got.Password != "pw-SECRETVAL" {
		t.Fatalf("rows changed: %+v ok %v err %v", got, ok, err)
	}
}

func TestLoadSMTPSettingsMarksLoadFailure(t *testing.T) {
	ctx := context.Background()
	key := bytes.Repeat([]byte{5}, 32)
	st, err := store.Open(filepath.Join(t.TempDir(), "c.db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	ok, err := loadSMTPSettings(ctx, st, key, discardLog(), config.Config{})
	if err != nil || ok.LoadFailed() {
		t.Fatalf("empty store: load failed %v err %v", ok.LoadFailed(), err)
	}
	if err := st.SaveSMTP(ctx, key, store.SMTPSettings{Host: "h.example", Port: 25, Password: "pw", TLS: "none"}); err != nil {
		t.Fatal(err)
	}
	live, err := loadSMTPSettings(ctx, st, bytes.Repeat([]byte{6}, 32), discardLog(), config.Config{})
	if err != nil || !live.LoadFailed() {
		t.Fatalf("corrupt row: load failed %v err %v", live.LoadFailed(), err)
	}
}
