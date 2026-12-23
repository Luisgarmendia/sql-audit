package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"strings"
	"time"
	"unicode/utf8"

	"modernc.org/sqlite"
	sqlite3 "modernc.org/sqlite/lib"
)

// Notification channel types.
const (
	ChannelEmail   = "email"
	ChannelWebhook = "webhook"
	ChannelSlack   = "slack"
	ChannelTeams   = "teams"
)

// MaxChannelNameLen is the maximum channel name length in characters.
const MaxChannelNameLen = 100

// notificationChannelURLAAD binds a sealed channel URL to its channel id, so a
// ciphertext copied to another row does not open.
const notificationChannelURLAAD = "sqlaudit-notify-channel-url-v1:"

var (
	// ErrChannelNotFound is returned when a notification channel does not exist.
	ErrChannelNotFound = errors.New("notification channel not found")
	// ErrChannelNameTaken is returned when another channel already has the name.
	ErrChannelNameTaken = errors.New("notification channel name already exists")
	// ErrInvalidChannel is wrapped by every channel validation failure.
	ErrInvalidChannel = errors.New("invalid notification channel")
)

// NotificationChannel is a named delivery target. URL is plaintext: it is
// input on create and update, and is returned only by OpenNotificationChannel;
// every other read sets URLSet and URLHost instead.
type NotificationChannel struct {
	ID         string
	Name       string
	Type       string
	Recipients []string // email channels
	URL        string   // webhook, slack and teams channels
	URLHost    string
	URLSet     bool
	Enabled    bool
	CreatedAt  time.Time
	UpdatedAt  time.Time
}

// channelConfig is the non-sensitive JSON stored in the config column.
type channelConfig struct {
	Recipients []string `json:"recipients,omitempty"`
	URLHost    string   `json:"url_host,omitempty"`
}

func channelNeedsURL(typ string) (needs, known bool) {
	switch typ {
	case ChannelEmail:
		return false, true
	case ChannelWebhook, ChannelSlack, ChannelTeams:
		return true, true
	}
	return false, false
}

// normalizeChannel trims and validates the shape of ch (not the address or URL
// syntax rules owned by the API layer, except that a URL must have a host).
func normalizeChannel(ch NotificationChannel) (NotificationChannel, error) {
	ch.Name = strings.TrimSpace(ch.Name)
	if n := utf8.RuneCountInString(ch.Name); n < 1 || n > MaxChannelNameLen {
		return ch, fmt.Errorf("%w: name must be 1 to %d characters", ErrInvalidChannel, MaxChannelNameLen)
	}
	needsURL, known := channelNeedsURL(ch.Type)
	if !known {
		return ch, fmt.Errorf("%w: type must be email, webhook, slack or teams", ErrInvalidChannel)
	}
	if needsURL {
		if len(ch.Recipients) > 0 {
			return ch, fmt.Errorf("%w: recipients only apply to email channels", ErrInvalidChannel)
		}
	} else {
		if len(ch.Recipients) == 0 {
			return ch, fmt.Errorf("%w: email channel needs at least one recipient", ErrInvalidChannel)
		}
		if ch.URL != "" {
			return ch, fmt.Errorf("%w: url does not apply to email channels", ErrInvalidChannel)
		}
	}
	return ch, nil
}

func channelURLHost(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Host == "" || u.Hostname() == "" {
		return "", fmt.Errorf("%w: url must have a host", ErrInvalidChannel)
	}
	return u.Host, nil
}

func sealChannelURL(masterKey []byte, id, raw string) ([]byte, error) {
	blob, err := SealSecret(masterKey, []byte(raw), notificationChannelURLAAD+id)
	if err != nil {
		return nil, fmt.Errorf("seal channel url: %w", err)
	}
	return blob, nil
}

func isUniqueViolation(err error) bool {
	var se *sqlite.Error
	if errors.As(err, &se) {
		return se.Code() == sqlite3.SQLITE_CONSTRAINT_UNIQUE || se.Code() == sqlite3.SQLITE_CONSTRAINT_PRIMARYKEY
	}
	return false
}

// CreateNotificationChannel stores ch, sealing its URL with masterKey. Name,
// type and per-type fields are validated before anything is written.
func (s *Store) CreateNotificationChannel(ctx context.Context, masterKey []byte, ch NotificationChannel, now time.Time) (NotificationChannel, error) {
	ch, err := normalizeChannel(ch)
	if err != nil {
		return NotificationChannel{}, err
	}
	cfg := channelConfig{Recipients: ch.Recipients}
	var enc []byte
	if needs, _ := channelNeedsURL(ch.Type); needs {
		if ch.URL == "" {
			return NotificationChannel{}, fmt.Errorf("%w: url is required for %s channels", ErrInvalidChannel, ch.Type)
		}
		if cfg.URLHost, err = channelURLHost(ch.URL); err != nil {
			return NotificationChannel{}, err
		}
	}
	id, err := newID()
	if err != nil {
		return NotificationChannel{}, err
	}
	if ch.URL != "" {
		if enc, err = sealChannelURL(masterKey, id, ch.URL); err != nil {
			return NotificationChannel{}, err
		}
	}
	raw, err := json.Marshal(cfg)
	if err != nil {
		return NotificationChannel{}, fmt.Errorf("encode channel config: %w", err)
	}
	ts := now.UTC().Format(timeLayout)
	if _, err := s.db.ExecContext(ctx, `INSERT INTO notification_channels
		(id, name, type, config, url_enc, enabled, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 1, ?, ?)`,
		id, ch.Name, ch.Type, string(raw), enc, ts, ts); err != nil {
		if isUniqueViolation(err) {
			return NotificationChannel{}, fmt.Errorf("create notification channel: %w", ErrChannelNameTaken)
		}
		return NotificationChannel{}, fmt.Errorf("create notification channel: %w", err)
	}
	return s.GetNotificationChannel(ctx, id)
}

const channelColumns = `id, name, type, config, url_enc IS NOT NULL, enabled, created_at, updated_at`

type rowScanner interface{ Scan(dest ...any) error }

func scanChannel(row rowScanner) (NotificationChannel, error) {
	var (
		ch               NotificationChannel
		cfgRaw           string
		created, updated string
	)
	if err := row.Scan(&ch.ID, &ch.Name, &ch.Type, &cfgRaw, &ch.URLSet, &ch.Enabled, &created, &updated); err != nil {
		return NotificationChannel{}, err
	}
	var cfg channelConfig
	if err := json.Unmarshal([]byte(cfgRaw), &cfg); err != nil {
		return NotificationChannel{}, fmt.Errorf("decode config of channel %s: %w", ch.ID, err)
	}
	ch.Recipients, ch.URLHost = cfg.Recipients, cfg.URLHost
	var err error
	if ch.CreatedAt, err = time.Parse(timeLayout, created); err != nil {
		return NotificationChannel{}, fmt.Errorf("parse created_at of channel %s: %w", ch.ID, err)
	}
	if ch.UpdatedAt, err = time.Parse(timeLayout, updated); err != nil {
		return NotificationChannel{}, fmt.Errorf("parse updated_at of channel %s: %w", ch.ID, err)
	}
	return ch, nil
}

// GetNotificationChannel returns the channel without its URL.
func (s *Store) GetNotificationChannel(ctx context.Context, id string) (NotificationChannel, error) {
	ch, err := scanChannel(s.db.QueryRowContext(ctx, `SELECT `+channelColumns+` FROM notification_channels WHERE id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return NotificationChannel{}, fmt.Errorf("get notification channel %s: %w", id, ErrChannelNotFound)
	}
	if err != nil {
		return NotificationChannel{}, fmt.Errorf("get notification channel %s: %w", id, err)
	}
	return ch, nil
}

// OpenNotificationChannel returns the channel with its URL decrypted with
// masterKey, for delivery. A wrong key fails with ErrOpenSecret.
func (s *Store) OpenNotificationChannel(ctx context.Context, masterKey []byte, id string) (NotificationChannel, error) {
	ch, err := s.GetNotificationChannel(ctx, id)
	if err != nil {
		return NotificationChannel{}, err
	}
	if !ch.URLSet {
		return ch, nil
	}
	var enc []byte
	if err := s.db.QueryRowContext(ctx, `SELECT url_enc FROM notification_channels WHERE id = ?`, id).Scan(&enc); err != nil {
		return NotificationChannel{}, fmt.Errorf("read url of notification channel %s: %w", id, err)
	}
	pt, err := OpenSecret(masterKey, enc, notificationChannelURLAAD+id)
	if err != nil {
		return NotificationChannel{}, fmt.Errorf("open url of notification channel %s: %w", id, err)
	}
	ch.URL = string(pt)
	return ch, nil
}

// ListNotificationChannels returns every channel ordered by name, without URLs.
func (s *Store) ListNotificationChannels(ctx context.Context) ([]NotificationChannel, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+channelColumns+` FROM notification_channels ORDER BY name, id`)
	if err != nil {
		return nil, fmt.Errorf("list notification channels: %w", err)
	}
	defer rows.Close()
	var out []NotificationChannel
	for rows.Next() {
		ch, err := scanChannel(rows)
		if err != nil {
			return nil, fmt.Errorf("scan notification channel: %w", err)
		}
		out = append(out, ch)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate notification channels: %w", err)
	}
	return out, nil
}

// UpdateNotificationChannel replaces name, type and recipients of channel id.
// An empty ch.URL keeps the sealed URL, except that changing the type of a
// URL channel requires a new URL; an email type drops the sealed URL. The
// enabled flag is not touched.
func (s *Store) UpdateNotificationChannel(ctx context.Context, masterKey []byte, id string, ch NotificationChannel, now time.Time) (NotificationChannel, error) {
	ch, err := normalizeChannel(ch)
	if err != nil {
		return NotificationChannel{}, err
	}
	cur, err := s.GetNotificationChannel(ctx, id)
	if err != nil {
		return NotificationChannel{}, err
	}
	cfg := channelConfig{Recipients: ch.Recipients}
	var enc any // NULL when the new type has no URL
	keepURL := false
	if needs, _ := channelNeedsURL(ch.Type); needs {
		switch {
		case ch.URL != "":
			if cfg.URLHost, err = channelURLHost(ch.URL); err != nil {
				return NotificationChannel{}, err
			}
			blob, err := sealChannelURL(masterKey, id, ch.URL)
			if err != nil {
				return NotificationChannel{}, err
			}
			enc = blob
		case cur.URLSet && cur.Type == ch.Type:
			keepURL = true
			cfg.URLHost = cur.URLHost
		default:
			return NotificationChannel{}, fmt.Errorf("%w: url is required for %s channels", ErrInvalidChannel, ch.Type)
		}
	}
	raw, err := json.Marshal(cfg)
	if err != nil {
		return NotificationChannel{}, fmt.Errorf("encode channel config: %w", err)
	}
	ts := now.UTC().Format(timeLayout)
	var res sql.Result
	if keepURL {
		res, err = s.db.ExecContext(ctx, `UPDATE notification_channels SET name = ?, type = ?, config = ?, updated_at = ? WHERE id = ?`,
			ch.Name, ch.Type, string(raw), ts, id)
	} else {
		res, err = s.db.ExecContext(ctx, `UPDATE notification_channels SET name = ?, type = ?, config = ?, url_enc = ?, updated_at = ? WHERE id = ?`,
			ch.Name, ch.Type, string(raw), enc, ts, id)
	}
	if err != nil {
		if isUniqueViolation(err) {
			return NotificationChannel{}, fmt.Errorf("update notification channel %s: %w", id, ErrChannelNameTaken)
		}
		return NotificationChannel{}, fmt.Errorf("update notification channel %s: %w", id, err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return NotificationChannel{}, fmt.Errorf("update notification channel %s: %w", id, ErrChannelNotFound)
	}
	return s.GetNotificationChannel(ctx, id)
}

// SetNotificationChannelEnabled enables or disables channel id.
func (s *Store) SetNotificationChannelEnabled(ctx context.Context, id string, enabled bool, now time.Time) (NotificationChannel, error) {
	res, err := s.db.ExecContext(ctx, `UPDATE notification_channels SET enabled = ?, updated_at = ? WHERE id = ?`,
		enabled, now.UTC().Format(timeLayout), id)
	if err != nil {
		return NotificationChannel{}, fmt.Errorf("set notification channel %s enabled: %w", id, err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return NotificationChannel{}, fmt.Errorf("set notification channel %s enabled: %w", id, ErrChannelNotFound)
	}
	return s.GetNotificationChannel(ctx, id)
}

// DeleteNotificationChannel removes channel id. A channel used by an alarm
// rule or by the health notification is not deleted: the error is a
// *ChannelInUseError (errors.Is ErrChannelInUse) listing its users.
func (s *Store) DeleteNotificationChannel(ctx context.Context, id string) error {
	users, err := s.channelUsers(ctx, id)
	if err != nil {
		return err
	}
	if len(users) > 0 {
		return fmt.Errorf("delete notification channel %s: %w", id, &ChannelInUseError{Users: users})
	}
	res, err := s.db.ExecContext(ctx, `DELETE FROM notification_channels WHERE id = ?`, id)
	if err != nil {
		return fmt.Errorf("delete notification channel %s: %w", id, err)
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return fmt.Errorf("delete notification channel %s: %w", id, ErrChannelNotFound)
	}
	return nil
}
