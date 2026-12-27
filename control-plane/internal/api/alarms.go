package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"mime"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/reports"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

// AlarmStore is the alarm rule and incident persistence the API needs.
type AlarmStore interface {
	CreateRule(ctx context.Context, r store.AlarmRule, now time.Time) (store.AlarmRule, error)
	UpdateRule(ctx context.Context, r store.AlarmRule) (store.AlarmRule, error)
	ListRules(ctx context.Context) ([]store.AlarmRule, error)
	GetRule(ctx context.Context, id string) (store.AlarmRule, error)
	SetRuleEnabled(ctx context.Context, id string, enabled bool) error
	SetRuleSilenceMinutes(ctx context.Context, id string, minutes int) error
	SetRuleChannels(ctx context.Context, ruleID string, channelIDs []string) error
	ListRuleChannelRefs(ctx context.Context) (map[string][]store.ChannelRef, error)
	DeleteRule(ctx context.Context, id string) error
	ListIncidents(ctx context.Context, ruleID string, statuses ...string) ([]store.Incident, error)
	GetIncident(ctx context.Context, id string) (store.Incident, error)
	AckIncidentBy(ctx context.Context, id, by string, at time.Time) error
	ResolveIncidentBy(ctx context.Context, id, by string, now time.Time) error
	AddIncidentNote(ctx context.Context, incidentID, author, text string, at time.Time) (store.IncidentNote, error)
	ListIncidentNotes(ctx context.Context, incidentID string) ([]store.IncidentNote, error)
	IncidentEvents(ctx context.Context, sc store.IncidentScope, limit, offset int) ([]store.Event, int, error)
	IncidentBreakdown(ctx context.Context, sc store.IncidentScope) (store.IncidentBreakdown, error)
	PreviewAlarmRule(ctx context.Context, r store.AlarmRule, rng string, now time.Time) (store.AlarmPreview, error)
}

// API status for an acknowledged incident; the store calls it "acknowledged".
const incidentStatusAck = "ack"

func (s *server) smtpHostConfigured() bool {
	return s.smtp.Configured()
}

// alarmFilterJSON is the filter wire shape, shared with the store matcher.
type alarmFilterJSON = store.AlarmFilter

type alarmRuleResponse struct {
	ID             string          `json:"id"`
	Name           string          `json:"name"`
	Filter         alarmFilterJSON `json:"filter"`
	GroupBy        []string        `json:"group_by"`
	Threshold      int             `json:"threshold"`
	WindowSeconds  int             `json:"window_seconds"`
	SilenceMinutes int             `json:"silence_minutes"`
	NotifyChannel  string          `json:"notify_channel"`
	NotifyTarget   string          `json:"notify_target"`
	Channels       []channelRef    `json:"channels"`
	Enabled        bool            `json:"enabled"`
	CreatedAt      string          `json:"created_at"`
	// TemplateKey is present only on rules activated from the catalog.
	TemplateKey string `json:"template_key,omitempty"`
	ruleConditionsJSON
}

// ruleConditionsJSON are the optional rule conditions, absent when unset.
type ruleConditionsJSON struct {
	AfterFailures   *store.AlarmFailures  `json:"after_failures,omitempty"`
	OutsideSchedule *store.AlarmSchedule  `json:"outside_schedule,omitempty"`
	FirstSeen       *store.AlarmFirstSeen `json:"first_seen,omitempty"`
	RowsOver        *int                  `json:"rows_over,omitempty"`
	Classified      *bool                 `json:"classified,omitempty"`
}

func toRuleConditions(r store.AlarmRule) ruleConditionsJSON {
	return ruleConditionsJSON{AfterFailures: r.AfterFailures, OutsideSchedule: r.OutsideSchedule,
		FirstSeen: r.FirstSeen, RowsOver: r.RowsOver, Classified: r.Classified}
}

// optionalField tells an omitted field (keep the stored value) from null
// (remove it) in an update.
type optionalField[T any] struct {
	set   bool
	value *T
}

func (f *optionalField[T]) UnmarshalJSON(data []byte) error {
	f.set = true
	dec := json.NewDecoder(bytes.NewReader(data))
	dec.DisallowUnknownFields()
	return dec.Decode(&f.value)
}

// channelRef is a notification channel as listed in a rule response.
type channelRef struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Type string `json:"type"`
}

// toAlarmRuleResponse builds the rule answer. notify_channel and notify_target
// are the legacy fields kept for one version: the target is never returned for
// webhook-type channels, whose URL carries a secret token.
func toAlarmRuleResponse(r store.AlarmRule, refs []store.ChannelRef) alarmRuleResponse {
	gb := r.GroupBy
	if gb == nil {
		gb = []string{}
	}
	target := r.NotifyTarget
	switch r.NotifyChannel {
	case store.ChannelWebhook, store.ChannelSlack, store.ChannelTeams:
		target = ""
	}
	channels := make([]channelRef, 0, len(refs))
	for _, c := range refs {
		channels = append(channels, channelRef{ID: c.ID, Name: c.Name, Type: c.Type})
	}
	return alarmRuleResponse{
		ID: r.ID, Name: r.Name, Filter: alarmFilterJSON(r.Filter), GroupBy: gb,
		Threshold: r.Threshold, WindowSeconds: r.WindowSeconds, SilenceMinutes: r.SilenceMinutes,
		NotifyChannel: r.NotifyChannel, NotifyTarget: target, Channels: channels, Enabled: r.Enabled,
		CreatedAt: formatTime(r.CreatedAt), TemplateKey: r.TemplateID,
		ruleConditionsJSON: toRuleConditions(r),
	}
}

// ruleResponse is toAlarmRuleResponse with the rule's channels loaded.
func (s *server) ruleResponse(ctx context.Context, r store.AlarmRule) (alarmRuleResponse, error) {
	refs, err := s.store.ListRuleChannelRefs(ctx)
	if err != nil {
		return alarmRuleResponse{}, err
	}
	return toAlarmRuleResponse(r, refs[r.ID]), nil
}

type createAlarmRuleRequest struct {
	Name           string          `json:"name"`
	Filter         alarmFilterJSON `json:"filter"`
	GroupBy        []string        `json:"group_by"`
	Threshold      int             `json:"threshold"`
	WindowSeconds  int             `json:"window_seconds"`
	SilenceMinutes int             `json:"silence_minutes"`
	ruleConditionsJSON
	// ChannelIDs are the notification channels of the rule. NotifyChannel and
	// NotifyTarget are legacy, accepted for one version and converted to a channel.
	ChannelIDs    []string `json:"channel_ids"`
	NotifyChannel string   `json:"notify_channel"`
	NotifyTarget  string   `json:"notify_target"`
}

type updateAlarmRuleRequest struct {
	Name           string          `json:"name"`
	Filter         alarmFilterJSON `json:"filter"`
	GroupBy        []string        `json:"group_by"`
	Threshold      int             `json:"threshold"`
	WindowSeconds  int             `json:"window_seconds"`
	SilenceMinutes *int            `json:"silence_minutes"`
	ChannelIDs     []string        `json:"channel_ids"`
	NotifyChannel  string          `json:"notify_channel"`
	NotifyTarget   string          `json:"notify_target"`
	Enabled        *bool           `json:"enabled"`

	AfterFailures   optionalField[store.AlarmFailures]  `json:"after_failures"`
	OutsideSchedule optionalField[store.AlarmSchedule]  `json:"outside_schedule"`
	FirstSeen       optionalField[store.AlarmFirstSeen] `json:"first_seen"`
	RowsOver        optionalField[int]                  `json:"rows_over"`
	Classified      optionalField[bool]                 `json:"classified"`
}

type previewAlarmRuleRequest struct {
	Filter        alarmFilterJSON `json:"filter"`
	GroupBy       []string        `json:"group_by"`
	Threshold     int             `json:"threshold"`
	WindowSeconds int             `json:"window_seconds"`
	Range         string          `json:"range"`
	ruleConditionsJSON
}

type alarmPreviewRangeResponse struct {
	From string `json:"from"`
	To   string `json:"to"`
}

type alarmPreviewGroupResponse struct {
	Key       json.RawMessage `json:"key"`
	Count     int             `json:"count"`
	LastAt    string          `json:"last_at"`
	Breaching bool            `json:"breaching"`
}

type alarmPreviewResponse struct {
	Range           alarmPreviewRangeResponse   `json:"range"`
	Matched         int64                       `json:"matched"`
	Total           int64                       `json:"total"`
	Threshold       int                         `json:"threshold"`
	WindowSeconds   int                         `json:"window_seconds"`
	GroupBy         []string                    `json:"group_by"`
	Groups          []alarmPreviewGroupResponse `json:"groups"`
	BreachingGroups int                         `json:"breaching_groups"`
	Sample          []eventResponse             `json:"sample"`
}

type incidentResponse struct {
	ID          string  `json:"id"`
	RuleID      string  `json:"rule_id"`
	RuleName    string  `json:"rule_name"`
	GroupKey    string  `json:"group_key"`
	Status      string  `json:"status"`
	EventCount  int     `json:"event_count"`
	OpenedAt    string  `json:"opened_at"`
	LastEventAt string  `json:"last_event_at"`
	ClosedAt    *string `json:"closed_at"`

	AcknowledgedBy *string `json:"acknowledged_by"`
	AcknowledgedAt *string `json:"acknowledged_at"`
	ResolvedBy     *string `json:"resolved_by"`
	ResolvedAt     *string `json:"resolved_at"`
}

// incidentStatusName maps a stored incident status to the API status.
func incidentStatusName(status string) string {
	if status == store.IncidentAcknowledged {
		return incidentStatusAck
	}
	return status
}

func toIncidentResponse(i store.Incident, ruleName string) incidentResponse {
	status := incidentStatusName(i.Status)
	var closed *string
	if i.ClosedAt != nil {
		closed = formatTimePtr(*i.ClosedAt)
	}
	return incidentResponse{
		ID: i.ID, RuleID: i.RuleID, RuleName: ruleName, GroupKey: i.GroupKey, Status: status,
		EventCount: i.EventCount, OpenedAt: formatTime(i.OpenedAt), LastEventAt: formatTime(i.LastEventAt),
		ClosedAt:       closed,
		AcknowledgedBy: i.AcknowledgedBy, AcknowledgedAt: optTime(i.AcknowledgedAt),
		ResolvedBy: i.ResolvedBy, ResolvedAt: optTime(i.ResolvedAt),
	}
}

func optTime(t *time.Time) *string {
	if t == nil {
		return nil
	}
	return formatTimePtr(*t)
}

// adminTokenActor is the actor recorded for actions made with the admin token.
const adminTokenActor = "token de administrador"

// actorName is who an incident action is attributed to: the session display
// name (username when it has none), or the admin token label.
func actorName(r *http.Request) string {
	p, ok := principalFrom(r)
	switch {
	case !ok:
		return ""
	case p.method == methodAdminToken:
		return adminTokenActor
	case p.user.DisplayName != "":
		return p.user.DisplayName
	}
	return p.user.Username
}

func (s *server) internalError(w http.ResponseWriter, msg string, err error, attrs ...any) {
	s.log.Error(msg, append(attrs, "error", err)...)
	writeError(w, http.StatusInternalServerError, "internal server error")
}

// decodeJSONBody enforces application/json, the body cap and unknown-field
// rejection, writing the error response itself; it reports whether v is filled.
func decodeJSONBody(w http.ResponseWriter, r *http.Request, v any) bool {
	mt, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || mt != "application/json" {
		writeError(w, http.StatusUnsupportedMediaType, "content type must be application/json")
		return false
	}
	r.Body = http.MaxBytesReader(w, r.Body, maxCreateBodyBytes)
	dec := json.NewDecoder(r.Body)
	dec.DisallowUnknownFields()
	if err := dec.Decode(v); err != nil {
		var tooBig *http.MaxBytesError
		if errors.As(err, &tooBig) {
			writeError(w, http.StatusRequestEntityTooLarge, "request body too large")
			return false
		}
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return false
	}
	return true
}

func methodNotAllowed(w http.ResponseWriter, allow string) {
	w.Header().Set("Allow", allow)
	writeError(w, http.StatusMethodNotAllowed, "method not allowed")
}

func (s *server) handleAlarmRules(w http.ResponseWriter, r *http.Request) {
	switch r.Method {
	case http.MethodGet:
		rs, err := s.store.ListRules(r.Context())
		if err != nil {
			s.internalError(w, "list alarm rules failed", err)
			return
		}
		refs, err := s.store.ListRuleChannelRefs(r.Context())
		if err != nil {
			s.internalError(w, "list rule channels failed", err)
			return
		}
		out := make([]alarmRuleResponse, 0, len(rs))
		for _, x := range rs {
			out = append(out, toAlarmRuleResponse(x, refs[x.ID]))
		}
		writeJSON(w, http.StatusOK, out)
	case http.MethodPost:
		s.handleCreateAlarmRule(w, r)
	default:
		methodNotAllowed(w, "GET, POST")
	}
}

func validNotify(channel, target string) string {
	switch channel {
	case "log":
		return ""
	case "webhook":
		if !strings.HasPrefix(target, "http://") && !strings.HasPrefix(target, "https://") {
			return "notify_target must be an http or https URL for webhook"
		}
		return ""
	case "slack":
		if !strings.HasPrefix(target, "http://") && !strings.HasPrefix(target, "https://") {
			return "notify_target must be an http or https URL for slack"
		}
		return ""
	case "email":
		if strings.TrimSpace(target) == "" {
			return "notify_target must list at least one email address for email"
		}
		for _, raw := range strings.Split(target, ",") {
			if !validEmailAddress(strings.TrimSpace(raw)) {
				return "notify_target must be a comma-separated list of valid email addresses for email"
			}
		}
		return ""
	default:
		return "notify_channel must be log, webhook, email or slack"
	}
}

func validEmailAddress(addr string) bool {
	if addr == "" || strings.ContainsAny(addr, " \t\r\n") {
		return false
	}
	at := strings.IndexByte(addr, '@')
	return at > 0 && at == strings.LastIndexByte(addr, '@') && at < len(addr)-1
}

const maxRuleChannels = 50

// ruleNotifyPlan is the validated notification part of a rule write.
type ruleNotifyPlan struct {
	channelIDs []string // explicit channel_ids
	// column and target are stored in the legacy columns: never a URL.
	column, target string
	// legacyType and legacyTarget, when set, are converted to a channel once the
	// rule itself is stored.
	legacyType, legacyTarget string
}

// planRuleNotify validates channel_ids and the legacy notify_channel and
// notify_target of a rule write, changing nothing; it writes the 400 itself.
// Legacy fields are converted to a channel only when they carry a target, or
// when channel_ids is absent; otherwise they are ignored.
func (s *server) planRuleNotify(w http.ResponseWriter, r *http.Request, channel, target string, ids []string) (ruleNotifyPlan, bool) {
	plan := ruleNotifyPlan{column: "log"}
	switch channel {
	case "", "log", "webhook", "slack", "email":
	default:
		writeError(w, http.StatusBadRequest, "notify_channel must be log, webhook, email or slack")
		return plan, false
	}
	if len(ids) > maxRuleChannels {
		writeError(w, http.StatusBadRequest, "channel_ids must list at most 50 channels")
		return plan, false
	}
	for _, id := range ids {
		if _, err := s.store.GetNotificationChannel(r.Context(), id); err != nil {
			if errors.Is(err, store.ErrChannelNotFound) {
				writeError(w, http.StatusBadRequest, "channel_ids must reference existing notification channels")
			} else {
				s.internalError(w, "get notification channel failed", err, "channel_id", id)
			}
			return plan, false
		}
	}
	plan.channelIDs = ids
	if channel == "" && ids != nil || channel == "log" || ids != nil && target == "" {
		return plan, true
	}
	if msg := validNotify(channel, target); msg != "" {
		writeError(w, http.StatusBadRequest, msg)
		return plan, false
	}
	if channel != "email" && rules.ValidateHTTPURL(target) != nil {
		writeError(w, http.StatusBadRequest, "notify_target must be an http or https URL with a host for "+channel)
		return plan, false
	}
	if channel == "email" && !s.smtpHostConfigured() {
		writeError(w, http.StatusBadRequest, "email notifications require SMTP configuration (Settings > SMTP)")
		return plan, false
	}
	plan.column, plan.legacyType, plan.legacyTarget = channel, channel, target
	if channel == "email" {
		plan.target = target
	}
	return plan, true
}

// applyRuleChannels links the rule to the explicit channels plus the one made
// from a legacy target, through the same dedupe as the startup migration. It
// reports false after writing the error.
func (s *server) applyRuleChannels(ctx context.Context, w http.ResponseWriter, ruleID string, plan ruleNotifyPlan, replace bool) bool {
	ids := slices.Clone(plan.channelIDs)
	if plan.legacyType != "" {
		ch, _, err := s.store.EnsureNotificationChannel(ctx, s.smtpKey, plan.legacyType, plan.legacyTarget, s.now())
		if err != nil {
			s.channelErr(w, err, "convert legacy notification target failed", "")
			return false
		}
		if !slices.Contains(ids, ch.ID) {
			ids = append(ids, ch.ID)
		}
	}
	if len(ids) == 0 && !replace {
		return true
	}
	if err := s.store.SetRuleChannels(ctx, ruleID, ids); err != nil {
		s.channelErr(w, err, "set rule channels failed", "")
		return false
	}
	return true
}

func (s *server) handleCreateAlarmRule(w http.ResponseWriter, r *http.Request) {
	var req createAlarmRuleRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.SilenceMinutes < 0 {
		writeError(w, http.StatusBadRequest, "silence_minutes must be non-negative")
		return
	}
	plan, ok := s.planRuleNotify(w, r, req.NotifyChannel, req.NotifyTarget, req.ChannelIDs)
	if !ok {
		return
	}
	s.createRule(w, r, store.AlarmRule{
		Name: req.Name, Filter: store.AlarmFilter(req.Filter), GroupBy: req.GroupBy,
		Threshold: req.Threshold, WindowSeconds: req.WindowSeconds, SilenceMinutes: req.SilenceMinutes,
		Enabled: true, AfterFailures: req.AfterFailures, OutsideSchedule: req.OutsideSchedule,
		FirstSeen: req.FirstSeen, RowsOver: req.RowsOver, Classified: req.Classified,
	}, plan)
}

// createRule stores a new rule with its planned notification channels and
// writes the response.
func (s *server) createRule(w http.ResponseWriter, r *http.Request, rule store.AlarmRule, plan ruleNotifyPlan) {
	rule.NotifyChannel, rule.NotifyTarget = plan.column, plan.target
	rule, err := s.store.CreateRule(r.Context(), rule, time.Now())
	switch {
	case errors.Is(err, store.ErrInvalidAlarmRule):
		writeError(w, http.StatusBadRequest, err.Error())
		return
	case errors.Is(err, store.ErrTemplateActive):
		writeError(w, http.StatusConflict, store.ErrTemplateActive.Error())
		return
	case err != nil:
		s.internalError(w, "create alarm rule failed", err)
		return
	}
	if !s.applyRuleChannels(r.Context(), w, rule.ID, plan, false) {
		// the response is already written; do not leave a rule without its channels
		if err := s.store.DeleteRule(r.Context(), rule.ID); err != nil {
			s.log.Error("remove alarm rule after channel failure failed", "rule_id", rule.ID, "error", err)
		}
		return
	}
	resp, err := s.ruleResponse(r.Context(), rule)
	if err != nil {
		s.internalError(w, "list rule channels failed", err)
		return
	}
	s.log.Info("alarm rule created", "rule_id", rule.ID)
	writeJSON(w, http.StatusCreated, resp)
}

func toAlarmPreviewResponse(r store.AlarmRule, p store.AlarmPreview) alarmPreviewResponse {
	gb := r.GroupBy
	if gb == nil {
		gb = []string{}
	}
	groups := make([]alarmPreviewGroupResponse, 0, len(p.Groups))
	for _, g := range p.Groups {
		groups = append(groups, alarmPreviewGroupResponse{
			Key: json.RawMessage(g.Key), Count: g.Count, LastAt: formatTime(g.LastAt), Breaching: g.Breaching,
		})
	}
	sample := make([]eventResponse, 0, len(p.Sample))
	for _, e := range p.Sample {
		sample = append(sample, toEventResponse(e))
	}
	return alarmPreviewResponse{
		Range:   alarmPreviewRangeResponse{From: formatTime(p.From), To: formatTime(p.To)},
		Matched: p.Matched, Total: p.Total, Threshold: r.Threshold, WindowSeconds: r.WindowSeconds,
		GroupBy: gb, Groups: groups, BreachingGroups: p.BreachingGroups, Sample: sample,
	}
}

func (s *server) alarmPreviewErr(w http.ResponseWriter, err error, logMsg string) {
	switch {
	case errors.Is(err, store.ErrInvalidAlarmRule):
		writeError(w, http.StatusBadRequest, err.Error())
	case errors.Is(err, store.ErrInvalidAlarmRange):
		writeError(w, http.StatusBadRequest, "range must be 1h, 24h, 7d, 30d or all")
	default:
		s.internalError(w, logMsg, err)
	}
}

func (s *server) handleAlarmPreview(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	var req previewAlarmRuleRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	rule := store.AlarmRule{
		Filter: store.AlarmFilter(req.Filter), GroupBy: req.GroupBy,
		Threshold: req.Threshold, WindowSeconds: req.WindowSeconds,
		AfterFailures: req.AfterFailures, OutsideSchedule: req.OutsideSchedule,
		FirstSeen: req.FirstSeen, RowsOver: req.RowsOver, Classified: req.Classified,
	}
	if !s.setRuleZone(r.Context(), w, &rule) {
		return
	}
	p, err := s.store.PreviewAlarmRule(r.Context(), rule, req.Range, time.Now())
	if err != nil {
		s.alarmPreviewErr(w, err, "preview alarm rule failed")
		return
	}
	writeJSON(w, http.StatusOK, toAlarmPreviewResponse(rule, p))
}

func (s *server) handleSavedAlarmPreview(w http.ResponseWriter, r *http.Request, id string) {
	if !requireGET(w, r) {
		return
	}
	rule, err := s.store.GetRule(r.Context(), id)
	if err != nil {
		s.alarmErr(w, err, "alarm rule not found", "get alarm rule failed", "rule_id", id)
		return
	}
	if !s.setRuleZone(r.Context(), w, &rule) {
		return
	}
	p, err := s.store.PreviewAlarmRule(r.Context(), rule, r.URL.Query().Get("range"), time.Now())
	if err != nil {
		s.alarmPreviewErr(w, err, "preview alarm rule failed")
		return
	}
	writeJSON(w, http.StatusOK, toAlarmPreviewResponse(rule, p))
}

// setRuleZone gives a rule with a schedule the platform time zone, writing
// the error itself; it reports whether the rule can be evaluated.
func (s *server) setRuleZone(ctx context.Context, w http.ResponseWriter, r *store.AlarmRule) bool {
	if r.OutsideSchedule == nil {
		return true
	}
	loc, _, err := reports.PlatformLocation(ctx, s.store, s.log)
	if err != nil {
		s.internalError(w, "read time zone failed", err)
		return false
	}
	r.TimeZone = loc
	return true
}

// pathID returns the single path segment after prefix, or "" if absent or nested.
func pathID(r *http.Request, prefix string) string {
	id := strings.TrimPrefix(r.URL.Path, prefix)
	if strings.Contains(id, "/") {
		return ""
	}
	return id
}

func (s *server) handleAlarmRuleByID(w http.ResponseWriter, r *http.Request) {
	rest := strings.TrimPrefix(r.URL.Path, "/api/alarm-rules/")
	if rest == "" {
		s.handleNotFound(w, r)
		return
	}
	if id, sub, nested := strings.Cut(rest, "/"); nested {
		if id == "" || sub != "preview" {
			s.handleNotFound(w, r)
			return
		}
		s.handleSavedAlarmPreview(w, r, id)
		return
	}
	if rest == "preview" {
		s.handleAlarmPreview(w, r)
		return
	}
	id := rest
	switch r.Method {
	case http.MethodPut:
		s.handleUpdateAlarmRule(w, r, id)
	case http.MethodPatch:
		var req struct {
			Enabled        *bool `json:"enabled"`
			SilenceMinutes *int  `json:"silence_minutes"`
		}
		if !decodeJSONBody(w, r, &req) {
			return
		}
		if req.Enabled == nil && req.SilenceMinutes == nil {
			writeError(w, http.StatusBadRequest, "enabled or silence_minutes is required")
			return
		}
		if req.SilenceMinutes != nil && *req.SilenceMinutes < 0 {
			writeError(w, http.StatusBadRequest, "silence_minutes must be non-negative")
			return
		}
		var err error
		if req.Enabled != nil {
			err = s.store.SetRuleEnabled(r.Context(), id, *req.Enabled)
		}
		if err == nil && req.SilenceMinutes != nil {
			err = s.store.SetRuleSilenceMinutes(r.Context(), id, *req.SilenceMinutes)
		}
		if err == nil {
			var rule store.AlarmRule
			if rule, err = s.store.GetRule(r.Context(), id); err == nil {
				var resp alarmRuleResponse
				if resp, err = s.ruleResponse(r.Context(), rule); err == nil {
					writeJSON(w, http.StatusOK, resp)
					return
				}
			}
		}
		s.alarmErr(w, err, "alarm rule not found", "update alarm rule failed", "rule_id", id)
	case http.MethodDelete:
		if err := s.store.DeleteRule(r.Context(), id); err != nil {
			s.alarmErr(w, err, "alarm rule not found", "delete alarm rule failed", "rule_id", id)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	default:
		methodNotAllowed(w, "PUT, PATCH, DELETE")
	}
}

func (s *server) handleUpdateAlarmRule(w http.ResponseWriter, r *http.Request, id string) {
	var req updateAlarmRuleRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.SilenceMinutes != nil && *req.SilenceMinutes < 0 {
		writeError(w, http.StatusBadRequest, "silence_minutes must be non-negative")
		return
	}
	// A PUT that says nothing about notifications (an older client) keeps the
	// rule's channels and legacy columns as they are.
	keepNotify := req.ChannelIDs == nil && req.NotifyChannel == "" && req.NotifyTarget == ""
	var plan ruleNotifyPlan
	if !keepNotify {
		var ok bool
		if plan, ok = s.planRuleNotify(w, r, req.NotifyChannel, req.NotifyTarget, req.ChannelIDs); !ok {
			return
		}
	}
	rule, err := s.store.GetRule(r.Context(), id)
	if err != nil {
		s.alarmErr(w, err, "alarm rule not found", "get alarm rule failed", "rule_id", id)
		return
	}
	rule.Name = req.Name
	rule.Filter = store.AlarmFilter(req.Filter)
	rule.GroupBy = req.GroupBy
	rule.Threshold = req.Threshold
	rule.WindowSeconds = req.WindowSeconds
	if req.AfterFailures.set {
		rule.AfterFailures = req.AfterFailures.value
	}
	if req.OutsideSchedule.set {
		rule.OutsideSchedule = req.OutsideSchedule.value
	}
	if req.FirstSeen.set {
		rule.FirstSeen = req.FirstSeen.value
	}
	if req.RowsOver.set {
		rule.RowsOver = req.RowsOver.value
	}
	if req.Classified.set {
		rule.Classified = req.Classified.value
	}
	if !keepNotify {
		rule.NotifyChannel = plan.column
		rule.NotifyTarget = plan.target
	}
	if req.Enabled != nil {
		rule.Enabled = *req.Enabled
	}
	if req.SilenceMinutes != nil {
		rule.SilenceMinutes = *req.SilenceMinutes
	}
	rule, err = s.store.UpdateRule(r.Context(), rule)
	switch {
	case errors.Is(err, store.ErrInvalidAlarmRule):
		writeError(w, http.StatusBadRequest, err.Error())
		return
	case errors.Is(err, store.ErrAlarmNotFound):
		writeError(w, http.StatusNotFound, "alarm rule not found")
		return
	case err != nil:
		s.internalError(w, "update alarm rule failed", err, "rule_id", id)
		return
	}
	if !keepNotify && !s.applyRuleChannels(r.Context(), w, rule.ID, plan, true) {
		return
	}
	resp, err := s.ruleResponse(r.Context(), rule)
	if err != nil {
		s.internalError(w, "list rule channels failed", err)
		return
	}
	s.log.Info("alarm rule updated", "rule_id", rule.ID)
	writeJSON(w, http.StatusOK, resp)
}

// alarmErr maps ErrAlarmNotFound to 404 and anything else to 500.
func (s *server) alarmErr(w http.ResponseWriter, err error, notFound, logMsg string, attrs ...any) {
	if errors.Is(err, store.ErrAlarmNotFound) {
		writeError(w, http.StatusNotFound, notFound)
		return
	}
	s.internalError(w, logMsg, err, attrs...)
}

func (s *server) handleIncidents(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	var statuses []string
	switch v := r.URL.Query().Get("status"); v {
	case "":
		statuses = []string{store.IncidentOpen, store.IncidentAcknowledged}
	case "open":
		statuses = []string{store.IncidentOpen}
	case incidentStatusAck:
		statuses = []string{store.IncidentAcknowledged}
	case "resolved":
		statuses = []string{store.IncidentResolved}
	case "all":
		statuses = nil
	default:
		writeError(w, http.StatusBadRequest, "status must be open, ack, resolved or all")
		return
	}
	incs, err := s.store.ListIncidents(r.Context(), r.URL.Query().Get("rule_id"), statuses...)
	if err != nil {
		s.internalError(w, "list incidents failed", err)
		return
	}
	rs, err := s.store.ListRules(r.Context())
	if err != nil {
		s.internalError(w, "list alarm rules failed", err)
		return
	}
	names := make(map[string]string, len(rs))
	for _, x := range rs {
		names[x.ID] = x.Name
	}
	out := make([]incidentResponse, 0, len(incs))
	for _, i := range incs {
		out = append(out, toIncidentResponse(i, names[i.RuleID]))
	}
	writeJSON(w, http.StatusOK, out)
}

// handleIncidentSub serves GET /api/incidents/{id}, /events and /breakdown,
// and POST /api/incidents/{id}/ack, /resolve and /notes.
func (s *server) handleIncidentSub(w http.ResponseWriter, r *http.Request) {
	id, action, ok := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/incidents/"), "/")
	if r.Method == http.MethodGet && id != "" {
		switch {
		case !ok:
			s.handleIncidentDetail(w, r, id)
			return
		case action == "events":
			s.handleIncidentEvents(w, r, id)
			return
		case action == "breakdown":
			s.handleIncidentBreakdown(w, r, id)
			return
		}
	}
	if ok && id != "" && action == "notes" {
		if r.Method != http.MethodPost {
			methodNotAllowed(w, http.MethodPost)
			return
		}
		s.handleAddIncidentNote(w, r, id)
		return
	}
	if !ok || id == "" || (action != "ack" && action != "resolve") {
		s.handleNotFound(w, r)
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	ctx := r.Context()
	inc, err := s.store.GetIncident(ctx, id)
	if err != nil {
		s.alarmErr(w, err, "incident not found", "get incident failed", "incident_id", id)
		return
	}
	if inc.Status == store.IncidentResolved {
		writeError(w, http.StatusConflict, "incident already resolved")
		return
	}
	changed := false
	switch {
	case action == "resolve":
		err = s.store.ResolveIncidentBy(ctx, id, actorName(r), s.now())
		changed = err == nil
	case inc.Status == store.IncidentOpen: // ack of an acknowledged incident is a no-op
		err = s.store.AckIncidentBy(ctx, id, actorName(r), s.now())
		changed = err == nil
	}
	if errors.Is(err, store.ErrAlarmNotFound) {
		// the incident left the eligible state between the read and the update
		writeError(w, http.StatusConflict, "incident state changed")
		return
	}
	if err != nil {
		s.internalError(w, action+" incident failed", err, "incident_id", id)
		return
	}
	inc, err = s.store.GetIncident(ctx, id)
	if err != nil {
		s.alarmErr(w, err, "incident not found", "get incident failed", "incident_id", id)
		return
	}
	name := ""
	if rule, err := s.store.GetRule(ctx, inc.RuleID); err == nil {
		name = rule.Name
	}
	if changed {
		switch action {
		case "resolve":
			s.publishIncident("incident.closed", inc, name, inc.Status, inc.EventCount)
		case "ack":
			s.publishIncident("incident.acknowledged", inc, name, inc.Status, inc.EventCount)
		}
	}
	writeJSON(w, http.StatusOK, toIncidentResponse(inc, name))
}
