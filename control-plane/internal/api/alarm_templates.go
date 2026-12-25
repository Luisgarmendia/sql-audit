package api

import (
	"maps"
	"net/http"
	"slices"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/i18n"
	"github.com/sqlaudit/control-plane/internal/rules"
	"github.com/sqlaudit/control-plane/internal/store"
)

type alarmTemplateResponse struct {
	Key           string                `json:"key"`
	Name          rules.Localized       `json:"name"`
	Explanation   rules.Localized       `json:"explanation"`
	Severity      string                `json:"severity"`
	Filter        alarmFilterJSON       `json:"filter"`
	GroupBy       []string              `json:"group_by"`
	Threshold     int                   `json:"threshold"`
	WindowSeconds int                   `json:"window_seconds"`
	Categories    []string              `json:"categories"`
	Inputs        []rules.TemplateInput `json:"inputs"`
	Active        bool                  `json:"active"`
	RuleID        *string               `json:"rule_id"`
	RuleEnabled   *bool                 `json:"rule_enabled"`
	CoverageGaps  []coverageGapResponse `json:"coverage_gaps"`
	ruleConditionsJSON
}

// coverageGapResponse is an instance that does not collect every category a
// template needs, so the alarm would miss its events.
type coverageGapResponse struct {
	InstanceID        string   `json:"instance_id"`
	MissingCategories []string `json:"missing_categories"`
	// MissingData lists data the template needs that the instance has not sent:
	// "row_counts" or "baseline".
	MissingData []string `json:"missing_data,omitempty"`
	// Message is the human-readable gap, e.g. "sin línea base".
	Message string `json:"message,omitempty"`
}

type templateRequest struct {
	rules.TemplateInputs
	ChannelIDs []string `json:"channel_ids"`
	// Range applies to preview only.
	Range string `json:"range"`
}

func (s *server) handleAlarmTemplates(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	stored, err := s.store.ListRules(r.Context())
	if err != nil {
		s.internalError(w, "list alarm rules failed", err)
		return
	}
	categories, err := s.store.ListInstanceCategories(r.Context())
	if err != nil {
		s.internalError(w, "list instance categories failed", err)
		return
	}
	withRows, err := s.store.InstancesWithRowCounts(r.Context())
	if err != nil {
		s.internalError(w, "list instances with row counts failed", err)
		return
	}
	withBaseline, err := s.store.InstancesWithBaseline(r.Context())
	if err != nil {
		s.internalError(w, "list instances with baseline failed", err)
		return
	}
	active := make(map[string]store.AlarmRule, len(stored))
	for _, x := range stored {
		if x.TemplateID != "" {
			active[x.TemplateID] = x
		}
	}
	catalog := rules.Catalog()
	out := make([]alarmTemplateResponse, 0, len(catalog))
	for _, t := range catalog {
		if _, ok := active[t.ID]; !ok && !offered(t, withRows) {
			continue
		}
		resp := alarmTemplateResponse{
			Key: t.ID, Name: t.Name, Explanation: t.Explanation, Severity: t.Severity,
			Filter: t.Filter, GroupBy: t.GroupBy, Threshold: t.Threshold, WindowSeconds: t.WindowSeconds,
			Categories: t.Categories, Inputs: t.Inputs(), CoverageGaps: coverageGaps(t.Categories, categories),
			ruleConditionsJSON: ruleConditionsJSON{AfterFailures: t.AfterFailures, OutsideSchedule: t.OutsideSchedule,
				FirstSeen: t.FirstSeen, RowsOver: t.RowsOver, Classified: t.Classified},
		}
		if t.RowsOver != nil {
			resp.CoverageGaps = rowCountGaps(resp.CoverageGaps, categories, withRows)
		}
		if t.ID == "baseline" {
			resp.CoverageGaps = baselineGaps(s.languageFor(r), categories, withBaseline)
		}
		if x, ok := active[t.ID]; ok {
			resp.Active, resp.RuleID, resp.RuleEnabled = true, &x.ID, &x.Enabled
		}
		out = append(out, resp)
	}
	writeJSON(w, http.StatusOK, out)
}

// coverageGaps compares the categories a template needs with those each
// instance is configured to collect. As for the agent, a list without any
// known category collects all of them.
func coverageGaps(needed []string, instances map[string]string) []coverageGapResponse {
	out := []coverageGapResponse{}
	for _, id := range slices.Sorted(maps.Keys(instances)) {
		var collected []string
		for _, part := range strings.Split(instances[id], ",") {
			if name := strings.TrimSpace(part); validCategories[name] {
				collected = append(collected, name)
			}
		}
		if len(collected) == 0 {
			continue
		}
		var missing []string
		for _, c := range needed {
			if !slices.Contains(collected, c) {
				missing = append(missing, c)
			}
		}
		if len(missing) > 0 {
			out = append(out, coverageGapResponse{InstanceID: id, MissingCategories: missing})
		}
	}
	return out
}

// offered reports whether a template can be offered: one that counts rows only
// once some instance sends row counts.
func offered(t rules.Template, withRows map[string]bool) bool {
	return t.RowsOver == nil || len(withRows) > 0
}

// baselineGaps reports the instances that have never sent a baseline snapshot;
// the baseline template cannot see changes there yet.
func baselineGaps(lang i18n.Lang, instances map[string]string, withBaseline map[string]bool) []coverageGapResponse {
	out := []coverageGapResponse{}
	for _, id := range slices.Sorted(maps.Keys(instances)) {
		if withBaseline[id] {
			continue
		}
		out = append(out, coverageGapResponse{
			InstanceID: id, MissingCategories: []string{}, MissingData: []string{"baseline"},
			Message: i18n.Pick(lang, "sin línea base", "no baseline"),
		})
	}
	return out
}

// rowCountGaps adds to the category gaps the instances that have sent no row
// count, so the alarm is not shown as covering them.
func rowCountGaps(gaps []coverageGapResponse, instances map[string]string, withRows map[string]bool) []coverageGapResponse {
	for _, id := range slices.Sorted(maps.Keys(instances)) {
		if withRows[id] {
			continue
		}
		i := slices.IndexFunc(gaps, func(g coverageGapResponse) bool { return g.InstanceID == id })
		if i < 0 {
			gaps = append(gaps, coverageGapResponse{InstanceID: id, MissingCategories: []string{}})
			i = len(gaps) - 1
		}
		gaps[i].MissingData = []string{"row_counts"}
	}
	slices.SortFunc(gaps, func(a, b coverageGapResponse) int { return strings.Compare(a.InstanceID, b.InstanceID) })
	return gaps
}

// handleAlarmTemplateAction serves POST /api/alarm-templates/{key}/preview and
// /activate.
func (s *server) handleAlarmTemplateAction(w http.ResponseWriter, r *http.Request) {
	id, action, _ := strings.Cut(strings.TrimPrefix(r.URL.Path, "/api/alarm-templates/"), "/")
	if action != "preview" && action != "activate" {
		s.handleNotFound(w, r)
		return
	}
	if r.Method != http.MethodPost {
		methodNotAllowed(w, http.MethodPost)
		return
	}
	t, ok := rules.FindTemplate(id)
	if ok && t.RowsOver != nil {
		withRows, err := s.store.InstancesWithRowCounts(r.Context())
		if err != nil {
			s.internalError(w, "list instances with row counts failed", err)
			return
		}
		ok = offered(t, withRows)
	}
	if !ok {
		writeError(w, http.StatusNotFound, "alarm template not found")
		return
	}
	var req templateRequest
	if !decodeJSONBody(w, r, &req) {
		return
	}
	if req.SilenceMinutes < 0 {
		writeError(w, http.StatusBadRequest, "silence_minutes must be non-negative")
		return
	}
	rule, err := t.RuleLang(req.TemplateInputs, s.languageFor(r))
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	if action == "preview" {
		if !s.setRuleZone(r.Context(), w, &rule) {
			return
		}
		p, err := s.store.PreviewAlarmRule(r.Context(), rule, req.Range, time.Now())
		if err != nil {
			s.alarmPreviewErr(w, err, "preview alarm template failed")
			return
		}
		writeJSON(w, http.StatusOK, toAlarmPreviewResponse(rule, p))
		return
	}
	plan, ok := s.planRuleNotify(w, r, "log", "", req.ChannelIDs)
	if !ok {
		return
	}
	s.createRule(w, r, rule, plan)
}
