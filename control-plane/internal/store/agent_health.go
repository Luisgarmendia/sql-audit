package store

import (
	"context"
	"database/sql"
	"fmt"
	"time"
)

// Reading mode values stored in AuditHealth.ReadingMode. Empty means unknown.
const (
	ReadingModeUnknown          = ""
	ReadingModePerFile          = "per_file"
	ReadingModeWholePattern     = "whole_pattern"
	ReadingModeFullScanFallback = "full_scan_fallback"
)

// AuditHealth is the latest health an agent reported for one audit path.
// Pointer fields are nil when the agent could not measure them.
type AuditHealth struct {
	Path             string
	AuditName        string
	Enabled          *bool
	StatusDesc       *string
	NewestEventAt    *time.Time
	LagSeconds       *int64
	DiskFreeBytes    *int64
	DiskTotalBytes   *int64
	LastErrorCode    *int32
	LastErrorMessage *string
	AuditFiles       *int64
	OldestFileUnixMs *int64
	TotalFileBytes   *int64
	MaxFileSizeBytes *int64
	MaxRolloverFiles *int64
	DegradedMessage  *string
	// ReadingMode is how the agent reads the path; empty when unknown.
	ReadingMode string
	// Notice carries informational reading notices; empty when none.
	Notice string
	// ReportedAt is when the control plane received the report (set by the store).
	ReportedAt time.Time
}

// ReplaceAgentAuditHealth makes items the agent's current health: it deletes the
// agent's previous rows and inserts items (a repeated path keeps the last one),
// all in one transaction. An empty items clears the agent's health.
func (s *Store) ReplaceAgentAuditHealth(ctx context.Context, agentID string, items []AuditHealth, reportedAt time.Time) error {
	ts := reportedAt.UTC().Format(timeLayout)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("replace audit health of agent %s: %w", agentID, err)
	}
	defer func() { _ = tx.Rollback() }()
	if _, err := tx.ExecContext(ctx, `DELETE FROM agent_audit_health WHERE agent_id = ?`, agentID); err != nil {
		return fmt.Errorf("clear audit health of agent %s: %w", agentID, err)
	}
	for _, h := range items {
		var newest *string
		if h.NewestEventAt != nil {
			v := h.NewestEventAt.UTC().Format(timeLayout)
			newest = &v
		}
		if _, err := tx.ExecContext(ctx, `INSERT INTO agent_audit_health
			(agent_id, path, audit_name, enabled, status_desc, newest_event_at, lag_seconds,
			 disk_free_bytes, disk_total_bytes, last_error_code, last_error_message,
			 audit_files, oldest_file_unix_ms, total_file_bytes, max_file_size_bytes, max_rollover_files,
			 degraded_message, reading_mode, notice, reported_at)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
			ON CONFLICT (agent_id, path) DO UPDATE SET audit_name = excluded.audit_name,
			enabled = excluded.enabled, status_desc = excluded.status_desc,
			newest_event_at = excluded.newest_event_at, lag_seconds = excluded.lag_seconds,
			disk_free_bytes = excluded.disk_free_bytes, disk_total_bytes = excluded.disk_total_bytes,
			last_error_code = excluded.last_error_code, last_error_message = excluded.last_error_message,
			audit_files = excluded.audit_files, oldest_file_unix_ms = excluded.oldest_file_unix_ms,
			total_file_bytes = excluded.total_file_bytes, max_file_size_bytes = excluded.max_file_size_bytes,
			max_rollover_files = excluded.max_rollover_files, degraded_message = excluded.degraded_message,
			reading_mode = excluded.reading_mode, notice = excluded.notice, reported_at = excluded.reported_at`,
			agentID, h.Path, h.AuditName, h.Enabled, h.StatusDesc, newest, h.LagSeconds,
			h.DiskFreeBytes, h.DiskTotalBytes, h.LastErrorCode, h.LastErrorMessage,
			h.AuditFiles, h.OldestFileUnixMs, h.TotalFileBytes, h.MaxFileSizeBytes, h.MaxRolloverFiles,
			h.DegradedMessage, h.ReadingMode, h.Notice, ts); err != nil {
			return fmt.Errorf("insert audit health of agent %s: %w", agentID, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("replace audit health of agent %s: %w", agentID, err)
	}
	return nil
}

// ListAgentAuditHealth returns every agent's latest audit health keyed by agent
// id, each list ordered by path. Agents that never reported are absent.
func (s *Store) ListAgentAuditHealth(ctx context.Context) (map[string][]AuditHealth, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT agent_id, path, audit_name, enabled, status_desc, newest_event_at,
		lag_seconds, disk_free_bytes, disk_total_bytes, last_error_code, last_error_message,
		audit_files, oldest_file_unix_ms, total_file_bytes, max_file_size_bytes, max_rollover_files,
		degraded_message, reading_mode, notice, reported_at
		FROM agent_audit_health ORDER BY agent_id, path`)
	if err != nil {
		return nil, fmt.Errorf("list agent audit health: %w", err)
	}
	defer rows.Close()
	out := map[string][]AuditHealth{}
	for rows.Next() {
		var agentID, reported string
		var h AuditHealth
		var enabled, lag, free, total, code sql.NullInt64
		var status, newest, msg sql.NullString
		var auditFiles, oldest, totalBytes, maxSize, maxRollover sql.NullInt64
		var degraded sql.NullString
		if err := rows.Scan(&agentID, &h.Path, &h.AuditName, &enabled, &status, &newest,
			&lag, &free, &total, &code, &msg,
			&auditFiles, &oldest, &totalBytes, &maxSize, &maxRollover, &degraded, &h.ReadingMode, &h.Notice, &reported); err != nil {
			return nil, fmt.Errorf("scan agent audit health: %w", err)
		}
		if enabled.Valid {
			v := enabled.Int64 != 0
			h.Enabled = &v
		}
		if status.Valid {
			h.StatusDesc = &status.String
		}
		if msg.Valid {
			h.LastErrorMessage = &msg.String
		}
		if newest.Valid {
			t, err := time.Parse(timeLayout, newest.String)
			if err != nil {
				return nil, fmt.Errorf("parse newest_event_at of agent %s: %w", agentID, err)
			}
			h.NewestEventAt = &t
		}
		if lag.Valid {
			h.LagSeconds = &lag.Int64
		}
		if free.Valid {
			h.DiskFreeBytes = &free.Int64
		}
		if total.Valid {
			h.DiskTotalBytes = &total.Int64
		}
		if code.Valid {
			c := int32(code.Int64)
			h.LastErrorCode = &c
		}
		if auditFiles.Valid {
			v := auditFiles.Int64
			h.AuditFiles = &v
		}
		if oldest.Valid {
			v := oldest.Int64
			h.OldestFileUnixMs = &v
		}
		if totalBytes.Valid {
			v := totalBytes.Int64
			h.TotalFileBytes = &v
		}
		if maxSize.Valid {
			v := maxSize.Int64
			h.MaxFileSizeBytes = &v
		}
		if maxRollover.Valid {
			v := maxRollover.Int64
			h.MaxRolloverFiles = &v
		}
		if degraded.Valid {
			v := degraded.String
			h.DegradedMessage = &v
		}
		if h.ReportedAt, err = time.Parse(timeLayout, reported); err != nil {
			return nil, fmt.Errorf("parse reported_at of agent %s: %w", agentID, err)
		}
		out[agentID] = append(out[agentID], h)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate agent audit health: %w", err)
	}
	return out, nil
}

// AgentHealthState is the last health status the monitor recorded for an agent.
type AgentHealthState struct {
	AgentID   string
	Status    string
	ChangedAt time.Time
	// NotifiedAt is when a notification for this status was delivered; nil when none was.
	NotifiedAt *time.Time
}

// SaveAgentHealthState records the state of one agent, replacing its previous one.
func (s *Store) SaveAgentHealthState(ctx context.Context, st AgentHealthState) error {
	var notified *string
	if st.NotifiedAt != nil {
		v := st.NotifiedAt.UTC().Format(timeLayout)
		notified = &v
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO agent_health_state (agent_id, status, changed_at, notified_at)
		VALUES (?, ?, ?, ?)
		ON CONFLICT (agent_id) DO UPDATE SET status = excluded.status,
		changed_at = excluded.changed_at, notified_at = excluded.notified_at`,
		st.AgentID, st.Status, st.ChangedAt.UTC().Format(timeLayout), notified); err != nil {
		return fmt.Errorf("save health state of agent %s: %w", st.AgentID, err)
	}
	return nil
}

// ListAgentHealthState returns the recorded health state of every agent keyed by agent id.
func (s *Store) ListAgentHealthState(ctx context.Context) (map[string]AgentHealthState, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT agent_id, status, changed_at, notified_at FROM agent_health_state`)
	if err != nil {
		return nil, fmt.Errorf("list agent health state: %w", err)
	}
	defer rows.Close()
	out := map[string]AgentHealthState{}
	for rows.Next() {
		var st AgentHealthState
		var changed string
		var notified sql.NullString
		if err := rows.Scan(&st.AgentID, &st.Status, &changed, &notified); err != nil {
			return nil, fmt.Errorf("scan agent health state: %w", err)
		}
		if st.ChangedAt, err = time.Parse(timeLayout, changed); err != nil {
			return nil, fmt.Errorf("parse changed_at of agent %s: %w", st.AgentID, err)
		}
		if notified.Valid {
			t, err := time.Parse(timeLayout, notified.String)
			if err != nil {
				return nil, fmt.Errorf("parse notified_at of agent %s: %w", st.AgentID, err)
			}
			st.NotifiedAt = &t
		}
		out[st.AgentID] = st
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate agent health state: %w", err)
	}
	return out, nil
}
