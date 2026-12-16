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
