package factory

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	defaultSQLServerPort = 1433
	defaultCategories    = "login,permission,ddl"
	maxInstanceIDLen     = 64
	maxAuditPathLen      = 260
)

// Instance is the full stored instance record (an alias for
// store.InstanceRecord so the store and factory share one type).
type Instance = store.InstanceRecord

// InstanceInput is the operator's registration input for a SQL Server
// instance. ID may be empty, in which case a slug is derived from Name.
// Categories is a CSV list; empty selects login,permission,ddl.
type InstanceInput struct {
	ID          string
	Name        string
	Engine      string
	Host        string
	Port        int
	Environment string
	SQLUsername string
	SQLPassword string
	Categories  string
	// AuditPath is the SQL Server audit folder (optional). SQLAuth is windows
	// or sql; empty defaults to windows without SQLUsername, else sql.
	AuditPath string
	SQLAuth   string
}

// UpdateInput is a partial change set for an existing instance. A nil field
// leaves the stored value unchanged; Categories is a CSV list.
type UpdateInput struct {
	Name        *string
	Host        *string
	Port        *int
	Environment *string
	SQLUsername *string
	SQLPassword *string
	Categories  *string
	AuditPath   *string
	SQLAuth     *string
}

// ValidationError reports operator input that failed validation; callers map it
// to a client error rather than a server failure.
type ValidationError struct{ Err error }

func (e *ValidationError) Error() string { return e.Err.Error() }
func (e *ValidationError) Unwrap() error { return e.Err }

var allowedCategories = map[string]bool{
	"login":      true,
	"permission": true,
	"ddl":        true,
	"dml":        true,
	"admin":      true,
}

// Register validates in, encrypts the SQL password with masterKey and stores
// the instance. A duplicate id is rejected atomically with store.ErrInstanceExists. Passwords are never included in
// returned errors.
func Register(ctx context.Context, st *store.Store, masterKey []byte, in InstanceInput) (Instance, error) {
	if err := checkMasterKey(masterKey); err != nil {
		return Instance{}, err
	}
	norm, err := validateInput(in)
	if err != nil {
		return Instance{}, &ValidationError{Err: err}
	}

	var enc []byte
	if norm.SQLPassword != "" {
		plaintext := []byte(norm.SQLPassword)
		enc, err = sealSecret(masterKey, plaintext)
		clear(plaintext)
		if err != nil {
			return Instance{}, fmt.Errorf("register instance %s: encrypt sql password: %w", norm.ID, err)
		}
	}
	now := time.Now().UTC()
	inst := Instance{
		ID:             norm.ID,
		Name:           norm.Name,
		Engine:         norm.Engine,
		Host:           norm.Host,
		Port:           norm.Port,
		Environment:    norm.Environment,
		SQLUsername:    norm.SQLUsername,
		SQLPasswordEnc: enc,
		Categories:     norm.Categories,
		AuditPath:      norm.AuditPath,
		SQLAuth:        norm.SQLAuth,
		CreatedAt:      now,
		UpdatedAt:      now,
	}
	if err := st.CreateInstance(ctx, inst); err != nil {
		return Instance{}, fmt.Errorf("register instance %s: %w", norm.ID, err)
	}
	return inst, nil
}

// Update validates patch, merges it onto the stored instance and saves it.
// The instance id, engine and created_at never change. A missing id returns an
// error wrapping sql.ErrNoRows. An omitted or empty SQLPassword keeps the
// stored ciphertext; switching SQLAuth to windows clears the SQL username and
// stored password. Passwords are never included in returned errors.
func Update(ctx context.Context, st *store.Store, masterKey []byte, id string, patch UpdateInput) (Instance, error) {
	if err := checkMasterKey(masterKey); err != nil {
		return Instance{}, err
	}
	current, err := st.GetInstance(ctx, id)
	if err != nil {
		return Instance{}, fmt.Errorf("update instance %s: %w", id, err)
	}

	merged := InstanceInput{
		ID:          current.ID,
		Name:        current.Name,
		Engine:      current.Engine,
		Host:        current.Host,
		Port:        current.Port,
		Environment: current.Environment,
		SQLUsername: current.SQLUsername,
		Categories:  current.Categories,
		AuditPath:   current.AuditPath,
		SQLAuth:     current.SQLAuth,
	}
	if patch.Name != nil {
		merged.Name = *patch.Name
	}
	if patch.Host != nil {
		merged.Host = *patch.Host
	}
	if patch.Port != nil {
		merged.Port = *patch.Port
	}
	if patch.Environment != nil {
		merged.Environment = *patch.Environment
	}
	if patch.SQLUsername != nil {
		merged.SQLUsername = *patch.SQLUsername
	}
	if patch.Categories != nil {
		merged.Categories = *patch.Categories
	}
	if patch.AuditPath != nil {
		merged.AuditPath = *patch.AuditPath
	}
	if patch.SQLAuth != nil {
		merged.SQLAuth = *patch.SQLAuth
	}

	clearCredentials := false
	if patch.SQLAuth != nil && strings.ToLower(strings.TrimSpace(*patch.SQLAuth)) == "windows" {
		merged.SQLUsername = ""
		clearCredentials = true
	}

	norm, err := validateInput(merged)
	if err != nil {
		return Instance{}, &ValidationError{Err: err}
	}
	if norm.SQLAuth == "sql" && strings.TrimSpace(norm.SQLUsername) == "" {
		return Instance{}, &ValidationError{Err: errors.New("sql_username is required when sql_auth is sql")}
	}

	enc := current.SQLPasswordEnc
	if clearCredentials {
		enc = nil
	} else if patch.SQLPassword != nil && *patch.SQLPassword != "" {
		plaintext := []byte(*patch.SQLPassword)
		enc, err = sealSecret(masterKey, plaintext)
		clear(plaintext)
		if err != nil {
			return Instance{}, fmt.Errorf("update instance %s: encrypt sql password: %w", norm.ID, err)
		}
	}

	updated := Instance{
		ID:             current.ID,
		Name:           norm.Name,
		Engine:         norm.Engine,
		Host:           norm.Host,
		Port:           norm.Port,
		Environment:    norm.Environment,
		SQLUsername:    norm.SQLUsername,
		SQLPasswordEnc: enc,
		Categories:     norm.Categories,
		AuditPath:      norm.AuditPath,
		SQLAuth:        norm.SQLAuth,
		CreatedAt:      current.CreatedAt,
		UpdatedAt:      time.Now().UTC(),
	}
	if err := st.SaveInstance(ctx, updated); err != nil {
		return Instance{}, fmt.Errorf("update instance %s: %w", norm.ID, err)
	}
	return updated, nil
}

func validateInput(in InstanceInput) (InstanceInput, error) {
	name := strings.TrimSpace(in.Name)
	id := in.ID
	if id == "" {
		id = slugify(name)
		if id == "" {
			return InstanceInput{}, errors.New("instance id or name is required")
		}
	} else {
		if strings.TrimSpace(id) != id {
			return InstanceInput{}, errors.New("instance id must not have surrounding whitespace")
		}
		if err := validateID(id); err != nil {
			return InstanceInput{}, err
		}
	}
	if name == "" {
		name = id
	}
	engine := strings.ToLower(strings.TrimSpace(in.Engine))
	if engine != "sqlserver" {
		return InstanceInput{}, fmt.Errorf("engine must be sqlserver, got %q", in.Engine)
	}
	host := strings.TrimSpace(in.Host)
	if host == "" {
		return InstanceInput{}, errors.New("host must not be empty")
	}
	port := in.Port
	if port == 0 {
		port = defaultSQLServerPort
	}
	if port < 1 || port > 65535 {
		return InstanceInput{}, fmt.Errorf("port must be between 1 and 65535, got %d", port)
	}
	categories, err := normalizeCategories(in.Categories)
	if err != nil {
		return InstanceInput{}, err
	}
	auditPath := strings.TrimSpace(in.AuditPath)
	if len(auditPath) > maxAuditPathLen {
		return InstanceInput{}, fmt.Errorf("audit path longer than %d bytes", maxAuditPathLen)
	}
	if strings.IndexFunc(auditPath, func(r rune) bool { return r < ' ' || r == 0x7f || strings.ContainsRune("\"'`", r) }) >= 0 {
		return InstanceInput{}, errors.New("audit path contains control characters or quotes")
	}
	if auditPath != "" && !strings.Contains(auditPath, "*") &&
		!strings.HasSuffix(strings.ToLower(auditPath), ".sqlaudit") {
		return InstanceInput{}, errors.New("audit_path must be a file pattern such as F:\\SQLAudit\\*.sqlaudit (not just the folder)")
	}
	sqlAuth := strings.ToLower(strings.TrimSpace(in.SQLAuth))
	switch sqlAuth {
	case "":
		sqlAuth = "sql"
		if in.SQLUsername == "" {
			sqlAuth = "windows"
		}
	case "windows", "sql":
	default:
		return InstanceInput{}, fmt.Errorf("sql_auth must be windows or sql, got %q", in.SQLAuth)
	}
	return InstanceInput{
		ID:          id,
		Name:        name,
		Engine:      engine,
		Host:        host,
		Port:        port,
		Environment: strings.TrimSpace(in.Environment),
		SQLUsername: in.SQLUsername,
		SQLPassword: in.SQLPassword,
		Categories:  categories,
		AuditPath:   auditPath,
		SQLAuth:     sqlAuth,
	}, nil
}

func normalizeCategories(raw string) (string, error) {
	if strings.TrimSpace(raw) == "" {
		return defaultCategories, nil
	}
	var out []string
	seen := map[string]bool{}
	for _, part := range strings.Split(raw, ",") {
		c := strings.ToLower(strings.TrimSpace(part))
		if c == "" {
			continue
		}
		if !allowedCategories[c] {
			return "", fmt.Errorf("unknown category %q (allowed: login, permission, ddl, dml, admin)", c)
		}
		if !seen[c] {
			seen[c] = true
			out = append(out, c)
		}
	}
	if len(out) == 0 {
		return defaultCategories, nil
	}
	return strings.Join(out, ","), nil
}

// validateID restricts instance ids to characters that are safe both as a
// certificate identity and inside the generated installer scripts/file paths.
func validateID(id string) error {
	if id == "" {
		return errors.New("instance id must not be empty")
	}
	if len(id) > maxInstanceIDLen {
		return fmt.Errorf("instance id longer than %d bytes", maxInstanceIDLen)
	}
	for i, r := range id {
		isAlnum := (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9')
		if i == 0 {
			if !isAlnum {
				return fmt.Errorf("instance id %q must start with a letter or digit", id)
			}
			continue
		}
		if !isAlnum && r != '-' && r != '_' && r != '.' {
			return fmt.Errorf("instance id %q contains unsafe characters", id)
		}
	}
	return nil
}

func slugify(name string) string {
	var b strings.Builder
	lastDash := false
	for _, r := range strings.ToLower(name) {
		isAlnum := (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9')
		if isAlnum {
			b.WriteRune(r)
			lastDash = false
			continue
		}
		if b.Len() > 0 && !lastDash {
			b.WriteByte('-')
			lastDash = true
		}
	}
	slug := b.String()
	if len(slug) > maxInstanceIDLen {
		slug = slug[:maxInstanceIDLen]
	}
	return strings.Trim(slug, "-")
}
