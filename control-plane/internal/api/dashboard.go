package api

import (
	"net/http"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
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
	End        string `json:"end"`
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

type dashboardPrevious struct {
	Events            int64 `json:"events"`
	Failed            int64 `json:"failed"`
	FailedLogins      int64 `json:"failed_logins"`
	DDL               int64 `json:"ddl"`
	PermissionChanges int64 `json:"permission_changes"`
}

type dashboardDatabase struct {
	InstanceID   string `json:"instance_id"`
	DatabaseName string `json:"database_name"`
	Count        int64  `json:"count"`
}

type dashboardObject struct {
	ObjectName string `json:"object_name"`
	Count      int64  `json:"count"`
}

type dashboardApplication struct {
	ApplicationName string `json:"application_name"`
	Count           int64  `json:"count"`
}

type dashboardAgentVersion struct {
	Version string `json:"version"`
	Count   int64  `json:"count"`
}

type dashboardInstanceRef struct {
	InstanceID string `json:"instance_id"`
	Name       string `json:"name"`
}

type dashboardRecentIncident struct {
	ID          string `json:"id"`
	RuleID      string `json:"rule_id"`
	RuleName    string `json:"rule_name"`
	Status      string `json:"status"`
	GroupKey    string `json:"group_key"`
	EventCount  int    `json:"event_count"`
	OpenedAt    string `json:"opened_at"`
	LastEventAt string `json:"last_event_at"`
}

type dashboardResponse struct {
	Range                     dashboardRange            `json:"range"`
	Totals                    dashboardTotals           `json:"totals"`
	Previous                  *dashboardPrevious        `json:"previous"`
	ByCategory                dashboardByCategory       `json:"by_category"`
	Series                    []dashboardPoint          `json:"series"`
	TopFailedPrincipals       []dashboardPrincipal      `json:"top_failed_principals"`
	TopFailedHosts            []dashboardHost           `json:"top_failed_hosts"`
	RecentChanges             []eventResponse           `json:"recent_changes"`
	Fleet                     dashboardFleet            `json:"fleet"`
	Incidents                 dashboardIncidents        `json:"incidents"`
	ByDatabase                []dashboardDatabase       `json:"by_database"`
	TopObjects                []dashboardObject         `json:"top_objects"`
	TopApplications           []dashboardApplication    `json:"top_applications"`
	RecentIncidents           []dashboardRecentIncident `json:"recent_incidents"`
	AgentsByVersion           []dashboardAgentVersion   `json:"agents_by_version"`
	CertsExpiring30d          int64                     `json:"certs_expiring_30d"`
	InstancesWithoutInventory []dashboardInstanceRef    `json:"instances_without_inventory"`
	Attention                 dashboardAttention        `json:"attention"`
}

// handleDashboard serves GET /api/dashboard?range=1h|24h|7d|30d|all&instance=<id>&database=<name>.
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
		writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
		return
	}
	// Read once, so the whole response uses one zone.
	loc, _, err := reports.PlatformLocation(r.Context(), s.store, s.log)
	if err != nil {
		s.internalError(w, "load platform time zone failed", err)
		return
	}
	now := s.now().UTC()
	d, err := s.store.Dashboard(r.Context(), store.DashboardParams{
		Range: rng, InstanceID: q.Get("instance"), DatabaseName: q.Get("database"),
		Now: now, OnlineWindow: agentOnlineWindow, Location: loc,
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
	attention, err := s.dashboardAttention(r.Context(), d, q.Get("instance"), now, s.languageFor(r))
	if err != nil {
		s.internalError(w, "dashboard attention failed", err)
		return
	}
	writeJSON(w, http.StatusOK, toDashboardResponse(d, names, attention))
}

func toDashboardResponse(d store.Dashboard, ruleNames map[string]string, attention dashboardAttention) dashboardResponse {
	out := dashboardResponse{
		Attention: attention,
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
		Series:                    make([]dashboardPoint, 0, len(d.Series)),
		TopFailedPrincipals:       make([]dashboardPrincipal, 0, len(d.TopFailedPrincipals)),
		TopFailedHosts:            make([]dashboardHost, 0, len(d.TopFailedHosts)),
		RecentChanges:             make([]eventResponse, 0, len(d.RecentChanges)),
		ByDatabase:                make([]dashboardDatabase, 0, len(d.ByDatabase)),
		TopObjects:                make([]dashboardObject, 0, len(d.TopObjects)),
		TopApplications:           make([]dashboardApplication, 0, len(d.TopApplications)),
		RecentIncidents:           make([]dashboardRecentIncident, 0, len(d.RecentIncidents)),
		AgentsByVersion:           make([]dashboardAgentVersion, 0, len(d.AgentsByVersion)),
		CertsExpiring30d:          d.CertsExpiring30d,
		InstancesWithoutInventory: make([]dashboardInstanceRef, 0, len(d.InstancesWithoutInventory)),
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
	if d.Previous != nil {
		out.Previous = &dashboardPrevious{
			Events: d.Previous.Events, Failed: d.Previous.Failed, FailedLogins: d.Previous.FailedLogins,
			DDL: d.Previous.DDL, PermissionChanges: d.Previous.Permission,
		}
	}
	for _, p := range d.Series {
		out.Series = append(out.Series, dashboardPoint{
			T: p.Start.UTC().Format(time.RFC3339), End: p.End.UTC().Format(time.RFC3339), Login: p.Categories["login"], DDL: p.Categories["ddl"],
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
	for _, row := range d.ByDatabase {
		out.ByDatabase = append(out.ByDatabase, dashboardDatabase{
			InstanceID: row.InstanceID, DatabaseName: row.DatabaseName, Count: row.Count,
		})
	}
	for _, row := range d.TopObjects {
		out.TopObjects = append(out.TopObjects, dashboardObject{ObjectName: row.Name, Count: row.Count})
	}
	for _, row := range d.TopApplications {
		out.TopApplications = append(out.TopApplications, dashboardApplication{ApplicationName: row.Name, Count: row.Count})
	}
	for _, i := range d.RecentIncidents {
		out.RecentIncidents = append(out.RecentIncidents, dashboardRecentIncident{
			ID: i.ID, RuleID: i.RuleID, RuleName: ruleNames[i.RuleID], Status: incidentStatusName(i.Status),
			GroupKey: i.GroupKey, EventCount: i.EventCount,
			OpenedAt: formatTime(i.OpenedAt), LastEventAt: formatTime(i.LastEventAt),
		})
	}
	for _, row := range d.AgentsByVersion {
		out.AgentsByVersion = append(out.AgentsByVersion, dashboardAgentVersion{Version: row.Version, Count: row.Count})
	}
	for _, ref := range d.InstancesWithoutInventory {
		out.InstancesWithoutInventory = append(out.InstancesWithoutInventory, dashboardInstanceRef{
			InstanceID: ref.ID, Name: ref.Name,
		})
	}
	return out
}
