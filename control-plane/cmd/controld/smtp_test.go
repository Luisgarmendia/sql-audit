package main

import (
	"bytes"
	"context"
	"path/filepath"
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

	empty, err := loadSMTPSettings(ctx, st, key, config.Config{})
	if err != nil || empty.Configured() {
		t.Fatalf("empty config = configured %v err %v", empty.Configured(), err)
	}

	flags := config.Config{SMTPHost: "flags.example", SMTPPort: 2525, SMTPUser: "u", SMTPPassword: "pw", SMTPFrom: "f@x.com", SMTPTLS: "none"}
	live, err := loadSMTPSettings(ctx, st, key, flags)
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
	live, err = loadSMTPSettings(ctx, st, key, config.Config{SMTPHost: "other.example", SMTPPort: 25, SMTPTLS: "starttls"})
	if err != nil {
		t.Fatal(err)
	}
	if got := live.Get(); got.Host != "flags.example" {
		t.Fatalf("db did not win: %+v", got)
	}
}
