package store

import (
	"context"
	"database/sql"
	"encoding/base64"
	"fmt"
	"strconv"
)

const (
	smtpHostKey     = "smtp.host"
	smtpPortKey     = "smtp.port"
	smtpUserKey     = "smtp.user"
	smtpPasswordKey = "smtp.password_enc"
	smtpFromKey     = "smtp.from"
	smtpTLSKey      = "smtp.tls"

	smtpPasswordAAD = "sqlaudit-smtp-password-v1"
)

// SMTPSettings are the persisted SMTP delivery settings. Password is
// plaintext in memory only; it is stored AES-256-GCM encrypted.
type SMTPSettings struct {
	Host     string
	Port     int
	User     string
	Password string
	From     string
	TLS      string
}

// LoadSMTP returns the stored SMTP settings, decrypting the password with
// masterKey. ok is false when no SMTP host is stored.
func (s *Store) LoadSMTP(ctx context.Context, masterKey []byte) (cfg SMTPSettings, ok bool, err error) {
	rows, err := s.db.QueryContext(ctx, `SELECT key, value FROM settings WHERE key LIKE 'smtp.%'`)
	if err != nil {
		return SMTPSettings{}, false, fmt.Errorf("read smtp settings: %w", err)
	}
	defer rows.Close()
	vals := map[string]string{}
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			return SMTPSettings{}, false, fmt.Errorf("scan smtp settings: %w", err)
		}
		vals[k] = v
	}
	if err := rows.Err(); err != nil {
		return SMTPSettings{}, false, fmt.Errorf("iterate smtp settings: %w", err)
	}
	if vals[smtpHostKey] == "" {
		return SMTPSettings{}, false, nil
	}
	cfg = SMTPSettings{Host: vals[smtpHostKey], User: vals[smtpUserKey], From: vals[smtpFromKey], TLS: vals[smtpTLSKey]}
	if raw := vals[smtpPortKey]; raw != "" {
		if cfg.Port, err = strconv.Atoi(raw); err != nil {
			return SMTPSettings{}, false, fmt.Errorf("parse smtp.port %q: %w", raw, err)
		}
	}
	if enc := vals[smtpPasswordKey]; enc != "" {
		blob, err := base64.StdEncoding.DecodeString(enc)
		if err != nil {
			return SMTPSettings{}, false, fmt.Errorf("decode smtp password: %w", ErrOpenSecret)
		}
		pt, err := OpenSecret(masterKey, blob, smtpPasswordAAD)
		if err != nil {
			return SMTPSettings{}, false, fmt.Errorf("open smtp password: %w", err)
		}
		cfg.Password = string(pt)
	}
	return cfg, true, nil
}

// SaveSMTP replaces the stored SMTP settings atomically, encrypting the
// password with masterKey.
func (s *Store) SaveSMTP(ctx context.Context, masterKey []byte, cfg SMTPSettings) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("save smtp settings: %w", err)
	}
	if err := writeSMTP(ctx, tx, masterKey, cfg, true); err != nil {
		_ = tx.Rollback()
		return err
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("save smtp settings: %w", err)
	}
	return nil
}

// SeedSMTP stores cfg only when no smtp settings rows exist yet and reports
// whether it stored them.
func (s *Store) SeedSMTP(ctx context.Context, masterKey []byte, cfg SMTPSettings) (bool, error) {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return false, fmt.Errorf("seed smtp settings: %w", err)
	}
	var n int
	if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM settings WHERE key LIKE 'smtp.%'`).Scan(&n); err != nil {
		_ = tx.Rollback()
		return false, fmt.Errorf("seed smtp settings: %w", err)
	}
	if n > 0 {
		_ = tx.Rollback()
		return false, nil
	}
	if err := writeSMTP(ctx, tx, masterKey, cfg, false); err != nil {
		_ = tx.Rollback()
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, fmt.Errorf("seed smtp settings: %w", err)
	}
	return true, nil
}

// ClearSMTP removes every stored smtp setting.
func (s *Store) ClearSMTP(ctx context.Context) error {
	if _, err := s.db.ExecContext(ctx, `DELETE FROM settings WHERE key LIKE 'smtp.%'`); err != nil {
		return fmt.Errorf("clear smtp settings: %w", err)
	}
	return nil
}

func writeSMTP(ctx context.Context, tx *sql.Tx, masterKey []byte, cfg SMTPSettings, replace bool) error {
	enc := ""
	if cfg.Password != "" {
		blob, err := SealSecret(masterKey, []byte(cfg.Password), smtpPasswordAAD)
		if err != nil {
			return fmt.Errorf("seal smtp password: %w", err)
		}
		enc = base64.StdEncoding.EncodeToString(blob)
	}
	if replace {
		if _, err := tx.ExecContext(ctx, `DELETE FROM settings WHERE key LIKE 'smtp.%'`); err != nil {
			return fmt.Errorf("write smtp settings: %w", err)
		}
	}
	for _, kv := range [][2]string{
		{smtpHostKey, cfg.Host}, {smtpPortKey, strconv.Itoa(cfg.Port)}, {smtpUserKey, cfg.User},
		{smtpPasswordKey, enc}, {smtpFromKey, cfg.From}, {smtpTLSKey, cfg.TLS},
	} {
		if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
			ON CONFLICT (key) DO UPDATE SET value = excluded.value`, kv[0], kv[1]); err != nil {
			return fmt.Errorf("write %s: %w", kv[0], err)
		}
	}
	return nil
}
