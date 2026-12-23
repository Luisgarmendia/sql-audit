package api

import (
	"context"
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/store"
)

// LogStore is the agent-log persistence the API needs.
type LogStore interface {
	QueryLogs(ctx context.Context, f store.LogFilter) ([]store.AgentLog, int, error)
}

// maxLogSearchRunes caps the q parameter of GET /api/logs.
const maxLogSearchRunes = 200

// validLogLevels are the tracing levels an agent reports.
var validLogLevels = map[string]bool{
	"trace": true, "debug": true, "info": true, "warn": true, "error": true,
}

type logResponse struct {
	ID              string `json:"id"`
	InstanceID      string `json:"instance_id"`
	Timestamp       string `json:"timestamp"`
	TimestampUnixMs int64  `json:"timestamp_unix_ms"`
	Level           string `json:"level"`
	Target          string `json:"target"`
	Message         string `json:"message"`
}

type logsResponse struct {
	Items []logResponse `json:"items"`
	Total int           `json:"total"`
	// Q echoes the applied search, so a client can tell it from a server that
	// ignores the parameter.
	Q string `json:"q,omitempty"`
}

// handleLogs serves GET /api/logs: the agent's own log lines, newest first.
// Filters: instance_id, level (trace|debug|info|warn|error, case-insensitive),
// q (literal text in the message or target, ignoring case, trimmed, at most
// 200 characters),
// limit (default 100, max 500) and before (the id of the last item of the
// previous page). Viewer readable: it only reads stored, already redacted lines.
func (s *server) handleLogs(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	f := store.LogFilter{InstanceID: strings.TrimSpace(q.Get("instance_id"))}
	if level := strings.ToLower(strings.TrimSpace(q.Get("level"))); level != "" {
		if !validLogLevels[level] {
			writeError(w, http.StatusBadRequest, "unknown level")
			return
		}
		f.Level = level
	}
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		f.Limit = n
	}
	f.Search = strings.TrimSpace(q.Get("q"))
	if utf8.RuneCountInString(f.Search) > maxLogSearchRunes {
		writeError(w, http.StatusBadRequest, "q must be at most 200 characters")
		return
	}
	f.Before = strings.TrimSpace(q.Get("before"))
	logs, total, err := s.store.QueryLogs(r.Context(), f)
	if errors.Is(err, store.ErrInvalidLogCursor) {
		writeError(w, http.StatusBadRequest, "invalid before cursor")
		return
	}
	if err != nil {
		s.internalError(w, "query agent logs failed", err)
		return
	}
	items := make([]logResponse, 0, len(logs))
	for _, e := range logs {
		items = append(items, logResponse{
			ID:              e.ID,
			InstanceID:      e.InstanceID,
			Timestamp:       time.UnixMilli(e.TimestampUnixMs).UTC().Format(time.RFC3339Nano),
			TimestampUnixMs: e.TimestampUnixMs,
			Level:           e.Level,
			Target:          e.Target,
			Message:         e.Message,
		})
	}
	writeJSON(w, http.StatusOK, logsResponse{Items: items, Total: total, Q: f.Search})
}
