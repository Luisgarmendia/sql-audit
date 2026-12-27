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
	"github.com/sqlaudit/control-plane/internal/stream"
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
	// Hub receives incident lifecycle events; nil disables publishing.
	Hub    *stream.Hub
	store  *store.Store
	router *Router
	wake   chan struct{}
	// pruneAt is where the next cleanup step of covered events starts.
	pruneAt store.CoverageCursor
	// stateLoaded reports whether pruneAt was loaded from the store.
	stateLoaded bool
}

const (
	// latestIncidentScan bounds the resolved incidents examined per rule and tick.
	latestIncidentScan = 500
	// pruneStep bounds the covered events examined per cleanup step.
	pruneStep = 100
	// pruneBudget bounds the covered-event rows examined per Evaluate tick. The
	// engine runs pruneStep-sized steps until the budget is spent or the list
	// ends, so a backlog drains faster than one step per tick without unbounded
	// work in a single tick.
	pruneBudget = 1000
	// wakeDebounce collapses a burst of ingest notifications into one early
	// evaluation while keeping the regular interval ticker intact.
	wakeDebounce = 400 * time.Millisecond
)

// NewEngine returns an engine that delivers through router to the channels
// linked to each rule (rule_channels). The legacy notify_channel and
// notify_target columns of a rule are not read.
func NewEngine(s *store.Store, router *Router) *Engine {
	return &Engine{Clock: time.Now, Logger: slog.Default(), store: s, router: router, wake: make(chan struct{}, 1)}
}

// Wake asks Run to evaluate after a short debounce; it never blocks.
func (e *Engine) Wake() {
	if e == nil {
		return
	}
	select {
	case e.wake <- struct{}{}:
	default:
	}
}

func incidentEventStatus(status string) string {
	if status == store.IncidentAcknowledged {
		return "ack"
	}
	return status
}

func (e *Engine) publishIncidentEvent(eventType string, r store.AlarmRule, inc store.Incident, status string, count int) {
	if e == nil || e.Hub == nil {
		return
	}
	e.Hub.Publish(eventType, map[string]any{
		"incident_id": inc.ID,
		"rule_id":     r.ID,
		"rule_name":   r.Name,
		"status":      incidentEventStatus(status),
		"event_count": count,
	})
}

// LoadCoverageState restores the persisted covered-event cleanup cursor so a
// restarted engine resumes where the previous run stopped. Evaluate calls it on
// first use when it has not been loaded explicitly.
func (e *Engine) LoadCoverageState(ctx context.Context) error {
	cursor, err := e.store.LoadCoverageCursor(ctx)
	if err != nil {
		return fmt.Errorf("load coverage state: %w", err)
	}
	e.pruneAt = cursor
	e.stateLoaded = true
	return nil
}

// Evaluate runs every enabled rule at now, clamped by the persisted monotonic
// coverage watermark when needed. The watermark is the latest evaluation time
// ever seen; it is persisted and only moves forward. Coverage retention/pruning
// always uses the watermark as its effective now. Each rule evaluates at the
// requested now unless moving the clock back from the watermark could expose an
// event pruned at the watermark: an event pruned for a rule of window w is older
// than max(w, MaxRuleWindowSeconds), so the rule is evaluated at the watermark
// whenever watermark-now exceeds MaxRuleWindowSeconds-w. Otherwise it keeps the
// requested now, preserving late-event evaluation for small backward steps.
// Rule time decisions clamped with that evaluation time include window bounds,
// incident opened/resolved/cleared timestamps, silence, maintenance windows and
// notification times. A clock moved backwards near or past the coverage window
// therefore cannot bring a pruned event back into a window or repeat an alert.
// Real-time scheduling outside evaluation (the Clock input and Run's ticker) is
// not clamped.
// Every rule counts only the events no resolved incident covers: each incident
// covers the events it was evaluated over. For each group with at least
// threshold uncovered matching events in [now-window, now) it opens an incident
// (and notifies) or updates the active one. A resolved incident never counts its
// covered events again, so a new incident opens only when uncovered events
// reach the threshold on their own; resolved incidents are never continued and
// never escalate. Active incidents whose group has not breached the threshold
// for a full window since its last event are resolved.
// A failing rule does not stop the others; errors are joined.
func (e *Engine) Evaluate(ctx context.Context, now time.Time) error {
	rules, err := e.store.ListRules(ctx)
	if err != nil {
		return fmt.Errorf("evaluate: %w", err)
	}
	if !e.stateLoaded {
		if err := e.LoadCoverageState(ctx); err != nil {
			return fmt.Errorf("evaluate: %w", err)
		}
	}
	requestedNow := now
	watermark, err := e.store.AdvanceCoverageWatermark(ctx, requestedNow)
	if err != nil {
		return fmt.Errorf("evaluate: %w", err)
	}
	var errs []error
	var zone *time.Location
	if err := e.prune(ctx, watermark); err != nil {
		errs = append(errs, err)
	}
	for _, r := range rules {
		if !r.Enabled {
			continue
		}
		ruleNow := evaluationTime(requestedNow, watermark, time.Duration(r.WindowSeconds)*time.Second)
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
		var err error
		if isBaselineRule(r) {
			err = e.evaluateBaselineRule(ctx, r, ruleNow)
		} else {
			err = e.evaluateRule(ctx, r, ruleNow)
		}
		if err != nil {
			errs = append(errs, fmt.Errorf("rule %s: %w", r.ID, err))
		}
	}
	return errors.Join(errs...)
}

// evaluationTime returns the time a rule is evaluated at. Coverage retention
// always uses the watermark. A rule keeps the requested time when moving the
// clock back cannot bring a pruned event into its window: an event pruned at
// the watermark is older than max(window, MaxRuleWindowSeconds), so when the
// backward gap is at most MaxRuleWindowSeconds-window no event in
// [requested-window, requested) could have been pruned. Larger gaps clamp the
// rule to the watermark.
func evaluationTime(requested, watermark time.Time, window time.Duration) time.Time {
	if !requested.Before(watermark) {
		return requested
	}
	maxWindow := time.Duration(store.MaxRuleWindowSeconds) * time.Second
	if watermark.Sub(requested) > maxWindow-window {
		return watermark
	}
	return requested
}

// prune advances covered-event cleanup through at most pruneBudget rows in
// pruneStep-sized batches, saving the cursor after each batch that moved it so
// a restart resumes from the last completed batch.
func (e *Engine) prune(ctx context.Context, now time.Time) error {
	var errs []error
	for range (pruneBudget + pruneStep - 1) / pruneStep {
		next, err := e.store.PruneCoveredEvents(ctx, e.pruneAt, pruneStep, now)
		if err != nil {
			errs = append(errs, err)
			break
		}
		if next != e.pruneAt {
			e.pruneAt = next
			if err := e.store.SaveCoverageCursor(ctx, next); err != nil {
				errs = append(errs, err)
				break
			}
		}
		if next == (store.CoverageCursor{}) {
			break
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
			displayCount := g.Count
			if r.RowsOver != nil {
				// Count through the same incident range and view as the
				// related-events list so event_count never drifts while active.
				from, to := store.IncidentRange(inc, r, now)
				sc := store.IncidentScope{Rule: r, IncidentID: inc.ID, GroupKey: inc.GroupKey, From: from, To: to}
				_, total, err := e.store.IncidentEvents(ctx, sc, 1, 0)
				if err != nil {
					errs = append(errs, err)
					continue
				}
				displayCount = total
			}
			if err := e.store.UpdateIncident(ctx, inc.ID, displayCount, g.LastEventAt); err != nil {
				errs = append(errs, err)
			} else {
				e.publishIncidentEvent("incident.updated", r, inc, inc.Status, displayCount)
				if err := e.cover(ctx, matching, inc.ID, g.Key, now.Add(-window), now); err != nil {
					errs = append(errs, err)
				}
			}
			continue
		}
		displayCount := g.Count
		if r.RowsOver != nil {
			// On open opened_at is now, so the incident range equals the
			// sliding window; the count comes from the same linked view.
			c, err := e.store.RelatedEventCount(ctx, r, g.Key, now.Add(-window), now)
			if err != nil {
				errs = append(errs, err)
				continue
			}
			displayCount = c
		}
		inc, err := e.store.OpenIncident(ctx, r.ID, g.Key, displayCount, now, g.LastEventAt)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		e.publishIncidentEvent("incident.opened", r, inc, inc.Status, displayCount)
		if err := e.cover(ctx, matching, inc.ID, g.Key, now.Add(-window), now); err != nil {
			errs = append(errs, err)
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
		if suppressed, err := e.maintenanceSuppressed(ctx, r, g.Key, now); err != nil {
			errs = append(errs, err)
			continue
		} else if suppressed {
			continue
		}
		var lines []string
		if r.TemplateID == "config" {
			changes, err := e.store.ConfigIncidentChanges(ctx, r, inc, now)
			if err != nil {
				errs = append(errs, err)
			} else {
				for _, c := range changes {
					lines = append(lines, store.ConfigChangeLine(c))
				}
			}
		}
		if e.notify(ctx, Notification{Rule: r, GroupKey: g.Key, EventCount: displayCount, OpenedAt: now,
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

// maintenanceSuppressed reports whether an active maintenance window covers
// a notification for rule r and groupKey at now. It logs the suppression.
func (e *Engine) maintenanceSuppressed(ctx context.Context, r store.AlarmRule, groupKey string, now time.Time) (bool, error) {
	w, err := e.store.ActiveMaintenanceWindowFor(ctx, now, r, groupKey)
	if err != nil {
		return false, fmt.Errorf("check maintenance window: %w", err)
	}
	if w == nil {
		return false, nil
	}
	e.Logger.InfoContext(ctx, fmt.Sprintf("notification suppressed for %s/%s (maintenance window %s)", r.Name, groupKey, w.ID),
		"rule_id", r.ID, "rule", r.Name, "group_key", groupKey, "maintenance_window_id", w.ID)
	return true, nil
}

// Run evaluates every interval until ctx is cancelled, returning ctx.Err().
// Evaluation errors are logged and do not stop the loop.
func (e *Engine) Run(ctx context.Context, interval time.Duration) error {
	if interval <= 0 {
		return fmt.Errorf("run rules engine: interval must be positive, got %s", interval)
	}
	t := time.NewTicker(interval)
	defer t.Stop()
	wake := e.wake
	var debounce *time.Timer
	var debounceC <-chan time.Time
	defer func() {
		if debounce != nil {
			debounce.Stop()
		}
	}()
	eval := func() {
		if err := e.Evaluate(ctx, e.Clock()); err != nil && ctx.Err() == nil {
			e.Logger.ErrorContext(ctx, "rules evaluation failed", "err", err)
		}
	}
	eval()
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-t.C:
			eval()
		case <-wake:
			if debounce == nil {
				debounce = time.NewTimer(wakeDebounce)
			} else {
				if !debounce.Stop() {
					select {
					case <-debounce.C:
					default:
					}
				}
				debounce.Reset(wakeDebounce)
			}
			debounceC = debounce.C
		case <-debounceC:
			debounceC = nil
			eval()
		}
	}
}
