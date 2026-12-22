package store

import (
	"context"
	"fmt"
	"time"
)

// IncidentNote is a team note attached to an incident.
type IncidentNote struct {
	ID         string
	IncidentID string
	Author     string
	Text       string
	CreatedAt  time.Time
}

// AddIncidentNote stores a note on an incident, or returns ErrAlarmNotFound
// when the incident does not exist.
func (s *Store) AddIncidentNote(ctx context.Context, incidentID, author, text string, at time.Time) (IncidentNote, error) {
	id, err := newID()
	if err != nil {
		return IncidentNote{}, fmt.Errorf("add note to incident %s: %w", incidentID, err)
	}
	at = at.UTC()
	res, err := s.db.ExecContext(ctx, `INSERT INTO incident_notes (id, incident_id, author, text, created_at)
		SELECT ?, id, ?, ?, ? FROM alarm_incidents WHERE id = ?`,
		id, author, text, at.Format(timeLayout), incidentID)
	if err := requireOne(res, err, "add note to incident "+incidentID); err != nil {
		return IncidentNote{}, err
	}
	return IncidentNote{ID: id, IncidentID: incidentID, Author: author, Text: text, CreatedAt: at}, nil
}

// ListIncidentNotes returns the notes of an incident, oldest first.
func (s *Store) ListIncidentNotes(ctx context.Context, incidentID string) ([]IncidentNote, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT id, incident_id, author, text, created_at
		FROM incident_notes WHERE incident_id = ? ORDER BY created_at, id`, incidentID)
	if err != nil {
		return nil, fmt.Errorf("list notes of incident %s: %w", incidentID, err)
	}
	defer rows.Close()
	var out []IncidentNote
	for rows.Next() {
		var n IncidentNote
		var created string
		if err := rows.Scan(&n.ID, &n.IncidentID, &n.Author, &n.Text, &created); err != nil {
			return nil, fmt.Errorf("scan incident note: %w", err)
		}
		if n.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
			return nil, fmt.Errorf("parse created_at of note %s: %w", n.ID, err)
		}
		out = append(out, n)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate notes of incident %s: %w", incidentID, err)
	}
	return out, nil
}
