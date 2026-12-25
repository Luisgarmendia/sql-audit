package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"
)

// Report schedule kinds, ranges, cadences and formats.
const (
	ReportScheduleKindPrincipal = "principal"
	ReportScheduleKindInstance  = "instance"
	ReportScheduleKindRisk      = "risk"

	ReportScheduleRange24h = "24h"
	ReportScheduleRange7d  = "7d"
	ReportScheduleRange30d = "30d"
	ReportScheduleRangeAll = "all"

	ReportScheduleCadenceDaily  = "daily"
	ReportScheduleCadenceWeekly = "weekly"

	ReportScheduleFormatCSV = "csv"
	ReportScheduleFormatPDF = "pdf"

	MaxReportScheduleNameLen  = 200
	MaxReportScheduleChannels = 50
)

var (
	// ErrInvalidReportSchedule is wrapped by every report schedule validation failure.
	ErrInvalidReportSchedule = errors.New("invalid report schedule")
	// ErrReportScheduleNotFound is returned when a schedule does not exist.
	ErrReportScheduleNotFound = errors.New("report schedule not found")
)

// ReportSchedule is a saved scheduled report definition and its last run state.
type ReportSchedule struct {
	ID         string
	Name       string
	Kind       string
	InstanceID string // empty = all instances / not applicable
	Range      string
	Cadence    string
	Weekday    *int // 0 (Sunday) .. 6 (Saturday); required for weekly, nil for daily
	TimeOfDay  string
	Format     string
	ChannelIDs []string
	Enabled    bool
	LastRunAt  *time.Time
	LastStatus string
	LastFile   string
	// Principal selects the principal report glob; default "*" when empty.
	Principal string
	// Preset selects the risk preset; default "brute_force_success" when empty.
	Preset    string
	CreatedAt time.Time
	CreatedBy string
	UpdatedAt time.Time
}

func invalidReportSchedule(format string, args ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalidReportSchedule, fmt.Sprintf(format, args...))
}

func validReportScheduleTime(v string) bool {
	if len(v) != 5 || v[2] != ':' {
		return false
	}
	_, err := time.Parse("15:04", v)
	return err == nil
}

func normalizeReportSchedule(s *ReportSchedule) error {
	s.Name = strings.TrimSpace(s.Name)
	s.Kind = strings.TrimSpace(s.Kind)
	s.InstanceID = strings.TrimSpace(s.InstanceID)
	s.Range = strings.TrimSpace(s.Range)
	s.Cadence = strings.TrimSpace(s.Cadence)
	s.TimeOfDay = strings.TrimSpace(s.TimeOfDay)
	s.Format = strings.TrimSpace(s.Format)
	s.Principal = strings.TrimSpace(s.Principal)
	s.Preset = strings.TrimSpace(s.Preset)
	if n := utf8.RuneCountInString(s.Name); n < 1 || n > MaxReportScheduleNameLen {
		return invalidReportSchedule("name must be 1 to %d characters", MaxReportScheduleNameLen)
	}
	switch s.Kind {
	case ReportScheduleKindPrincipal, ReportScheduleKindInstance, ReportScheduleKindRisk:
	default:
		return invalidReportSchedule("kind must be principal, instance or risk")
	}
	switch s.Range {
	case ReportScheduleRange24h, ReportScheduleRange7d, ReportScheduleRange30d, ReportScheduleRangeAll:
	default:
		return invalidReportSchedule("range must be 24h, 7d, 30d or all")
	}
	switch s.Cadence {
	case ReportScheduleCadenceDaily, ReportScheduleCadenceWeekly:
	default:
		return invalidReportSchedule("cadence must be daily or weekly")
	}
	if s.Cadence == ReportScheduleCadenceWeekly {
		if s.Weekday == nil {
			return invalidReportSchedule("weekday is required for weekly cadence")
		}
	} else if s.Weekday != nil {
		return invalidReportSchedule("weekday must be null for daily cadence")
	}
	if s.Weekday != nil && (*s.Weekday < 0 || *s.Weekday > 6) {
		return invalidReportSchedule("weekday must be between 0 and 6")
	}
	if !validReportScheduleTime(s.TimeOfDay) {
		return invalidReportSchedule("time_of_day must be HH:MM")
	}
	switch s.Format {
	case ReportScheduleFormatCSV, ReportScheduleFormatPDF:
	default:
		return invalidReportSchedule("format must be csv or pdf")
	}
	if len(s.ChannelIDs) > MaxReportScheduleChannels {
		return invalidReportSchedule("channel_ids must list at most %d channels", MaxReportScheduleChannels)
	}
	seen := map[string]bool{}
	out := make([]string, 0, len(s.ChannelIDs))
	for _, id := range s.ChannelIDs {
		id = strings.TrimSpace(id)
		if id == "" {
			return invalidReportSchedule("channel_ids must not contain empty ids")
		}
		if !seen[id] {
			seen[id] = true
			out = append(out, id)
		}
	}
	s.ChannelIDs = out
	if s.Kind == ReportScheduleKindPrincipal && s.Principal == "" {
		s.Principal = "*"
	}
	if s.Kind == ReportScheduleKindRisk && s.Preset == "" {
		s.Preset = "brute_force_success"
	}
	return nil
}

func encodeChannelIDs(ids []string) string {
	if ids == nil {
		ids = []string{}
	}
	b, _ := json.Marshal(ids)
	return string(b)
}

const reportScheduleColumns = `id, name, kind, COALESCE(instance_id, ''), range, cadence,
	weekday, time_of_day, format, channel_ids, enabled, last_run_at, last_status, last_file,
	principal, preset, created_at, created_by, updated_at`

func scanReportSchedule(sc interface{ Scan(...any) error }) (ReportSchedule, error) {
	var s ReportSchedule
	var weekday sql.NullInt64
	var channelIDs []byte
	var enabled int
	var lastRun sql.NullString
	var created, updated string
	if err := sc.Scan(&s.ID, &s.Name, &s.Kind, &s.InstanceID, &s.Range, &s.Cadence,
		&weekday, &s.TimeOfDay, &s.Format, &channelIDs, &enabled, &lastRun, &s.LastStatus, &s.LastFile,
		&s.Principal, &s.Preset, &created, &s.CreatedBy, &updated); err != nil {
		return ReportSchedule{}, err
	}
	if weekday.Valid {
		v := int(weekday.Int64)
		s.Weekday = &v
	}
	if err := json.Unmarshal(channelIDs, &s.ChannelIDs); err != nil {
		return ReportSchedule{}, fmt.Errorf("decode channel_ids of report schedule %s: %w", s.ID, err)
	}
	if s.ChannelIDs == nil {
		s.ChannelIDs = []string{}
	}
	s.Enabled = enabled != 0
	if lastRun.Valid && lastRun.String != "" {
		t, err := time.Parse(timeLayout, lastRun.String)
		if err != nil {
			return ReportSchedule{}, fmt.Errorf("parse last_run_at of report schedule %s: %w", s.ID, err)
		}
		s.LastRunAt = &t
	}
	var err error
	if s.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return ReportSchedule{}, fmt.Errorf("parse created_at of report schedule %s: %w", s.ID, err)
	}
	if s.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
		return ReportSchedule{}, fmt.Errorf("parse updated_at of report schedule %s: %w", s.ID, err)
	}
	return s, nil
}

func reportScheduleTimePtr(t *time.Time) any {
	if t == nil {
		return nil
	}
	return t.UTC().Format(timeLayout)
}

func reportScheduleNullable(v string) any {
	if strings.TrimSpace(v) == "" {
		return nil
	}
	return v
}

// CreateReportSchedule validates and stores s. ID, timestamps and created_by
// defaults are filled in.
func (s *Store) CreateReportSchedule(ctx context.Context, rs ReportSchedule, now time.Time) (ReportSchedule, error) {
	if err := normalizeReportSchedule(&rs); err != nil {
		return ReportSchedule{}, err
	}
	if rs.InstanceID != "" {
		ok, err := s.instanceExists(ctx, rs.InstanceID)
		if err != nil {
			return ReportSchedule{}, err
		}
		if !ok {
			return ReportSchedule{}, invalidReportSchedule("instance_id %q does not exist", rs.InstanceID)
		}
	}
	id, err := newID()
	if err != nil {
		return ReportSchedule{}, fmt.Errorf("create report schedule: %w", err)
	}
	if now.IsZero() {
		now = time.Now().UTC()
	}
	rs.ID = id
	rs.CreatedAt = now.UTC()
	rs.UpdatedAt = rs.CreatedAt
	rs.CreatedBy = strings.TrimSpace(rs.CreatedBy)
	rs.LastRunAt, rs.LastStatus, rs.LastFile = nil, "", ""
	enabled := 0
	if rs.Enabled {
		enabled = 1
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO report_schedules
		(id, name, kind, instance_id, range, cadence, weekday, time_of_day, format, channel_ids,
		 enabled, last_run_at, last_status, last_file, principal, preset, created_at, created_by, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, '', '', ?, ?, ?, ?, ?)`,
		rs.ID, rs.Name, rs.Kind, reportScheduleNullable(rs.InstanceID), rs.Range, rs.Cadence,
		weekdayNullable(rs.Weekday), rs.TimeOfDay, rs.Format, encodeChannelIDs(rs.ChannelIDs),
		enabled, rs.Principal, rs.Preset, rs.CreatedAt.Format(timeLayout), rs.CreatedBy, rs.UpdatedAt.Format(timeLayout)); err != nil {
		return ReportSchedule{}, fmt.Errorf("create report schedule: %w", err)
	}
	return s.GetReportSchedule(ctx, rs.ID)
}

func weekdayNullable(v *int) any {
	if v == nil {
		return nil
	}
	return int64(*v)
}

// GetReportSchedule returns the schedule with id, or ErrReportScheduleNotFound.
func (s *Store) GetReportSchedule(ctx context.Context, id string) (ReportSchedule, error) {
	rs, err := scanReportSchedule(s.db.QueryRowContext(ctx, `SELECT `+reportScheduleColumns+` FROM report_schedules WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return ReportSchedule{}, fmt.Errorf("get report schedule %s: %w", id, ErrReportScheduleNotFound)
	}
	if err != nil {
		return ReportSchedule{}, fmt.Errorf("get report schedule %s: %w", id, err)
	}
	return rs, nil
}

// ListReportSchedules returns every schedule, oldest first.
func (s *Store) ListReportSchedules(ctx context.Context) ([]ReportSchedule, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+reportScheduleColumns+` FROM report_schedules ORDER BY created_at, id`)
	if err != nil {
		return nil, fmt.Errorf("list report schedules: %w", err)
	}
	defer rows.Close()
	var out []ReportSchedule
	for rows.Next() {
		rs, err := scanReportSchedule(rows)
		if err != nil {
			return nil, fmt.Errorf("scan report schedule: %w", err)
		}
		out = append(out, rs)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate report schedules: %w", err)
	}
	if out == nil {
		out = []ReportSchedule{}
	}
	return out, nil
}

// UpdateReportSchedule validates and replaces the editable fields of rs,
// keeping its id, created_at, created_by and last run state.
func (s *Store) UpdateReportSchedule(ctx context.Context, rs ReportSchedule) (ReportSchedule, error) {
	if err := normalizeReportSchedule(&rs); err != nil {
		return ReportSchedule{}, err
	}
	if rs.InstanceID != "" {
		ok, err := s.instanceExists(ctx, rs.InstanceID)
		if err != nil {
			return ReportSchedule{}, err
		}
		if !ok {
			return ReportSchedule{}, invalidReportSchedule("instance_id %q does not exist", rs.InstanceID)
		}
	}
	if strings.TrimSpace(rs.ID) == "" {
		return ReportSchedule{}, fmt.Errorf("update report schedule: %w", ErrReportScheduleNotFound)
	}
	updated := rs.UpdatedAt
	if updated.IsZero() {
		updated = time.Now().UTC()
	}
	enabled := 0
	if rs.Enabled {
		enabled = 1
	}
	res, err := s.db.ExecContext(ctx, `UPDATE report_schedules SET
		name = ?, kind = ?, instance_id = ?, range = ?, cadence = ?, weekday = ?, time_of_day = ?,
		format = ?, channel_ids = ?, enabled = ?, principal = ?, preset = ?, updated_at = ?
		WHERE id = ?`,
		rs.Name, rs.Kind, reportScheduleNullable(rs.InstanceID), rs.Range, rs.Cadence, weekdayNullable(rs.Weekday),
		rs.TimeOfDay, rs.Format, encodeChannelIDs(rs.ChannelIDs), enabled, rs.Principal, rs.Preset,
		updated.UTC().Format(timeLayout), rs.ID)
	if err != nil {
		return ReportSchedule{}, fmt.Errorf("update report schedule %s: %w", rs.ID, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return ReportSchedule{}, fmt.Errorf("update report schedule %s: %w", rs.ID, err)
	}
	if n == 0 {
		return ReportSchedule{}, fmt.Errorf("update report schedule %s: %w", rs.ID, ErrReportScheduleNotFound)
	}
	return s.GetReportSchedule(ctx, rs.ID)
}

// DeleteReportSchedule removes a schedule by id.
func (s *Store) DeleteReportSchedule(ctx context.Context, id string) error {
	res, err := s.db.ExecContext(ctx, `DELETE FROM report_schedules WHERE id = ?`, id)
	if err != nil {
		return fmt.Errorf("delete report schedule %s: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("delete report schedule %s: %w", id, err)
	}
	if n == 0 {
		return fmt.Errorf("delete report schedule %s: %w", id, ErrReportScheduleNotFound)
	}
	return nil
}

// UpdateReportScheduleRun records the outcome of one scheduler run. A non-empty
// file replaces last_file; an empty file keeps the previous successful file.
func (s *Store) UpdateReportScheduleRun(ctx context.Context, id string, at time.Time, status, file string) error {
	if r := []rune(status); len(r) > 500 {
		status = string(r[:500])
	}
	atText := at.UTC().Format(timeLayout)
	res, err := s.db.ExecContext(ctx, `UPDATE report_schedules SET
		last_run_at = ?, last_status = ?, last_file = CASE WHEN ? <> '' THEN ? ELSE last_file END
		WHERE id = ?`, atText, status, file, file, id)
	if err != nil {
		return fmt.Errorf("record report schedule %s run: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("record report schedule %s run: %w", id, err)
	}
	if n == 0 {
		return fmt.Errorf("record report schedule %s run: %w", id, ErrReportScheduleNotFound)
	}
	return nil
}
