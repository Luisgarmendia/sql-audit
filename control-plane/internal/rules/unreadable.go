package rules

import (
	"context"
	"slices"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// unreadableAction is the action the agent gives a record whose action or result
// it could not read. It sends success true when the result is unknown.
const unreadableAction = "UNREADABLE_RECORD"

// sensitiveTemplates are the templates about logins, permissions and audit
// changes that select by action. newhost is not one: it learns from readable
// logins only.
var sensitiveTemplates = []string{"sa", "sysadmin", "login", "audit", "bfok", "ssms"}

// withUnreadable returns r and, when r watches a sensitive action by name, a
// second form of it that matches the unreadable records of the same events:
// every other filter and condition of the rule still applies. A rule without an
// action filter already matches them, and one asking for failures never does.
func withUnreadable(r store.AlarmRule) []store.AlarmRule {
	matching := []store.AlarmRule{r}
	f := r.Filter
	if (f.Action == "" && f.ActionMatch == nil) || (f.Success != nil && !*f.Success) || f.Action == "LOGIN_FAILED" {
		return matching
	}
	var categories []string
	if t, ok := FindTemplate(r.TemplateID); ok {
		if !slices.Contains(sensitiveTemplates, t.ID) {
			return matching
		}
		categories = t.Categories
	} else {
		// A custom rule says what it watches by one plain action.
		switch strings.ToUpper(f.Action) {
		case "LOGIN_SUCCEEDED":
			categories = []string{"login"}
		case "GRANT", "REVOKE", "DENY", "ADD_MEMBER", "DROP_MEMBER":
			categories = []string{"permission"}
		default:
			return matching
		}
	}
	u := r
	u.Filter.Action, u.Filter.ActionMatch = unreadableAction, nil
	if u.Filter.Category == "" && u.Filter.CategoryMatch == nil {
		u.Filter.CategoryMatch = oneOf(categories...)
	}
	return append(matching, u)
}

// countGroups adds up the groups of every form of a rule. The forms never match
// the same event.
func (e *Engine) countGroups(ctx context.Context, matching []store.AlarmRule, from, to time.Time) ([]store.GroupCount, error) {
	var out []store.GroupCount
	at := map[string]int{}
	for _, r := range matching {
		groups, err := e.store.CountGroupsFrom(ctx, r, from, to, 1)
		if err != nil {
			return nil, err
		}
		for _, g := range groups {
			i, ok := at[g.Key]
			if !ok {
				at[g.Key] = len(out)
				out = append(out, g)
				continue
			}
			out[i].Count += g.Count
			if g.LastEventAt.After(out[i].LastEventAt) {
				out[i].LastEventAt = g.LastEventAt
			}
		}
	}
	return out, nil
}

func (e *Engine) firstGroupEvent(ctx context.Context, matching []store.AlarmRule, key string, from, to time.Time) (time.Time, error) {
	var first time.Time
	for _, r := range matching {
		at, err := e.store.FirstGroupEvent(ctx, r, key, from, to)
		if err != nil {
			return time.Time{}, err
		}
		if !at.IsZero() && (first.IsZero() || at.Before(first)) {
			first = at
		}
	}
	return first, nil
}

func (e *Engine) cover(ctx context.Context, matching []store.AlarmRule, incidentID, key string, from, to time.Time) error {
	for _, r := range matching {
		if err := e.store.CoverIncident(ctx, r, incidentID, key, from, to); err != nil {
			return err
		}
	}
	return nil
}
