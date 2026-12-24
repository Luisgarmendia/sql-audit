package health

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// DefaultInterval is how often the monitor evaluates every agent.
const DefaultInterval = 60 * time.Second

const notifyRuleName = "audit_health"

// MonitorStore is the persistence the Monitor needs.
type MonitorStore interface {
	ListAgents(ctx context.Context) ([]store.Agent, error)
	ListAgentAuditHealth(ctx context.Context) (map[string][]store.AuditHealth, error)
	ListAgentSpecState(ctx context.Context) (map[string]store.SpecState, error)
	ListInstanceCategories(ctx context.Context) (map[string]string, error)
	LoadHealthChannelIDs(ctx context.Context) ([]string, error)
	ListAgentHealthState(ctx context.Context) (map[string]store.AgentHealthState, error)
	SaveAgentHealthState(ctx context.Context, st store.AgentHealthState) error
}

// Monitor evaluates every non-revoked agent and announces status changes
// through the configured notification channels: one message per change to warn
// or critical (configuration drift included; an agent silent for more than
// OfflineThreshold is critical), one when a kind of reason not yet seen since
// the agent was last ok appears under the same status, and one when the agent
// recovers to ok. The last status of each agent and the kinds seen are
// persisted, so repeated checks and restarts do not resend.
type Monitor struct {
	Store MonitorStore
	// Router delivers to the channels and records every delivery.
	Router *rules.Router
	// PublicURL is the optional console base URL used for the message link.
	PublicURL string
	Logger    *slog.Logger
	// Now defaults to time.Now.
	Now func() time.Time
}

// Run checks immediately and then every interval until ctx is cancelled.
func (m *Monitor) Run(ctx context.Context, interval time.Duration) {
	t := time.NewTicker(interval)
	defer t.Stop()
	for {
		if err := m.Check(ctx); err != nil && ctx.Err() == nil {
			m.logger().Warn("audit health check failed", "error", err)
		}
		select {
		case <-ctx.Done():
			return
		case <-t.C:
		}
	}
}

// Check evaluates all agents once. An agent whose notification could not be
// delivered keeps its previous state and is retried on the next check; other
// agents are still processed and the errors are joined.
func (m *Monitor) Check(ctx context.Context) error {
	now := m.now()
	agents, err := m.Store.ListAgents(ctx)
	if err != nil {
		return err
	}
	audits, err := m.Store.ListAgentAuditHealth(ctx)
	if err != nil {
		return err
	}
	specs, err := m.Store.ListAgentSpecState(ctx)
	if err != nil {
		return err
	}
	categories, err := m.Store.ListInstanceCategories(ctx)
	if err != nil {
		return err
	}
	states, err := m.Store.ListAgentHealthState(ctx)
	if err != nil {
		return err
	}
	channelIDs, err := m.Store.LoadHealthChannelIDs(ctx)
	if err != nil {
		return err
	}
	var errs []error
	for _, a := range agents {
		if !a.RevokedAt.IsZero() {
			continue
		}
		// Between OnlineWindow and OfflineThreshold the agent cannot have fresh
		// data and Evaluate ignores lag for it, which would read as a recovery:
		// keep its state. Past OfflineThreshold it is critical (agent_offline).
		if silent := now.Sub(a.LastSeenAt); !a.LastSeenAt.IsZero() && silent > OnlineWindow && silent <= OfflineThreshold {
			continue
		}
		res := Evaluate(audits[a.ID], a.LastSeenAt, now, NewSpecInput(specs, categories, a))
		if res.Status == StatusUnknown {
			continue
		}
		prev, known := states[a.ID]
		// The status column holds "status|code,code"; a row without codes
		// was written before they were kept.
		prevStatus, codes, tracked := strings.Cut(prev.Status, "|")
		var seen []string
		if tracked {
			seen = strings.Split(codes, ",")
		}
		// Kinds add up until the agent is ok again, so one that comes and
		// goes is announced once.
		var kinds []string
		added := false
		if res.Status != StatusOK {
			kinds = slices.Clone(seen)
			for _, r := range res.Reasons {
				// An outdated script is informative and never raises the status.
				if r.Code != CodeScriptOutdated && !slices.Contains(kinds, r.Code) {
					kinds = append(kinds, r.Code)
					added = true
				}
			}
			slices.Sort(kinds)
		}
		same := known && prevStatus == res.Status
		if same && !added {
			continue
		}
		next := store.AgentHealthState{AgentID: a.ID, Status: res.Status, ChangedAt: now}
		if len(kinds) > 0 {
			next.Status += "|" + strings.Join(kinds, ",")
		}
		if same {
			next.ChangedAt, next.NotifiedAt = prev.ChangedAt, prev.NotifiedAt
		}
		// A first ok report is only a baseline, and so are the kinds of a row
		// that had none; any other change is announced.
		announce := (known || res.Status != StatusOK) && (!same || tracked)
		if announce && len(channelIDs) > 0 {
			if err := m.send(ctx, channelIDs, a, prevStatus, res, now); err != nil {
				errs = append(errs, fmt.Errorf("notify health of agent %s: %w", a.ID, err))
				continue
			}
			next.NotifiedAt = &now
		}
		if err := m.Store.SaveAgentHealthState(ctx, next); err != nil {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

// send delivers the change to every channel. It fails, so the change is
// retried on the next check, only when no channel got it and at least one
// failed; channels that are disabled are skipped (and recorded) without
// blocking the announcement.
func (m *Monitor) send(ctx context.Context, channelIDs []string, a store.Agent, prev string, res Result, now time.Time) error {
	if m.Router == nil {
		return errors.New("no router for notification channels")
	}
	subject := fmt.Sprintf("Salud de la auditoría de %s: %s", a.InstanceID, strings.ToUpper(res.Status))
	status := "Estado: " + res.Status
	if res.Status == StatusOK {
		subject = fmt.Sprintf("Salud de la auditoría de %s: recuperada (OK)", a.InstanceID)
		status = "Estado: ok (recuperada)"
	}
	if prev == res.Status {
		status += " (nuevo problema)"
	} else if prev != "" {
		status += " (antes: " + prev + ")"
	}
	lines := []string{"Instancia: " + a.InstanceID, status}
	for _, r := range res.Reasons {
		lines = append(lines, "- "+r.Message)
	}
	n := rules.Notification{
		Rule:     store.AlarmRule{Name: notifyRuleName},
		GroupKey: a.InstanceID,
		OpenedAt: now,
		Subject:  subject,
		Lines:    lines,
	}
	if base := strings.TrimRight(strings.TrimSpace(m.PublicURL), "/"); base != "" {
		n.IncidentURL = base + "/?view=agents"
	}
	out := m.Router.Send(ctx, rules.SourceHealth, a.ID, channelIDs, n)
	if out.Sent == 0 && out.Failed > 0 {
		return fmt.Errorf("no notification channel accepted the message (%d failed)", out.Failed)
	}
	m.logger().Info("audit health notification sent", "instance_id", a.InstanceID, "agent_id", a.ID, "status", res.Status,
		"sent", out.Sent, "suppressed", out.Suppressed, "failed", out.Failed)
	return nil
}

func (m *Monitor) now() time.Time {
	if m.Now != nil {
		return m.Now().UTC()
	}
	return time.Now().UTC()
}

func (m *Monitor) logger() *slog.Logger {
	if m.Logger != nil {
		return m.Logger
	}
	return slog.Default()
}
