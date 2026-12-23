package store

import (
	"bytes"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
)

// maxAlarmInValues caps the values of a list operator in an alarm filter.
const maxAlarmInValues = 20

// maxAlarmConditions caps the operator array of one text filter value.
const maxAlarmConditions = 8

// alarmTextOperatorNames lists the text operators in canonical order.
var alarmTextOperatorNames = []string{"eq", "contains", "prefix", "suffix", "ne", "in",
	"not_contains", "not_prefix", "not_suffix", "not_in", "contains_any"}

// AlarmTextOp is one operator object of a text filter value. Exactly one
// field is set.
type AlarmTextOp struct {
	Eq          *string  `json:"eq,omitempty"`
	Contains    *string  `json:"contains,omitempty"`
	Prefix      *string  `json:"prefix,omitempty"`
	Suffix      *string  `json:"suffix,omitempty"`
	Ne          *string  `json:"ne,omitempty"`
	In          []string `json:"in,omitempty"`
	NotContains *string  `json:"not_contains,omitempty"`
	NotPrefix   *string  `json:"not_prefix,omitempty"`
	NotSuffix   *string  `json:"not_suffix,omitempty"`
	NotIn       []string `json:"not_in,omitempty"`
	// ContainsAny matches text containing at least one of the values.
	ContainsAny []string `json:"contains_any,omitempty"`
}

// operators returns the names of the set operator fields, in canonical order.
func (o AlarmTextOp) operators() []string {
	set := []struct {
		name string
		on   bool
	}{
		{"eq", o.Eq != nil},
		{"contains", o.Contains != nil},
		{"prefix", o.Prefix != nil},
		{"suffix", o.Suffix != nil},
		{"ne", o.Ne != nil},
		{"in", o.In != nil},
		{"not_contains", o.NotContains != nil},
		{"not_prefix", o.NotPrefix != nil},
		{"not_suffix", o.NotSuffix != nil},
		{"not_in", o.NotIn != nil},
		{"contains_any", o.ContainsAny != nil},
	}
	var names []string
	for _, x := range set {
		if x.on {
			names = append(names, x.name)
		}
	}
	return names
}

// AlarmTextMatch is a text filter value: a plain string (case-insensitive
// equality), one operator object, or an array of 1 to 8 operator objects
// combined with AND. A negated operator matches only a present field (non-empty
// after trim) whose positive form does not match; an absent field never matches
// a negation. Positive operators treat an absent field as empty text.
type AlarmTextMatch struct {
	Value string
	Ops   []AlarmTextOp
	list  bool // the value was an operator array
}

// AllAlarmText matches text that satisfies every operator, the array form of a
// filter value. Each operator may appear once.
func AllAlarmText(ops ...AlarmTextOp) *AlarmTextMatch {
	return &AlarmTextMatch{Ops: ops, list: true}
}

// MarshalJSON encodes the match as its plain string, operator object or array.
func (m AlarmTextMatch) MarshalJSON() ([]byte, error) {
	switch {
	case m.list:
		return json.Marshal(m.Ops)
	case len(m.Ops) > 0:
		return json.Marshal(m.Ops[0])
	default:
		return json.Marshal(m.Value)
	}
}

// UnmarshalJSON decodes a plain string, an operator object or an array.
func (m *AlarmTextMatch) UnmarshalJSON(data []byte) error {
	v, _, err := parseAlarmText(data)
	if err != nil {
		return err
	}
	*m = v
	return nil
}

// parseAlarmText decodes a text filter value, reporting whether it was an
// operator object or array instead of a plain string.
func parseAlarmText(data []byte) (AlarmTextMatch, bool, error) {
	trimmed := bytes.TrimSpace(data)
	if string(trimmed) == "null" {
		return AlarmTextMatch{}, false, fmt.Errorf("must be a string, an operator object or an array of operator objects")
	}
	var plain string
	if err := json.Unmarshal(trimmed, &plain); err == nil {
		return AlarmTextMatch{Value: plain}, false, nil
	}
	var rawOp map[string]json.RawMessage
	if err := json.Unmarshal(trimmed, &rawOp); err == nil {
		op, err := parseAlarmTextOp(rawOp)
		if err != nil {
			return AlarmTextMatch{}, true, err
		}
		return AlarmTextMatch{Ops: []AlarmTextOp{op}}, true, nil
	}
	var rawList []map[string]json.RawMessage
	if err := json.Unmarshal(trimmed, &rawList); err != nil {
		return AlarmTextMatch{}, false, fmt.Errorf("must be a string, an operator object or an array of operator objects")
	}
	ops := make([]AlarmTextOp, len(rawList))
	for i, raw := range rawList {
		op, err := parseAlarmTextOp(raw)
		if err != nil {
			return AlarmTextMatch{}, true, fmt.Errorf("condition %d: %w", i+1, err)
		}
		ops[i] = op
	}
	return AlarmTextMatch{Ops: ops, list: true}, true, nil
}

// parseAlarmTextOp decodes one operator object.
func parseAlarmTextOp(raw map[string]json.RawMessage) (AlarmTextOp, error) {
	var op AlarmTextOp
	keys := make([]string, 0, len(raw))
	for k := range raw {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, name := range keys {
		val := raw[name]
		switch name {
		case "eq", "contains", "prefix", "suffix", "ne", "not_contains", "not_prefix", "not_suffix":
			if string(bytes.TrimSpace(val)) == "null" {
				return AlarmTextOp{}, fmt.Errorf("operator %q must be a string", name)
			}
			var v string
			if err := json.Unmarshal(val, &v); err != nil {
				return AlarmTextOp{}, fmt.Errorf("operator %q must be a string", name)
			}
			switch name {
			case "eq":
				op.Eq = &v
			case "contains":
				op.Contains = &v
			case "prefix":
				op.Prefix = &v
			case "suffix":
				op.Suffix = &v
			case "ne":
				op.Ne = &v
			case "not_contains":
				op.NotContains = &v
			case "not_prefix":
				op.NotPrefix = &v
			case "not_suffix":
				op.NotSuffix = &v
			}
		case "in", "not_in", "contains_any":
			if string(bytes.TrimSpace(val)) == "null" {
				return AlarmTextOp{}, fmt.Errorf("operator %q must be an array of strings", name)
			}
			var vs []string
			if err := json.Unmarshal(val, &vs); err != nil {
				return AlarmTextOp{}, fmt.Errorf("operator %q must be an array of strings", name)
			}
			switch name {
			case "in":
				op.In = vs
			case "not_in":
				op.NotIn = vs
			default:
				op.ContainsAny = vs
			}
		default:
			return AlarmTextOp{}, fmt.Errorf("unknown operator %q", name)
		}
	}
	return op, nil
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
	if m == nil || (m.Ops == nil && !m.list) {
		return nil
	}
	if m.list {
		if len(m.Ops) == 0 {
			return fmt.Errorf("%w: filter key %q: conditions must not be empty", ErrInvalidAlarmRule, key)
		}
		if len(m.Ops) > maxAlarmConditions {
			return fmt.Errorf("%w: filter key %q: at most %d conditions are allowed", ErrInvalidAlarmRule, key, maxAlarmConditions)
		}
	}
	seen := make(map[string]bool, len(m.Ops))
	for _, op := range m.Ops {
		names := op.operators()
		if len(names) != 1 {
			return fmt.Errorf("%w: filter key %q: exactly one of %s is required", ErrInvalidAlarmRule, key, strings.Join(alarmTextOperatorNames, ", "))
		}
		name := names[0]
		if seen[name] {
			return fmt.Errorf("%w: filter key %q: operator %q is repeated", ErrInvalidAlarmRule, key, name)
		}
		seen[name] = true
		switch name {
		case "in":
			if err := validateAlarmInValues(key, name, op.In); err != nil {
				return err
			}
		case "not_in":
			if err := validateAlarmInValues(key, name, op.NotIn); err != nil {
				return err
			}
		case "contains_any":
			if err := validateAlarmInValues(key, name, op.ContainsAny); err != nil {
				return err
			}
		}
	}
	return nil
}

// validateAlarmInValues checks the list of an in, not_in or contains_any operator.
func validateAlarmInValues(key, name string, values []string) error {
	if len(values) == 0 {
		return fmt.Errorf("%w: filter key %q: %s needs at least one value", ErrInvalidAlarmRule, key, name)
	}
	if len(values) > maxAlarmInValues {
		return fmt.Errorf("%w: filter key %q: %s accepts at most %d values", ErrInvalidAlarmRule, key, name, maxAlarmInValues)
	}
	for _, v := range values {
		if v == "" {
			return fmt.Errorf("%w: filter key %q: %s values must not be empty", ErrInvalidAlarmRule, key, name)
		}
	}
	return nil
}

// alarmTextColumn folds a nullable text column for case-insensitive matching.
func alarmTextColumn(column string) string {
	return unicodeFoldExpr("COALESCE(" + column + ", '')")
}

// alarmTextPresent is the SQL for a field that exists: non-empty after trim.
func alarmTextPresent(col string) string {
	return "TRIM(" + col + ") <> ''"
}

// alarmTextPlaceholders returns the placeholders and folded args of a list.
func alarmTextPlaceholders(values []string) (string, []any) {
	placeholders := make([]string, len(values))
	args := make([]any, len(values))
	for i, v := range values {
		placeholders[i] = "?"
		args[i] = strings.ToLower(v)
	}
	return strings.Join(placeholders, ", "), args
}

func addAlarmTextCondition(conds []string, args []any, column string, m *AlarmTextMatch) ([]string, []any) {
	if m == nil {
		return conds, args
	}
	col := alarmTextColumn(column)
	if len(m.Ops) == 0 {
		if m.Value == "" {
			return conds, args
		}
		return append(conds, col+" = ?"), append(args, strings.ToLower(m.Value))
	}
	for _, op := range m.Ops {
		conds, args = addAlarmTextOpCondition(conds, args, col, op)
	}
	return conds, args
}

// addAlarmTextOpCondition adds exactly one SQL condition for one operator.
// Negated operators require a present field and the absence of the positive
// match, so they never match an absent (empty) field.
func addAlarmTextOpCondition(conds []string, args []any, col string, op AlarmTextOp) ([]string, []any) {
	add := func(cond string, vs ...any) {
		conds = append(conds, cond)
		args = append(args, vs...)
	}
	negated := func(cond string, vs ...any) {
		add("("+alarmTextPresent(col)+" AND "+cond+")", vs...)
	}
	like := col + ` LIKE ? ESCAPE '\'`
	notLike := col + ` NOT LIKE ? ESCAPE '\'`
	switch {
	case op.Eq != nil:
		add(col+" = ?", strings.ToLower(*op.Eq))
	case op.Contains != nil:
		add(like, "%"+escapeLike(strings.ToLower(*op.Contains))+"%")
	case op.Prefix != nil:
		add(like, escapeLike(strings.ToLower(*op.Prefix))+"%")
	case op.Suffix != nil:
		add(like, "%"+escapeLike(strings.ToLower(*op.Suffix)))
	case op.In != nil:
		ph, vs := alarmTextPlaceholders(op.In)
		add(col+" IN ("+ph+")", vs...)
	case op.ContainsAny != nil:
		likes := make([]string, len(op.ContainsAny))
		vs := make([]any, len(op.ContainsAny))
		for i, v := range op.ContainsAny {
			likes[i] = like
			vs[i] = "%" + escapeLike(strings.ToLower(v)) + "%"
		}
		add("("+strings.Join(likes, " OR ")+")", vs...)
	case op.Ne != nil:
		negated(col+" <> ?", strings.ToLower(*op.Ne))
	case op.NotContains != nil:
		negated(notLike, "%"+escapeLike(strings.ToLower(*op.NotContains))+"%")
	case op.NotPrefix != nil:
		negated(notLike, escapeLike(strings.ToLower(*op.NotPrefix))+"%")
	case op.NotSuffix != nil:
		negated(notLike, "%"+escapeLike(strings.ToLower(*op.NotSuffix)))
	case op.NotIn != nil:
		ph, vs := alarmTextPlaceholders(op.NotIn)
		negated(col+" NOT IN ("+ph+")", vs...)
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
