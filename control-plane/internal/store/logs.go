package store

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	// DefaultLogLimit is the page size used when a log query specifies no limit.
	DefaultLogLimit = 100
	// MaxLogLimit caps the number of log lines a single query may return.
	MaxLogLimit = 500
	// LogRetention is how long agent log lines are kept by default.
	LogRetention = 30 * 24 * time.Hour
	// MaxLogsPerInstance caps the stored log lines of one agent.
	MaxLogsPerInstance = 200_000
)

// ErrInvalidLogCursor is returned when a log page cursor is malformed.
var ErrInvalidLogCursor = errors.New("invalid log cursor")

// AgentLog is one line of an agent's own log.
type AgentLog struct {
	// ID is a sortable cursor: a zero-padded timestamp in milliseconds, a
	// dash, then a random hex suffix. It orders like the log time.
	ID              string
	InstanceID      string
	TimestampUnixMs int64
	Level           string
	Target          string
	Message         string
	ReceivedAt      time.Time
}

// LogFilter selects agent log lines for the read view. Empty strings apply no
// filter. Search keeps the lines whose message or target contains it as literal
// text, ignoring case (non-ASCII letters too). Before is the ID of the last line of the previous page (exclusive).
// Limit <= 0 uses DefaultLogLimit; values above MaxLogLimit are clamped.
type LogFilter struct {
	InstanceID string
	Level      string
	Search     string
	Before     string
	Limit      int
}

// newLogID builds a cursor whose lexical order matches (timestamp, insertion).
func newLogID(timestampUnixMs int64) string {
	ts := timestampUnixMs
	if ts < 0 {
		ts = 0
	}
	var suffix [6]byte
	_, _ = rand.Read(suffix[:])
	return fmt.Sprintf("%013d-%s", ts, hex.EncodeToString(suffix[:]))
}

// parseLogCursor validates a page cursor and returns its timestamp.
func parseLogCursor(cursor string) (int64, error) {
	tsPart, suffix, ok := strings.Cut(cursor, "-")
	if !ok || len(tsPart) != 13 || len(suffix) != 12 {
		return 0, ErrInvalidLogCursor
	}
	if _, err := hex.DecodeString(suffix); err != nil {
		return 0, ErrInvalidLogCursor
	}
	ts, err := strconv.ParseInt(tsPart, 10, 64)
	if err != nil || ts < 0 {
		return 0, ErrInvalidLogCursor
	}
	return ts, nil
}

// InsertAgentLogs stores one agent's log lines in a single transaction and
// returns how many were written. The instance id is the authenticated identity,
// not a value taken from each entry.
func (s *Store) InsertAgentLogs(ctx context.Context, instanceID string, entries []AgentLog, receivedAt time.Time) (int, error) {
	if instanceID == "" {
		return 0, fmt.Errorf("insert agent logs: instance id is required")
	}
	if len(entries) == 0 {
		return 0, nil
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, fmt.Errorf("insert agent logs: %w", err)
	}
	defer func() { _ = tx.Rollback() }()
	stmt, err := tx.PrepareContext(ctx, `INSERT INTO agent_logs
		(id, instance_id, timestamp_unix_ms, level, target, message, received_at)
		VALUES (?, ?, ?, ?, ?, ?, ?)`)
	if err != nil {
		return 0, fmt.Errorf("prepare insert agent logs: %w", err)
	}
	defer stmt.Close()
	received := receivedAt.UTC().Format(timeLayout)
	for _, e := range entries {
		if _, err := stmt.ExecContext(ctx, newLogID(e.TimestampUnixMs), instanceID,
			e.TimestampUnixMs, e.Level, e.Target, e.Message, received); err != nil {
			return 0, fmt.Errorf("insert agent log of %s: %w", instanceID, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return 0, fmt.Errorf("commit agent logs: %w", err)
	}
	return len(entries), nil
}

// QueryLogs returns log lines matching f, newest first, plus the total number
// of matches ignoring the cursor and limit.
func (s *Store) QueryLogs(ctx context.Context, f LogFilter) ([]AgentLog, int, error) {
	limit := f.Limit
	if limit <= 0 {
		limit = DefaultLogLimit
	}
	if limit > MaxLogLimit {
		limit = MaxLogLimit
	}
	var conds []string
	var args []any
	if f.InstanceID != "" {
		conds = append(conds, "instance_id = ?")
		args = append(args, f.InstanceID)
	}
	if f.Level != "" {
		conds = append(conds, "level = ?")
		args = append(args, strings.ToLower(f.Level))
	}
	if f.Search != "" {
		// LIKE ignores ASCII case by itself; the Go fold, several times
		// slower per row, is only needed for other letters.
		message, target := "message", "target"
		if strings.IndexFunc(f.Search, func(r rune) bool { return r >= utf8.RuneSelf }) >= 0 {
			message, target = unicodeFoldExpr(message), unicodeFoldExpr(target)
		}
		conds = append(conds, "("+message+` LIKE ? ESCAPE '\' OR `+target+` LIKE ? ESCAPE '\')`)
		pattern := "%" + escapeLike(strings.ToLower(f.Search)) + "%"
		args = append(args, pattern, pattern)
	}
	where := ""
	if len(conds) > 0 {
		where = "WHERE " + strings.Join(conds, " AND ")
	}
	var total int64
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM agent_logs `+where, args...).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count agent logs: %w", err)
	}
	pageConds := conds
	pageArgs := args
	if f.Before != "" {
		ts, err := parseLogCursor(f.Before)
		if err != nil {
			return nil, 0, err
		}
		pageConds = append(append([]string{}, conds...),
			"(timestamp_unix_ms < ? OR (timestamp_unix_ms = ? AND id < ?))")
		pageArgs = append(append([]any{}, args...), ts, ts, f.Before)
	}
	pageWhere := ""
	if len(pageConds) > 0 {
		pageWhere = "WHERE " + strings.Join(pageConds, " AND ")
	}
	rows, err := s.db.QueryContext(ctx, `SELECT id, instance_id, timestamp_unix_ms, level, target, message, received_at
		FROM agent_logs `+pageWhere+` ORDER BY timestamp_unix_ms DESC, id DESC LIMIT ?`,
		append(pageArgs, limit)...)
	if err != nil {
		return nil, 0, fmt.Errorf("query agent logs: %w", err)
	}
	defer rows.Close()
	var out []AgentLog
	for rows.Next() {
		var e AgentLog
		var received string
		if err := rows.Scan(&e.ID, &e.InstanceID, &e.TimestampUnixMs, &e.Level, &e.Target,
			&e.Message, &received); err != nil {
			return nil, 0, fmt.Errorf("scan agent log: %w", err)
		}
		if e.ReceivedAt, err = time.Parse(timeLayout, received); err != nil {
			return nil, 0, fmt.Errorf("parse received_at of agent log %s: %w", e.ID, err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate agent logs: %w", err)
	}
	return out, int(total), nil
}

// PruneAgentLogs deletes lines older than maxAge and keeps at most
// maxPerInstance lines per instance (newest first). Zero or negative bounds
// disable that rule. It returns how many rows were deleted.
func (s *Store) PruneAgentLogs(ctx context.Context, now time.Time, maxAge time.Duration, maxPerInstance int) (int64, error) {
	var total int64
	if maxAge > 0 {
		cutoff := now.Add(-maxAge).UTC().Format(timeLayout)
		res, err := s.db.ExecContext(ctx, `DELETE FROM agent_logs WHERE received_at < ?`, cutoff)
		if err != nil {
			return 0, fmt.Errorf("prune agent logs by age: %w", err)
		}
		n, err := res.RowsAffected()
		if err != nil {
			return 0, fmt.Errorf("prune agent logs by age: %w", err)
		}
		total += n
	}
	if maxPerInstance > 0 {
		res, err := s.db.ExecContext(ctx, `DELETE FROM agent_logs WHERE id IN (
			SELECT id FROM (
				SELECT id, ROW_NUMBER() OVER (
					PARTITION BY instance_id ORDER BY timestamp_unix_ms DESC, id DESC
				) AS rn
				FROM agent_logs
			) WHERE rn > ?)`, maxPerInstance)
		if err != nil {
			return 0, fmt.Errorf("prune agent logs by count: %w", err)
		}
		n, err := res.RowsAffected()
		if err != nil {
			return 0, fmt.Errorf("prune agent logs by count: %w", err)
		}
		total += n
	}
	return total, nil
}
