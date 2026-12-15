package api

import (
	"context"
	"embed"
	"encoding/json"
	"io/fs"
	"log/slog"
	"net"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

//go:embed static
var staticFS embed.FS

// Store is the persistence the read API needs; *store.Store satisfies it.
type Store interface {
	QueryEvents(ctx context.Context, f store.EventFilter) ([]store.Event, error)
	ListInstances(ctx context.Context) ([]store.Instance, error)
	ListDatabases(ctx context.Context) ([]store.Database, error)
	ListAgents(ctx context.Context) ([]store.Agent, error)
	EventStats(ctx context.Context) (int64, map[string]int64, error)
}

type server struct {
	store Store
	log   *slog.Logger
}

var validCategories = map[string]bool{
	"login":      true,
	"ddl":        true,
	"dml":        true,
	"permission": true,
	"admin":      true,
}

// NewHandler returns the HTTP handler exposing the JSON read API under /api/
// and the embedded web UI at /. The endpoint has no authentication yet; the
// listener is loopback-only by config and every request must carry a loopback
// Host header.
func NewHandler(st Store, log *slog.Logger) http.Handler {
	if log == nil {
		log = slog.Default()
	}
	s := &server{store: st, log: log}
	mux := http.NewServeMux()
	mux.HandleFunc("/api/events", s.handleEvents)
	mux.HandleFunc("/api/instances", s.handleInstances)
	mux.HandleFunc("/api/databases", s.handleDatabases)
	mux.HandleFunc("/api/agents", s.handleAgents)
	mux.HandleFunc("/api/overview", s.handleOverview)
	mux.HandleFunc("/api/", s.handleNotFound)
	mux.HandleFunc("/api", s.handleNotFound)
	mux.Handle("/", newStaticHandler())
	return requireLoopbackHost(mux)
}

// requireLoopbackHost rejects requests whose Host header is not localhost or a
// loopback IP, defending the unauthenticated read API against DNS rebinding.
func requireLoopbackHost(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !isLoopbackHost(r.Host) {
			writeError(w, http.StatusForbidden, "host not allowed")
			return
		}
		next.ServeHTTP(w, r)
	})
}

func isLoopbackHost(hostport string) bool {
	host, _, err := net.SplitHostPort(hostport)
	if err != nil {
		host = strings.TrimSuffix(strings.TrimPrefix(hostport, "["), "]")
	}
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

func newStaticHandler() http.Handler {
	sub, err := fs.Sub(staticFS, "static")
	if err != nil {
		return http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			http.Error(w, "static files unavailable", http.StatusInternalServerError)
		})
	}
	return http.FileServer(http.FS(sub))
}

func (s *server) handleNotFound(w http.ResponseWriter, _ *http.Request) {
	writeError(w, http.StatusNotFound, "not found")
}

func requireGET(w http.ResponseWriter, r *http.Request) bool {
	if r.Method != http.MethodGet {
		w.Header().Set("Allow", http.MethodGet)
		writeError(w, http.StatusMethodNotAllowed, "method not allowed")
		return false
	}
	return true
}

type eventResponse struct {
	ID           string  `json:"id"`
	OccurredAt   string  `json:"occurred_at"`
	ReceivedAt   string  `json:"received_at"`
	InstanceID   string  `json:"instance_id"`
	DatabaseName *string `json:"database_name"`
	Engine       string  `json:"engine"`
	Category     string  `json:"category"`
	Action       string  `json:"action"`
	Principal    string  `json:"principal"`
	ClientHost   *string `json:"client_host"`
	ObjectName   *string `json:"object_name"`
	Success      bool    `json:"success"`
	Severity     string  `json:"severity"`
	SessionID    string  `json:"session_id"`
	SequenceNo   uint64  `json:"sequence_no"`
	Raw          string  `json:"raw"`
}

func toEventResponse(e store.Event) eventResponse {
	return eventResponse{
		ID:           e.ID,
		OccurredAt:   e.OccurredAt.UTC().Format(time.RFC3339Nano),
		ReceivedAt:   e.ReceivedAt.UTC().Format(time.RFC3339Nano),
		InstanceID:   e.InstanceID,
		DatabaseName: e.DatabaseName,
		Engine:       e.Engine,
		Category:     e.Category,
		Action:       e.Action,
		Principal:    e.Principal,
		ClientHost:   e.ClientHost,
		ObjectName:   e.ObjectName,
		Success:      e.Success,
		Severity:     e.Severity,
		SessionID:    e.SessionID,
		SequenceNo:   e.SequenceNo,
		Raw:          e.Raw,
	}
}

func (s *server) handleEvents(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	f := store.EventFilter{
		InstanceID:   q.Get("instance"),
		DatabaseName: q.Get("database"),
		Category:     q.Get("category"),
	}
	if f.Category != "" && !validCategories[f.Category] {
		writeError(w, http.StatusBadRequest, "unknown category")
		return
	}
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			writeError(w, http.StatusBadRequest, "limit must be a positive integer")
			return
		}
		f.Limit = n
	}
	evs, err := s.store.QueryEvents(r.Context(), f)
	if err != nil {
		s.log.Error("query events failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]eventResponse, 0, len(evs))
	for _, e := range evs {
		out = append(out, toEventResponse(e))
	}
	writeJSON(w, http.StatusOK, out)
}

type instanceResponse struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	Engine     string `json:"engine"`
	Host       string `json:"host"`
	EventCount int64  `json:"event_count"`
}

func (s *server) handleInstances(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	instances, err := s.store.ListInstances(r.Context())
	if err != nil {
		s.log.Error("list instances failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]instanceResponse, 0, len(instances))
	for _, i := range instances {
		out = append(out, instanceResponse{
			ID: i.ID, Name: i.Name, Engine: i.Engine, Host: i.Host, EventCount: i.EventCount,
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type databaseResponse struct {
	InstanceID   string `json:"instance_id"`
	DatabaseName string `json:"database_name"`
	EventCount   int64  `json:"event_count"`
}

func (s *server) handleDatabases(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	dbs, err := s.store.ListDatabases(r.Context())
	if err != nil {
		s.log.Error("list databases failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]databaseResponse, 0, len(dbs))
	for _, d := range dbs {
		out = append(out, databaseResponse{
			InstanceID: d.InstanceID, DatabaseName: d.DatabaseName, EventCount: d.EventCount,
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type agentResponse struct {
	ID         string  `json:"id"`
	InstanceID string  `json:"instance_id"`
	Version    string  `json:"version"`
	Status     string  `json:"status"`
	LastSeenAt *string `json:"last_seen_at"`
}

func (s *server) handleAgents(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	agents, err := s.store.ListAgents(r.Context())
	if err != nil {
		s.log.Error("list agents failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]agentResponse, 0, len(agents))
	for _, a := range agents {
		var lastSeen *string
		if !a.LastSeenAt.IsZero() {
			v := a.LastSeenAt.UTC().Format(time.RFC3339Nano)
			lastSeen = &v
		}
		out = append(out, agentResponse{
			ID: a.ID, InstanceID: a.InstanceID, Version: a.Version, Status: a.Status, LastSeenAt: lastSeen,
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type overviewResponse struct {
	EventCount       int64            `json:"event_count"`
	EventsByCategory map[string]int64 `json:"events_by_category"`
	ActiveAgents     int              `json:"active_agents"`
}

func (s *server) handleOverview(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	total, byCategory, err := s.store.EventStats(r.Context())
	if err != nil {
		s.log.Error("event stats failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	if byCategory == nil {
		byCategory = map[string]int64{}
	}
	agents, err := s.store.ListAgents(r.Context())
	if err != nil {
		s.log.Error("list agents failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	active := 0
	for _, a := range agents {
		if a.Status == store.AgentStatusOnline {
			active++
		}
	}
	writeJSON(w, http.StatusOK, overviewResponse{
		EventCount: total, EventsByCategory: byCategory, ActiveAgents: active,
	})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}
