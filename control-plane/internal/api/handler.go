package api

import (
	"context"
	"embed"
	"encoding/json"
	"errors"
	"io/fs"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/archive"
	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/stream"
	"github.com/sqlaudit/control-plane/internal/update"
	"github.com/sqlaudit/control-plane/internal/version"
)

//go:embed static
var staticFS embed.FS

// Store is the persistence the read API needs; *store.Store satisfies it.
type Store interface {
	QueryEvents(ctx context.Context, f store.EventFilter) ([]store.Event, int, error)
	QueryEventGroups(ctx context.Context, f store.EventFilter) ([]store.EventGroup, int, error)
	QueryEventGroupsPage(ctx context.Context, f store.EventFilter) (store.EventGroupPage, error)
	Timeline(ctx context.Context, f store.EventFilter, limit, offset int) ([]store.Event, int, error)
	EventByID(ctx context.Context, id string) (store.Event, error)
	EventParts(ctx context.Context, e store.Event) (store.EventParts, error)
	EventGroupForEvent(ctx context.Context, e store.Event) (store.EventGroup, error)
	SplitPartIDs(ctx context.Context, events []store.Event) (map[string]bool, error)
	IncidentDistinctStatements(ctx context.Context, sc store.IncidentScope) (int, error)
	Overview(ctx context.Context, f store.EventFilter) (int64, map[string]int64, *time.Time, error)
	ListInstances(ctx context.Context) ([]store.Instance, error)
	ListDatabases(ctx context.Context, instanceID string) ([]store.Database, error)
	ListAgents(ctx context.Context) ([]store.Agent, error)
	ListAgentAuditHealth(ctx context.Context) (map[string][]store.AuditHealth, error)
	ListAgentSpecState(ctx context.Context) (map[string]store.SpecState, error)
	ListInstanceCategories(ctx context.Context) (map[string]string, error)
	InstancesWithRowCounts(ctx context.Context) (map[string]bool, error)
	GetInstance(ctx context.Context, id string) (store.InstanceRecord, error)
	GetAgent(ctx context.Context, agentID string) (store.Agent, error)
	SetAgentUpdateTarget(ctx context.Context, agentID, target string) error
	ClearAgentUpdateTarget(ctx context.Context, agentID string) error
	Dashboard(ctx context.Context, p store.DashboardParams) (store.Dashboard, error)
	AlarmStore
	ExclusionStore
	StorageStore
	SMTPStore
	ArchiveStore
	ArchiveUnitStore
	HealthNotifyStore
	BaselineStore
	TimeZoneStore
	NotificationChannelStore
	SessionStore
	MFAStore
	APITokenStore
	AdminAuditStore
	LDAPStore
	InventoryStore
	LogStore
	OrderStore
	ReportStore
	EvidenceStore
	ReportScheduleStore
	BackupScheduleStore
	MaintenanceWindowStore
	RowCountStore
	IntegrityStore
}

type server struct {
	store     Store
	log       *slog.Logger
	factory   *FactoryDeps
	version   string
	dataDir   string
	lang      i18n.Lang
	smtp      *rules.SMTPSettings
	smtpKey   []byte
	smtpMu    sync.Mutex // serialises smtp settings writes
	portalTLS *PortalTLS

	router *rules.Router // notification channel delivery and its history (test endpoint)

	updateStatus     func() update.Status
	updateRefresh    func(context.Context) update.Status
	updateApplier    *update.Applier
	updateDownloader update.Downloader
	servedVersion    func(context.Context) string

	dir        auth.Directory
	now        func() time.Time
	throttle   *auth.Throttle // per username
	ipThrottle *auth.Throttle // per client IP, higher threshold (NAT/proxy)
	loginDelay time.Duration
	ldapMu     sync.Mutex // serialises directory settings writes

	consult *archive.Manager // temporary archive consult databases; nil without a data directory

	hub             *stream.Hub
	streamHeartbeat time.Duration
}

var validCategories = map[string]bool{
	"login":      true,
	"ddl":        true,
	"dml":        true,
	"permission": true,
	"admin":      true,
}

const agentOnlineWindow = health.OnlineWindow

// Option configures optional HTTP handler behavior.
type Option func(*handlerOptions)

type handlerOptions struct {
	allowedHosts     []string
	dataDir          string
	smtp             *rules.SMTPSettings
	smtpKey          []byte
	deliverer        *rules.Deliverer
	dir              auth.Directory
	now              func() time.Time
	loginDelay       time.Duration
	delaySet         bool
	updateStatus     func() update.Status
	updateRefresh    func(context.Context) update.Status
	updateApplier    *update.Applier
	updateDownloader update.Downloader
	servedVersion    func(context.Context) string
	lang             i18n.Lang
	background       context.Context
	hub              *stream.Hub
	streamHeartbeat  time.Duration
	portalTLS        *PortalTLS
}

// defaultLoginFailureDelay is the minimum duration of a failed login. It is
// meant to cover a typical directory bind round trip so unknown users (no user
// bind) and bad passwords (extra bind) are indistinguishable by timing.
const defaultLoginFailureDelay = 750 * time.Millisecond

// WithDirectory replaces the LDAP client used for directory login.
func WithDirectory(d auth.Directory) Option {
	return func(o *handlerOptions) { o.dir = d }
}

// WithClock replaces the clock used for sessions and login throttling.
func WithClock(now func() time.Time) Option {
	return func(o *handlerOptions) { o.now = now }
}

// WithLoginFailureDelay sets the minimum duration of a failed login (timing
// floor); zero disables it.
func WithLoginFailureDelay(d time.Duration) Option {
	return func(o *handlerOptions) { o.loginDelay, o.delaySet = d, true }
}

// WithAllowedHTTPHosts adds Host header names/IPs to the loopback allowlist.
// Entries may include a port, which is ignored; matching is case-insensitive.
func WithAllowedHTTPHosts(hosts ...string) Option {
	return func(o *handlerOptions) {
		o.allowedHosts = append(o.allowedHosts, hosts...)
	}
}

// WithBackgroundContext ties the handler's background work to ctx: the archive
// consult sessions are expired every minute and all dropped when ctx is done
// (controld shutdown). Without it they expire only when a consult request arrives.
func WithBackgroundContext(ctx context.Context) Option {
	return func(o *handlerOptions) { o.background = ctx }
}

// WithDataDir sets the control-plane data directory used by POST /api/backup.
func WithDataDir(dir string) Option {
	return func(o *handlerOptions) {
		o.dataDir = dir
	}
}

// WithUpdateStatus sets the source of the cached update-check status served by
// GET /api/update.
func WithUpdateStatus(status func() update.Status) Option {
	return func(o *handlerOptions) { o.updateStatus = status }
}

// WithServedVersion sets the source of the version of the served agent binary,
// the target of POST /api/agents/{id}/update. It returns "" when unknown.
func WithServedVersion(f func(context.Context) string) Option {
	return func(o *handlerOptions) { o.servedVersion = f }
}

// WithUpdateRefresh sets the forced check behind POST /api/update/check. It
// owns any cooldown; without it the endpoint answers the cached status.
func WithUpdateRefresh(refresh func(context.Context) update.Status) Option {
	return func(o *handlerOptions) { o.updateRefresh = refresh }
}

// WithUpdateApplier sets the applier behind POST /api/update/apply.
func WithUpdateApplier(a *update.Applier) Option {
	return func(o *handlerOptions) { o.updateApplier = a }
}

// WithUpdateDownloader overrides the installer downloader behind
// GET /api/update/installer (the zero value is the production default).
func WithUpdateDownloader(d update.Downloader) Option {
	return func(o *handlerOptions) { o.updateDownloader = d }
}

// WithSMTPSettings shares the live SMTP settings holder with the API and sets
// the master key used to encrypt the stored SMTP password. When the key is
// omitted the factory master key is used.
func WithSMTPSettings(live *rules.SMTPSettings, masterKey []byte) Option {
	return func(o *handlerOptions) {
		o.smtp = live
		o.smtpKey = masterKey
	}
}

// WithPortalTLS shares the live portal TLS certificate holder with the API so
// GET/PUT /api/settings/tls can report and update the served certificate.
func WithPortalTLS(p *PortalTLS) Option {
	return func(o *handlerOptions) { o.portalTLS = p }
}

// WithDeliverer replaces the notification channel deliverer behind
// POST /api/notification-channels/{id}/test (the default sends through the live
// SMTP settings and a 5s HTTP client).
func WithDeliverer(d *rules.Deliverer) Option {
	return func(o *handlerOptions) { o.deliverer = d }
}

// NewHandler returns the HTTP handler exposing the JSON read API under /api/
// and the embedded web UI at /. Every request must carry an allowed Host
// header (loopback plus configured hosts) and every /api route requires
// "Authorization: Bearer <adminToken>"; the static UI is public.
func NewHandler(st Store, log *slog.Logger, adminToken string, opts ...Option) http.Handler {
	return newHandler(st, log, nil, adminToken, opts...)
}

// NewHandlerWithFactory is NewHandler plus the agent factory endpoints
// (POST/GET/PATCH /api/instances, GET /api/instances/{id}/agent-bundle and
// GET /api/instances/{id}/agent-installer).
func NewHandlerWithFactory(st Store, log *slog.Logger, deps FactoryDeps, adminToken string, opts ...Option) http.Handler {
	return newHandler(st, log, &deps, adminToken, opts...)
}

func newHandler(st Store, log *slog.Logger, deps *FactoryDeps, adminToken string, opts ...Option) http.Handler {
	if log == nil {
		log = slog.Default()
	}
	var o handlerOptions
	for _, opt := range opts {
		if opt != nil {
			opt(&o)
		}
	}
	if o.smtp == nil {
		o.smtp = rules.NewSMTPSettings(rules.SMTPConfig{})
	}
	if len(o.smtpKey) == 0 && deps != nil {
		o.smtpKey = deps.MasterKey
	}
	if o.deliverer == nil {
		o.deliverer = rules.NewDeliverer(o.smtp)
	}
	if o.dir == nil {
		o.dir = auth.NewLDAP()
	}
	if o.now == nil {
		o.now = func() time.Time { return time.Now().UTC() }
	}
	if !o.delaySet {
		o.loginDelay = defaultLoginFailureDelay
	}
	if o.hub == nil {
		o.hub = stream.NewHub()
	}
	if o.streamHeartbeat <= 0 {
		o.streamHeartbeat = defaultStreamHeartbeat
	}
	s := &server{store: st, log: log, factory: deps, version: version.Current(), dataDir: o.dataDir, lang: o.lang, smtp: o.smtp, smtpKey: o.smtpKey,
		router:       &rules.Router{Store: st, Deliverer: o.deliverer, MasterKey: o.smtpKey, Logger: log, Now: o.now, Hub: o.hub},
		updateStatus: o.updateStatus, updateRefresh: o.updateRefresh, servedVersion: o.servedVersion, updateApplier: o.updateApplier, updateDownloader: o.updateDownloader,
		dir: o.dir, now: o.now, throttle: auth.NewThrottle(), ipThrottle: auth.NewThrottleWithLimit(auth.ThrottleIPMaxFailures), loginDelay: o.loginDelay,
		hub: o.hub, streamHeartbeat: o.streamHeartbeat, portalTLS: o.portalTLS}
	if o.dataDir != "" {
		// Creating the manager removes consult databases left by a previous run.
		m, err := archive.NewManager(filepath.Join(o.dataDir, archive.ConsultDirName), archive.ManagerOptions{Now: o.now})
		if err != nil {
			log.Error("archive consult unavailable", "error", err)
		} else {
			s.consult = m
			if o.background != nil {
				go m.Run(o.background, consultSweepInterval)
			}
		}
	}
	mux, policies := s.newMux()
	return withSecurityHeaders(withHSTS(requireAllowedHosts(o.allowedHosts, s.authenticate(adminToken, mux, policies))))
}

// consultSweepInterval is how often idle archive consult sessions are expired.
const consultSweepInterval = time.Minute

// route is one registered pattern with its mandatory access policy.
type route struct {
	pattern string
	handler http.HandlerFunc
	access  access
}

// routes is the single registration point of the API: the mux and the policy
// table are both built from it, so no route exists without a policy.
func (s *server) routes() []route {
	return []route{
		{"/api/auth/login", s.handleLogin, accessPublic},
		{"/api/auth/me", s.handleMe, accessAnyRole},
		{"/api/auth/logout", s.handleLogout, accessAnyRole},
		{"/api/auth/mfa", s.handleMFA, accessAnyRole},
		{"/api/auth/mfa/enroll", s.handleMFAEnroll, accessAnyRole},
		{"/api/auth/mfa/confirm", s.handleMFAConfirm, accessAnyRole},
		{"/api/auth/mfa/disable", s.handleMFADisable, accessAnyRole},
		{"/api/auth/tokens", s.handleAPITokens, accessAdmin},
		{"/api/auth/tokens/", s.handleAPITokenSub, accessAdmin},
		{"/api/auth/sessions", s.handleSessions, accessAdmin},
		{"/api/auth/sessions/", s.handleSessionSub, accessAdmin},
		{"/api/auth/audit", s.handleAdminAudit, accessAdmin},
		{"/api/session", s.handleSession, accessReadOnly},
		{"/api/stream", s.handleStream, accessReadOnly},
		{"/api/events", s.handleEvents, accessReadOnly},
		{"/api/events/", s.handleEventByID, accessReadOnly},
		{"/api/evidence", s.handleEvidence, accessReadOnly},
		{"/api/timeline", s.handleTimeline, accessReadOnly},
		{"/api/row-counts", s.handleRowCounts, accessReadOnly},
		{"/api/row-counts/script", s.handleRowCountsScript, accessAdmin},
		{"/api/instances", s.handleInstances, accessReadOnly},
		{"/api/instances/", s.handleInstanceSub, accessInstances},
		{"/api/databases", s.handleDatabases, accessReadOnly},
		{"/api/inventories/databases", s.handleInventoryDatabases, accessReadOnly},
		{"/api/inventories/tables", s.handleInventoryTables, accessReadOnly},
		{"/api/baseline", s.handleBaseline, accessReadOnly},
		{"/api/baseline/changes", s.handleBaselineChanges, accessReadOnly},
		{"/api/followed-tables", s.handleFollowedTables, accessReadOnly},
		{"/api/followed-tables/summary", s.handleFollowedTablesSummary, accessReadOnly},
		{"/api/agents", s.handleAgents, accessReadOnly},
		{"/api/agents/", s.handleAgentSub, accessAgentSub},
		{"/api/logs", s.handleLogs, accessReadOnly},
		{"/api/update", s.handleUpdate, accessReadOnly},
		{"/api/update/check", s.handleUpdateCheck, accessAdmin},
		{"/api/update/installer", s.handleUpdateInstaller, accessAdmin},
		{"/api/update/apply", s.handleUpdateApply, accessAdmin},
		{"/api/overview", s.handleOverview, accessReadOnly},
		{"/api/dashboard", s.handleDashboard, accessReadOnly},
		{"/api/reports/principal", s.handleReportPrincipal, accessReadOnly},
		{"/api/reports/instance", s.handleReportInstance, accessReadOnly},
		{"/api/reports/risk", s.handleReportRisk, accessReadOnly},
		{"/api/reports/export", s.handleReportExport, accessReadOnly},
		{"/api/reports/decisions", s.handleReportDecisions, accessReadOnly},
		{"/api/reports/decisions/", s.handleReportDecisionByID, accessAdmin},
		{"/api/report-schedules", s.handleReportSchedules, accessReadOnly},
		{"/api/report-schedules/", s.handleReportScheduleByID, accessReadOnly},
		{"/api/alarm-rules", s.handleAlarmRules, accessReadOnly},
		{"/api/alarm-rules/", s.handleAlarmRuleByID, accessReadOnly},
		{"/api/alarm-templates", s.handleAlarmTemplates, accessReadOnly},
		{"/api/alarm-templates/", s.handleAlarmTemplateAction, accessReadOnly},
		{"/api/incidents", s.handleIncidents, accessReadOnly},
		{"/api/incidents/", s.handleIncidentSub, accessReadOnly},
		{"/api/maintenance-windows", s.handleMaintenanceWindows, accessReadOnly},
		{"/api/maintenance-windows/", s.handleMaintenanceWindowByID, accessReadOnly},
		{"/api/exclusions", s.handleExclusions, accessReadOnly},
		{"/api/exclusions/", s.handleExclusionSub, accessReadOnly},
		{"/api/storage", s.handleStorage, accessReadOnly},
		{"/api/backup", s.handleBackup, accessAdmin},
		{"/api/backup-schedule", s.handleBackupSchedule, accessAdmin},
		{"/api/backups", s.handleBackups, accessAdmin},
		{"/api/backups/run", s.handleBackupRun, accessAdmin},
		{"/api/settings/smtp", s.handleSMTPSettings, accessAdmin},
		{"/api/settings/smtp/test", s.handleSMTPTest, accessAdmin},
		{"/api/settings/health", s.handleHealthSettings, accessAdmin},
		{"/api/settings/tls", s.handlePortalTLS, accessAdmin},
		{"/api/settings/timezone", s.handleTimezone, accessReadOnly},
		{"/api/timezones", s.handleTimezones, accessReadOnly},
		{"/api/notification-channels", s.handleNotificationChannels, accessAdmin},
		{"/api/notification-channels/", s.handleNotificationChannelByID, accessAdmin},
		{"/api/notification-deliveries", s.handleNotificationDeliveries, accessAdmin},
		{"/api/settings/archive", s.handleArchiveSettings, accessAdmin},
		{"/api/settings/archive/public-key", s.handleArchivePublicKey, accessAdmin},
		{"/api/archive/days", s.handleArchiveDays, accessAdmin},
		{"/api/archive/days/", s.handleArchiveDaySub, accessAdmin},
		{"/api/archive/consult", s.handleArchiveConsult, accessAdmin},
		{"/api/archive/consult/", s.handleArchiveConsultSub, accessAdmin},
		{"/api/settings/ldap", s.handleLDAPSettings, accessAdmin},
		{"/api/settings/ldap/test", s.handleLDAPTest, accessAdmin},
		{"/api/settings/ldap/groups", s.handleLDAPGroups, accessAdmin},
		{"/api/integrity/reconciliation", s.handleIntegrityReconciliation, accessReadOnly},
		{"/api/integrity/seals", s.handleIntegritySeals, accessReadOnly},
		{"/api/integrity/seal", s.handleIntegritySeal, accessAdmin},
		{"/api/integrity/verify", s.handleIntegrityVerify, accessReadOnly},
		{"/api/", s.handleNotFound, accessAnyRole},
		{"/api", s.handleNotFound, accessAnyRole},
	}
}

func (s *server) newMux() (*http.ServeMux, map[string]access) {
	mux := http.NewServeMux()
	policies := map[string]access{}
	for _, rt := range s.routes() {
		mux.HandleFunc(rt.pattern, rt.handler)
		policies[rt.pattern] = rt.access
	}
	mux.Handle("/", newStaticHandler())
	return mux, policies
}

const contentSecurityPolicy = "default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"

// withSecurityHeaders adds the baseline security headers to every response,
// including API JSON, errors and embedded static files.
func withSecurityHeaders(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("Content-Security-Policy", contentSecurityPolicy)
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		next.ServeHTTP(w, r)
	})
}

// withHSTS adds Strict-Transport-Security to responses served over TLS.
func withHSTS(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.TLS != nil {
			w.Header().Set("Strict-Transport-Security", "max-age=31536000")
		}
		next.ServeHTTP(w, r)
	})
}

// requireAllowedHosts rejects requests whose Host header is neither a loopback
// host nor in the configured allowlist, defending the API against DNS
// rebinding.
func requireAllowedHosts(hosts []string, next http.Handler) http.Handler {
	allowed := make(map[string]bool, len(hosts))
	for _, h := range hosts {
		if host := normalizeHost(h); host != "" {
			allowed[host] = true
		}
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !isLoopbackHost(r.Host) && !allowed[normalizeHost(r.Host)] {
			writeError(w, http.StatusForbidden, "host not allowed")
			return
		}
		next.ServeHTTP(w, r)
	})
}

func normalizeHost(hostport string) string {
	host, _, err := net.SplitHostPort(hostport)
	if err != nil {
		host = strings.TrimSuffix(strings.TrimPrefix(hostport, "["), "]")
	}
	return strings.ToLower(strings.TrimSpace(host))
}

func isLoopbackHost(hostport string) bool {
	host := normalizeHost(hostport)
	if host == "localhost" {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

func newStaticHandler() http.Handler {
	sub, err := fs.Sub(staticFS, "static")
	if err != nil {
		return http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			http.Error(w, "static files unavailable", http.StatusInternalServerError)
		})
	}
	return http.FileServer(http.FS(sub))
}

func (s *server) handleNotFound(w http.ResponseWriter, _ *http.Request) {
	writeError(w, http.StatusNotFound, "not found")
}

func requireGET(w http.ResponseWriter, r *http.Request) bool {
	if r.Method != http.MethodGet {
		w.Header().Set("Allow", http.MethodGet)
		writeError(w, http.StatusMethodNotAllowed, "method not allowed")
		return false
	}
	return true
}

type eventResponse struct {
	ID           string  `json:"id"`
	OccurredAt   string  `json:"occurred_at"`
	ReceivedAt   string  `json:"received_at"`
	InstanceID   string  `json:"instance_id"`
	DatabaseName *string `json:"database_name"`
	Engine       string  `json:"engine"`
	Category     string  `json:"category"`
	Action       string  `json:"action"`
	Principal    string  `json:"principal"`
	ClientHost   *string `json:"client_host"`
	ObjectName   *string `json:"object_name"`
	Success      bool    `json:"success"`
	Severity     string  `json:"severity"`
	SessionID    string  `json:"session_id"`
	SequenceNo   uint64  `json:"sequence_no"`
	Raw          string  `json:"raw"`

	ApplicationName *string `json:"application_name"`
	Statement       *string `json:"statement"`
	// SplitPart marks an event that is one part of a statement written as
	// several audit events. It is computed for the event list endpoints.
	SplitPart bool `json:"split_part"`
	// StatementIncomplete, MissingParts and MissingEnd are the additive split
	// statement warnings on grouped list items (detail sets its own fields).
	StatementIncomplete bool                `json:"statement_incomplete,omitempty"`
	MissingParts        []partRangeResponse `json:"missing_parts,omitempty"`
	MissingEnd          bool                `json:"missing_end,omitempty"`
	// QueryRows and QueryMs are the linked batch counts once per query, shown
	// only for access events of databases with row counts enabled.
	QueryRows     *int64 `json:"query_rows,omitempty"`
	QueryMs       *int64 `json:"query_ms,omitempty"`
	QueryUnlinked bool   `json:"query_unlinked,omitempty"`
	// Grouped list fields (absent in the flat response). GroupCount is the
	// number of child events; Children is bounded by store.MaxGroupChildren.
	GroupID           string               `json:"group_id,omitempty"`
	GroupRole         string               `json:"group_role,omitempty"`
	GroupParentID     string               `json:"group_parent_id,omitempty"`
	GroupCount        *int                 `json:"group_count,omitempty"`
	GroupLink         string               `json:"group_link,omitempty"`
	Children          []eventChildResponse `json:"children,omitempty"`
	ChildrenTotal     int                  `json:"children_total,omitempty"`
	ChildrenTruncated bool                 `json:"children_truncated,omitempty"`
}

func toEventResponse(e store.Event) eventResponse {
	return eventResponse{
		ID:           e.ID,
		OccurredAt:   e.OccurredAt.UTC().Format(time.RFC3339Nano),
		ReceivedAt:   e.ReceivedAt.UTC().Format(time.RFC3339Nano),
		InstanceID:   e.InstanceID,
		DatabaseName: e.DatabaseName,
		Engine:       e.Engine,
		Category:     e.Category,
		Action:       e.Action,
		Principal:    e.Principal,
		ClientHost:   e.ClientHost,
		ObjectName:   e.ObjectName,
		Success:      e.Success,
		Severity:     e.Severity,
		SessionID:    e.SessionID,
		SequenceNo:   e.SequenceNo,
		Raw:          e.Raw,

		ApplicationName: e.ApplicationName,
		Statement:       e.Statement,
	}
}

type eventsResponse struct {
	Items      []eventResponse `json:"items"`
	Total      int             `json:"total"`
	Limit      int             `json:"limit"`
	Offset     int             `json:"offset"`
	ScanCapped *bool           `json:"scan_capped,omitempty"`
}

// eventPartResponse is one audit part of a split statement. Offset and Length
// are UTF-8 byte offsets into joined_statement.
type eventPartResponse struct {
	ID         string  `json:"id"`
	SequenceNo uint64  `json:"sequence_no"`
	Statement  *string `json:"statement"`
	IsThis     bool    `json:"is_this"`
	Offset     int     `json:"offset"`
	Length     int     `json:"length"`
}

// partRangeResponse is a range of audit sequence numbers, both ends included.
type partRangeResponse struct {
	From int64 `json:"from"`
	To   int64 `json:"to"`
}

// eventDetailResponse is GET /api/events/{id}: the event plus its statement
// parts reconstructed at read time.
type eventDetailResponse struct {
	eventResponse
	Parts           []eventPartResponse `json:"parts"`
	JoinedStatement string              `json:"joined_statement"`
	// StatementIncomplete says the statement text is not known to be whole.
	StatementIncomplete bool                      `json:"statement_incomplete"`
	MissingParts        []partRangeResponse       `json:"missing_parts"`
	MissingEnd          bool                      `json:"missing_end"`
	QueryResult         *queryResultResponse      `json:"query_result,omitempty"`
	Group               *eventGroupDetailResponse `json:"group,omitempty"`
}

type queryResultResponse struct {
	RowsReturned    *int64    `json:"rows_returned,omitempty"`
	RowsAffected    *int64    `json:"rows_affected,omitempty"`
	DurationMs      *int64    `json:"duration_ms,omitempty"`
	Tables          *[]string `json:"tables,omitempty"`
	BatchID         string    `json:"batch_id,omitempty"`
	BatchOccurredAt string    `json:"batch_occurred_at,omitempty"`
	Unlinked        string    `json:"unlinked,omitempty"`
}

func toQueryResultResponse(q *store.QueryResult) *queryResultResponse {
	if q == nil {
		return nil
	}
	if q.Unlinked != "" {
		return &queryResultResponse{Unlinked: q.Unlinked}
	}
	rowsReturned, rowsAffected, duration := q.RowsReturned, q.RowsAffected, q.DurationMs
	tables := q.Tables
	if tables == nil {
		tables = []string{}
	}
	return &queryResultResponse{
		RowsReturned: &rowsReturned, RowsAffected: &rowsAffected, DurationMs: &duration,
		Tables: &tables, BatchID: q.BatchID, BatchOccurredAt: formatTime(q.BatchOccurredAt),
	}
}

// handleEvents serves GET /api/events. Filters: instance (instance_id),
// database (database_name), category, action, q (substring search), object
// (exact case-insensitive match on object_name, e.g. dbo.Clientes), statement
// (exact case-insensitive match on the truncated statement text), label
// (trimmed exact case-insensitive match on a followed table label or an
// inventory column's native sensitivity_label; empty disables it), principal
// and client_host (exact, case-sensitive), success, from, to, grouped, limit
// and offset. grouped=1 pages logical query groups instead of raw events;
// absent or grouped=0 keeps the flat contract.
func (s *server) handleEvents(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	f, msg := parseEventFilter(r.URL.Query())
	if msg != "" {
		writeError(w, http.StatusBadRequest, msg)
		return
	}
	if f.Grouped {
		page, err := s.store.QueryEventGroupsPage(r.Context(), f)
		if err != nil {
			s.log.Error("query event groups failed", "error", err)
			writeError(w, http.StatusInternalServerError, "internal server error")
			return
		}
		items := newGroupedEventsResponse(page.Groups, page.Total, page.ScanCapped, f)
		annotateGroupedQueryResults(page.QueryResults, page.Groups, items.Items)
		writeJSON(w, http.StatusOK, items)
		return
	}
	evs, total, err := s.store.QueryEvents(r.Context(), f)
	if err != nil {
		s.log.Error("query events failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	split, err := s.store.SplitPartIDs(r.Context(), evs)
	if err != nil {
		s.log.Error("mark split statement parts failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	items := newEventsResponseWithSplit(evs, total, f, split)
	if err := s.annotateQueryResults(r.Context(), evs, items.Items); err != nil {
		s.log.Error("annotate query results failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	writeJSON(w, http.StatusOK, items)
}

func (s *server) annotateQueryResults(ctx context.Context, evs []store.Event, items []eventResponse) error {
	results, err := s.store.AnnotateEventQueryResults(ctx, evs)
	if err != nil {
		return err
	}
	for i := range items {
		qr, ok := results[items[i].ID]
		if !ok {
			continue
		}
		applyQueryResultToEvent(qr, &items[i])
	}
	return nil
}

// parseEventFilter builds the filter and page of an events request from its
// query string; msg is the 400 error text, empty when the query is valid. It
// is shared by /api/events and the archive consult events.
func parseEventFilter(q url.Values) (f store.EventFilter, msg string) {
	f = store.EventFilter{
		InstanceID:     q.Get("instance"),
		DatabaseName:   q.Get("database"),
		Category:       q.Get("category"),
		Action:         q.Get("action"),
		Object:         q.Get("object"),
		Statement:      q.Get("statement"),
		Label:          strings.TrimSpace(q.Get("label")),
		Principal:      q.Get("principal"),
		ClientHost:     q.Get("client_host"),
		Query:          q.Get("q"),
		StatementQuery: q.Get("statement_q"),
	}
	if v := q.Get("include_batches"); v != "" {
		switch v {
		case "1":
			f.IncludeBatches = true
		case "0":
		default:
			return f, "include_batches must be 0 or 1"
		}
	}
	if v := q.Get("grouped"); v != "" {
		switch v {
		case "1":
			f.Grouped = true
		case "0":
		default:
			return f, "grouped must be 0 or 1"
		}
	}
	if f.Category != "" && !validCategories[f.Category] {
		return f, "unknown category"
	}
	if v := q.Get("success"); v != "" {
		switch v {
		case "true":
			b := true
			f.Success = &b
		case "false":
			b := false
			f.Success = &b
		default:
			return f, "success must be true or false"
		}
	}
	if v := q.Get("from"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			return f, "from must be RFC3339"
		}
		f.From = t
	}
	if v := q.Get("to"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			return f, "to must be RFC3339"
		}
		f.To = t
	}
	f.Limit = store.DefaultEventLimit
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 {
			return f, "limit must be a positive integer"
		}
		if n > store.MaxEventLimit {
			n = store.MaxEventLimit
		}
		f.Limit = n
	}
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			return f, "offset must be a non-negative integer"
		}
		f.Offset = n
	}
	return f, ""
}

func newEventsResponse(evs []store.Event, total int, f store.EventFilter) eventsResponse {
	out := make([]eventResponse, 0, len(evs))
	for _, e := range evs {
		out = append(out, toEventResponse(e))
	}
	return eventsResponse{Items: out, Total: total, Limit: f.Limit, Offset: f.Offset}
}

func newEventsResponseWithSplit(evs []store.Event, total int, f store.EventFilter, split map[string]bool) eventsResponse {
	out := newEventsResponse(evs, total, f)
	for i := range out.Items {
		out.Items[i].SplitPart = split[evs[i].ID]
	}
	return out
}

func (s *server) handleEventByID(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	id := strings.TrimPrefix(r.URL.Path, "/api/events/")
	if id == "" || strings.Contains(id, "/") {
		s.handleNotFound(w, r)
		return
	}
	ev, err := s.store.EventByID(r.Context(), id)
	if errors.Is(err, store.ErrEventNotFound) {
		writeError(w, http.StatusNotFound, "event not found")
		return
	}
	if err != nil {
		s.log.Error("get event failed", "event_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	parts, err := s.store.EventParts(r.Context(), ev)
	if err != nil {
		s.log.Error("get event parts failed", "event_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	split, err := s.store.SplitPartIDs(r.Context(), []store.Event{ev})
	if err != nil {
		s.log.Error("mark split statement part failed", "event_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := eventDetailResponse{eventResponse: toEventResponse(ev), Parts: make([]eventPartResponse, 0, len(parts.Parts)), JoinedStatement: parts.JoinedStatement,
		StatementIncomplete: parts.Incomplete, MissingParts: make([]partRangeResponse, 0, len(parts.MissingParts)), MissingEnd: parts.MissingEnd}
	out.SplitPart = split[ev.ID]
	for _, m := range parts.MissingParts {
		out.MissingParts = append(out.MissingParts, partRangeResponse{From: m.From, To: m.To})
	}
	for _, p := range parts.Parts {
		out.Parts = append(out.Parts, eventPartResponse{ID: p.ID, SequenceNo: p.SequenceNo, Statement: p.Statement, IsThis: p.IsThis,
			Offset: p.Offset, Length: p.Length})
	}
	group, err := s.store.EventGroupForEvent(r.Context(), ev)
	if err != nil {
		s.log.Error("get event group failed", "event_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	groupResp := toEventGroupDetailResponse(group)
	out.Group = &groupResp
	qr, err := s.store.QueryResultForEvent(r.Context(), ev)
	if err != nil {
		s.log.Error("get event query result failed", "event_id", id, "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out.QueryResult = toQueryResultResponse(qr)
	writeJSON(w, http.StatusOK, out)
}

func formatTime(t time.Time) string {
	return t.UTC().Format(time.RFC3339Nano)
}

func formatTimePtr(t time.Time) *string {
	if t.IsZero() {
		return nil
	}
	v := formatTime(t)
	return &v
}

func stringPtrOrNil(s string) *string {
	if s == "" {
		return nil
	}
	v := s
	return &v
}

func splitCategories(csv string) []string {
	out := make([]string, 0)
	for _, part := range strings.Split(csv, ",") {
		if c := strings.TrimSpace(part); c != "" {
			out = append(out, c)
		}
	}
	return out
}

type instanceResponse struct {
	ID              string   `json:"id"`
	Name            string   `json:"name"`
	Engine          string   `json:"engine"`
	Host            string   `json:"host"`
	Port            int      `json:"port"`
	Environment     string   `json:"environment"`
	Categories      []string `json:"categories"`
	EventCount      int64    `json:"event_count"`
	LastEventAt     *string  `json:"last_event_at"`
	AgentStatus     *string  `json:"agent_status"`
	AgentLastSeenAt *string  `json:"agent_last_seen_at"`
	Revoked         bool     `json:"revoked"`
	RevokedAt       *string  `json:"revoked_at"`
}

func (s *server) handleInstances(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodPost:
		s.handleCreateInstance(w, r)
		return
	case http.MethodGet:
	default:
		w.Header().Set("Allow", "GET, POST")
		writeError(w, http.StatusMethodNotAllowed, "method not allowed")
		return
	}
	instances, err := s.store.ListInstances(r.Context())
	if err != nil {
		s.log.Error("list instances failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]instanceResponse, 0, len(instances))
	for _, i := range instances {
		out = append(out, instanceResponse{
			ID: i.ID, Name: i.Name, Engine: i.Engine, Host: i.Host, Port: i.Port,
			Environment: i.Environment, Categories: splitCategories(i.Categories),
			EventCount: i.EventCount, LastEventAt: formatTimePtr(i.LastEventAt),
			AgentStatus: stringPtrOrNil(i.AgentStatus), AgentLastSeenAt: formatTimePtr(i.AgentLastSeenAt),
			Revoked: !i.RevokedAt.IsZero(), RevokedAt: formatTimePtr(i.RevokedAt),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type databaseResponse struct {
	InstanceID   string  `json:"instance_id"`
	DatabaseName string  `json:"database_name"`
	EventCount   int64   `json:"event_count"`
	LastEventAt  *string `json:"last_event_at"`
}

func (s *server) handleDatabases(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	dbs, err := s.store.ListDatabases(r.Context(), r.URL.Query().Get("instance"))
	if err != nil {
		s.log.Error("list databases failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	out := make([]databaseResponse, 0, len(dbs))
	for _, d := range dbs {
		out = append(out, databaseResponse{
			InstanceID: d.InstanceID, DatabaseName: d.DatabaseName,
			EventCount: d.EventCount, LastEventAt: formatTimePtr(d.LastEventAt),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type agentResponse struct {
	ID              string  `json:"id"`
	InstanceID      string  `json:"instance_id"`
	Version         string  `json:"version"`
	Status          string  `json:"status"`
	Online          bool    `json:"online"`
	LastSeenAt      *string `json:"last_seen_at"`
	LatestVersion   string  `json:"latest_version"`
	UpdateAvailable bool    `json:"update_available"`
	Revoked         bool    `json:"revoked"`
	RevokedAt       *string `json:"revoked_at"`
	UpdateTarget    string  `json:"update_target"`
	// UpdateBlocked is why the agent is not applying its update target; absent
	// otherwise.
	UpdateBlocked string              `json:"update_blocked,omitempty"`
	Health        agentHealthResponse `json:"health"`
}

func isAgentOnline(lastSeen, now time.Time) bool {
	if lastSeen.IsZero() {
		return false
	}
	return now.Sub(lastSeen) <= agentOnlineWindow
}

func (s *server) handleAgents(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	lang := s.languageFor(r)
	agents, err := s.store.ListAgents(r.Context())
	if err != nil {
		s.log.Error("list agents failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	audits, err := s.store.ListAgentAuditHealth(r.Context())
	if err != nil {
		s.log.Error("list agent audit health failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	in, err := s.loadDriftInputs(r.Context(), true)
	if err != nil {
		s.log.Error("load drift inputs failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	now := time.Now().UTC()
	out := make([]agentResponse, 0, len(agents))
	for _, a := range agents {
		blocked := ""
		if a.UpdateTarget != "" {
			rt, err := s.store.GetAgentRuntime(r.Context(), a.ID)
			if err != nil {
				s.internalError(w, "get agent runtime failed", err, "agent_id", a.ID)
				return
			}
			blocked = rt.RestartBlocker
		}
		out = append(out, agentResponse{
			ID: a.ID, InstanceID: a.InstanceID, Version: a.Version, Status: a.Status,
			Online: isAgentOnline(a.LastSeenAt, now), LastSeenAt: formatTimePtr(a.LastSeenAt),
			LatestVersion: s.version, UpdateAvailable: version.UpdateAvailable(a.Version, s.version),
			Revoked: !a.RevokedAt.IsZero(), RevokedAt: formatTimePtr(a.RevokedAt),
			UpdateTarget: a.UpdateTarget, UpdateBlocked: blocked,
			Health: agentHealth(a, audits[a.ID], now, in, lang),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type overviewResponse struct {
	EventCount       int64               `json:"event_count"`
	EventsByCategory map[string]int64    `json:"events_by_category"`
	AgentsOnline     int                 `json:"agents_online"`
	AgentsHealth     agentsHealthSummary `json:"agents_health"`
	LastEventAt      *string             `json:"last_event_at"`
	Version          string              `json:"version"`
}

func (s *server) handleOverview(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	lang := s.languageFor(r)
	q := r.URL.Query()
	f := store.EventFilter{
		InstanceID:   q.Get("instance"),
		DatabaseName: q.Get("database"),
	}
	if v := q.Get("from"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			writeError(w, http.StatusBadRequest, "from must be RFC3339")
			return
		}
		f.From = t
	}
	if v := q.Get("to"); v != "" {
		t, err := time.Parse(time.RFC3339, v)
		if err != nil {
			writeError(w, http.StatusBadRequest, "to must be RFC3339")
			return
		}
		f.To = t
	}
	total, byCategory, lastEventAt, err := s.store.Overview(r.Context(), f)
	if err != nil {
		s.log.Error("overview events failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	if byCategory == nil {
		byCategory = map[string]int64{}
	}
	agents, err := s.store.ListAgents(r.Context())
	if err != nil {
		s.log.Error("list agents failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	now := time.Now().UTC()
	var allowed map[string]bool
	if f.DatabaseName != "" {
		dbs, err := s.store.ListDatabases(r.Context(), f.InstanceID)
		if err != nil {
			s.log.Error("list databases failed", "error", err)
			writeError(w, http.StatusInternalServerError, "internal server error")
			return
		}
		allowed = make(map[string]bool)
		for _, d := range dbs {
			if d.DatabaseName == f.DatabaseName {
				allowed[d.InstanceID] = true
			}
		}
	}
	audits, err := s.store.ListAgentAuditHealth(r.Context())
	if err != nil {
		s.log.Error("list agent audit health failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	in, err := s.loadDriftInputs(r.Context(), false)
	if err != nil {
		s.log.Error("load drift inputs failed", "error", err)
		writeError(w, http.StatusInternalServerError, "internal server error")
		return
	}
	online := 0
	var healthSummary agentsHealthSummary
	for _, a := range agents {
		inScope := true
		if allowed != nil {
			inScope = allowed[a.InstanceID]
		} else if f.InstanceID != "" {
			inScope = a.InstanceID == f.InstanceID
		}
		if !inScope {
			continue
		}
		if isAgentOnline(a.LastSeenAt, now) {
			online++
		}
		switch agentHealth(a, audits[a.ID], now, in, lang).Status {
		case health.StatusWarn:
			healthSummary.Warn++
		case health.StatusCritical:
			healthSummary.Critical++
		}
	}
	var last *string
	if lastEventAt != nil {
		last = formatTimePtr(*lastEventAt)
	}
	writeJSON(w, http.StatusOK, overviewResponse{
		EventCount: total, EventsByCategory: byCategory, AgentsOnline: online, AgentsHealth: healthSummary, LastEventAt: last,
		Version: s.version,
	})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

// writeCodedError adds a stable machine code next to the human message, and
// cert_hosts when the caller passes certificate host names.
func writeCodedError(w http.ResponseWriter, status int, msg, code string, certHosts ...string) {
	body := map[string]any{"error": msg, "code": code}
	if len(certHosts) > 0 {
		body["cert_hosts"] = certHosts
	}
	writeJSON(w, status, body)
}
