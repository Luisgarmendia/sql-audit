package api

import (
	"net/http"
	"net/http/httptest"
	"testing"
)

// routePolicy is the reviewed policy of every registered route: whether it is
// public, and whether a viewer may GET / POST it. Adding a route to
// (*server).routes without adding it here fails TestEveryRouteHasReviewedPolicy.
var routePolicy = map[string]struct{ public, viewerGET, viewerPOST bool }{
	"/api/auth/login":                  {public: true},
	"/api/auth/me":                     {viewerGET: true, viewerPOST: true},
	"/api/auth/logout":                 {viewerGET: true, viewerPOST: true},
	"/api/auth/mfa":                    {viewerGET: true, viewerPOST: true},
	"/api/auth/mfa/enroll":             {viewerGET: true, viewerPOST: true},
	"/api/auth/mfa/confirm":            {viewerGET: true, viewerPOST: true},
	"/api/auth/mfa/disable":            {viewerGET: true, viewerPOST: true},
	"/api/auth/tokens":                 {},
	"/api/auth/tokens/":                {},
	"/api/auth/sessions":               {},
	"/api/auth/sessions/":              {},
	"/api/auth/audit":                  {},
	"/api/session":                     {viewerGET: true},
	"/api/stream":                      {viewerGET: true},
	"/api/events":                      {viewerGET: true},
	"/api/events/":                     {viewerGET: true},
	"/api/evidence":                    {viewerGET: true},
	"/api/timeline":                    {viewerGET: true},
	"/api/row-counts":                  {viewerGET: true},
	"/api/row-counts/script":           {},
	"/api/instances":                   {viewerGET: true},
	"/api/instances/":                  {viewerGET: true}, // plain /api/instances/{id}; downloads are covered by TestInstanceSubpathPolicy
	"/api/databases":                   {viewerGET: true},
	"/api/inventories/databases":       {viewerGET: true},
	"/api/inventories/tables":          {viewerGET: true},
	"/api/baseline":                    {viewerGET: true},
	"/api/baseline/changes":            {viewerGET: true},
	"/api/followed-tables":             {viewerGET: true},
	"/api/followed-tables/summary":     {viewerGET: true},
	"/api/agents":                      {viewerGET: true},
	"/api/agents/":                     {},
	"/api/logs":                        {viewerGET: true},
	"/api/update":                      {viewerGET: true},
	"/api/update/check":                {},
	"/api/update/installer":            {},
	"/api/update/apply":                {},
	"/api/overview":                    {viewerGET: true},
	"/api/dashboard":                   {viewerGET: true},
	"/api/reports/principal":           {viewerGET: true},
	"/api/reports/instance":            {viewerGET: true},
	"/api/reports/risk":                {viewerGET: true},
	"/api/reports/export":              {viewerGET: true},
	"/api/reports/decisions":           {viewerGET: true},
	"/api/reports/decisions/":          {},
	"/api/report-schedules":            {viewerGET: true},
	"/api/report-schedules/":           {viewerGET: true},
	"/api/alarm-rules":                 {viewerGET: true},
	"/api/alarm-rules/":                {viewerGET: true},
	"/api/alarm-templates":             {viewerGET: true},
	"/api/alarm-templates/":            {viewerGET: true},
	"/api/incidents":                   {viewerGET: true},
	"/api/incidents/":                  {viewerGET: true},
	"/api/maintenance-windows":         {viewerGET: true},
	"/api/maintenance-windows/":        {viewerGET: true},
	"/api/exclusions":                  {viewerGET: true},
	"/api/exclusions/":                 {viewerGET: true},
	"/api/storage":                     {viewerGET: true},
	"/api/backup":                      {},
	"/api/backup-schedule":             {},
	"/api/backups":                     {},
	"/api/backups/run":                 {},
	"/api/settings/smtp":               {},
	"/api/settings/smtp/test":          {},
	"/api/settings/health":             {},
	"/api/settings/tls":                {},
	"/api/settings/timezone":           {viewerGET: true},
	"/api/timezones":                   {viewerGET: true},
	"/api/notification-channels":       {},
	"/api/notification-channels/":      {},
	"/api/notification-deliveries":     {},
	"/api/settings/archive":            {},
	"/api/settings/archive/public-key": {},
	"/api/archive/days":                {},
	"/api/archive/days/":               {},
	"/api/archive/consult":             {},
	"/api/archive/consult/":            {},
	"/api/settings/ldap":               {},
	"/api/settings/ldap/test":          {},
	"/api/settings/ldap/groups":        {},
	"/api/integrity/reconciliation":    {viewerGET: true},
	"/api/integrity/seals":             {viewerGET: true},
	"/api/integrity/seal":              {},
	"/api/integrity/verify":            {viewerGET: true},
	"/api/":                            {viewerGET: true, viewerPOST: true},
	"/api":                             {viewerGET: true, viewerPOST: true},
}

func TestEveryRouteHasReviewedPolicy(t *testing.T) {
	s := &server{}
	seen := map[string]bool{}
	for _, rt := range s.routes() {
		want, ok := routePolicy[rt.pattern]
		if !ok {
			t.Errorf("route %s has no reviewed entry in routePolicy", rt.pattern)
			continue
		}
		if seen[rt.pattern] {
			t.Errorf("route %s registered twice", rt.pattern)
		}
		seen[rt.pattern] = true
		allow := func(method string) bool {
			return rt.access.viewer != nil && rt.access.viewer(httptest.NewRequest(method, rt.pattern, nil))
		}
		if rt.access.public != want.public || allow(http.MethodGet) != want.viewerGET || allow(http.MethodPost) != want.viewerPOST {
			t.Errorf("route %s policy = public:%v get:%v post:%v, want %+v", rt.pattern, rt.access.public, allow(http.MethodGet), allow(http.MethodPost), want)
		}
		// no route may let a viewer mutate except the explicit any-role ones
		for _, m := range []string{http.MethodPut, http.MethodPatch, http.MethodDelete} {
			if allow(m) != want.viewerPOST {
				t.Errorf("route %s viewer %s = %v, want %v", rt.pattern, m, allow(m), want.viewerPOST)
			}
		}
	}
	for p := range routePolicy {
		if !seen[p] {
			t.Errorf("routePolicy entry %s is not a registered route", p)
		}
	}
}

func TestFollowedTablesScriptRouteRemoved(t *testing.T) {
	s := &server{}
	for _, rt := range s.routes() {
		if rt.pattern == "/api/followed-tables/script" {
			t.Fatal("removed script route /api/followed-tables/script is still registered")
		}
	}
}

func TestInstanceSubpathPolicy(t *testing.T) {
	for path, want := range map[string]bool{
		"/api/instances/x":                 true,
		"/api/instances/x/scripts":         true,
		"/api/instances/x/scripts/a":       false,
		"/api/instances/x/agent-bundle":    false,
		"/api/instances/x/agent-installer": false,
		"/api/instances/x/revoke":          false,
		"/api/instances/x/certificates":    false,
		"/api/instances/x/anything-new":    false,
		"/api/instances/x/scripts/a/b":     false,
	} {
		if got := accessInstances.viewer(httptest.NewRequest(http.MethodGet, path, nil)); got != want {
			t.Errorf("viewer GET %s = %v, want %v", path, got, want)
		}
		if accessInstances.viewer(httptest.NewRequest(http.MethodPatch, path, nil)) {
			t.Errorf("viewer PATCH %s must be denied", path)
		}
	}
}
