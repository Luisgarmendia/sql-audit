package store

import (
	"context"
	"encoding/json"
	"fmt"
	"time"
)

// SpecState is the audit configuration SQL Server actually has, as the agent
// last reported it: facts only, drift is computed by the health package.
type SpecState struct {
	ServerSpecs   []ServerSpec   `json:"server_specs"`
	DatabaseSpecs []DatabaseSpec `json:"database_specs"`
	// ConfigErrorCode/Message are set when the agent could not read the catalog.
	ConfigErrorCode    *int32  `json:"config_error_code,omitempty"`
	ConfigErrorMessage *string `json:"config_error_message,omitempty"`
	// Truncated means the report is incomplete (agent limit, unreadable master or
	// database, or a controld cap): a missing specification proves nothing.
	Truncated bool `json:"truncated,omitempty"`
	// ReportedAt is when the control plane received the report (set by the store).
	ReportedAt time.Time `json:"-"`
}

// ServerSpec is one server audit specification.
type ServerSpec struct {
	Name         string   `json:"name"`
	Enabled      bool     `json:"enabled"`
	ActionGroups []string `json:"action_groups"`
}

// DatabaseSpec is one database audit specification of a database.
type DatabaseSpec struct {
	Database string       `json:"database"`
	Name     string       `json:"name"`
	Enabled  bool         `json:"enabled"`
	Details  []SpecDetail `json:"details"`
}

// SpecDetail is one audited action of a database audit specification. Class is
// OBJECT, SCHEMA or DATABASE.
type SpecDetail struct {
	ActionName string `json:"action_name"`
	Class      string `json:"class"`
	Schema     string `json:"schema"`
	Object     string `json:"object"`
}

// ReplaceAgentSpecState makes st the agent's current spec state.
func (s *Store) ReplaceAgentSpecState(ctx context.Context, agentID string, st SpecState, reportedAt time.Time) error {
	doc, err := json.Marshal(st)
	if err != nil {
		return fmt.Errorf("encode spec state of agent %s: %w", agentID, err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO agent_spec_state (agent_id, state, reported_at)
		VALUES (?, ?, ?)
		ON CONFLICT (agent_id) DO UPDATE SET state = excluded.state, reported_at = excluded.reported_at`,
		agentID, string(doc), reportedAt.UTC().Format(timeLayout)); err != nil {
		return fmt.Errorf("replace spec state of agent %s: %w", agentID, err)
	}
	return nil
}

// ListAgentSpecState returns the latest spec state of every agent that sent
// one, keyed by agent id. Agents that never reported are absent.
func (s *Store) ListAgentSpecState(ctx context.Context) (map[string]SpecState, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT agent_id, state, reported_at FROM agent_spec_state`)
	if err != nil {
		return nil, fmt.Errorf("list agent spec state: %w", err)
	}
	defer rows.Close()
	out := map[string]SpecState{}
	for rows.Next() {
		var id, doc, reported string
		if err := rows.Scan(&id, &doc, &reported); err != nil {
			return nil, fmt.Errorf("scan agent spec state: %w", err)
		}
		var st SpecState
		if err := json.Unmarshal([]byte(doc), &st); err != nil {
			return nil, fmt.Errorf("decode spec state of agent %s: %w", id, err)
		}
		if st.ReportedAt, err = time.Parse(timeLayout, reported); err != nil {
			return nil, fmt.Errorf("parse reported_at of agent %s: %w", id, err)
		}
		out[id] = st
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate agent spec state: %w", err)
	}
	return out, nil
}

// ListInstanceCategories returns the stored audit categories CSV of every
// instance keyed by instance id (empty means all categories).
func (s *Store) ListInstanceCategories(ctx context.Context) (map[string]string, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, categories FROM instances`)
	if err != nil {
		return nil, fmt.Errorf("list instance categories: %w", err)
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var id, cats string
		if err := rows.Scan(&id, &cats); err != nil {
			return nil, fmt.Errorf("scan instance categories: %w", err)
		}
		out[id] = cats
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate instance categories: %w", err)
	}
	return out, nil
}

// ListFollowedTableKeys returns every followed table with only its four-name
// key set (no event coverage counts, so it is cheap enough for polling reads).
func (s *Store) ListFollowedTableKeys(ctx context.Context) ([]FollowedTable, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT instance_id, database_name, schema_name, table_name
		FROM followed_tables ORDER BY instance_id, database_name, schema_name, table_name`)
	if err != nil {
		return nil, fmt.Errorf("list followed table keys: %w", err)
	}
	defer rows.Close()
	var out []FollowedTable
	for rows.Next() {
		var f FollowedTable
		if err := rows.Scan(&f.InstanceID, &f.DatabaseName, &f.SchemaName, &f.TableName); err != nil {
			return nil, fmt.Errorf("scan followed table key: %w", err)
		}
		out = append(out, f)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate followed table keys: %w", err)
	}
	return out, nil
}
