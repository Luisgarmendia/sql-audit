package store

import (
	"context"
	"database/sql"
	"fmt"
	"strings"
	"time"
)

// Delivery sources and statuses recorded in notification_deliveries.
const (
	DeliverySourceAlarm  = "alarm"
	DeliverySourceHealth = "health"
	DeliverySourceTest   = "test"
	DeliverySourceReport = "report"

	DeliverySent       = "sent"
	DeliveryFailed     = "failed"
	DeliverySuppressed = "suppressed"
)

const (
	// DeliveryRetentionDays is how long delivery history is kept (S7).
	DeliveryRetentionDays = 30
	maxDeliveryMessageLen = 500
	defaultDeliveryLimit  = 50
	maxDeliveryLimit      = 500
)

// NotificationDelivery is one recorded send attempt chain. Message is the
// bounded, safe text of the delivery Result, never a raw error.
type NotificationDelivery struct {
	ID          string
	ChannelID   string // empty when the channel is gone or was never resolved
	ChannelName string // filled on reads only
	Source      string
	SourceID    string // incident id (alarm), agent id (health) or channel id (test)
	Status      string
	Category    string
	Message     string
	Attempts    int
	CreatedAt   time.Time
}

// DeliveryFilter selects deliveries; empty fields match everything.
type DeliveryFilter struct {
	Status    string
	ChannelID string
	Source    string
	Limit     int // default 50, at most 500
	Offset    int
}

// RecordNotificationDelivery stores d. An empty ID is generated and the
// message is truncated to 500 characters.
func (s *Store) RecordNotificationDelivery(ctx context.Context, d NotificationDelivery) error {
	if d.ID == "" {
		id, err := newID()
		if err != nil {
			return err
		}
		d.ID = id
	}
	if r := []rune(d.Message); len(r) > maxDeliveryMessageLen {
		d.Message = string(r[:maxDeliveryMessageLen])
	}
	var channel any // NULL when there is no channel
	if d.ChannelID != "" {
		channel = d.ChannelID
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO notification_deliveries
		(id, channel_id, source, source_id, status, category, message, attempts, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		d.ID, channel, d.Source, d.SourceID, d.Status, d.Category, d.Message, d.Attempts,
		d.CreatedAt.UTC().Format(timeLayout)); err != nil {
		return fmt.Errorf("record notification delivery: %w", err)
	}
	return nil
}

// ListNotificationDeliveries returns the page of deliveries matching f, newest
// first, and the total number of matches.
func (s *Store) ListNotificationDeliveries(ctx context.Context, f DeliveryFilter) ([]NotificationDelivery, int, error) {
	var where []string
	var args []any
	for _, c := range []struct{ col, val string }{
		{"d.status", f.Status}, {"d.channel_id", f.ChannelID}, {"d.source", f.Source},
	} {
		if c.val != "" {
			where = append(where, c.col+" = ?")
			args = append(args, c.val)
		}
	}
	clause := ""
	if len(where) > 0 {
		clause = " WHERE " + strings.Join(where, " AND ")
	}
	var total int
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM notification_deliveries d`+clause, args...).Scan(&total); err != nil {
		return nil, 0, fmt.Errorf("count notification deliveries: %w", err)
	}
	limit := f.Limit
	if limit <= 0 {
		limit = defaultDeliveryLimit
	}
	limit = min(limit, maxDeliveryLimit)
	offset := max(f.Offset, 0)
	rows, err := s.db.QueryContext(ctx, `SELECT d.id, d.channel_id, COALESCE(c.name, ''), d.source, d.source_id,
		d.status, d.category, d.message, d.attempts, d.created_at
		FROM notification_deliveries d LEFT JOIN notification_channels c ON c.id = d.channel_id`+clause+
		` ORDER BY d.created_at DESC, d.id DESC LIMIT ? OFFSET ?`, append(args, limit, offset)...)
	if err != nil {
		return nil, 0, fmt.Errorf("list notification deliveries: %w", err)
	}
	defer rows.Close()
	var out []NotificationDelivery
	for rows.Next() {
		var (
			d       NotificationDelivery
			channel sql.NullString
			created string
		)
		if err := rows.Scan(&d.ID, &channel, &d.ChannelName, &d.Source, &d.SourceID, &d.Status, &d.Category,
			&d.Message, &d.Attempts, &created); err != nil {
			return nil, 0, fmt.Errorf("scan notification delivery: %w", err)
		}
		d.ChannelID = channel.String
		if d.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
			return nil, 0, fmt.Errorf("parse created_at of delivery %s: %w", d.ID, err)
		}
		out = append(out, d)
	}
	if err := rows.Err(); err != nil {
		return nil, 0, fmt.Errorf("iterate notification deliveries: %w", err)
	}
	return out, total, nil
}

// DeleteNotificationDeliveriesBefore removes deliveries recorded before cutoff
// and returns how many.
func (s *Store) DeleteNotificationDeliveriesBefore(ctx context.Context, cutoff time.Time) (int64, error) {
	res, err := s.db.ExecContext(ctx, `DELETE FROM notification_deliveries WHERE created_at < ?`,
		cutoff.UTC().Format(timeLayout))
	if err != nil {
		return 0, fmt.Errorf("delete old notification deliveries: %w", err)
	}
	n, err := res.RowsAffected()
	if err != nil {
		return 0, fmt.Errorf("count deleted notification deliveries: %w", err)
	}
	return n, nil
}
