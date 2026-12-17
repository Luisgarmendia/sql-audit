package store

import (
	"bytes"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
)

// maxAlarmInValues caps the values of an in operator in an alarm filter.
const maxAlarmInValues = 20

// AlarmTextOp is the operator object of a text filter value. Exactly one
// field is set.
type AlarmTextOp struct {
	Eq       *string  `json:"eq,omitempty"`
	Contains *string  `json:"contains,omitempty"`
	Prefix   *string  `json:"prefix,omitempty"`
	Ne       *string  `json:"ne,omitempty"`
	In       []string `json:"in,omitempty"`
}

// AlarmTextMatch is a text filter value: a plain string (case-insensitive
// equality) or an operator object.
type AlarmTextMatch struct {
	Value string
	Op    *AlarmTextOp
}

// MarshalJSON encodes the match as its plain string or operator object.
func (m AlarmTextMatch) MarshalJSON() ([]byte, error) {
	if m.Op == nil {
		return json.Marshal(m.Value)
	}
	return json.Marshal(m.Op)
}

// UnmarshalJSON decodes a plain string or an operator object.
func (m *AlarmTextMatch) UnmarshalJSON(data []byte) error {
	v, _, err := parseAlarmText(data)
	if err != nil {
		return err
	}
	*m = v
	return nil
}

// parseAlarmText decodes a text filter value, reporting whether it was an
// operator object.
func parseAlarmText(data []byte) (AlarmTextMatch, bool, error) {
	trimmed := bytes.TrimSpace(data)
	if string(trimmed) == "null" {
		return AlarmTextMatch{}, false, fmt.Errorf("must be a string or an operator object")
	}
	var plain string
	if err := json.Unmarshal(trimmed, &plain); err == nil {
		return AlarmTextMatch{Value: plain}, false, nil
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(trimmed, &raw); err != nil {
		return AlarmTextMatch{}, false, fmt.Errorf("must be a string or an operator object")
	}
	op := &AlarmTextOp{}
	keys := make([]string, 0, len(raw))
	for k := range raw {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, name := range keys {
		val := raw[name]
		switch name {
		case "eq", "contains", "prefix", "ne":
			if string(bytes.TrimSpace(val)) == "null" {
				return AlarmTextMatch{}, true, fmt.Errorf("operator %q must be a string", name)
			}
			var v string
			if err := json.Unmarshal(val, &v); err != nil {
				return AlarmTextMatch{}, true, fmt.Errorf("operator %q must be a string", name)
			}
			switch name {
			case "eq":
				op.Eq = &v
			case "contains":
				op.Contains = &v
			case "prefix":
				op.Prefix = &v
			case "ne":
				op.Ne = &v
			}
		case "in":
			if string(bytes.TrimSpace(val)) == "null" {
				return AlarmTextMatch{}, true, fmt.Errorf("operator %q must be an array of strings", name)
			}
			var vs []string
			if err := json.Unmarshal(val, &vs); err != nil {
				return AlarmTextMatch{}, true, fmt.Errorf("operator %q must be an array of strings", name)
			}
			op.In = vs
		default:
			return AlarmTextMatch{}, true, fmt.Errorf("unknown operator %q", name)
		}
	}
	return AlarmTextMatch{Op: op}, true, nil
}

// AlarmFilter selects the events an alarm rule counts. Zero fields match
// everything. The plain string fields keep their legacy exact-match meaning;
// the *Match fields are the case-insensitive operator form of the same keys.
type AlarmFilter struct {
	Category string `json:"category,omitempty"`
	Action   string `json:"action,omitempty"`
	Success  *bool  `json:"success,omitempty"`
	Instance string `json:"instance,omitempty"`
	Database string `json:"database,omitempty"`

	Object      *AlarmTextMatch `json:"object,omitempty"`
	Application *AlarmTextMatch `json:"application,omitempty"`
	Principal   *AlarmTextMatch `json:"principal,omitempty"`
	ClientHost  *AlarmTextMatch `json:"client_host,omitempty"`
	Statement   *AlarmTextMatch `json:"statement,omitempty"`

	CategoryMatch *AlarmTextMatch `json:"-"`
	ActionMatch   *AlarmTextMatch `json:"-"`
	InstanceMatch *AlarmTextMatch `json:"-"`
	DatabaseMatch *AlarmTextMatch `json:"-"`

	invalid string
}

func (f *AlarmFilter) setInvalid(key string, err error) {
	if f.invalid == "" {
		f.invalid = fmt.Sprintf("filter key %q: %v", key, err)
	}
}

// UnmarshalJSON decodes the filter object. Shape errors are recorded and
// reported by validateAlarmFilter so the caller always sees the offending key.
func (f *AlarmFilter) UnmarshalJSON(data []byte) error {
	*f = AlarmFilter{}
	if string(bytes.TrimSpace(data)) == "null" {
		return nil
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(data, &raw); err != nil {
		f.invalid = "filter must be an object"
		return nil
	}
	keys := make([]string, 0, len(raw))
	for k := range raw {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, key := range keys {
		val := raw[key]
		switch key {
		case "category", "action", "instance", "database":
			m, isOp, err := parseAlarmText(val)
			if err != nil {
				f.setInvalid(key, err)
				continue
			}
			if isOp {
				switch key {
				case "category":
					f.CategoryMatch = &m
				case "action":
					f.ActionMatch = &m
				case "instance":
					f.InstanceMatch = &m
				case "database":
					f.DatabaseMatch = &m
				}
				continue
			}
			switch key {
			case "category":
				f.Category = m.Value
			case "action":
				f.Action = m.Value
			case "instance":
				f.Instance = m.Value
			case "database":
				f.Database = m.Value
			}
		case "object", "application", "principal", "client_host", "statement":
			m, _, err := parseAlarmText(val)
			if err != nil {
				f.setInvalid(key, err)
				continue
			}
			switch key {
			case "object":
				f.Object = &m
			case "application":
				f.Application = &m
			case "principal":
				f.Principal = &m
			case "client_host":
				f.ClientHost = &m
			case "statement":
				f.Statement = &m
			}
		case "success":
			if string(bytes.TrimSpace(val)) == "null" {
				f.setInvalid(key, fmt.Errorf("must be a boolean"))
				continue
			}
			var b bool
			if err := json.Unmarshal(val, &b); err != nil {
				f.setInvalid(key, fmt.Errorf("must be a boolean"))
				continue
			}
			f.Success = &b
		default:
			f.setInvalid(key, fmt.Errorf("unknown key"))
		}
	}
	return nil
}

// MarshalJSON encodes the plain and operator forms under their shared keys.
func (f AlarmFilter) MarshalJSON() ([]byte, error) {
	m := make(map[string]any, 14)
	add := func(key, plain string, match *AlarmTextMatch) {
		if match != nil {
			m[key] = match
			return
		}
		if plain != "" {
			m[key] = plain
		}
	}
	add("category", f.Category, f.CategoryMatch)
	add("action", f.Action, f.ActionMatch)
	add("instance", f.Instance, f.InstanceMatch)
	add("database", f.Database, f.DatabaseMatch)
	if f.Success != nil {
		m["success"] = *f.Success
	}
	if f.Object != nil {
		m["object"] = f.Object
	}
	if f.Application != nil {
		m["application"] = f.Application
	}
	if f.Principal != nil {
		m["principal"] = f.Principal
	}
	if f.ClientHost != nil {
		m["client_host"] = f.ClientHost
	}
	if f.Statement != nil {
		m["statement"] = f.Statement
	}
	return json.Marshal(m)
}

func validateAlarmFilter(f AlarmFilter) error {
	if f.invalid != "" {
		return fmt.Errorf("%w: %s", ErrInvalidAlarmRule, f.invalid)
	}
	if f.Category != "" && !validAlarmCategory(f.Category) {
		return fmt.Errorf("%w: category %q not allowed", ErrInvalidAlarmRule, f.Category)
	}
	matches := []struct {
		key string
		m   *AlarmTextMatch
	}{
		{"object", f.Object},
		{"application", f.Application},
		{"principal", f.Principal},
		{"client_host", f.ClientHost},
		{"statement", f.Statement},
		{"category", f.CategoryMatch},
		{"action", f.ActionMatch},
		{"instance", f.InstanceMatch},
		{"database", f.DatabaseMatch},
	}
	for _, x := range matches {
		if err := validateAlarmTextMatch(x.key, x.m); err != nil {
			return err
		}
	}
	legacy := []struct {
		key   string
		plain string
		m     *AlarmTextMatch
	}{
		{"category", f.Category, f.CategoryMatch},
		{"action", f.Action, f.ActionMatch},
		{"instance", f.Instance, f.InstanceMatch},
		{"database", f.Database, f.DatabaseMatch},
	}
	for _, x := range legacy {
		if x.plain != "" && x.m != nil {
			return fmt.Errorf("%w: filter key %q: set once", ErrInvalidAlarmRule, x.key)
		}
	}
	return nil
}

func validateAlarmTextMatch(key string, m *AlarmTextMatch) error {
	if m == nil || m.Op == nil {
		return nil
	}
	op := m.Op
	n := 0
	for _, set := range []bool{op.Eq != nil, op.Contains != nil, op.Prefix != nil, op.Ne != nil, op.In != nil} {
		if set {
			n++
		}
	}
	if n != 1 {
		return fmt.Errorf("%w: filter key %q: exactly one of eq, contains, prefix, ne, in is required", ErrInvalidAlarmRule, key)
	}
	if op.In != nil {
		if len(op.In) == 0 {
			return fmt.Errorf("%w: filter key %q: in needs at least one value", ErrInvalidAlarmRule, key)
		}
		if len(op.In) > maxAlarmInValues {
			return fmt.Errorf("%w: filter key %q: in accepts at most %d values", ErrInvalidAlarmRule, key, maxAlarmInValues)
		}
		for _, v := range op.In {
			if v == "" {
				return fmt.Errorf("%w: filter key %q: in values must not be empty", ErrInvalidAlarmRule, key)
			}
		}
	}
	return nil
}

// alarmTextColumn folds a nullable text column for case-insensitive matching.
func alarmTextColumn(column string) string {
	return unicodeFoldExpr("COALESCE(" + column + ", '')")
}

func addAlarmTextCondition(conds []string, args []any, column string, m *AlarmTextMatch) ([]string, []any) {
	if m == nil {
		return conds, args
	}
	col := alarmTextColumn(column)
	add := func(cond string, v any) {
		conds = append(conds, cond)
		args = append(args, v)
	}
	if m.Op == nil {
		if m.Value == "" {
			return conds, args
		}
		add(col+" = ?", strings.ToLower(m.Value))
		return conds, args
	}
	op := m.Op
	switch {
	case op.Eq != nil:
		add(col+" = ?", strings.ToLower(*op.Eq))
	case op.Contains != nil:
		add(col+` LIKE ? ESCAPE '\'`, "%"+escapeLike(strings.ToLower(*op.Contains))+"%")
	case op.Prefix != nil:
		add(col+` LIKE ? ESCAPE '\'`, escapeLike(strings.ToLower(*op.Prefix))+"%")
	case op.Ne != nil:
		add(col+" <> ?", strings.ToLower(*op.Ne))
	case op.In != nil:
		placeholders := make([]string, len(op.In))
		for i, v := range op.In {
			placeholders[i] = "?"
			args = append(args, strings.ToLower(v))
		}
		conds = append(conds, col+" IN ("+strings.Join(placeholders, ", ")+")")
	}
	return conds, args
}

// alarmFilterConditions builds the WHERE conditions for an alarm filter. It is
// shared by alarm evaluation and the preview endpoint.
func alarmFilterConditions(f AlarmFilter) ([]string, []any) {
	var conds []string
	var args []any
	addExact := func(column, v string) {
		if v != "" {
			conds = append(conds, column+" = ?")
			args = append(args, v)
		}
	}
	addExact("category", f.Category)
	addExact("action", f.Action)
	if f.Success != nil {
		success := 0
		if *f.Success {
			success = 1
		}
		conds = append(conds, "success = ?")
		args = append(args, success)
	}
	addExact("instance_id", f.Instance)
	addExact("database_name", f.Database)
	conds, args = addAlarmTextCondition(conds, args, "object_name", f.Object)
	conds, args = addAlarmTextCondition(conds, args, "application_name", f.Application)
	conds, args = addAlarmTextCondition(conds, args, "principal", f.Principal)
	conds, args = addAlarmTextCondition(conds, args, "client_host", f.ClientHost)
	conds, args = addAlarmTextCondition(conds, args, "statement", f.Statement)
	conds, args = addAlarmTextCondition(conds, args, "category", f.CategoryMatch)
	conds, args = addAlarmTextCondition(conds, args, "action", f.ActionMatch)
	conds, args = addAlarmTextCondition(conds, args, "instance_id", f.InstanceMatch)
	conds, args = addAlarmTextCondition(conds, args, "database_name", f.DatabaseMatch)
	return conds, args
}
