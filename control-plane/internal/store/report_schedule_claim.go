package store

import (
	"context"
	"database/sql"
	"fmt"
	"time"
)

// ClaimReportScheduleRun atomically claims a due run for id: it sets
// last_run_at=at and last_status="running" only when last_run_at still matches
// expected, so concurrent ticks (or processes) cannot both run the schedule.
// It returns false when another caller already claimed it.
func (s *Store) ClaimReportScheduleRun(ctx context.Context, id string, at time.Time, expected *time.Time) (bool, error) {
	atText := at.UTC().Format(timeLayout)
	var (
		res sql.Result
		err error
	)
	if expected == nil {
		res, err = s.db.ExecContext(ctx, `UPDATE report_schedules SET last_run_at = ?, last_status = 'running'
			WHERE id = ? AND last_run_at IS NULL`, atText, id)
	} else {
		res, err = s.db.ExecContext(ctx, `UPDATE report_schedules SET last_run_at = ?, last_status = 'running'
			WHERE id = ? AND last_run_at = ?`, atText, id, expected.UTC().Format(timeLayout))
	}
	if err != nil {
		return false, fmt.Errorf("claim report schedule %s: %w", id, err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, fmt.Errorf("claim report schedule %s: %w", id, err)
	}
	return n == 1, nil
}
