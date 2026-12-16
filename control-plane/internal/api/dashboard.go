package api

import (
	"net/http"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

type dashboardRange struct {
	From          string `json:"from"`
	To            string `json:"to"`
	BucketSeconds int    `json:"bucket_seconds"`
}

type dashboardTotals struct {
	Events       int64 `json:"events"`
	Failed       int64 `json:"failed"`
	FailedLogins int64 `json:"failed_logins"`
	DDL          int64 `json:"ddl"`
	Permission   int64 `json:"permission"`
}

type dashboardByCategory struct {
	Login      int64 `json:"login"`
	DDL        int64 `json:"ddl"`
	DML        int64 `json:"dml"`
	Permission int64 `json:"permission"`
	Admin      int64 `json:"admin"`
}

type dashboardPoint struct {
	T          string `json:"t"`
	Login      int64  `json:"login"`
	DDL        int64  `json:"ddl"`
	DML        int64  `json:"dml"`
	Permission int64  `json:"permission"`
	Admin      int64  `json:"admin"`
	Failed     int64  `json:"failed"`
}

type dashboardPrincipal struct {
	Principal string `json:"principal"`
	Count     int64  `json:"count"`
	LastAt    string `json:"last_at"`
}

type dashboardHost struct {
	ClientHost string `json:"client_host"`
	Count      int64  `json:"count"`
	LastAt     string `json:"last_at"`
}

type dashboardFleetItem struct {
	ID              string  `json:"id"`
	Name            string  `json:"name"`
	AgentOnline     bool    `json:"agent_online"`
	AgentLastSeenAt *string `json:"agent_last_seen_at"`
	LastEventAt     *string `json:"last_event_at"`
	EventsInRange   int64   `json:"events_in_range"`
}

type dashboardFleet struct {
	Instances             int                  `json:"instances"`
	AgentsOnline          int                  `json:"agents_online"`
	AgentsOffline         int                  `json:"agents_offline"`
	InstancesWithoutAgent int                  `json:"instances_without_agent"`
	Items                 []dashboardFleetItem `json:"items"`
}

type dashboardIncidents struct {
	Open   int                `json:"open"`
	Ack    int                `json:"ack"`
	Latest []incidentResponse `json:"latest"`
}

type dashboardResponse struct {
	Range               dashboardRange       `json:"range"`
	Totals              dashboardTotals      `json:"totals"`
	ByCategory          dashboardByCategory  `json:"by_category"`
	Series              []dashboardPoint     `json:"series"`
	TopFailedPrincipals []dashboardPrincipal `json:"top_failed_principals"`
	TopFailedHosts      []dashboardHost      `json:"top_failed_hosts"`
	RecentChanges       []eventResponse      `json:"recent_changes"`
	Fleet               dashboardFleet       `json:"fleet"`
	Incidents           dashboardIncidents   `json:"incidents"`
}

// handleDashboard serves GET /api/dashboard?range=24h|7d|30d|all&instance=<id>.
func (s *server) handleDashboard(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	rng := q.Get("range")
	if rng == "" {
		rng = store.DashboardRange24h
	}
	if !store.ValidDashboardRange(rng) {
		writeError(w, http.StatusBadRequest, "range must be 24h, 7d, 30d or all")
		return
	}
	d, err := s.store.Dashboard(r.Context(), store.DashboardParams{
		Range: rng, InstanceID: q.Get("instance"), Now: time.Now(), OnlineWindow: agentOnlineWindow,
	})
	if err != nil {
		s.internalError(w, "dashboard failed", err)
		return
	}
	rules, err := s.store.ListRules(r.Context())
	if err != nil {
		s.internalError(w, "list alarm rules failed", err)
		return
	}
	names := make(map[string]string, len(rules))
	for _, x := range rules {
		names[x.ID] = x.Name
	}
	writeJSON(w, http.StatusOK, toDashboardResponse(d, names))
}

func toDashboardResponse(d store.Dashboard, ruleNames map[string]string) dashboardResponse {
	out := dashboardResponse{
		Range: dashboardRange{
			From: d.From.UTC().Format(time.RFC3339), To: d.To.UTC().Format(time.RFC3339),
			BucketSeconds: d.BucketSeconds,
		},
		Totals: dashboardTotals{
			Events: d.Totals.Events, Failed: d.Totals.Failed, FailedLogins: d.Totals.FailedLogins,
			DDL: d.Totals.DDL, Permission: d.Totals.Permission,
		},
		ByCategory: dashboardByCategory{
			Login: d.ByCategory["login"], DDL: d.ByCategory["ddl"], DML: d.ByCategory["dml"],
			Permission: d.ByCategory["permission"], Admin: d.ByCategory["admin"],
		},
		Series:              make([]dashboardPoint, 0, len(d.Series)),
		TopFailedPrincipals: make([]dashboardPrincipal, 0, len(d.TopFailedPrincipals)),
		TopFailedHosts:      make([]dashboardHost, 0, len(d.TopFailedHosts)),
		RecentChanges:       make([]eventResponse, 0, len(d.RecentChanges)),
		Fleet: dashboardFleet{
			Instances: d.Fleet.Instances, AgentsOnline: d.Fleet.AgentsOnline,
			AgentsOffline: d.Fleet.AgentsOffline, InstancesWithoutAgent: d.Fleet.InstancesWithoutAgent,
			Items: make([]dashboardFleetItem, 0, len(d.Fleet.Items)),
		},
		Incidents: dashboardIncidents{
			Open: d.Incidents.Open, Ack: d.Incidents.Ack,
			Latest: make([]incidentResponse, 0, len(d.Incidents.Latest)),
		},
	}
	for _, p := range d.Series {
		out.Series = append(out.Series, dashboardPoint{
			T: p.Start.UTC().Format(time.RFC3339), Login: p.Categories["login"], DDL: p.Categories["ddl"],
			DML: p.Categories["dml"], Permission: p.Categories["permission"], Admin: p.Categories["admin"],
			Failed: p.Failed,
		})
	}
	for _, p := range d.TopFailedPrincipals {
		out.TopFailedPrincipals = append(out.TopFailedPrincipals, dashboardPrincipal{Principal: p.Key, Count: p.Count, LastAt: formatTime(p.LastAt)})
	}
	for _, h := range d.TopFailedHosts {
		out.TopFailedHosts = append(out.TopFailedHosts, dashboardHost{ClientHost: h.Key, Count: h.Count, LastAt: formatTime(h.LastAt)})
	}
	for _, e := range d.RecentChanges {
		out.RecentChanges = append(out.RecentChanges, toEventResponse(e))
	}
	for _, it := range d.Fleet.Items {
		out.Fleet.Items = append(out.Fleet.Items, dashboardFleetItem{
			ID: it.ID, Name: it.Name, AgentOnline: it.AgentOnline,
			AgentLastSeenAt: formatTimePtr(it.AgentLastSeenAt), LastEventAt: formatTimePtr(it.LastEventAt),
			EventsInRange: it.EventsInRange,
		})
	}
	for _, i := range d.Incidents.Latest {
		out.Incidents.Latest = append(out.Incidents.Latest, toIncidentResponse(i, ruleNames[i.RuleID]))
	}
	return out
}
