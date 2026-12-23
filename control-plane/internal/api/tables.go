package api

import (
	"context"
	"database/sql"
	"errors"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// maxFollowedLabelRunes bounds the platform label of a followed table.
const maxFollowedLabelRunes = 64

// InventoryStore is the inventory and followed-table persistence the API
// needs.
type InventoryStore interface {
	ListInventoryDatabases(ctx context.Context) ([]store.InventoryDatabase, error)
	InventoryTables(ctx context.Context, instanceID, databaseName string) ([]store.InventoryTable, error)
	InventoryTableExists(ctx context.Context, instanceID, databaseName, schemaName, tableName string) (bool, error)
	UpsertFollowedTable(ctx context.Context, ft store.FollowedTable) (store.FollowedTable, error)
	DeleteFollowedTable(ctx context.Context, instanceID, databaseName, schemaName, tableName string) error
	ListFollowedTables(ctx context.Context) ([]store.FollowedTable, error)
	ListFollowedTablesForDatabase(ctx context.Context, instanceID, databaseName string) ([]store.FollowedTable, error)
	TableSummary(ctx context.Context, instanceID, databaseName, schemaName, tableName, rng string, now time.Time) (store.TableEventSummary, error)
	GetInstance(ctx context.Context, id string) (store.InstanceRecord, error)
}

type inventoryDatabaseResponse struct {
	InstanceID   string `json:"instance_id"`
	DatabaseName string `json:"database_name"`
	Tables       int    `json:"tables"`
	Columns      int    `json:"columns"`
	UpdatedAt    string `json:"updated_at"`
	// Status is read, no_permission, offline, system, error or unknown.
	Status     string  `json:"status"`
	ReportedAt *string `json:"reported_at"`
}

type inventoryDatabasesResponse struct {
	Items []inventoryDatabaseResponse `json:"items"`
}

type inventoryColumnResponse struct {
	Name                       string `json:"name"`
	Ordinal                    int    `json:"ordinal"`
	DataType                   string `json:"data_type"`
	Nullable                   bool   `json:"nullable"`
	IsComputed                 bool   `json:"is_computed"`
	SensitivityLabel           string `json:"sensitivity_label"`
	SensitivityInformationType string `json:"sensitivity_information_type"`
	SensitivityRank            string `json:"sensitivity_rank"`
}

type followedSummaryResponse struct {
	Actions             []string `json:"actions"`
	Label               string   `json:"label"`
	UpdatedAt           string   `json:"updated_at"`
	Status              string   `json:"status"`
	LastEventAt         *string  `json:"last_event_at"`
	EventsSinceFollowed int64    `json:"events_since_followed"`
}

type inventoryTableResponse struct {
	SchemaName string                    `json:"schema_name"`
	TableName  string                    `json:"table_name"`
	Columns    []inventoryColumnResponse `json:"columns"`
	Followed   *followedSummaryResponse  `json:"followed"`
}

type inventoryTablesResponse struct {
	Items []inventoryTableResponse `json:"items"`
	Total int                      `json:"total"`
}

type followedTableResponse struct {
	InstanceID          string   `json:"instance_id"`
	DatabaseName        string   `json:"database_name"`
	SchemaName          string   `json:"schema_name"`
	TableName           string   `json:"table_name"`
	Actions             []string `json:"actions"`
	Label               string   `json:"label"`
	CreatedAt           string   `json:"created_at"`
	UpdatedAt           string   `json:"updated_at"`
	Status              string   `json:"status"`
	LastEventAt         *string  `json:"last_event_at"`
	EventsSinceFollowed int64    `json:"events_since_followed"`
}

type followedTableSummaryResponse struct {
	Range       string                             `json:"range"`
	Events      int64                              `json:"events"`
	LastEventAt *string                            `json:"last_event_at"`
	ByAction    []followedSummaryActionResponse    `json:"by_action"`
	ByPrincipal []followedSummaryPrincipalResponse `json:"by_principal"`
}

type followedSummaryActionResponse struct {
	Action string `json:"action"`
	Count  int64  `json:"count"`
}

type followedSummaryPrincipalResponse struct {
	Principal string `json:"principal"`
	Count     int64  `json:"count"`
}

type followedTablesResponse struct {
	Items []followedTableResponse `json:"items"`
}

type followTableRequest struct {
	InstanceID   string   `json:"instance_id"`
	DatabaseName string   `json:"database_name"`
	SchemaName   string   `json:"schema_name"`
	TableName    string   `json:"table_name"`
	Actions      []string `json:"actions"`
	Label        string   `json:"label"`
}

func toFollowedTableResponse(ft store.FollowedTable) followedTableResponse {
	actions := make([]string, len(ft.Actions))
	copy(actions, ft.Actions)
	return followedTableResponse{
		InstanceID: ft.InstanceID, DatabaseName: ft.DatabaseName,
		SchemaName: ft.SchemaName, TableName: ft.TableName,
		Actions: actions, Label: ft.Label,
		CreatedAt: formatTime(ft.CreatedAt), UpdatedAt: formatTime(ft.UpdatedAt),
		Status: ft.Status, LastEventAt: formatTimePtr(ft.LastEventAt),
		EventsSinceFollowed: ft.EventsSinceFollowed,
	}
}

func (s *server) handleInventoryDatabases(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	dbs, err := s.store.ListInventoryDatabases(r.Context())
	if err != nil {
		s.internalError(w, "list inventory databases failed", err)
		return
	}
	out := make([]inventoryDatabaseResponse, 0, len(dbs))
	for _, d := range dbs {
		// updated_at stays a string for older clients: "" without a snapshot.
		updated := ""
		if !d.UpdatedAt.IsZero() {
			updated = formatTime(d.UpdatedAt)
		}
		out = append(out, inventoryDatabaseResponse{
			InstanceID: d.InstanceID, DatabaseName: d.DatabaseName,
			Tables: d.Tables, Columns: d.Columns, UpdatedAt: updated,
			Status: d.Status, ReportedAt: formatTimePtr(d.ReportedAt),
		})
	}
	writeJSON(w, http.StatusOK, inventoryDatabasesResponse{Items: out})
}

func (s *server) handleInventoryTables(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	instanceID, databaseName := q.Get("instance_id"), q.Get("database_name")
	if instanceID == "" || databaseName == "" {
		writeError(w, http.StatusBadRequest, "instance_id and database_name are required")
		return
	}
	tables, err := s.store.InventoryTables(r.Context(), instanceID, databaseName)
	if err != nil {
		s.internalError(w, "list inventory tables failed", err, "instance_id", instanceID, "database_name", databaseName)
		return
	}
	follows, err := s.store.ListFollowedTablesForDatabase(r.Context(), instanceID, databaseName)
	if err != nil {
		s.internalError(w, "list followed tables failed", err, "instance_id", instanceID, "database_name", databaseName)
		return
	}
	followedIndex := make(map[[2]string]store.FollowedTable, len(follows))
	for _, ft := range follows {
		followedIndex[[2]string{ft.SchemaName, ft.TableName}] = ft
	}
	out := make([]inventoryTableResponse, 0, len(tables))
	for _, t := range tables {
		columns := make([]inventoryColumnResponse, 0, len(t.Columns))
		for _, c := range t.Columns {
			columns = append(columns, inventoryColumnResponse{
				Name: c.Name, Ordinal: c.Ordinal, DataType: c.DataType,
				Nullable: c.Nullable, IsComputed: c.IsComputed,
				SensitivityLabel:           c.SensitivityLabel,
				SensitivityInformationType: c.SensitivityInformationType,
				SensitivityRank:            c.SensitivityRank,
			})
		}
		item := inventoryTableResponse{SchemaName: t.SchemaName, TableName: t.TableName, Columns: columns}
		if ft, ok := followedIndex[[2]string{t.SchemaName, t.TableName}]; ok {
			actions := make([]string, len(ft.Actions))
			copy(actions, ft.Actions)
			item.Followed = &followedSummaryResponse{
				Actions: actions, Label: ft.Label, UpdatedAt: formatTime(ft.UpdatedAt),
				Status: ft.Status, LastEventAt: formatTimePtr(ft.LastEventAt),
				EventsSinceFollowed: ft.EventsSinceFollowed,
			}
		}
		out = append(out, item)
	}
	writeJSON(w, http.StatusOK, inventoryTablesResponse{Items: out, Total: len(out)})
}

func (s *server) handleFollowedTables(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		s.handleListFollowedTables(w, r)
	case http.MethodPost:
		s.handleCreateFollowedTable(w, r)
	case http.MethodDelete:
		s.handleDeleteFollowedTable(w, r)
	default:
		methodNotAllowed(w, "GET, POST, DELETE")
	}
}

func (s *server) handleListFollowedTables(w http.ResponseWriter, r *http.Request) {
	follows, err := s.store.ListFollowedTables(r.Context())
	if err != nil {
		s.internalError(w, "list followed tables failed", err)
		return
	}
	out := make([]followedTableResponse, 0, len(follows))
	for _, ft := range follows {
		out = append(out, toFollowedTableResponse(ft))
	}
	writeJSON(w, http.StatusOK, followedTablesResponse{Items: out})
}

func (s *server) handleCreateFollowedTable(w http.ResponseWriter, r *http.Request) {
	var req followTableRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.InstanceID == "" || req.DatabaseName == "" || req.SchemaName == "" || req.TableName == "" {
		writeError(w, http.StatusBadRequest, "instance_id, database_name, schema_name and table_name are required")
		return
	}
	actions, err := store.NormalizeFollowedActions(req.Actions)
	if err != nil {
		writeError(w, http.StatusBadRequest, "invalid action")
		return
	}
	label := strings.TrimSpace(req.Label)
	if utf8.RuneCountInString(label) > maxFollowedLabelRunes {
		writeError(w, http.StatusBadRequest, "label must be at most 64 characters")
		return
	}
	exists, err := s.store.InventoryTableExists(r.Context(), req.InstanceID, req.DatabaseName, req.SchemaName, req.TableName)
	if err != nil {
		s.internalError(w, "check inventory table failed", err,
			"instance_id", req.InstanceID, "database_name", req.DatabaseName)
		return
	}
	if !exists {
		writeError(w, http.StatusNotFound, "table not found in inventory")
		return
	}
	now := s.now().UTC()
	ft, err := s.store.UpsertFollowedTable(r.Context(), store.FollowedTable{
		InstanceID: req.InstanceID, DatabaseName: req.DatabaseName,
		SchemaName: req.SchemaName, TableName: req.TableName,
		Actions: actions, Label: label, CreatedAt: now, UpdatedAt: now,
	})
	if errors.Is(err, store.ErrInvalidFollowedAction) {
		writeError(w, http.StatusBadRequest, "invalid action")
		return
	}
	if err != nil {
		s.internalError(w, "upsert followed table failed", err,
			"instance_id", req.InstanceID, "database_name", req.DatabaseName)
		return
	}
	writeJSON(w, http.StatusOK, toFollowedTableResponse(ft))
}

func (s *server) handleDeleteFollowedTable(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	instanceID, databaseName := q.Get("instance_id"), q.Get("database_name")
	schemaName, tableName := q.Get("schema_name"), q.Get("table_name")
	if instanceID == "" || databaseName == "" || schemaName == "" || tableName == "" {
		writeError(w, http.StatusBadRequest, "instance_id, database_name, schema_name and table_name are required")
		return
	}
	err := s.store.DeleteFollowedTable(r.Context(), instanceID, databaseName, schemaName, tableName)
	if errors.Is(err, store.ErrFollowedTableNotFound) {
		writeError(w, http.StatusNotFound, "followed table not found")
		return
	}
	if err != nil {
		s.internalError(w, "delete followed table failed", err,
			"instance_id", instanceID, "database_name", databaseName)
		return
	}
	writeJSON(w, http.StatusOK, map[string]bool{"deleted": true})
}

func (s *server) handleFollowedTablesSummary(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	instanceID, databaseName := q.Get("instance_id"), q.Get("database_name")
	schemaName, tableName := q.Get("schema_name"), q.Get("table_name")
	if instanceID == "" || databaseName == "" || schemaName == "" || tableName == "" {
		writeError(w, http.StatusBadRequest, "instance_id, database_name, schema_name and table_name are required")
		return
	}
	rng := q.Get("range")
	if rng == "" {
		rng = store.TableSummaryRange24h
	}
	if !store.ValidTableSummaryRange(rng) {
		writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
		return
	}
	summary, err := s.store.TableSummary(r.Context(), instanceID, databaseName, schemaName, tableName, rng, s.now())
	if err != nil {
		s.internalError(w, "summarize table failed", err,
			"instance_id", instanceID, "database_name", databaseName, "range", rng)
		return
	}
	byAction := make([]followedSummaryActionResponse, 0, len(summary.ByAction))
	for _, a := range summary.ByAction {
		byAction = append(byAction, followedSummaryActionResponse{Action: a.Action, Count: a.Count})
	}
	byPrincipal := make([]followedSummaryPrincipalResponse, 0, len(summary.ByPrincipal))
	for _, p := range summary.ByPrincipal {
		byPrincipal = append(byPrincipal, followedSummaryPrincipalResponse{Principal: p.Principal, Count: p.Count})
	}
	writeJSON(w, http.StatusOK, followedTableSummaryResponse{
		Range: summary.Range, Events: summary.Events,
		LastEventAt: formatTimePtr(summary.LastEventAt),
		ByAction:    byAction, ByPrincipal: byPrincipal,
	})
}

func (s *server) handleFollowedTablesScript(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	instanceID, databaseName := q.Get("instance_id"), q.Get("database_name")
	if instanceID == "" || databaseName == "" {
		writeError(w, http.StatusBadRequest, "instance_id and database_name are required")
		return
	}
	follows, err := s.store.ListFollowedTablesForDatabase(r.Context(), instanceID, databaseName)
	if err != nil {
		s.internalError(w, "list followed tables failed", err,
			"instance_id", instanceID, "database_name", databaseName)
		return
	}
	if len(follows) == 0 {
		writeError(w, http.StatusNotFound, "no followed tables")
		return
	}
	inst, err := s.store.GetInstance(r.Context(), instanceID)
	if errors.Is(err, sql.ErrNoRows) {
		writeError(w, http.StatusNotFound, "instance not found")
		return
	}
	if err != nil {
		s.internalError(w, "get instance failed", err, "instance_id", instanceID)
		return
	}
	targets := make([]factory.TableAuditTarget, 0, len(follows))
	for _, ft := range follows {
		targets = append(targets, factory.TableAuditTarget{
			SchemaName: ft.SchemaName, TableName: ft.TableName, Actions: ft.Actions,
		})
	}
	script, err := factory.GenerateTableAuditScript(inst, databaseName, targets, s.now())
	var ve *factory.ValidationError
	switch {
	case errors.As(err, &ve):
		writeError(w, http.StatusBadRequest, ve.Error())
		return
	case err != nil:
		s.internalError(w, "generate table audit script failed", err,
			"instance_id", instanceID, "database_name", databaseName)
		return
	}
	w.Header().Set("Content-Type", "text/plain; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	_, _ = w.Write([]byte(script))
}
