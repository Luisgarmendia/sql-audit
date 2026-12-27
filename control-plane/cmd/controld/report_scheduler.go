package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/url"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
)

const (
	reportScheduleInterval = time.Minute
	reportScheduleKeep     = 5
)

// reportScheduler runs due scheduled reports, stores their generated files and
// notifies the configured channels.
type reportScheduler struct {
	Store   *store.Store
	DataDir string
	Router  *rules.Router
	Log     *slog.Logger
	Now     func() time.Time
	// Lang is the language of the notification text. Empty resolves SQLAUDIT_LANG.
	Lang i18n.Lang
	// Build renders one report export. Nil uses the API's report builders.
	Build func(ctx context.Context, st *store.Store, log *slog.Logger, now func() time.Time, kind, format string, q url.Values) ([]byte, string, error)
	// Hub receives report.generated events; nil disables publishing.
	Hub *stream.Hub
}

func (s *reportScheduler) logger() *slog.Logger {
	if s.Log != nil {
		return s.Log
	}
	return slog.Default()
}

func (s *reportScheduler) now() time.Time {
	if s.Now != nil {
		return s.Now()
	}
	return time.Now()
}

func (s *reportScheduler) language() i18n.Lang {
	if s.Lang != "" {
		return s.Lang
	}
	return i18n.FromEnv()
}

func (s *reportScheduler) build(ctx context.Context, kind, format string, q url.Values) ([]byte, string, error) {
	if s.Build != nil {
		return s.Build(ctx, s.Store, s.logger(), s.now, kind, format, q)
	}
	return api.BuildReportExport(ctx, s.Store, s.logger(), s.now, kind, format, q)
}

func parseTimeOfDay(v string) (hour, minute int, err error) {
	parts := strings.Split(v, ":")
	if len(parts) != 2 {
		return 0, 0, errors.New("time_of_day must be HH:MM")
	}
	hour, err = strconv.Atoi(parts[0])
	if err != nil || hour < 0 || hour > 23 {
		return 0, 0, errors.New("time_of_day must be HH:MM")
	}
	minute, err = strconv.Atoi(parts[1])
	if err != nil || minute < 0 || minute > 59 {
		return 0, 0, errors.New("time_of_day must be HH:MM")
	}
	return hour, minute, nil
}

// reportScheduleDue reports whether s should run at now in the platform zone
// loc. Due is decided by local wall-clock and the current local date (not
// time.Date, which normalizes a nonexistent DST spring-forward time backwards):
// after the scheduled minute on the right day/weekday and not already run on
// that local date. Missed periods run once on the next tick later the same
// local date; a repeated fall-back hour runs only once.
func reportScheduleDue(s store.ReportSchedule, now time.Time, loc *time.Location) bool {
	if !s.Enabled {
		return false
	}
	hour, minute, err := parseTimeOfDay(s.TimeOfDay)
	if err != nil {
		return false
	}
	local := now.In(loc)
	if s.Cadence == store.ReportScheduleCadenceWeekly {
		if s.Weekday == nil || int(local.Weekday()) != *s.Weekday {
			return false
		}
	}
	if local.Hour()*60+local.Minute() < hour*60+minute {
		return false
	}
	if s.LastRunAt != nil {
		last := s.LastRunAt.In(loc)
		ly, lm, ld := last.Date()
		y, m, d := local.Date()
		if ly == y && lm == m && ld == d {
			return false
		}
	}
	return true
}

// scheduleRange resolves the schedule's range relative to now.
func (s *reportScheduler) scheduleRange(ctx context.Context, sc store.ReportSchedule, now time.Time) (time.Time, time.Time, error) {
	to := now.UTC()
	switch sc.Range {
	case store.ReportScheduleRange24h:
		return to.Add(-24 * time.Hour), to, nil
	case store.ReportScheduleRange7d:
		return to.Add(-7 * 24 * time.Hour), to, nil
	case store.ReportScheduleRange30d:
		return to.Add(-30 * 24 * time.Hour), to, nil
	case store.ReportScheduleRangeAll:
		earliest, ok, err := s.Store.EarliestEventAt(ctx, sc.InstanceID)
		if err != nil {
			return time.Time{}, time.Time{}, err
		}
		from := to.Add(-24 * time.Hour)
		if ok {
			from = earliest
		}
		// The report builders cap a fixed range at MaxRangeDays.
		if min := to.Add(-time.Duration(reports.MaxRangeDays) * 24 * time.Hour); from.Before(min) {
			from = min
		}
		if !from.Before(to) {
			from = to.Add(-time.Second)
		}
		return from, to, nil
	}
	return time.Time{}, time.Time{}, fmt.Errorf("unknown report schedule range %q", sc.Range)
}

func (s *reportScheduler) runSchedule(ctx context.Context, sc store.ReportSchedule, now time.Time, zone string) error {
	claimed, err := s.Store.ClaimReportScheduleRun(ctx, sc.ID, now, sc.LastRunAt)
	if err != nil {
		return fmt.Errorf("report schedule %s: %w", sc.ID, err)
	}
	if !claimed {
		return nil
	}
	fail := func(err error) error {
		status := "failed: " + err.Error()
		if uerr := s.Store.UpdateReportScheduleRun(ctx, sc.ID, now, status, ""); uerr != nil {
			s.logger().ErrorContext(ctx, "record report schedule failure failed", "schedule_id", sc.ID, "error", uerr)
		}
		return fmt.Errorf("report schedule %s: %w", sc.ID, err)
	}
	from, to, err := s.scheduleRange(ctx, sc, now)
	if err != nil {
		return fail(err)
	}
	q := url.Values{}
	q.Set("from", from.UTC().Format(time.RFC3339Nano))
	q.Set("to", to.UTC().Format(time.RFC3339Nano))
	q.Set("timezone", zone)
	switch sc.Kind {
	case store.ReportScheduleKindPrincipal:
		principal := sc.Principal
		if principal == "" {
			principal = "*"
		}
		q.Set("principal", principal)
		if sc.InstanceID != "" {
			q.Set("instance", sc.InstanceID)
		}
	case store.ReportScheduleKindInstance:
		if sc.InstanceID != "" {
			q.Set("instance", sc.InstanceID)
		}
	case store.ReportScheduleKindRisk:
		preset := sc.Preset
		if preset == "" {
			preset = "brute_force_success"
		}
		q.Set("preset", preset)
		if sc.InstanceID != "" {
			q.Set("instance", sc.InstanceID)
		}
	default:
		return fail(fmt.Errorf("unknown report kind %q", sc.Kind))
	}
	if strings.TrimSpace(s.DataDir) == "" {
		return fail(errors.New("data directory is not configured"))
	}
	data, _, err := s.build(ctx, sc.Kind, sc.Format, q)
	if err != nil {
		return fail(err)
	}
	dir := filepath.Join(s.DataDir, "report-runs", sc.ID)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fail(fmt.Errorf("create report run folder: %w", err))
	}
	filename := now.UTC().Format("20060102T150405Z") + "." + sc.Format
	path := filepath.Join(dir, filename)
	if err := writeReportFile(path, data); err != nil {
		return fail(err)
	}
	pruneReportRuns(dir, reportScheduleKeep)
	if s.Router != nil {
		lang := s.language()
		n := rules.Notification{
			Rule: store.AlarmRule{Name: sc.Name}, OpenedAt: now, Lang: lang,
			Subject: i18n.Pick(lang, "Informe programado: ", "Scheduled report: ") + sc.Name,
			Lines: []string{
				i18n.Pick(lang, "Nombre: ", "Name: ") + sc.Name,
				i18n.Pick(lang, "Tipo: ", "Type: ") + sc.Kind,
				i18n.Pick(lang, "Rango: ", "Range: ") + sc.Range,
				i18n.Pick(lang, "Generado: ", "Generated: ") + now.UTC().Format(time.RFC3339),
				i18n.Pick(lang, "Archivo: ", "File: ") + filename,
				i18n.Pick(lang, "Para obtenerlo, descargue desde Informes programados", "To get it, download it from Scheduled reports"),
			},
		}
		s.Router.Send(ctx, rules.SourceReport, sc.ID, sc.ChannelIDs, n)
	}
	if err := s.Store.UpdateReportScheduleRun(ctx, sc.ID, now, "ok", path); err != nil {
		return fmt.Errorf("report schedule %s: %w", sc.ID, err)
	}
	if s.Hub != nil {
		s.Hub.Publish("report.generated", map[string]any{"schedule_id": sc.ID, "format": sc.Format})
	}
	return nil
}

func writeReportFile(path string, data []byte) error {
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o644); err != nil {
		return fmt.Errorf("write report file: %w", err)
	}
	if err := os.Rename(tmp, path); err != nil {
		_ = os.Remove(tmp)
		return fmt.Errorf("move report file into place: %w", err)
	}
	return nil
}

// pruneReportRuns keeps the newest keep report files in dir.
func pruneReportRuns(dir string, keep int) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	var names []string
	for _, e := range entries {
		if e.IsDir() || strings.HasSuffix(e.Name(), ".tmp") {
			continue
		}
		names = append(names, e.Name())
	}
	sort.Sort(sort.Reverse(sort.StringSlice(names)))
	for i := keep; i < len(names); i++ {
		_ = os.Remove(filepath.Join(dir, names[i]))
	}
}

// runReportSchedulesOnce runs every due enabled schedule once and never lets
// one schedule's failure stop the others.
func runReportSchedulesOnce(ctx context.Context, s *reportScheduler) error {
	list, err := s.Store.ListReportSchedules(ctx)
	if err != nil {
		return fmt.Errorf("list report schedules: %w", err)
	}
	loc, zone, err := reports.PlatformLocation(ctx, s.Store, s.logger())
	if err != nil {
		return fmt.Errorf("read platform time zone: %w", err)
	}
	now := s.now()
	for _, sc := range list {
		if !reportScheduleDue(sc, now, loc) {
			continue
		}
		if err := s.runSchedule(ctx, sc, now, zone); err != nil && !errors.Is(err, context.Canceled) {
			s.logger().ErrorContext(ctx, "scheduled report failed", "schedule_id", sc.ID, "error", err)
		}
	}
	return nil
}

func runReportSchedulerLoop(ctx context.Context, s *reportScheduler, interval time.Duration) {
	if interval <= 0 {
		interval = reportScheduleInterval
	}
	run := func() {
		if err := runReportSchedulesOnce(ctx, s); err != nil && !errors.Is(err, context.Canceled) {
			s.logger().ErrorContext(ctx, "report scheduler failed", "error", err)
		}
	}
	run()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			run()
		}
	}
}
