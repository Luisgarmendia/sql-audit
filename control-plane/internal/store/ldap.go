package store

import (
	"context"
	"database/sql"
	"encoding/base64"
	"fmt"
	"strconv"
)

const (
	ldapEnabledKey   = "ldap.enabled"
	ldapURLKey       = "ldap.url"
	ldapStartTLSKey  = "ldap.start_tls"
	ldapInsecureKey  = "ldap.insecure_skip_verify"
	ldapCAKey        = "ldap.ca_pem"
	ldapBindDNKey    = "ldap.bind_dn"
	ldapPasswordKey  = "ldap.bind_password_enc"
	ldapBaseDNKey    = "ldap.base_dn"
	ldapFilterKey    = "ldap.user_filter"
	ldapAdminKey     = "ldap.admin_group_dn"
	ldapViewerKey    = "ldap.viewer_group_dn"
	ldapSessionHKey  = "ldap.session_hours"
	ldapPasswordAAD  = "sqlaudit-ldap-bind-password-v1"
	ldapSettingsLike = "ldap.%"
)

// LDAPSettings are the persisted directory-login settings. BindPassword is
// plaintext in memory only; it is stored AES-256-GCM encrypted.
type LDAPSettings struct {
	Enabled            bool
	URL                string
	StartTLS           bool
	InsecureSkipVerify bool
	CAPEM              string
	BindDN             string
	BindPassword       string
	BaseDN             string
	UserFilter         string
	AdminGroupDN       string
	ViewerGroupDN      string
	SessionHours       int
}

// LoadLDAP returns the stored directory settings, decrypting the bind password
// with masterKey. ok is false when nothing was ever saved.
func (s *Store) LoadLDAP(ctx context.Context, masterKey []byte) (cfg LDAPSettings, ok bool, err error) {
	rows, err := s.db.QueryContext(ctx, `SELECT key, value FROM settings WHERE key LIKE 'ldap.%'`)
	if err != nil {
		return LDAPSettings{}, false, fmt.Errorf("read ldap settings: %w", err)
	}
	defer rows.Close()
	vals := map[string]string{}
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			return LDAPSettings{}, false, fmt.Errorf("scan ldap settings: %w", err)
		}
		vals[k] = v
	}
	if err := rows.Err(); err != nil {
		return LDAPSettings{}, false, fmt.Errorf("iterate ldap settings: %w", err)
	}
	if _, found := vals[ldapEnabledKey]; !found {
		return LDAPSettings{}, false, nil
	}
	cfg = LDAPSettings{
		Enabled: vals[ldapEnabledKey] == "1", URL: vals[ldapURLKey], StartTLS: vals[ldapStartTLSKey] == "1",
		InsecureSkipVerify: vals[ldapInsecureKey] == "1", CAPEM: vals[ldapCAKey], BindDN: vals[ldapBindDNKey],
		BaseDN: vals[ldapBaseDNKey], UserFilter: vals[ldapFilterKey],
		AdminGroupDN: vals[ldapAdminKey], ViewerGroupDN: vals[ldapViewerKey],
	}
	if raw := vals[ldapSessionHKey]; raw != "" {
		if cfg.SessionHours, err = strconv.Atoi(raw); err != nil {
			return LDAPSettings{}, false, fmt.Errorf("parse %s: not a valid number", ldapSessionHKey)
		}
	}
	if enc := vals[ldapPasswordKey]; enc != "" {
		blob, err := base64.StdEncoding.DecodeString(enc)
		if err != nil {
			return LDAPSettings{}, false, fmt.Errorf("decode %s: %w", ldapPasswordKey, ErrOpenSecret)
		}
		pt, err := OpenSecret(masterKey, blob, ldapPasswordAAD)
		if err != nil {
			return LDAPSettings{}, false, fmt.Errorf("open %s: %w", ldapPasswordKey, err)
		}
		cfg.BindPassword = string(pt)
	}
	return cfg, true, nil
}

// SaveLDAP replaces the stored directory settings atomically, encrypting the
// bind password with masterKey.
func (s *Store) SaveLDAP(ctx context.Context, masterKey []byte, cfg LDAPSettings) error {
	enc := ""
	if cfg.BindPassword != "" {
		blob, err := SealSecret(masterKey, []byte(cfg.BindPassword), ldapPasswordAAD)
		if err != nil {
			return fmt.Errorf("seal ldap bind password: %w", err)
		}
		enc = base64.StdEncoding.EncodeToString(blob)
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("save ldap settings: %w", err)
	}
	if err := writeLDAP(ctx, tx, cfg, enc); err != nil {
		_ = tx.Rollback()
		return err
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("save ldap settings: %w", err)
	}
	return nil
}

func writeLDAP(ctx context.Context, tx *sql.Tx, cfg LDAPSettings, enc string) error {
	if _, err := tx.ExecContext(ctx, `DELETE FROM settings WHERE key LIKE ?`, ldapSettingsLike); err != nil {
		return fmt.Errorf("write ldap settings: %w", err)
	}
	for _, kv := range [][2]string{
		{ldapEnabledKey, boolSetting(cfg.Enabled)}, {ldapURLKey, cfg.URL}, {ldapStartTLSKey, boolSetting(cfg.StartTLS)},
		{ldapInsecureKey, boolSetting(cfg.InsecureSkipVerify)}, {ldapCAKey, cfg.CAPEM}, {ldapBindDNKey, cfg.BindDN},
		{ldapPasswordKey, enc}, {ldapBaseDNKey, cfg.BaseDN}, {ldapFilterKey, cfg.UserFilter},
		{ldapAdminKey, cfg.AdminGroupDN}, {ldapViewerKey, cfg.ViewerGroupDN}, {ldapSessionHKey, strconv.Itoa(cfg.SessionHours)},
	} {
		if _, err := tx.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
			ON CONFLICT (key) DO UPDATE SET value = excluded.value`, kv[0], kv[1]); err != nil {
			return fmt.Errorf("write %s: %w", kv[0], err)
		}
	}
	return nil
}

func boolSetting(b bool) string {
	if b {
		return "1"
	}
	return "0"
}
