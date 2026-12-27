package rules

import (
	"context"
	"errors"
	"fmt"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// isBaselineRule reports whether the rule evaluates baseline changes instead
// of audit events. Only rules activated from the baseline template do.
func isBaselineRule(r store.AlarmRule) bool { return r.TemplateID == "baseline" }

// evaluateBaselineRule mirrors evaluateRule over baseline_changes: uncovered
// changes in the window grouped by instance. A resolved incident's covered
// changes never count again. An active incident resolves after a full window
// without a covering change, like every other rule.
func (e *Engine) evaluateBaselineRule(ctx context.Context, r store.AlarmRule, now time.Time) error {
	window := time.Duration(r.WindowSeconds) * time.Second
	from := now.Add(-window)
	seen, err := e.store.CountBaselineGroups(ctx, r, from, now, 1)
	if err != nil {
		return err
	}
	active, err := e.store.ListIncidents(ctx, r.ID, store.IncidentOpen, store.IncidentAcknowledged)
	if err != nil {
		return err
	}
	byKey := make(map[string]store.Incident, len(active))
	for _, inc := range active {
		byKey[inc.GroupKey] = inc
	}
	var errs []error
	breaching := make(map[string]bool, len(seen))
	present := make(map[string]bool, len(seen))
	for _, g := range seen {
		present[g.Key] = true
		if g.Count < r.Threshold {
			continue
		}
		breaching[g.Key] = true
		if inc, ok := byKey[g.Key]; ok {
			if err := e.store.CoverBaselineIncident(ctx, r, inc.ID, g.Key, from, now); err != nil {
				errs = append(errs, err)
				continue
			}
			count, err := e.store.BaselineIncidentChangeCount(ctx, inc.ID)
			if err != nil {
				errs = append(errs, err)
				continue
			}
			if err := e.store.UpdateIncident(ctx, inc.ID, count, g.LastEventAt); err != nil {
				errs = append(errs, err)
			} else {
				e.publishIncidentEvent("incident.updated", r, inc, inc.Status, count)
			}
			continue
		}
		inc, err := e.store.OpenIncident(ctx, r.ID, g.Key, g.Count, now, g.LastEventAt)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		if err := e.store.CoverBaselineIncident(ctx, r, inc.ID, g.Key, from, now); err != nil {
			errs = append(errs, err)
		}
		count, err := e.store.BaselineIncidentChangeCount(ctx, inc.ID)
		if err == nil && count != g.Count {
			if err := e.store.UpdateIncident(ctx, inc.ID, count, g.LastEventAt); err != nil {
				errs = append(errs, err)
			}
		} else if err != nil {
			errs = append(errs, err)
		}
		openedCount := g.Count
		if err == nil {
			openedCount = count
		}
		e.publishIncidentEvent("incident.opened", r, inc, inc.Status, openedCount)
		if r.SilenceMinutes > 0 {
			last, err := e.store.LastNotifiedAt(ctx, r.ID, g.Key)
			if err != nil {
				errs = append(errs, err)
			} else if last != nil && now.Sub(*last) < time.Duration(r.SilenceMinutes)*time.Minute {
				e.Logger.InfoContext(ctx, fmt.Sprintf("notification suppressed for %s/%s (silence %d min)", r.Name, g.Key, r.SilenceMinutes),
					"rule_id", r.ID, "rule", r.Name, "group_key", g.Key, "silence_minutes", r.SilenceMinutes)
				continue
			}
		}
		if suppressed, err := e.maintenanceSuppressed(ctx, r, g.Key, now); err != nil {
			errs = append(errs, err)
			continue
		} else if suppressed {
			continue
		}
		changes, err := e.store.BaselineIncidentChanges(ctx, inc.ID)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		lines := make([]string, 0, len(changes))
		for _, c := range changes {
			lines = append(lines, store.BaselineChangeLine(c))
		}
		if e.notify(ctx, Notification{Rule: r, GroupKey: g.Key, EventCount: count, OpenedAt: now,
			IncidentID: inc.ID, IncidentURL: e.incidentURL(inc.ID), Lines: lines}) {
			if err := e.store.MarkIncidentNotified(ctx, inc.ID, now); err != nil {
				errs = append(errs, err)
			}
		}
	}
	for _, inc := range active {
		if breaching[inc.GroupKey] || now.Sub(inc.LastEventAt) < window {
			continue
		}
		if err := e.store.ResolveIncidentBy(ctx, inc.ID, store.IncidentActorSystem, now); err != nil {
			errs = append(errs, err)
			continue
		}
		e.publishIncidentEvent("incident.closed", r, inc, store.IncidentResolved, inc.EventCount)
		if err := e.store.MarkIncidentCleared(ctx, inc.ID, now); err != nil {
			errs = append(errs, err)
		}
	}
	resolved, err := e.store.ListLatestResolvedIncidents(ctx, r.ID, latestIncidentScan)
	if err != nil {
		errs = append(errs, err)
	}
	for _, inc := range resolved {
		if present[inc.GroupKey] || inc.ClearedAt != nil {
			continue
		}
		if err := e.store.MarkIncidentCleared(ctx, inc.ID, now); err != nil {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}
