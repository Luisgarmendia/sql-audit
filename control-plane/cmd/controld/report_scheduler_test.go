package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

var schedulerTestKey = bytes.Repeat([]byte{3}, 32)

// loopbackDeliverer lets scheduler tests reach their local httptest webhook
// through the exported Client field without weakening the production guard.
func loopbackDeliverer() *rules.Deliverer {
	d := rules.NewDeliverer(nil)
	d.Client = &http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: (&net.Dialer{}).DialContext}}
	return d
}

func openSchedulerStore(t *testing.T) (*store.Store, string) {
	t.Helper()
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "audit.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st, dir
}

func newTestScheduler(st *store.Store, dataDir string, router *rules.Router, now *time.Time) *reportScheduler {
	return &reportScheduler{
		Store: st, DataDir: dataDir, Router: router,
		Log: slog.New(slog.NewTextHandler(io.Discard, nil)),
		Now: func() time.Time { return *now },
	}
}

func TestReportScheduleDueTimezoneAndDedup(t *testing.T) {
	loc, err := time.LoadLocation("America/Tegucigalpa")
	if err != nil {
		t.Fatal(err)
	}
	daily := store.ReportSchedule{Enabled: true, Cadence: "daily", TimeOfDay: "09:00"}
	cases := []struct {
		name string
		at   time.Time
		last *time.Time
		want bool
	}{
		{"before local 09:00", time.Date(2026, 3, 2, 14, 59, 0, 0, time.UTC), nil, false},
		{"at local 09:00", time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC), nil, true},
		{"after local 09:00", time.Date(2026, 3, 2, 16, 0, 0, 0, time.UTC), nil, true},
	}
	ran := time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC)
	cases = append(cases, struct {
		name string
		at   time.Time
		last *time.Time
		want bool
	}{"already ran this period", time.Date(2026, 3, 2, 15, 1, 0, 0, time.UTC), &ran, false})
	ranYesterday := time.Date(2026, 3, 1, 15, 0, 0, 0, time.UTC)
	cases = append(cases, struct {
		name string
		at   time.Time
		last *time.Time
		want bool
	}{"next day due", time.Date(2026, 3, 3, 15, 0, 0, 0, time.UTC), &ranYesterday, true})
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			s := daily
			s.LastRunAt = tc.last
			if got := reportScheduleDue(s, tc.at, loc); got != tc.want {
				t.Fatalf("due = %v, want %v", got, tc.want)
			}
		})
	}
	monday := 1
	weekly := store.ReportSchedule{Enabled: true, Cadence: "weekly", Weekday: &monday, TimeOfDay: "09:00"}
	if !reportScheduleDue(weekly, time.Date(2026, 3, 2, 15, 0, 0, 0, time.UTC), loc) {
		t.Fatal("weekly Monday 09:00 local should be due")
	}
	if reportScheduleDue(weekly, time.Date(2026, 3, 3, 15, 0, 0, 0, time.UTC), loc) {
		t.Fatal("weekly Monday schedule ran on Tuesday")
	}
	disabled := daily
	disabled.Enabled = false
	if reportScheduleDue(disabled, time.Date(2026, 3, 2, 16, 0, 0, 0, time.UTC), loc) {
		t.Fatal("disabled schedule was due")
	}
}

func TestReportSchedulerTimezoneGenerationRetentionAndNotification(t *testing.T) {
	t.Setenv("SQLAUDIT_LANG", "")
	ctx := context.Background()
	st, dir := openSchedulerStore(t)
	dataDir := filepath.Join(dir, "data")
	seedSchedulerInstance(t, st, "i1")
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	var hits atomic.Int32
	var mu = make(chan struct{}, 1)
	mu <- struct{}{}
	var gotPayload map[string]any
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		<-mu
		defer func() { mu <- struct{}{} }()
		hits.Add(1)
		_ = json.NewDecoder(r.Body).Decode(&gotPayload)
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	ch, err := st.CreateNotificationChannel(ctx, schedulerTestKey, store.NotificationChannel{
		Name: "Ops webhook", Type: store.ChannelWebhook, URL: srv.URL,
	}, now)
	if err != nil {
		t.Fatal(err)
	}
	e := func(id string, at time.Time) {
		if err := st.Insert(ctx, store.Event{
			ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "alice", Success: false, Severity: "high", SessionID: "s",
			SequenceNo: 1, Raw: `{"n":1}`,
		}); err != nil {
			t.Fatal(err)
		}
	}
	e("ev1", now.Add(-time.Hour))
	router := &rules.Router{Store: st, Deliverer: loopbackDeliverer(), MasterKey: schedulerTestKey,
		Logger: slog.New(slog.NewTextHandler(io.Discard, nil)), Now: func() time.Time { return now }}
	sched, err := st.CreateReportSchedule(ctx, store.ReportSchedule{
		Name: "Daily ops", Kind: "instance", InstanceID: "i1", Range: "24h", Cadence: "daily",
		TimeOfDay: "09:00", Format: "csv", ChannelIDs: []string{ch.ID}, Enabled: true, CreatedBy: "admin",
	}, now.Add(-time.Hour))
	if err != nil {
		t.Fatal(err)
	}
	clock := now
	sch := newTestScheduler(st, dataDir, router, &clock)
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatalf("run once: %v", err)
	}
	got, err := st.GetReportSchedule(ctx, sched.ID)
	if err != nil {
		t.Fatal(err)
	}
	if got.LastRunAt == nil || !got.LastRunAt.Equal(now) || got.LastStatus != "ok" || got.LastFile == "" {
		t.Fatalf("after run = %+v", got)
	}
	if !strings.HasPrefix(got.LastFile, filepath.Join(dataDir, "report-runs", sched.ID)+string(filepath.Separator)) ||
		!strings.HasSuffix(got.LastFile, ".csv") {
		t.Fatalf("last_file = %q", got.LastFile)
	}
	body, err := os.ReadFile(got.LastFile)
	if err != nil || !strings.Contains(string(body), "# Informe") {
		t.Fatalf("generated report = %q (%v)", body, err)
	}
	if hits.Load() != 1 {
		t.Fatalf("webhook hits = %d, want 1", hits.Load())
	}
	<-mu
	subject, _ := gotPayload["subject"].(string)
	lines, _ := gotPayload["lines"].([]any)
	var joined []string
	for _, v := range lines {
		joined = append(joined, v.(string))
	}
	text := strings.Join(joined, "\n")
	mu <- struct{}{}
	if subject != "Informe programado: Daily ops" {
		t.Fatalf("subject = %q", subject)
	}
	for _, want := range []string{"Daily ops", "instance", "24h", "descargue desde Informes programados", filepath.Base(got.LastFile)} {
		if !strings.Contains(text, want) {
			t.Errorf("notification lines missing %q:\n%s", want, text)
		}
	}
	deliveries, total, err := st.ListNotificationDeliveries(ctx, store.DeliveryFilter{Source: store.DeliverySourceReport})
	if err != nil || total != 1 || deliveries[0].SourceID != sched.ID || deliveries[0].Status != store.DeliverySent {
		t.Fatalf("deliveries = %+v total %d err %v", deliveries, total, err)
	}
	// Same period: no second run.
	clock = now.Add(time.Minute)
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatal(err)
	}
	after, _ := st.GetReportSchedule(ctx, sched.ID)
	if !after.LastRunAt.Equal(now) || hits.Load() != 1 {
		t.Fatalf("ran twice in period: %+v hits %d", after, hits.Load())
	}
	// Five more days: newest 5 files kept.
	for day := 1; day <= 5; day++ {
		clock = now.Add(time.Duration(day) * 24 * time.Hour)
		if err := runReportSchedulesOnce(ctx, sch); err != nil {
			t.Fatalf("day %d: %v", day, err)
		}
	}
	runDir := filepath.Join(dataDir, "report-runs", sched.ID)
	entries, err := os.ReadDir(runDir)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 5 {
		names := make([]string, 0, len(entries))
		for _, e := range entries {
			names = append(names, e.Name())
		}
		sort.Strings(names)
		t.Fatalf("retained files = %d %v, want 5", len(entries), names)
	}
	oldest := now.UTC().Format("20060102T150405Z") + ".csv"
	if _, err := os.Stat(filepath.Join(runDir, oldest)); !os.IsNotExist(err) {
		t.Fatalf("oldest file was not removed: %v", err)
	}
	final, _ := st.GetReportSchedule(ctx, sched.ID)
	if filepath.Base(final.LastFile) != now.Add(5*24*time.Hour).UTC().Format("20060102T150405Z")+".csv" {
		t.Fatalf("last_file = %q", final.LastFile)
	}
}

func TestReportSchedulerNotificationLanguage(t *testing.T) {
	for _, tc := range []struct {
		name, env, subject string
		lang               i18n.Lang
		want, forbid       []string
	}{
		{
			name: "spanish default", env: "", subject: "Informe programado: Daily ops",
			want: []string{"Nombre: Daily ops", "Tipo: instance", "Rango: 24h", "Generado: ", "Archivo: ",
				"Para obtenerlo, descargue desde Informes programados"},
		},
		{
			name: "english env", env: "en", subject: "Scheduled report: Daily ops",
			want: []string{"Name: Daily ops", "Type: instance", "Range: 24h", "Generated: ", "File: ",
				"To get it, download it from Scheduled reports"},
			forbid: []string{"Informe programado", "Nombre:", "Tipo:", "Rango:", "Generado:", "Archivo:", "descargue desde"},
		},
		{
			name: "english explicit lang overrides env", env: "es", subject: "Scheduled report: Daily ops",
			lang: i18n.EN,
			want: []string{"Name: Daily ops", "Type: instance", "Range: 24h", "Generated: ", "File: ",
				"To get it, download it from Scheduled reports"},
			forbid: []string{"Informe programado", "Nombre:", "Tipo:", "Rango:", "Generado:", "Archivo:", "descargue desde"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", tc.env)
			ctx := context.Background()
			st, dir := openSchedulerStore(t)
			dataDir := filepath.Join(dir, "data")
			seedSchedulerInstance(t, st, "i1")
			if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
				t.Fatal(err)
			}
			now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
			payloads := make(chan map[string]any, 1)
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				var p map[string]any
				_ = json.NewDecoder(r.Body).Decode(&p)
				payloads <- p
				w.WriteHeader(http.StatusOK)
			}))
			defer srv.Close()
			ch, err := st.CreateNotificationChannel(ctx, schedulerTestKey, store.NotificationChannel{
				Name: "Ops webhook", Type: store.ChannelWebhook, URL: srv.URL,
			}, now)
			if err != nil {
				t.Fatal(err)
			}
			if err := st.Insert(ctx, store.Event{
				ID: "ev1", OccurredAt: now.Add(-time.Hour), ReceivedAt: now.Add(-time.Hour), InstanceID: "i1",
				Engine: "sql_server", Category: "login", Action: "LOGIN_FAILED", Principal: "alice",
				Success: false, Severity: "high", SessionID: "s", SequenceNo: 1, Raw: `{"n":1}`,
			}); err != nil {
				t.Fatal(err)
			}
			router := &rules.Router{Store: st, Deliverer: loopbackDeliverer(), MasterKey: schedulerTestKey,
				Logger: slog.New(slog.NewTextHandler(io.Discard, nil)), Now: func() time.Time { return now }}
			if _, err := st.CreateReportSchedule(ctx, store.ReportSchedule{
				Name: "Daily ops", Kind: "instance", InstanceID: "i1", Range: "24h", Cadence: "daily",
				TimeOfDay: "09:00", Format: "csv", ChannelIDs: []string{ch.ID}, Enabled: true, CreatedBy: "admin",
			}, now.Add(-time.Hour)); err != nil {
				t.Fatal(err)
			}
			clock := now
			sch := newTestScheduler(st, dataDir, router, &clock)
			sch.Lang = tc.lang
			if err := runReportSchedulesOnce(ctx, sch); err != nil {
				t.Fatalf("run once: %v", err)
			}
			var payload map[string]any
			select {
			case payload = <-payloads:
			default:
				t.Fatal("webhook was not called")
			}
			if subject, _ := payload["subject"].(string); subject != tc.subject {
				t.Fatalf("subject = %q, want %q", subject, tc.subject)
			}
			lines, _ := payload["lines"].([]any)
			var joined []string
			for _, v := range lines {
				joined = append(joined, v.(string))
			}
			text := strings.Join(joined, "\n")
			for _, want := range tc.want {
				if !strings.Contains(text, want) {
					t.Errorf("notification lines missing %q:\n%s", want, text)
				}
			}
			for _, forbid := range tc.forbid {
				if strings.Contains(text, forbid) {
					t.Errorf("notification lines contain Spanish %q:\n%s", forbid, text)
				}
			}
		})
	}
}

func TestReportSchedulerFailureRecordedAndLoopContinues(t *testing.T) {
	ctx := context.Background()
	st, dir := openSchedulerStore(t)
	dataDir := filepath.Join(dir, "data")
	if err := st.SaveTimeZone(ctx, "UTC"); err != nil {
		t.Fatal(err)
	}
	now := time.Date(2026, 3, 2, 9, 0, 0, 0, time.UTC)
	seedSchedulerInstance(t, st, "bad")
	seedSchedulerInstance(t, st, "i1")
	mk := func(name, instance string) store.ReportSchedule {
		s, err := st.CreateReportSchedule(ctx, store.ReportSchedule{
			Name: name, Kind: "instance", InstanceID: instance, Range: "24h", Cadence: "daily",
			TimeOfDay: "09:00", Format: "csv", ChannelIDs: []string{}, Enabled: true, CreatedBy: "admin",
		}, now.Add(-time.Hour))
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	bad := mk("Bad", "bad")
	good := mk("Good", "i1")
	clock := now
	sch := newTestScheduler(st, dataDir, nil, &clock)
	sch.Build = func(ctx context.Context, st *store.Store, log *slog.Logger, now func() time.Time, kind, format string, q url.Values) ([]byte, string, error) {
		if q.Get("instance") == "bad" {
			return nil, "", errors.New("boom")
		}
		return api.BuildReportExport(ctx, st, log, now, kind, format, q)
	}
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatalf("run once must continue past a schedule failure: %v", err)
	}
	gotBad, _ := st.GetReportSchedule(ctx, bad.ID)
	if gotBad.LastRunAt == nil || !strings.HasPrefix(gotBad.LastStatus, "failed") || !strings.Contains(gotBad.LastStatus, "boom") || gotBad.LastFile != "" {
		t.Fatalf("bad schedule = %+v", gotBad)
	}
	gotGood, _ := st.GetReportSchedule(ctx, good.ID)
	if gotGood.LastStatus != "ok" || gotGood.LastFile == "" || !strings.HasPrefix(gotGood.LastFile, dataDir) {
		t.Fatalf("good schedule = %+v", gotGood)
	}
	// Failure is retried next period, not in the same one.
	clock = now.Add(time.Minute)
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatal(err)
	}
	again, _ := st.GetReportSchedule(ctx, bad.ID)
	if !again.LastRunAt.Equal(now) {
		t.Fatalf("failed schedule retried in same period: %+v", again)
	}
	clock = now.Add(24 * time.Hour)
	sch.Build = nil
	if err := runReportSchedulesOnce(ctx, sch); err != nil {
		t.Fatal(err)
	}
	recovered, _ := st.GetReportSchedule(ctx, bad.ID)
	if recovered.LastStatus != "ok" || recovered.LastFile == "" || !recovered.LastRunAt.Equal(clock) {
		t.Fatalf("recovered schedule = %+v", recovered)
	}
}
