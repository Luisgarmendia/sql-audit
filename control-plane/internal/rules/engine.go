// Package rules evaluates alarm rules over audit events and manages incidents (S5).
package rules

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/url"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Engine evaluates enabled alarm rules with a sliding window.
type Engine struct {
	// Clock supplies the time used by Run. Defaults to time.Now.
	Clock  func() time.Time
	Logger *slog.Logger
	// PublicURL is the optional public console base URL; when set, new-incident
	// notifications link to the incident.
	PublicURL string
	// LogNotifier handles the rules that have no channels, which only log.
	// Defaults to a LogNotifier on Logger.
	LogNotifier Notifier
	store       *store.Store
	router      *Router
	// pruneAt is where the next cleanup step of covered events starts.
	pruneAt store.CoverageCursor
}

const (
	// ContinuingEscalation is how long a resolved group may keep breaching
	// before one "sigue ocurriendo" notification is sent (S4).
	ContinuingEscalation = 24 * time.Hour
	// latestIncidentScan bounds the resolved incidents examined per rule and tick.
	latestIncidentScan = 500
	// pruneStep bounds the covered events examined per tick.
	pruneStep = 100
)

// NewEngine returns an engine that delivers through router to the channels
// linked to each rule (rule_channels). The legacy notify_channel and
// notify_target columns of a rule are not read.
func NewEngine(s *store.Store, router *Router) *Engine {
	return &Engine{Clock: time.Now, Logger: slog.Default(), store: s, router: router}
}

// Evaluate runs every enabled rule at now. For each group with at least
// threshold matching events in [now-window, now) it opens an incident (and
// notifies) or updates the active one. A resolved incident whose group keeps
// breaching is continued instead of reopened (no notification) until the group
// clears; one escalation notification is sent when it keeps breaching past
// ContinuingEscalation. A rule with a condition instead counts only the events
// no resolved incident covers, and opens a new incident once those reach the
// threshold. Active incidents whose group has not breached the threshold for a full
// window since its last event are resolved.
// A failing rule does not stop the others; errors are joined.
func (e *Engine) Evaluate(ctx context.Context, now time.Time) error {
	rules, err := e.store.ListRules(ctx)
	if err != nil {
		return fmt.Errorf("evaluate: %w", err)
	}
	var errs []error
	var zone *time.Location
	next, err := e.store.PruneCoveredEvents(ctx, e.pruneAt, pruneStep, now)
	if err != nil {
		errs = append(errs, err)
	}
	e.pruneAt = next
	for _, r := range rules {
		if !r.Enabled {
			continue
		}
		if r.OutsideSchedule != nil {
			if zone == nil {
				// a schedule read in the wrong zone raises false alarms: skip
				loc, _, err := reports.PlatformLocation(ctx, e.store, e.Logger)
				if err != nil {
					errs = append(errs, fmt.Errorf("rule %s: %w", r.ID, err))
					continue
				}
				zone = loc
			}
			r.TimeZone = zone
		}
		if err := e.evaluateRule(ctx, r, now); err != nil {
			errs = append(errs, fmt.Errorf("rule %s: %w", r.ID, err))
		}
	}
	return errors.Join(errs...)
}

func (e *Engine) evaluateRule(ctx context.Context, r store.AlarmRule, now time.Time) error {
	window := time.Duration(r.WindowSeconds) * time.Second
	if r.FirstSeen != nil {
		if err := e.store.LearnFirstSeen(ctx, r, now.Add(-window), now); err != nil {
			return err
		}
	}
	// minCount 1 returns every group with any matching event, so a group that
	// dipped below the threshold is not mistaken for a cleared condition.
	matching := withUnreadable(r)
	seen, err := e.countGroups(ctx, matching, now.Add(-window), now)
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
			if err := e.store.UpdateIncident(ctx, inc.ID, g.Count, g.LastEventAt); err != nil {
				errs = append(errs, err)
			} else if r.Conditional() {
				if err := e.cover(ctx, matching, inc.ID, g.Key, now.Add(-window), now); err != nil {
					errs = append(errs, err)
				}
			}
			continue
		}
		latest, err := e.store.LatestIncident(ctx, r.ID, g.Key)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		// A conditional rule counts no event of a resolved incident, so what
		// breaches here is new and there is nothing to continue.
		if !r.Conditional() && latest != nil && latest.Status == store.IncidentResolved && latest.ClearedAt == nil {
			closed := latest.ClosedAt
			if closed == nil {
				closed = latest.ResolvedAt
			}
			// A whole window between evaluations is proven quiet when the group
			// had no event during [closed_at, closed_at+window): the condition
			// cleared for a full window after the close. Record the clear and let
			// this breach reopen instead of continuing the old incident. The
			// check spans from the close (not just the current window) so a long
			// evaluation interval cannot mistake a continuous breach for a clear.
			provenClear := false
			if closed != nil {
				first, err := e.firstGroupEvent(ctx, matching, g.Key, *closed, now)
				if err != nil {
					errs = append(errs, err)
					continue
				}
				provenClear = first.IsZero() || !first.Before(closed.Add(window))
			}
			if provenClear {
				if err := e.store.MarkIncidentCleared(ctx, latest.ID, now); err != nil {
					errs = append(errs, err)
					continue
				}
			} else {
				// Sticky resolution: the group never stopped breaching, so keep
				// recording it on the resolved incident instead of reopening.
				if err := e.store.ContinueIncident(ctx, latest.ID, g.Count, g.LastEventAt); err != nil {
					errs = append(errs, err)
					continue
				}
				if err := e.escalateContinuing(ctx, r, g, *latest, now); err != nil {
					errs = append(errs, err)
				}
				continue
			}
		}
		inc, err := e.store.OpenIncident(ctx, r.ID, g.Key, g.Count, now, g.LastEventAt)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		if r.Conditional() {
			if err := e.cover(ctx, matching, inc.ID, g.Key, now.Add(-window), now); err != nil {
				errs = append(errs, err)
			}
		}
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
		if e.notify(ctx, Notification{Rule: r, GroupKey: g.Key, EventCount: g.Count, OpenedAt: now,
			IncidentID: inc.ID, IncidentURL: e.incidentURL(inc.ID)}) {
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
		// A full window without events means the condition cleared, so a
		// later breach may open a fresh incident.
		if err := e.store.MarkIncidentCleared(ctx, inc.ID, now); err != nil {
			errs = append(errs, err)
		}
	}
	// Record the clear of resolved groups that stopped breaching, so their
	// next breach reopens (bounded scan).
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

// escalateContinuing sends the one "sigue ocurriendo" notification of a
// resolved incident that keeps breaching past ContinuingEscalation.
func (e *Engine) escalateContinuing(ctx context.Context, r store.AlarmRule, g store.GroupCount, inc store.Incident, now time.Time) error {
	closed := inc.ClosedAt
	if closed == nil {
		closed = inc.ResolvedAt
	}
	if inc.EscalatedAt != nil || closed == nil || now.Sub(*closed) <= ContinuingEscalation {
		return nil
	}
	n := Notification{
		Rule: r, GroupKey: g.Key, EventCount: g.Count, OpenedAt: now,
		IncidentID: inc.ID, IncidentURL: e.incidentURL(inc.ID),
		Subject: "sigue ocurriendo",
	}
	// The line carries a time, so the zone is needed before routing.
	loc, _, err := reports.PlatformLocation(ctx, e.store, e.Logger)
	if err != nil {
		e.Logger.WarnContext(ctx, "read time zone failed; using the default", "error", err)
	}
	n.Location = loc
	n.Lines = []string{fmt.Sprintf("%s sigue en brecha desde el cierre (%s): %d eventos en la ventana",
		g.Key, n.localTime(*closed), g.Count)}
	if !e.notify(ctx, n) {
		return nil
	}
	return e.store.MarkIncidentEscalated(ctx, inc.ID, now)
}

// incidentURL returns the console link for an incident, or "" when no public
// URL is configured.
func (e *Engine) incidentURL(id string) string {
	base := strings.TrimRight(strings.TrimSpace(e.PublicURL), "/")
	if base == "" {
		return ""
	}
	return base + "/?view=alarms&incident=" + url.QueryEscape(id)
}

// notify delivers a notification to every channel of the rule, reporting
// whether it reached at least one (a rule without channels only logs and counts
// as notified); failures are recorded in the delivery history and logged, never
// returned. Channels are served one after another, so a slow channel delays the
// evaluation by its delivery budget.
func (e *Engine) notify(ctx context.Context, n Notification) bool {
	ids, err := e.store.RuleChannelIDs(ctx, n.Rule.ID)
	if err != nil {
		e.Logger.ErrorContext(ctx, "list rule channels failed", "rule", n.Rule.Name, "err", err)
		return false
	}
	if len(ids) == 0 {
		var nt Notifier = LogNotifier{Logger: e.Logger}
		if e.LogNotifier != nil {
			nt = e.LogNotifier
		}
		if err := nt.Notify(ctx, n); err != nil {
			e.Logger.ErrorContext(ctx, "notify failed", "rule", n.Rule.Name, "err", err)
			return false
		}
		return true
	}
	if e.router == nil {
		e.Logger.WarnContext(ctx, "no router for notification channels", "rule", n.Rule.Name)
		return false
	}
	return e.router.Send(ctx, SourceAlarm, n.IncidentID, ids, n).Sent > 0
}

// Run evaluates every interval until ctx is cancelled, returning ctx.Err().
// Evaluation errors are logged and do not stop the loop.
func (e *Engine) Run(ctx context.Context, interval time.Duration) error {
	if interval <= 0 {
		return fmt.Errorf("run rules engine: interval must be positive, got %s", interval)
	}
	t := time.NewTicker(interval)
	defer t.Stop()
	for {
		if err := e.Evaluate(ctx, e.Clock()); err != nil && ctx.Err() == nil {
			e.Logger.ErrorContext(ctx, "rules evaluation failed", "err", err)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-t.C:
		}
	}
}
