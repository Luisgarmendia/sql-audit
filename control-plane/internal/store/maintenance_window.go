package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"
)

// MaxMaintenanceNoteLen bounds a maintenance window note in characters.
const MaxMaintenanceNoteLen = 2000

var (
	// ErrInvalidMaintenanceWindow is wrapped by every maintenance window validation failure.
	ErrInvalidMaintenanceWindow = errors.New("invalid maintenance window")
	// ErrMaintenanceWindowNotFound is returned when a maintenance window does not exist.
	ErrMaintenanceWindowNotFound = errors.New("maintenance window not found")
)

// MaintenanceWindow is a planned period where alert notifications are suppressed.
// InstanceID nil means all instances. The window is active on [StartsAt, EndsAt).
type MaintenanceWindow struct {
	ID         string
	InstanceID *string
	StartsAt   time.Time
	EndsAt     time.Time
	Note       string
	CreatedBy  string
	CreatedAt  time.Time
}

func invalidMaintenanceWindow(format string, args ...any) error {
	return fmt.Errorf("%w: %s", ErrInvalidMaintenanceWindow, fmt.Sprintf(format, args...))
}

func normalizeMaintenanceWindow(w *MaintenanceWindow) error {
	if w.InstanceID != nil {
		v := strings.TrimSpace(*w.InstanceID)
		if v == "" {
			w.InstanceID = nil
		} else {
			w.InstanceID = &v
		}
	}
	w.Note = strings.TrimSpace(w.Note)
	w.CreatedBy = strings.TrimSpace(w.CreatedBy)
	if w.StartsAt.IsZero() || w.EndsAt.IsZero() {
		return invalidMaintenanceWindow("starts_at and ends_at are required")
	}
	if !w.EndsAt.After(w.StartsAt) {
		return invalidMaintenanceWindow("ends_at must be after starts_at")
	}
	if utf8.RuneCountInString(w.Note) > MaxMaintenanceNoteLen {
		return invalidMaintenanceWindow("note must be at most %d characters", MaxMaintenanceNoteLen)
	}
	w.StartsAt = w.StartsAt.UTC()
	w.EndsAt = w.EndsAt.UTC()
	return nil
}

const maintenanceWindowColumns = `id, instance_id, starts_at, ends_at, note, created_by, created_at`

func scanMaintenanceWindow(sc interface{ Scan(...any) error }) (MaintenanceWindow, error) {
	var w MaintenanceWindow
	var instance sql.NullString
	var starts, ends, created string
	if err := sc.Scan(&w.ID, &instance, &starts, &ends, &w.Note, &w.CreatedBy, &created); err != nil {
		return MaintenanceWindow{}, err
	}
	if instance.Valid {
		v := instance.String
		w.InstanceID = &v
	}
	var err error
	if w.StartsAt, err = time.Parse(timeLayout, starts); err != nil {
		return MaintenanceWindow{}, fmt.Errorf("parse starts_at of maintenance window %s: %w", w.ID, err)
	}
	if w.EndsAt, err = time.Parse(timeLayout, ends); err != nil {
		return MaintenanceWindow{}, fmt.Errorf("parse ends_at of maintenance window %s: %w", w.ID, err)
	}
	if w.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return MaintenanceWindow{}, fmt.Errorf("parse created_at of maintenance window %s: %w", w.ID, err)
	}
	return w, nil
}

func maintenanceInstance(w MaintenanceWindow) any {
	if w.InstanceID == nil {
		return nil
	}
	return *w.InstanceID
}

// CreateMaintenanceWindow validates and stores w.
func (s *Store) CreateMaintenanceWindow(ctx context.Context, w MaintenanceWindow, now time.Time) (MaintenanceWindow, error) {
	if err := normalizeMaintenanceWindow(&w); err != nil {
		return MaintenanceWindow{}, err
	}
	if w.InstanceID != nil {
		ok, err := s.instanceExists(ctx, *w.InstanceID)
		if err != nil {
			return MaintenanceWindow{}, err
		}
		if !ok {
			return MaintenanceWindow{}, invalidMaintenanceWindow("instance_id %q does not exist", *w.InstanceID)
		}
	}
	id, err := newID()
	if err != nil {
		return MaintenanceWindow{}, fmt.Errorf("create maintenance window: %w", err)
	}
	if now.IsZero() {
		now = time.Now().UTC()
	}
	w.ID = id
	w.CreatedAt = now.UTC()
	if _, err := s.db.ExecContext(ctx, `INSERT INTO maintenance_windows
		(id, instance_id, starts_at, ends_at, note, created_by, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)`,
		w.ID, maintenanceInstance(w), w.StartsAt.UTC().Format(timeLayout), w.EndsAt.UTC().Format(timeLayout),
		w.Note, w.CreatedBy, w.CreatedAt.Format(timeLayout)); err != nil {
		return MaintenanceWindow{}, fmt.Errorf("create maintenance window: %w", err)
	}
	return s.GetMaintenanceWindow(ctx, w.ID)
}

// GetMaintenanceWindow returns the window with id, or ErrMaintenanceWindowNotFound.
func (s *Store) GetMaintenanceWindow(ctx context.Context, id string) (MaintenanceWindow, error) {
	w, err := scanMaintenanceWindow(s.db.QueryRowContext(ctx, `SELECT `+maintenanceWindowColumns+` FROM maintenance_windows WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return MaintenanceWindow{}, fmt.Errorf("get maintenance window %s: %w", id, ErrMaintenanceWindowNotFound)
	}
	if err != nil {
		return MaintenanceWindow{}, fmt.Errorf("get maintenance window %s: %w", id, err)
	}
	return w, nil
}

// ListMaintenanceWindows returns every window, newest starts first.
func (s *Store) ListMaintenanceWindows(ctx context.Context) ([]MaintenanceWindow, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+maintenanceWindowColumns+` FROM maintenance_windows ORDER BY starts_at DESC, id DESC`)
	if err != nil {
		return nil, fmt.Errorf("list maintenance windows: %w", err)
	}
	defer rows.Close()
	var out []MaintenanceWindow
	for rows.Next() {
		w, err := scanMaintenanceWindow(rows)
		if err != nil {
			return nil, fmt.Errorf("scan maintenance window: %w", err)
		}
		out = append(out, w)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate maintenance windows: %w", err)
	}
	if out == nil {
		out = []MaintenanceWindow{}
	}
	return out, nil
}

// UpdateMaintenanceWindow validates and replaces the editable fields of w,
// keeping its id and created_at.
func (s *Store) UpdateMaintenanceWindow(ctx context.Context, w MaintenanceWindow) (MaintenanceWindow, error) {
	if err := normalizeMaintenanceWindow(&w); err != nil {
		return MaintenanceWindow{}, err
	}
	if w.InstanceID != nil {
		ok, err := s.instanceExists(ctx, *w.InstanceID)
		if err != nil {
			return MaintenanceWindow{}, err
		}
		if !ok {
			return MaintenanceWindow{}, invalidMaintenanceWindow("instance_id %q does not exist", *w.InstanceID)
		}
	}
	if strings.TrimSpace(w.ID) == "" {
		return MaintenanceWindow{}, fmt.Errorf("update maintenance window: %w", ErrMaintenanceWindowNotFound)
	}
	res, err := s.db.ExecContext(ctx, `UPDATE maintenance_windows SET
		instance_id = ?, starts_at = ?, ends_at = ?, note = ?, created_by = ?
		WHERE id = ?`,
		maintenanceInstance(w), w.StartsAt.UTC().Format(timeLayout), w.EndsAt.UTC().Format(timeLayout),
		w.Note, w.CreatedBy, w.ID)
	if err != nil {
		return MaintenanceWindow{}, fmt.Errorf("update maintenance window %s: %w", w.ID, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return MaintenanceWindow{}, fmt.Errorf("update maintenance window %s: %w", w.ID, err)
	}
	if n == 0 {
		return MaintenanceWindow{}, fmt.Errorf("update maintenance window %s: %w", w.ID, ErrMaintenanceWindowNotFound)
	}
	return s.GetMaintenanceWindow(ctx, w.ID)
}

// DeleteMaintenanceWindow removes a window by id.
func (s *Store) DeleteMaintenanceWindow(ctx context.Context, id string) error {
	res, err := s.db.ExecContext(ctx, `DELETE FROM maintenance_windows WHERE id = ?`, id)
	if err != nil {
		return fmt.Errorf("delete maintenance window %s: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return fmt.Errorf("delete maintenance window %s: %w", id, err)
	}
	if n == 0 {
		return fmt.Errorf("delete maintenance window %s: %w", id, ErrMaintenanceWindowNotFound)
	}
	return nil
}

// ActiveMaintenanceWindowFor returns the first active window at now that covers
// a notification of rule r for groupKey, or nil when none does.
//
// A window with no instance matches everything. An instance window matches when
// the rule filter names that instance or when the rule groups by instance_id
// and that group's value is the window's instance. An unscoped rule (no
// instance filter, no instance_id group) only matches a global window.
func (s *Store) ActiveMaintenanceWindowFor(ctx context.Context, now time.Time, r AlarmRule, groupKey string) (*MaintenanceWindow, error) {
	at := now.UTC().Format(timeLayout)
	rows, err := s.db.QueryContext(ctx, `SELECT `+maintenanceWindowColumns+` FROM maintenance_windows
		WHERE starts_at <= ? AND ends_at > ? ORDER BY starts_at, id`, at, at)
	if err != nil {
		return nil, fmt.Errorf("active maintenance windows: %w", err)
	}
	defer rows.Close()
	var group map[string]string
	groupsByInstance := false
	for _, g := range r.GroupBy {
		if g == "instance_id" {
			groupsByInstance = true
			break
		}
	}
	if groupsByInstance && strings.TrimSpace(groupKey) != "" {
		group, _ = ParseGroupKey(groupKey)
	}
	for rows.Next() {
		w, err := scanMaintenanceWindow(rows)
		if err != nil {
			return nil, fmt.Errorf("scan active maintenance window: %w", err)
		}
		if w.InstanceID == nil {
			return &w, nil
		}
		id := *w.InstanceID
		if strings.TrimSpace(r.Filter.Instance) == id {
			return &w, nil
		}
		if groupsByInstance && group != nil && group["instance_id"] == id {
			return &w, nil
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate active maintenance windows: %w", err)
	}
	return nil, nil
}
