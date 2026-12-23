package store

import (
	"bytes"
	"context"
	"errors"
	"strings"
	"testing"
)

var testKey = bytes.Repeat([]byte{3}, 32)

func TestSMTPSettingsRoundTripEncrypted(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if _, ok, err := s.LoadSMTP(ctx, testKey); err != nil || ok {
		t.Fatalf("empty load = ok %v err %v", ok, err)
	}
	want := SMTPSettings{Host: "smtp.x.com", Port: 465, User: "u", Password: "hunter2-secret", From: "a@x.com", TLS: "tls"}
	if err := s.SaveSMTP(ctx, testKey, want); err != nil {
		t.Fatal(err)
	}
	got, ok, err := s.LoadSMTP(ctx, testKey)
	if err != nil || !ok || got != want {
		t.Fatalf("load = %+v ok %v err %v", got, ok, err)
	}
	rows, err := s.db.Query(`SELECT key, value FROM settings WHERE key LIKE 'smtp.%'`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	n := 0
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			t.Fatal(err)
		}
		n++
		if strings.Contains(v, "hunter2-secret") {
			t.Fatalf("%s stores plaintext password", k)
		}
	}
	if n != 6 {
		t.Fatalf("smtp rows = %d, want 6", n)
	}
	other := bytes.Repeat([]byte{4}, 32)
	if _, _, err := s.LoadSMTP(ctx, other); !errors.Is(err, ErrOpenSecret) {
		t.Fatalf("wrong key err = %v", err)
	}
	if err := s.ClearSMTP(ctx); err != nil {
		t.Fatal(err)
	}
	if _, ok, _ := s.LoadSMTP(ctx, testKey); ok {
		t.Fatal("settings remain after clear")
	}
}

func TestSeedSMTPOnlyWhenEmpty(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	first := SMTPSettings{Host: "a.example", Port: 587, TLS: "starttls", Password: "p1"}
	if seeded, err := s.SeedSMTP(ctx, testKey, first); err != nil || !seeded {
		t.Fatalf("first seed = %v, %v", seeded, err)
	}
	if seeded, err := s.SeedSMTP(ctx, testKey, SMTPSettings{Host: "b.example", Port: 25, TLS: "none"}); err != nil || seeded {
		t.Fatalf("second seed = %v, %v", seeded, err)
	}
	got, _, _ := s.LoadSMTP(ctx, testKey)
	if got != first {
		t.Fatalf("after second seed = %+v, want %+v", got, first)
	}
}

func TestSeedSMTPMarkerSurvivesClear(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	cfg := SMTPSettings{Host: "a.example", Port: 587, TLS: "starttls"}
	if seeded, err := s.SeedSMTP(ctx, testKey, cfg); err != nil || !seeded {
		t.Fatalf("first seed = %v, %v", seeded, err)
	}
	if err := s.ClearSMTP(ctx); err != nil {
		t.Fatal(err)
	}
	if seeded, err := s.SeedSMTP(ctx, testKey, cfg); err != nil || seeded {
		t.Fatalf("seed after clear = %v, %v", seeded, err)
	}
	if _, ok, _ := s.LoadSMTP(ctx, testKey); ok {
		t.Fatal("cleared settings were re-seeded")
	}
}

func TestSaveSMTPSetsSeedMarker(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if err := s.SaveSMTP(ctx, testKey, SMTPSettings{Host: "u.example", Port: 25, TLS: "none"}); err != nil {
		t.Fatal(err)
	}
	if err := s.ClearSMTP(ctx); err != nil {
		t.Fatal(err)
	}
	if seeded, err := s.SeedSMTP(ctx, testKey, SMTPSettings{Host: "c.example", Port: 25, TLS: "none"}); err != nil || seeded {
		t.Fatalf("seed after ui save+clear = %v, %v", seeded, err)
	}
}

func TestSeedSMTPWithExistingRowsSetsMarker(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	if _, err := s.db.Exec(`INSERT INTO settings (key, value) VALUES ('smtp.host', 'legacy.example')`); err != nil {
		t.Fatal(err)
	}
	if seeded, err := s.SeedSMTP(ctx, testKey, SMTPSettings{Host: "c.example", Port: 25, TLS: "none"}); err != nil || seeded {
		t.Fatalf("seed over rows = %v, %v", seeded, err)
	}
	if err := s.ClearSMTP(ctx); err != nil {
		t.Fatal(err)
	}
	if seeded, _ := s.SeedSMTP(ctx, testKey, SMTPSettings{Host: "c.example", Port: 25, TLS: "none"}); seeded {
		t.Fatal("seeded after clear")
	}
}

func TestLoadSMTPCorruptErrorsNameRowNotValue(t *testing.T) {
	ctx := context.Background()
	for _, tt := range []struct{ name, row, value string }{
		{"port", "smtp.port", "not-a-port-SECRETVAL"},
		{"password base64", "smtp.password_enc", "!!!SECRETVAL!!!"},
		{"password blob", "smtp.password_enc", "c2VjcmV0dmFs"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			s, _ := openStorageTemp(t)
			if err := s.SaveSMTP(ctx, testKey, SMTPSettings{Host: "h.example", Port: 25, TLS: "none"}); err != nil {
				t.Fatal(err)
			}
			if _, err := s.db.Exec(`UPDATE settings SET value = ? WHERE key = ?`, tt.value, tt.row); err != nil {
				t.Fatal(err)
			}
			_, _, err := s.LoadSMTP(ctx, testKey)
			if err == nil || !strings.Contains(err.Error(), tt.row) || strings.Contains(err.Error(), "SECRETVAL") {
				t.Fatalf("err = %v", err)
			}
		})
	}
}

func TestHealthNotifySettings(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	got, err := s.LoadHealthNotify(ctx)
	if err != nil || got != (HealthNotify{Channel: "none"}) {
		t.Fatalf("default = %+v, %v", got, err)
	}
	want := HealthNotify{Channel: "webhook", Target: "https://hooks.example.com/x"}
	if err := s.SaveHealthNotify(ctx, want); err != nil {
		t.Fatal(err)
	}
	if got, err := s.LoadHealthNotify(ctx); err != nil || got != want {
		t.Fatalf("load = %+v, %v", got, err)
	}
	if err := s.SaveHealthNotify(ctx, HealthNotify{Channel: "none"}); err != nil {
		t.Fatal(err)
	}
	if got, err := s.LoadHealthNotify(ctx); err != nil || got != (HealthNotify{Channel: "none"}) {
		t.Fatalf("cleared = %+v, %v", got, err)
	}
}
