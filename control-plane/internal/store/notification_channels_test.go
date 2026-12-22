package store

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

var channelKey = bytes.Repeat([]byte{7}, 32)

const slackURL = "https://hooks.slack.com/services/T000/B000/SECRETTOKEN"

func openChannelStore(t *testing.T) (*Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "c.db")
	s, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s, path
}

func TestNotificationChannelsMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("fresh database has the table", func(t *testing.T) {
		s, _ := openChannelStore(t)
		if got, err := s.ListNotificationChannels(ctx); err != nil || len(got) != 0 {
			t.Fatalf("fresh list = %+v, %v", got, err)
		}
	})
	t.Run("database at 0018 gains the table and keeps its data", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "legacy.db")
		db, err := sql.Open("sqlite", path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := db.ExecContext(ctx, `CREATE TABLE schema_migrations (
			version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`); err != nil {
			t.Fatal(err)
		}
		ms, err := loadMigrations()
		if err != nil {
			t.Fatal(err)
		}
		for _, m := range ms {
			if m.version > 18 {
				break
			}
			if err := applyMigration(ctx, db, m); err != nil {
				t.Fatal(err)
			}
		}
		ts := "2026-01-02T03:04:05.000000000Z"
		if _, err := db.ExecContext(ctx, `INSERT INTO instances (id, name, engine, host, port, created_at)
			VALUES ('i1', 'i1', 'sqlserver', '', 0, ?)`, ts); err != nil {
			t.Fatal(err)
		}
		if err := db.Close(); err != nil {
			t.Fatal(err)
		}
		s, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = s.Close() }()
		if got, err := s.ListNotificationChannels(ctx); err != nil || len(got) != 0 {
			t.Fatalf("legacy list = %+v, %v", got, err)
		}
		if _, err := s.GetInstance(ctx, "i1"); err != nil {
			t.Fatalf("legacy instance lost: %v", err)
		}
	})
}

func TestNotificationChannelCreateSealsURL(t *testing.T) {
	ctx := context.Background()
	s, path := openChannelStore(t)
	now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	got, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "Ops Slack", Type: ChannelSlack, URL: slackURL}, now)
	if err != nil {
		t.Fatal(err)
	}
	if got.ID == "" || !got.Enabled || !got.URLSet || got.URLHost != "hooks.slack.com" || got.URL != "" ||
		!got.CreatedAt.Equal(now) || !got.UpdatedAt.Equal(now) {
		t.Fatalf("created = %+v", got)
	}
	// Reads never return the URL; the dedicated open function does.
	read, err := s.GetNotificationChannel(ctx, got.ID)
	if err != nil || read.URL != "" || !read.URLSet || read.URLHost != "hooks.slack.com" {
		t.Fatalf("get = %+v, %v", read, err)
	}
	listed, _ := s.ListNotificationChannels(ctx)
	if len(listed) != 1 || listed[0].URL != "" {
		t.Fatalf("list = %+v", listed)
	}
	opened, err := s.OpenNotificationChannel(ctx, channelKey, got.ID)
	if err != nil || opened.URL != slackURL {
		t.Fatalf("open = %+v, %v", opened, err)
	}
	if _, err := s.OpenNotificationChannel(ctx, bytes.Repeat([]byte{9}, 32), got.ID); !errors.Is(err, ErrOpenSecret) {
		t.Fatalf("open with wrong key err = %v, want ErrOpenSecret", err)
	}
	// No plain text of the token anywhere in the stored row or the file.
	db, err := sql.Open("sqlite", path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = db.Close() }()
	var cfg string
	var enc []byte
	if err := db.QueryRowContext(ctx, `SELECT config, url_enc FROM notification_channels WHERE id = ?`, got.ID).Scan(&cfg, &enc); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(cfg, "SECRETTOKEN") || strings.Contains(cfg, "services") || bytes.Contains(enc, []byte("SECRETTOKEN")) || len(enc) == 0 {
		t.Fatalf("url not sealed: config=%q enc=%q", cfg, enc)
	}
	// The ciphertext is bound to the channel id.
	if _, err := OpenSecret(channelKey, enc, notificationChannelURLAAD+"other"); !errors.Is(err, ErrOpenSecret) {
		t.Fatalf("aad not enforced: %v", err)
	}
	if pt, err := OpenSecret(channelKey, enc, notificationChannelURLAAD+got.ID); err != nil || string(pt) != slackURL {
		t.Fatalf("aad = %q: %q %v", notificationChannelURLAAD+got.ID, pt, err)
	}
}

func TestNotificationChannelEmailAndValidation(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	now := time.Now().UTC()
	mail, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "DBAs", Type: ChannelEmail, Recipients: []string{"a@x.com", "b@x.com"}}, now)
	if err != nil || mail.URLSet || len(mail.Recipients) != 2 || mail.Recipients[1] != "b@x.com" {
		t.Fatalf("email channel = %+v, %v", mail, err)
	}
	for _, tt := range []struct {
		name string
		ch   NotificationChannel
	}{
		{"empty name", NotificationChannel{Name: "  ", Type: ChannelSlack, URL: slackURL}},
		{"long name", NotificationChannel{Name: strings.Repeat("n", 101), Type: ChannelSlack, URL: slackURL}},
		{"bad type", NotificationChannel{Name: "x", Type: "sms", URL: slackURL}},
		{"email without recipients", NotificationChannel{Name: "x", Type: ChannelEmail}},
		{"email with url", NotificationChannel{Name: "x", Type: ChannelEmail, Recipients: []string{"a@x.com"}, URL: slackURL}},
		{"slack without url", NotificationChannel{Name: "x", Type: ChannelSlack}},
		{"slack with recipients", NotificationChannel{Name: "x", Type: ChannelSlack, URL: slackURL, Recipients: []string{"a@x.com"}}},
		{"url without host", NotificationChannel{Name: "x", Type: ChannelWebhook, URL: "https://"}},
	} {
		t.Run(tt.name, func(t *testing.T) {
			if _, err := s.CreateNotificationChannel(ctx, channelKey, tt.ch, now); !errors.Is(err, ErrInvalidChannel) {
				t.Fatalf("err = %v, want ErrInvalidChannel", err)
			}
		})
	}
	if _, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "DBAs", Type: ChannelSlack, URL: slackURL}, now); !errors.Is(err, ErrChannelNameTaken) {
		t.Fatalf("duplicate name err = %v, want ErrChannelNameTaken", err)
	}
	if got, _ := s.ListNotificationChannels(ctx); len(got) != 1 {
		t.Fatalf("rejected creates changed data: %+v", got)
	}
}

func TestNotificationChannelUpdateEnableDelete(t *testing.T) {
	ctx := context.Background()
	s, _ := openChannelStore(t)
	t0 := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Hour)
	ch, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "Ops", Type: ChannelSlack, URL: slackURL}, t0)
	if err != nil {
		t.Fatal(err)
	}
	other, err := s.CreateNotificationChannel(ctx, channelKey, NotificationChannel{Name: "Other", Type: ChannelEmail, Recipients: []string{"a@x.com"}}, t0)
	if err != nil {
		t.Fatal(err)
	}

	// Update without a URL keeps the sealed one.
	up, err := s.UpdateNotificationChannel(ctx, channelKey, ch.ID, NotificationChannel{Name: "Ops renamed", Type: ChannelSlack}, t1)
	if err != nil || up.Name != "Ops renamed" || !up.URLSet || up.URLHost != "hooks.slack.com" || !up.UpdatedAt.Equal(t1) || !up.CreatedAt.Equal(t0) {
		t.Fatalf("update = %+v, %v", up, err)
	}
	if o, err := s.OpenNotificationChannel(ctx, channelKey, ch.ID); err != nil || o.URL != slackURL {
		t.Fatalf("url after update = %q, %v", o.URL, err)
	}
	// Update with a new URL replaces it and the host.
	const newURL = "https://hooks.example.org/other/TOKEN2"
	if _, err := s.UpdateNotificationChannel(ctx, channelKey, ch.ID, NotificationChannel{Name: "Ops renamed", Type: ChannelSlack, URL: newURL}, t1); err != nil {
		t.Fatal(err)
	}
	if o, _ := s.OpenNotificationChannel(ctx, channelKey, ch.ID); o.URL != newURL || o.URLHost != "hooks.example.org" {
		t.Fatalf("replaced url = %+v", o)
	}

	// Rejected updates leave the row unchanged.
	before, _ := s.OpenNotificationChannel(ctx, channelKey, ch.ID)
	for name, in := range map[string]NotificationChannel{
		"duplicate name":        {Name: "Other", Type: ChannelSlack},
		"type change, no url":   {Name: "Ops renamed", Type: ChannelTeams},
		"to email, no address":  {Name: "Ops renamed", Type: ChannelEmail},
		"empty name":            {Name: "", Type: ChannelSlack},
		"url without host":      {Name: "Ops renamed", Type: ChannelSlack, URL: "https://"},
		"recipients on webhook": {Name: "Ops renamed", Type: ChannelSlack, Recipients: []string{"a@x.com"}},
	} {
		_, err := s.UpdateNotificationChannel(ctx, channelKey, ch.ID, in, t1.Add(time.Hour))
		if name == "duplicate name" && !errors.Is(err, ErrChannelNameTaken) || name != "duplicate name" && !errors.Is(err, ErrInvalidChannel) {
			t.Fatalf("%s: err = %v", name, err)
		}
		after, _ := s.OpenNotificationChannel(ctx, channelKey, ch.ID)
		if after.Name != before.Name || after.URL != before.URL || after.Type != before.Type || !after.UpdatedAt.Equal(before.UpdatedAt) {
			t.Fatalf("%s changed the channel: %+v", name, after)
		}
	}
	if _, err := s.UpdateNotificationChannel(ctx, channelKey, "missing", NotificationChannel{Name: "n", Type: ChannelSlack, URL: slackURL}, t1); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("update missing err = %v", err)
	}

	// Type change to email drops the sealed URL.
	toMail, err := s.UpdateNotificationChannel(ctx, channelKey, ch.ID, NotificationChannel{Name: "Ops renamed", Type: ChannelEmail, Recipients: []string{"z@x.com"}}, t1)
	if err != nil || toMail.URLSet || toMail.URLHost != "" || len(toMail.Recipients) != 1 {
		t.Fatalf("to email = %+v, %v", toMail, err)
	}

	// Enabled flag.
	off, err := s.SetNotificationChannelEnabled(ctx, other.ID, false, t1)
	if err != nil || off.Enabled || !off.UpdatedAt.Equal(t1) {
		t.Fatalf("disable = %+v, %v", off, err)
	}
	if g, _ := s.GetNotificationChannel(ctx, other.ID); g.Enabled {
		t.Fatalf("enabled not persisted: %+v", g)
	}
	if _, err := s.SetNotificationChannelEnabled(ctx, "missing", true, t1); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("enable missing err = %v", err)
	}

	// Delete.
	if err := s.DeleteNotificationChannel(ctx, other.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := s.GetNotificationChannel(ctx, other.ID); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("get deleted err = %v", err)
	}
	if err := s.DeleteNotificationChannel(ctx, other.ID); !errors.Is(err, ErrChannelNotFound) {
		t.Fatalf("delete missing err = %v", err)
	}
	if got, _ := s.ListNotificationChannels(ctx); len(got) != 1 || got[0].ID != ch.ID {
		t.Fatalf("list after delete = %+v", got)
	}
}
