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
}

// NewEngine returns an engine that delivers through router to the channels
// linked to each rule (rule_channels). The legacy notify_channel and
// notify_target columns of a rule are not read.
func NewEngine(s *store.Store, router *Router) *Engine {
	return &Engine{Clock: time.Now, Logger: slog.Default(), store: s, router: router}
}

// Evaluate runs every enabled rule at now. For each group with at least
// threshold matching events in [now-window, now) it opens an incident (and
// notifies) or updates the active one. Active incidents whose group has not
// breached the threshold for a full window since its last event are resolved.
// A failing rule does not stop the others; errors are joined.
func (e *Engine) Evaluate(ctx context.Context, now time.Time) error {
	rules, err := e.store.ListRules(ctx)
	if err != nil {
		return fmt.Errorf("evaluate: %w", err)
	}
	var errs []error
	for _, r := range rules {
		if !r.Enabled {
			continue
		}
		if err := e.evaluateRule(ctx, r, now); err != nil {
			errs = append(errs, fmt.Errorf("rule %s: %w", r.ID, err))
		}
	}
	return errors.Join(errs...)
}

func (e *Engine) evaluateRule(ctx context.Context, r store.AlarmRule, now time.Time) error {
	window := time.Duration(r.WindowSeconds) * time.Second
	groups, err := e.store.CountGroups(ctx, r, now.Add(-window), now)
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
	breaching := make(map[string]bool, len(groups))
	for _, g := range groups {
		breaching[g.Key] = true
		if inc, ok := byKey[g.Key]; ok {
			if err := e.store.UpdateIncident(ctx, inc.ID, g.Count, g.LastEventAt); err != nil {
				errs = append(errs, err)
			}
			continue
		}
		inc, err := e.store.OpenIncident(ctx, r.ID, g.Key, g.Count, now, g.LastEventAt)
		if err != nil {
			errs = append(errs, err)
			continue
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
		}
	}
	return errors.Join(errs...)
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
