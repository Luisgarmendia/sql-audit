package store

import (
	"context"
	"database/sql"
	"fmt"
	"sort"
	"strings"
	"time"
)

// DashboardAttentionLimit caps the attention items returned by the dashboard.
const DashboardAttentionLimit = 50

// AttentionItem is one finding of the dashboard attention band.
type AttentionItem struct {
	Kind         string
	Code         string
	Severity     string
	InstanceID   *string
	InstanceName *string
	Count        int64
	LastAt       *time.Time
}

// DashboardAttentionIntegrityInstance is one instance's integrity state for
// the selected range.
type DashboardAttentionIntegrityInstance struct {
	InstanceID   string
	Name         string
	LastSealAt   *time.Time
	MissingHours int64
}

// DashboardAttentionIntegrity is the integrity summary of the attention panel.
type DashboardAttentionIntegrity struct {
	LastSealAt   *time.Time
	MissingHours int64
	Instances    []DashboardAttentionIntegrityInstance
}

// DashboardAttentionDeliveries counts failed deliveries in the range.
type DashboardAttentionDeliveries struct {
	Failed       int64
	LastFailedAt *time.Time
}

// DashboardAttentionBaseline counts baseline changes in the range.
type DashboardAttentionBaseline struct {
	Changes      int64
	LastChangeAt *time.Time
}

// DashboardMaintenanceWindow is an active maintenance window at request time.
type DashboardMaintenanceWindow struct {
	ID           string
	InstanceID   *string
	InstanceName *string
	StartsAt     time.Time
	EndsAt       time.Time
	Note         string
}

// DashboardAttention carries the attention data of the dashboard. The API adds
// agent findings and integrity verification results before returning it.
type DashboardAttention struct {
	Items             []AttentionItem
	Integrity         DashboardAttentionIntegrity
	Deliveries        DashboardAttentionDeliveries
	Baseline          DashboardAttentionBaseline
	MaintenanceActive []DashboardMaintenanceWindow
}

func attentionSeverityRank(severity string) int {
	switch severity {
	case "critical":
		return 3
	case "warn":
		return 2
	case "info":
		return 1
	}
	return 0
}

func attentionPtrString(p *string) string {
	if p == nil {
		return ""
	}
	return *p
}

// SortAttentionItems orders items by severity (critical > warn > info), then
// last_at descending (nil last), with deterministic tie breakers.
func SortAttentionItems(items []AttentionItem) {
	sort.SliceStable(items, func(i, j int) bool {
		a, b := items[i], items[j]
		if ra, rb := attentionSeverityRank(a.Severity), attentionSeverityRank(b.Severity); ra != rb {
			return ra > rb
		}
		if (a.LastAt == nil) != (b.LastAt == nil) {
			return a.LastAt != nil
		}
		if a.LastAt != nil && !a.LastAt.Equal(*b.LastAt) {
			return a.LastAt.After(*b.LastAt)
		}
		if a.Kind != b.Kind {
			return a.Kind < b.Kind
		}
		if a.Code != b.Code {
			return a.Code < b.Code
		}
		if ia, ib := attentionPtrString(a.InstanceID), attentionPtrString(b.InstanceID); ia != ib {
			return ia < ib
		}
		return a.Count > b.Count
	})
}

func cloneStringPtr(p *string) *string {
	if p == nil {
		return nil
	}
	v := *p
	return &v
}

func cloneTimePtr(t *time.Time) *time.Time {
	if t == nil {
		return nil
	}
	v := *t
	return &v
}

// dashboardAttention builds the attention data available in the store package.
// Integrity verification and agent health need other packages and are added by
// the API layer.
func (s *Store) dashboardAttention(ctx context.Context, from, to, now time.Time, instanceID string) (DashboardAttention, error) {
	out := DashboardAttention{
		Items:             []AttentionItem{},
		Integrity:         DashboardAttentionIntegrity{Instances: []DashboardAttentionIntegrityInstance{}},
		MaintenanceActive: []DashboardMaintenanceWindow{},
	}

	instances, err := s.ListInstances(ctx)
	if err != nil {
		return DashboardAttention{}, err
	}
	names := make(map[string]string, len(instances))
	ids := make([]string, 0, len(instances))
	for _, in := range instances {
		names[in.ID] = in.Name
		ids = append(ids, in.ID)
	}
	eventInstances, err := s.ListIntegrityInstances(ctx)
	if err != nil {
		return DashboardAttention{}, err
	}
	for _, id := range eventInstances {
		if _, ok := names[id]; !ok {
			names[id] = id
			ids = append(ids, id)
		}
	}
	sort.Strings(ids)
	if instanceID != "" {
		if _, ok := names[instanceID]; !ok {
			ids = []string{}
		} else {
			ids = []string{instanceID}
		}
	}

	// Missing hours only count closed UTC hours: the current open hour cannot
	// be sealed yet, so cap the upper bound at its start.
	integrityTo := now.UTC().Truncate(time.Hour)
	if to.Before(integrityTo) {
		integrityTo = to
	}
	for _, id := range ids {
		seal, err := s.LatestIntegritySeal(ctx, id)
		if err != nil {
			return DashboardAttention{}, err
		}
		var lastSeal *time.Time
		if seal != nil {
			at := seal.CreatedAt
			if at.IsZero() {
				at = seal.PeriodStart
			}
			lastSeal = &at
			if out.Integrity.LastSealAt == nil || at.After(*out.Integrity.LastSealAt) {
				out.Integrity.LastSealAt = cloneTimePtr(&at)
			}
		}
		var missingHours int64
		if integrityTo.After(from) {
			missing, err := s.MissingIntegrityHours(ctx, id, from, integrityTo, 0)
			if err != nil {
				return DashboardAttention{}, err
			}
			missingHours = int64(len(missing))
		}
		out.Integrity.MissingHours += missingHours
		out.Integrity.Instances = append(out.Integrity.Instances, DashboardAttentionIntegrityInstance{
			InstanceID: id, Name: names[id], LastSealAt: cloneTimePtr(lastSeal), MissingHours: missingHours,
		})
		if missingHours > 0 {
			instID := id
			name := names[id]
			out.Items = append(out.Items, AttentionItem{
				Kind: "integrity", Code: "integrity_missing_hours", Severity: "warn",
				InstanceID: &instID, InstanceName: &name, Count: missingHours, LastAt: cloneTimePtr(lastSeal),
			})
		}
	}

	var maxDelivery sql.NullString
	if err := s.db.QueryRowContext(ctx, `SELECT COUNT(*), MAX(created_at) FROM notification_deliveries
		WHERE status = ? AND created_at >= ? AND created_at < ?`,
		DeliveryFailed, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)).Scan(&out.Deliveries.Failed, &maxDelivery); err != nil {
		return DashboardAttention{}, fmt.Errorf("dashboard attention deliveries: %w", err)
	}
	if maxDelivery.Valid && maxDelivery.String != "" {
		at, err := time.Parse(timeLayout, maxDelivery.String)
		if err != nil {
			return DashboardAttention{}, fmt.Errorf("parse dashboard last failed delivery: %w", err)
		}
		out.Deliveries.LastFailedAt = &at
	}
	if out.Deliveries.Failed > 0 {
		out.Items = append(out.Items, AttentionItem{
			Kind: "delivery", Code: "deliveries_failed", Severity: "warn",
			Count: out.Deliveries.Failed, LastAt: cloneTimePtr(out.Deliveries.LastFailedAt),
		})
	}

	baselineQuery := `SELECT COUNT(*), MAX(detected_at) FROM baseline_changes
		WHERE detected_at >= ? AND detected_at < ?`
	baselineArgs := []any{from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)}
	if instanceID != "" {
		baselineQuery += ` AND instance_id = ?`
		baselineArgs = append(baselineArgs, instanceID)
	}
	var maxChange sql.NullString
	if err := s.db.QueryRowContext(ctx, baselineQuery, baselineArgs...).Scan(&out.Baseline.Changes, &maxChange); err != nil {
		return DashboardAttention{}, fmt.Errorf("dashboard attention baseline: %w", err)
	}
	if maxChange.Valid && maxChange.String != "" {
		at, err := time.Parse(timeLayout, maxChange.String)
		if err != nil {
			return DashboardAttention{}, fmt.Errorf("parse dashboard last baseline change: %w", err)
		}
		out.Baseline.LastChangeAt = &at
	}
	if out.Baseline.Changes > 0 {
		item := AttentionItem{
			Kind: "baseline", Code: "baseline_changes", Severity: "info",
			Count: out.Baseline.Changes, LastAt: cloneTimePtr(out.Baseline.LastChangeAt),
		}
		if instanceID != "" {
			instID := instanceID
			name := names[instanceID]
			if name == "" {
				name = instanceID
			}
			item.InstanceID = &instID
			item.InstanceName = &name
		}
		out.Items = append(out.Items, item)
	}

	windows, err := s.ListMaintenanceWindows(ctx)
	if err != nil {
		return DashboardAttention{}, err
	}
	for _, w := range windows {
		if now.Before(w.StartsAt) || !now.Before(w.EndsAt) {
			continue
		}
		if instanceID != "" && w.InstanceID != nil && *w.InstanceID != instanceID {
			continue
		}
		mw := DashboardMaintenanceWindow{
			ID: w.ID, StartsAt: w.StartsAt, EndsAt: w.EndsAt, Note: w.Note,
		}
		if w.InstanceID != nil {
			instID := *w.InstanceID
			name := names[instID]
			if name == "" {
				name = instID
			}
			mw.InstanceID = cloneStringPtr(&instID)
			mw.InstanceName = cloneStringPtr(&name)
		}
		out.MaintenanceActive = append(out.MaintenanceActive, mw)
	}

	SortAttentionItems(out.Items)
	return out, nil
}

func incidentMatchesInstance(inc Incident, rule AlarmRule, hasRule bool, instanceID string) bool {
	if group, err := ParseGroupKey(inc.GroupKey); err == nil {
		if v, ok := group["instance_id"]; ok {
			return v == instanceID
		}
	}
	if hasRule {
		if rule.Filter.Instance != "" {
			return rule.Filter.Instance == instanceID
		}
		if rule.Filter.InstanceMatch != nil {
			return alarmTextMatches(rule.Filter.InstanceMatch, instanceID)
		}
	}
	// A global rule with no instance relation applies to every instance.
	return true
}

// alarmTextMatches evaluates an AlarmTextMatch against value with the same
// case-insensitive semantics as alarmFilterConditions.
func alarmTextMatches(m *AlarmTextMatch, value string) bool {
	if m == nil {
		return true
	}
	low := strings.ToLower(value)
	if len(m.Ops) == 0 {
		return m.Value == "" || strings.EqualFold(m.Value, value)
	}
	present := strings.TrimSpace(value) != ""
	for _, op := range m.Ops {
		ok := false
		switch {
		case op.Eq != nil:
			ok = low == strings.ToLower(*op.Eq)
		case op.Contains != nil:
			ok = strings.Contains(low, strings.ToLower(*op.Contains))
		case op.Prefix != nil:
			ok = strings.HasPrefix(low, strings.ToLower(*op.Prefix))
		case op.Suffix != nil:
			ok = strings.HasSuffix(low, strings.ToLower(*op.Suffix))
		case op.In != nil:
			for _, v := range op.In {
				if low == strings.ToLower(v) {
					ok = true
					break
				}
			}
		case op.ContainsAny != nil:
			for _, v := range op.ContainsAny {
				if strings.Contains(low, strings.ToLower(v)) {
					ok = true
					break
				}
			}
		case op.Ne != nil:
			ok = present && low != strings.ToLower(*op.Ne)
		case op.NotContains != nil:
			ok = present && !strings.Contains(low, strings.ToLower(*op.NotContains))
		case op.NotPrefix != nil:
			ok = present && !strings.HasPrefix(low, strings.ToLower(*op.NotPrefix))
		case op.NotSuffix != nil:
			ok = present && !strings.HasSuffix(low, strings.ToLower(*op.NotSuffix))
		case op.NotIn != nil:
			if present {
				ok = true
				for _, v := range op.NotIn {
					if low == strings.ToLower(v) {
						ok = false
						break
					}
				}
			}
		}
		if !ok {
			return false
		}
	}
	return true
}
