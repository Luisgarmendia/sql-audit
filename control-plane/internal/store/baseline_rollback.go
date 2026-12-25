package store

import (
	"bytes"
	"encoding/json"
	"fmt"
	"regexp"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

var permissionNamePattern = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9_]*(?:[ ][A-Za-z][A-Za-z0-9_]*)*$`)

type jsonObject map[string]any

func parseJSONObject(s string) (jsonObject, bool) {
	dec := json.NewDecoder(bytes.NewBufferString(s))
	dec.UseNumber()
	var obj jsonObject
	if err := dec.Decode(&obj); err != nil || obj == nil {
		return nil, false
	}
	return obj, true
}

func objString(obj jsonObject, key string) (string, bool) {
	v, ok := obj[key]
	if !ok || v == nil {
		return "", false
	}
	s, ok := v.(string)
	return s, ok
}

func objBool(obj jsonObject, key string) (bool, bool) {
	v, ok := obj[key]
	if !ok || v == nil {
		return false, false
	}
	b, ok := v.(bool)
	return b, ok
}

func objInt(obj jsonObject, key string) (int64, bool) {
	v, ok := obj[key]
	if !ok || v == nil {
		return 0, false
	}
	switch n := v.(type) {
	case json.Number:
		i, err := n.Int64()
		return i, err == nil
	case float64:
		return int64(n), n == float64(int64(n))
	}
	return 0, false
}

func bracketIdent(s string) string {
	return "[" + strings.ReplaceAll(s, "]", "]]") + "]"
}

func sqlString(s string) string {
	return "N'" + strings.ReplaceAll(s, "'", "''") + "'"
}

// parseStringTuple decodes a JSON array of exactly n strings.
func parseStringTuple(s string, n int) ([]string, bool) {
	var parts []any
	if err := json.Unmarshal([]byte(s), &parts); err != nil || len(parts) != n {
		return nil, false
	}
	out := make([]string, n)
	for i, p := range parts {
		v, ok := p.(string)
		if !ok || v == "" {
			return nil, false
		}
		out[i] = v
	}
	return out, true
}

// parsePermissionTuple decodes [grantee, class, permission, major_id, minor_id].
func parsePermissionTuple(s string) (grantee, class, permission string, ok bool) {
	var parts []json.RawMessage
	if err := json.Unmarshal([]byte(s), &parts); err != nil || len(parts) != 5 {
		return "", "", "", false
	}
	var g, c, p string
	if json.Unmarshal(parts[0], &g) != nil || json.Unmarshal(parts[1], &c) != nil || json.Unmarshal(parts[2], &p) != nil {
		return "", "", "", false
	}
	var major, minor int64
	if json.Unmarshal(parts[3], &major) != nil || json.Unmarshal(parts[4], &minor) != nil {
		return "", "", "", false
	}
	if g == "" || c == "" || p == "" {
		return "", "", "", false
	}
	return g, c, p, true
}

func permissionAction(state string) (verb string, withGrant bool, ok bool) {
	switch strings.ToUpper(strings.ReplaceAll(strings.TrimSpace(state), " ", "_")) {
	case "GRANT":
		return "GRANT", false, true
	case "GRANT_WITH_GRANT_OPTION":
		return "GRANT", true, true
	case "DENY":
		return "DENY", false, true
	case "REVOKE":
		return "REVOKE", false, true
	}
	return "", false, false
}

func permissionStatement(prefix, verb, permission, grantee string, withGrant bool) string {
	if verb == "REVOKE" {
		return prefix + "REVOKE " + permission + " FROM " + bracketIdent(grantee) + ";"
	}
	stmt := prefix + verb + " " + permission + " TO " + bracketIdent(grantee)
	if withGrant {
		stmt += " WITH GRANT OPTION"
	}
	return stmt + ";"
}

// serverConfigRollback builds the rollback of one sys.configurations option.
// advanced is only true when it is known (baseline is_advanced or statement).
func serverConfigRollback(option, value string, advanced bool) *string {
	if strings.TrimSpace(option) == "" {
		return nil
	}
	stmt := "EXEC sp_configure " + sqlString(option) + ", " + value + "; RECONFIGURE;"
	if advanced {
		stmt = "EXEC sp_configure N'show advanced options', 1; RECONFIGURE; " + stmt
	}
	return &stmt
}

// validIdentifierName rejects empty, control-character or overlong SQL
// identifiers. Brackets and Unicode are allowed; bracketIdent quotes them.
func validIdentifierName(s string) bool {
	if strings.TrimSpace(s) == "" || !utf8.ValidString(s) || utf8.RuneCountInString(s) > 128 {
		return false
	}
	for _, r := range s {
		if unicode.IsControl(r) {
			return false
		}
	}
	return true
}

// objectPermissionTarget reads schema, object and optional column from a
// db_permissions value; absent or invalid fields keep rollback null.
func objectPermissionTarget(obj jsonObject) (schema, object, column string, ok bool) {
	if obj == nil {
		return "", "", "", false
	}
	schema, ok = objString(obj, "schema")
	if !ok || !validIdentifierName(schema) {
		return "", "", "", false
	}
	object, ok = objString(obj, "object")
	if !ok || !validIdentifierName(object) {
		return "", "", "", false
	}
	if raw, exists := obj["column"]; exists && raw != nil {
		column, ok = raw.(string)
		if !ok {
			return "", "", "", false
		}
		if column != "" && !validIdentifierName(column) {
			return "", "", "", false
		}
	}
	return schema, object, column, true
}

func objectPermissionStatement(target, verb, permission, grantee string, withGrant bool) string {
	if verb == "REVOKE" {
		return "REVOKE " + permission + " ON " + target + " FROM " + bracketIdent(grantee) + ";"
	}
	stmt := verb + " " + permission + " ON " + target + " TO " + bracketIdent(grantee)
	if withGrant {
		stmt += " WITH GRANT OPTION"
	}
	return stmt + ";"
}

// objectPermissionRollback builds the rollback for an OBJECT_OR_COLUMN
// permission. Added grants are revoked; removed grants restore the before
// state; a state change revokes and restores the before state. Missing
// schema/object (or malformed fields) return nil, never a guessed statement.
func objectPermissionRollback(permission, grantee string, before, after *string,
	beforeObj, afterObj jsonObject, beforeOK, afterOK bool) *string {
	text := func(s string) *string { return &s }
	schema, object, column := "", "", ""
	identity := false
	if beforeOK {
		s, o, c, ok := objectPermissionTarget(beforeObj)
		if ok {
			schema, object, column, identity = s, o, c, true
		}
	}
	if afterOK {
		s, o, c, ok := objectPermissionTarget(afterObj)
		if ok {
			if identity && (s != schema || o != object || c != column) {
				return nil
			}
			schema, object, column, identity = s, o, c, true
		}
	}
	if !identity {
		return nil
	}
	target := "OBJECT::" + bracketIdent(schema) + "." + bracketIdent(object)
	if column != "" {
		target += " (" + bracketIdent(column) + ")"
	}
	status := func(ok bool, obj jsonObject) (string, string, bool, bool) {
		if !ok {
			return "", "", false, false
		}
		state, _ := objString(obj, "state")
		verb, withGrant, valid := permissionAction(state)
		return state, verb, withGrant, valid
	}
	if before == nil {
		if after == nil {
			return nil
		}
		_, verb, _, valid := status(afterOK, afterObj)
		if !valid || verb == "REVOKE" {
			return nil
		}
		return text(objectPermissionStatement(target, "REVOKE", permission, grantee, false))
	}
	_, beforeVerb, beforeGrant, beforeValid := status(beforeOK, beforeObj)
	if !beforeValid {
		return nil
	}
	if after == nil {
		return text(objectPermissionStatement(target, beforeVerb, permission, grantee, beforeGrant))
	}
	_, afterVerb, afterGrant, afterValid := status(afterOK, afterObj)
	if !afterValid {
		return nil
	}
	if beforeVerb == afterVerb && beforeGrant == afterGrant {
		return nil
	}
	revoke := objectPermissionStatement(target, "REVOKE", permission, grantee, false)
	restore := objectPermissionStatement(target, beforeVerb, permission, grantee, beforeGrant)
	return text(revoke + " " + restore)
}

// BaselineRollback derives the T-SQL that restores the before state of a
// change. It never invents a value: unknown or malformed encodings return nil.
func BaselineRollback(section, databaseName, key string, before, after *string) *string {
	beforeObj, beforeOK := jsonObject(nil), false
	if before != nil {
		beforeObj, beforeOK = parseJSONObject(*before)
	}
	afterObj, afterOK := jsonObject(nil), false
	if after != nil {
		afterObj, afterOK = parseJSONObject(*after)
	}
	text := func(s string) *string { return &s }

	switch section {
	case "server_config":
		if !beforeOK {
			return nil
		}
		value, ok := objInt(beforeObj, "value")
		if !ok || strings.TrimSpace(key) == "" {
			return nil
		}
		advanced, known := objBool(beforeObj, "is_advanced")
		if !known {
			return nil
		}
		return serverConfigRollback(key, strconv.FormatInt(value, 10), advanced)
	case "databases":
		if !beforeOK || !afterOK {
			return nil
		}
		var stmts []string
		dbName := databaseName
		if dbName == "" {
			dbName = key
		}
		for _, prop := range []struct {
			field, option string
		}{
			{"trustworthy", "TRUSTWORTHY"},
			{"db_chaining", "DB_CHAINING"},
			{"auto_close", "AUTO_CLOSE"},
			{"read_only", "READ_ONLY"},
		} {
			b, ok := objBool(beforeObj, prop.field)
			if !ok {
				continue
			}
			a, aok := objBool(afterObj, prop.field)
			if aok && a == b {
				continue
			}
			state := "OFF"
			if b {
				state = "ON"
			}
			stmts = append(stmts, "ALTER DATABASE "+bracketIdent(dbName)+" SET "+prop.option+" "+state+";")
		}
		if len(stmts) == 0 {
			return nil
		}
		return text(strings.Join(stmts, " "))
	case "server_roles", "db_roles":
		role, member := "", ""
		if k, ok := parseStringTuple(key, 2); ok {
			role, member = k[0], k[1]
		} else if beforeOK {
			role, _ = objString(beforeObj, "role")
			member, _ = objString(beforeObj, "member")
		}
		if (role == "" || member == "") && afterOK {
			if role == "" {
				role, _ = objString(afterObj, "role")
			}
			if member == "" {
				member, _ = objString(afterObj, "member")
			}
		}
		if role == "" || member == "" {
			return nil
		}
		// Added item: undo by removing it. Removed item: undo by adding it.
		verb := "DROP"
		if before == nil && after != nil {
			verb = "DROP"
		} else if after == nil && before != nil {
			verb = "ADD"
		} else {
			return nil
		}
		if section == "server_roles" {
			return text("ALTER SERVER ROLE " + bracketIdent(role) + " " + verb + " MEMBER " + bracketIdent(member) + ";")
		}
		if strings.TrimSpace(databaseName) == "" {
			return nil
		}
		return text("USE " + bracketIdent(databaseName) + "; ALTER ROLE " + bracketIdent(role) + " " + verb + " MEMBER " + bracketIdent(member) + ";")
	case "server_permissions", "db_permissions":
		var grantee, class, permission, state string
		if beforeOK {
			grantee, _ = objString(beforeObj, "grantee")
			class, _ = objString(beforeObj, "class")
			permission, _ = objString(beforeObj, "permission")
			state, _ = objString(beforeObj, "state")
		}
		if (grantee == "" || class == "" || permission == "") && afterOK {
			if grantee == "" {
				grantee, _ = objString(afterObj, "grantee")
			}
			if class == "" {
				class, _ = objString(afterObj, "class")
			}
			if permission == "" {
				permission, _ = objString(afterObj, "permission")
			}
		}
		if kg, kc, kp, ok := parsePermissionTuple(key); ok {
			if grantee == "" {
				grantee = kg
			}
			if class == "" {
				class = kc
			}
			if permission == "" {
				permission = kp
			}
		}
		if grantee == "" || class == "" || permission == "" || !permissionNamePattern.MatchString(permission) ||
			!validIdentifierName(grantee) {
			return nil
		}
		class = strings.ToUpper(strings.TrimSpace(class))
		prefix := ""
		switch section {
		case "server_permissions":
			if class != "SERVER" {
				return nil
			}
		case "db_permissions":
			if class == "OBJECT_OR_COLUMN" {
				return objectPermissionRollback(permission, grantee, before, after, beforeObj, afterObj, beforeOK, afterOK)
			}
			if class != "DATABASE" || strings.TrimSpace(databaseName) == "" {
				return nil
			}
			prefix = "USE " + bracketIdent(databaseName) + "; "
		}
		if before == nil {
			// Added permission: undo by revoking it.
			if after == nil {
				return nil
			}
			return text(permissionStatement(prefix, "REVOKE", permission, grantee, false))
		}
		verb, withGrant, ok := permissionAction(state)
		if !ok {
			return nil
		}
		restore := permissionStatement(prefix, verb, permission, grantee, withGrant)
		if after != nil && afterOK {
			afterState, _ := objString(afterObj, "state")
			if av, aw, aok := permissionAction(afterState); aok && (av != verb || aw != withGrant) {
				revoke := permissionStatement(prefix, "REVOKE", permission, grantee, false)
				restoreWithoutPrefix := permissionStatement("", verb, permission, grantee, withGrant)
				if prefix != "" {
					restore = restoreWithoutPrefix
				}
				return text(revoke + " " + restore)
			}
		}
		return text(restore)
	}
	return nil
}

// BaselineChangeLine is the one-line summary of a change used in notifications:
// "section · database · key: before → after (rollback)". It resolves
// SQLAUDIT_LANG; use BaselineChangeLineLang to select the language explicitly.
func BaselineChangeLine(c BaselineChange) string {
	return BaselineChangeLineLang(i18n.FromEnv(), c)
}

// BaselineChangeLineLang is BaselineChangeLine with operator text in lang.
func BaselineChangeLineLang(lang i18n.Lang, c BaselineChange) string {
	base := c.DatabaseName
	if base == "" {
		base = i18n.Pick(lang, "servidor", "server")
	}
	before, after := "—", "—"
	if c.Before != nil {
		before = *c.Before
	}
	if c.After != nil {
		after = *c.After
	}
	rb := c.Rollback
	if rb == nil {
		rb = BaselineRollback(c.Section, c.DatabaseName, c.Key, c.Before, c.After)
	}
	rollback := i18n.Pick(lang, "sin rollback automático", "no automatic rollback")
	if rb != nil {
		rollback = strings.ReplaceAll(*rb, "\n", " ")
	}
	return fmt.Sprintf("%s · %s · %s: %s → %s (%s)", c.Section, base, c.Key, before, after, rollback)
}
