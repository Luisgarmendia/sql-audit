//! Incident detail panel of the Alarms view: header, related events,
//! breakdown, activity and notes, and the quick actions.

use std::collections::BTreeMap;

use super::*;
use crate::api::{
    AuditEventsResponse, IncidentBreakdown, IncidentChange, IncidentDetail, IncidentRange, IncidentRule,
    SeriesPoint,
};

/// Chips of the incident group, in the rule's `group_by` order and then any
/// other key alphabetically.
pub(super) fn group_chips(group: &BTreeMap<String, String>, group_by: &[String]) -> Vec<String> {
    let ordered = group_by
        .iter()
        .filter_map(|key| group.get_key_value(key))
        .chain(group.iter().filter(|(key, _)| !group_by.contains(key)));
    ordered
        .map(|(key, value)| format!("{}: {value}", group_label(key)))
        .collect()
}

fn group_label(key: &str) -> &str {
    match key {
        "instance_id" => i18n::t("incident_view.group_instance"),
        "database_name" => i18n::t("incident_view.group_database"),
        "object_name" => i18n::t("incident_view.group_object"),
        "client_host" => i18n::t("incident_view.group_client_host"),
        "action" => i18n::t("incident_view.group_action"),
        other => other,
    }
}

/// Readable name of a baseline section (`GET /api/incidents/{id}` changes).
pub(super) fn baseline_section_label(section: &str) -> &str {
    match section {
        "server_config" => i18n::t("incident_view.section_server_config"),
        "server_permissions" => i18n::t("incident_view.section_server_permissions"),
        "server_roles" => i18n::t("incident_view.section_server_roles"),
        "logins" => i18n::t("incident_view.section_logins"),
        "databases" => i18n::t("incident_view.section_databases"),
        "db_permissions" => i18n::t("incident_view.section_db_permissions"),
        "db_roles" => i18n::t("incident_view.section_db_roles"),
        "db_principals" => i18n::t("incident_view.section_db_principals"),
        other => other,
    }
}

/// Section and, when present, the database of one baseline change.
pub(super) fn change_location(change: &IncidentChange) -> String {
    let section = baseline_section_label(&change.section);
    let database = change.database_name.trim();
    if database.is_empty() {
        section.to_string()
    } else {
        format!("{section} · {database}")
    }
}

/// `clave: antes → después`; a null before is `nuevo`, a null after `eliminado`.
pub(super) fn change_line(change: &IncidentChange) -> String {
    let before = change
        .before
        .as_deref()
        .unwrap_or_else(|| i18n::t("incident_view.change_new"));
    let after = change
        .after
        .as_deref()
        .unwrap_or_else(|| i18n::t("incident_view.change_removed"));
    format!("{}: {before} → {after}", change.key)
}

/// The rollback T-SQL when the server derived one, else `None`.
pub(super) fn change_rollback_text(change: &IncidentChange) -> Option<&str> {
    change
        .rollback
        .as_deref()
        .map(str::trim)
        .filter(|sql| !sql.is_empty())
}

/// Time of a change in the platform zone (UTC, labelled, until known).
pub(super) fn change_time(change: &IncidentChange) -> String {
    format::format_exact(&change.detected_at)
}

/// Seconds the incident has been (or was) open: until `closed_at` once
/// resolved, otherwise until `now`.
pub(super) fn incident_duration_seconds(incident: &Incident, now: DateTime<Utc>) -> Option<i64> {
    let opened = format::parse_time(incident.opened_at.as_deref()?)?;
    let end = match (incident.status.as_str(), incident.closed_at.as_deref()) {
        ("resolved", Some(closed)) => format::parse_time(closed).unwrap_or(now),
        _ => now,
    };
    Some(end.signed_duration_since(opened).num_seconds().max(0))
}

/// "N eventos · M sentencias distintas" for the incident header.
pub(super) fn incident_statements_summary(event_count: i64, distinct_statements: i64) -> String {
    i18n::t_fmt(
        "incident_view.statements_summary",
        &[
            ("events", &format::format_count(event_count)),
            ("statements", &format::format_count(distinct_statements)),
        ],
    )
}

/// Count of the loaded related events at or after acknowledgement. A resolved
/// incident does not grow: its evaluated events are covered and later events
/// open a new incident. The API has no such counter, so the line says which
/// events it was computed from.
pub(super) fn incident_since_summary(
    acknowledged_at: Option<&str>,
    events: &[Event],
) -> Option<String> {
    let since = format::parse_time(acknowledged_at?)?;
    let count = events
        .iter()
        .filter(|event| format::parse_time(&event.occurred_at).is_some_and(|at| at >= since))
        .count();
    Some(i18n::t_fmt(
        "incident_view.since_summary",
        &[("count", &count.to_string())],
    ))
}

/// Height of each bar and of the threshold line as fractions (0..=1) of one
/// shared scale.
#[derive(Debug, PartialEq)]
pub(super) struct SeriesBars {
    pub bars: Vec<f32>,
    pub threshold: Option<f32>,
}

pub(super) fn series_bars(points: &[SeriesPoint], threshold: i64) -> SeriesBars {
    let scale = series_peak(points).max(threshold).max(1) as f32;
    let bars = points
        .iter()
        .map(|point| match point.count {
            count if count <= 0 => 0.0,
            count => (count as f32 / scale).max(MIN_BAR),
        })
        .collect();
    SeriesBars {
        bars,
        threshold: (threshold > 0).then(|| threshold as f32 / scale),
    }
}

/// A non-zero bucket is always visible.
const MIN_BAR: f32 = 0.02;

pub(super) fn series_peak(points: &[SeriesPoint]) -> i64 {
    points
        .iter()
        .map(|point| point.count)
        .max()
        .unwrap_or(0)
        .max(0)
}

/// Audit log filters for "Abrir en Registro de auditoría": the rule filter,
/// the group values and the evaluated range.
pub(super) fn incident_audit_filters(
    rule: &IncidentRule,
    group: &BTreeMap<String, String>,
    range: &IncidentRange,
) -> Filters {
    let mut filters = api::filters_for_rule_filter(&rule.filter);
    let value = |key: &str| group.get(key).filter(|value| !value.is_empty()).cloned();
    filters.principal = value("principal");
    filters.client_host = value("client_host");
    if let Some(instance) = value("instance_id") {
        filters.instance = Some(instance);
    }
    if let Some(database) = value("database_name") {
        filters.database = Some(database);
    }
    if let Some(action) = value("action") {
        filters.q = action;
    }
    if !range.from.is_empty() && !range.to.is_empty() {
        filters.window = Some((range.from.clone(), range.to.clone()));
    }
    filters
}

/// Every value known about an incident for the rule form, as
/// `(field, value, ticked)`: the group values ticked, the rest not.
pub(super) fn incident_choices(
    group: &BTreeMap<String, String>,
    breakdown: Option<&IncidentBreakdown>,
    events: &[Event],
) -> Vec<(&'static str, String, bool)> {
    let mut out: Vec<(&'static str, String, bool)> = Vec::new();
    let mut offer = |field: &'static str, value: &str, ticked: bool| {
        if !value.is_empty() && !out.iter().any(|(f, v, _)| *f == field && v == value) {
            out.push((field, value.to_string(), ticked));
        }
    };
    for (key, field) in [
        ("principal", "principal"),
        ("client_host", "client_host"),
        ("action", "action"),
        ("database_name", "database"),
    ] {
        if let Some(value) = group.get(key) {
            offer(field, value, true);
        }
    }
    if let Some(tops) = breakdown.map(|breakdown| &breakdown.tops) {
        for (field, items) in [
            ("principal", &tops.principals),
            ("database", &tops.databases),
            ("client_host", &tops.client_hosts),
            ("action", &tops.actions),
            ("object", &tops.objects),
        ] {
            for item in items {
                offer(field, &item.value, false);
            }
        }
    }
    for event in events {
        if let Some(value) = &event.application_name {
            offer("application", value, false);
        }
    }
    out
}

/// The instance an incident belongs to, or `None` when it cannot be told.
pub(super) fn incident_instance(
    group: &BTreeMap<String, String>,
    filtered: Option<&str>,
    events: &[Event],
) -> Option<String> {
    let named = group
        .get("instance_id")
        .map(String::as_str)
        .filter(|id| !id.is_empty())
        .or(filtered.filter(|id| !id.is_empty()));
    if let Some(id) = named {
        return Some(id.to_string());
    }
    let mut seen: Vec<&str> = events
        .iter()
        .map(|event| event.instance_id.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    seen.sort_unstable();
    seen.dedup();
    match seen[..] {
        [only] => Some(only.to_string()),
        _ => None,
    }
}

// ---- panel state ---------------------------------------------------------

/// A section of the panel that is fetched on its own.
pub(super) enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    fn set(&mut self, result: Result<T, String>) {
        *self = match result {
            Ok(value) => Load::Ready(value),
            Err(message) => Load::Failed(message),
        };
    }
}

pub(super) struct IncidentPanel {
    id: String,
    rule_id: String,
    generation: u64,
    detail: Load<IncidentDetail>,
    events: Load<AuditEventsResponse>,
    events_offset: usize,
    open_event: Option<String>,
    breakdown: Load<IncidentBreakdown>,
    pub(super) note: String,
    pub(super) note_edit: EditState,
    pub(super) note_focused: bool,
    note_busy: bool,
    note_error: Option<String>,
    scroll: ScrollHandle,
}

impl IncidentPanel {
    fn new(id: String, rule_id: String, generation: u64) -> Self {
        Self {
            id,
            rule_id,
            generation,
            detail: Load::Loading,
            events: Load::Loading,
            events_offset: 0,
            open_event: None,
            breakdown: Load::Loading,
            note: String::new(),
            note_edit: EditState::default(),
            note_focused: false,
            note_busy: false,
            note_error: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn note_editable(&self) -> bool {
        self.note_focused && !self.note_busy
    }

    fn detail(&self) -> Option<&IncidentDetail> {
        match &self.detail {
            Load::Ready(detail) => Some(detail),
            _ => None,
        }
    }
}

/// Page buttons of the related events: previous and next offsets.
fn events_pages(offset: usize, total: i64) -> (Option<usize>, Option<usize>) {
    let page = api::INCIDENT_EVENTS_PAGE;
    let next = offset + page;
    (
        (offset > 0).then(|| offset.saturating_sub(page)),
        (total > 0 && (next as i64) < total).then_some(next),
    )
}

const SILENCE_CHOICES: [i64; 3] = [30, 60, 240];
const CHART_HEIGHT: f32 = 80.0;

impl ControlPlane {
    pub(super) fn incident_panel_open(&self) -> bool {
        self.view == View::Alarms
            && self.alarm_pane == AlarmPane::Incidents
            && self.incident_panel.is_some()
    }

    /// Enter: opens the detail of the selected incident, or closes it when it
    /// is already open.
    pub(super) fn toggle_incident_detail(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_incident().map(|incident| incident.id.clone()) else {
            return;
        };
        if self
            .incident_panel
            .as_ref()
            .is_some_and(|panel| panel.id == id)
        {
            self.close_incident_detail(cx);
        } else {
            self.open_selected_incident(cx);
        }
    }

    /// Opens (or keeps open) the detail of the selected incident.
    pub(super) fn open_selected_incident(&mut self, cx: &mut Context<Self>) {
        let Some((id, rule_id)) = self
            .selected_incident()
            .map(|incident| (incident.id.clone(), incident.rule_id.clone()))
        else {
            return;
        };
        if self
            .incident_panel
            .as_ref()
            .is_some_and(|panel| panel.id == id)
        {
            return;
        }
        self.incident_generation = self.incident_generation.wrapping_add(1);
        self.incident_panel = Some(IncidentPanel::new(id, rule_id, self.incident_generation));
        self.event_detail = None;
        self.reset_detail_scroll();
        self.load_incident_panel(cx);
        cx.notify();
    }

    pub(super) fn close_incident_detail(&mut self, cx: &mut Context<Self>) {
        self.event_detail = None;
        if self.incident_panel.take().is_some() {
            self.incident_generation = self.incident_generation.wrapping_add(1);
            cx.notify();
        }
    }

    /// The panel follows the list selection while it is open.
    pub(super) fn follow_incident_selection(&mut self, cx: &mut Context<Self>) {
        if self.incident_panel.is_some() {
            self.open_selected_incident(cx);
        }
    }

    /// Fetches detail, related events and breakdown again, keeping what is on
    /// screen until the answers arrive (normal refresh, after an action).
    pub(super) fn load_incident_panel(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &self.incident_panel else {
            return;
        };
        let (id, offset) = (panel.id.clone(), panel.events_offset);
        let events_id = id.clone();
        self.incident_fetch(
            id.clone(),
            move |base, token, tls| api::fetch_incident_detail(base, token, tls, &id),
            |panel, result| panel.detail.set(result),
            cx,
        );
        let id = events_id.clone();
        self.incident_fetch(
            events_id.clone(),
            move |base, token, tls| api::fetch_incident_audit_events(base, token, tls, &id, offset),
            move |panel, result| {
                if panel.events_offset == offset {
                    panel.events.set(result);
                }
            },
            cx,
        );
        let id = events_id.clone();
        self.incident_fetch(
            events_id,
            move |base, token, tls| api::fetch_incident_breakdown(base, token, tls, &id),
            |panel, result| panel.breakdown.set(result),
            cx,
        );
    }

    fn incident_fetch<T: Send + 'static>(
        &mut self,
        id: String,
        job: impl FnOnce(&str, &str, &api::TlsConfig) -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut IncidentPanel, Result<T, String>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(generation) = self.incident_panel.as_ref().map(|panel| panel.generation) else {
            return;
        };
        let Some(token) = self.token.clone() else {
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { job(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if matches!(&result, Err(message) if message == api::unauthorized_message()) {
                    this.on_unauthorized();
                    cx.notify();
                    return;
                }
                if let Some(panel) = this
                    .incident_panel
                    .as_mut()
                    .filter(|panel| panel.id == id && panel.generation == generation)
                {
                    apply(panel, result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn incident_events_page(&mut self, offset: usize, cx: &mut Context<Self>) {
        let Some(panel) = self.incident_panel.as_mut() else {
            return;
        };
        panel.events_offset = offset;
        panel.open_event = None;
        panel.events = Load::Loading;
        self.event_detail = None;
        let id = panel.id.clone();
        let fetch_id = id.clone();
        self.incident_fetch(
            id,
            move |base, token, tls| {
                api::fetch_incident_audit_events(base, token, tls, &fetch_id, offset)
            },
            move |panel, result| {
                if panel.events_offset == offset {
                    panel.events.set(result);
                }
            },
            cx,
        );
        cx.notify();
    }

    fn toggle_incident_event(&mut self, event_id: String, cx: &mut Context<Self>) {
        let Some(panel) = self.incident_panel.as_mut() else {
            return;
        };
        panel.open_event = if panel.open_event.as_deref() == Some(event_id.as_str()) {
            None
        } else {
            Some(event_id.clone())
        };
        let open = panel.open_event.is_some();
        if open {
            self.open_event_detail(event_id, cx);
        } else {
            self.event_detail = None;
        }
        self.reset_detail_scroll();
        cx.notify();
    }

    // ---- actions -----------------------------------------------------------

    fn panel_incident_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let Some(id) = self.incident_panel.as_ref().map(|panel| panel.id.clone()) else {
            return;
        };
        let done = if action == "ack" {
            i18n::t("incident_view.incident_acked")
        } else {
            i18n::t("incident_view.incident_resolved")
        };
        self.run_action(
            i18n::t_fmt("incident_view.updating_incident", &[("id", &id)]),
            move |base, token, tls| {
                api::incident_action(base, token, tls, &id, action).map(|_| done.to_string())
            },
            cx,
        );
    }

    fn silence_incident_rule(&mut self, minutes: i64, cx: &mut Context<Self>) {
        let Some(panel) = &self.incident_panel else {
            return;
        };
        let rule_id = panel.rule_id.clone();
        let name = panel
            .detail()
            .map(|detail| detail.rule.name.clone())
            .unwrap_or_default();
        self.run_action(
            i18n::t_fmt("incident_view.silencing_rule", &[("name", &name)]),
            move |base, token, tls| {
                api::set_rule_silence(base, token, tls, &rule_id, minutes).map(|_| {
                    i18n::t_fmt(
                        "incident_view.rule_silenced",
                        &[("name", &name), ("minutes", &minutes.to_string())],
                    )
                })
            },
            cx,
        );
    }

    /// "Excluir…" on an incident: the rule form opens with what is known
    /// about it, scoped to its instance.
    fn exclude_incident(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(panel) = self.incident_panel.as_ref() else {
            return;
        };
        let Some(detail) = panel.detail() else {
            return;
        };
        let breakdown = match &panel.breakdown {
            Load::Ready(breakdown) => Some(breakdown),
            _ => None,
        };
        let events: Vec<Event> = match &panel.events {
            Load::Ready(events) => events
                .items
                .iter()
                .map(|item| item.event.clone())
                .collect(),
            _ => Vec::new(),
        };
        let choices = incident_choices(&detail.group, breakdown, &events);
        let instance = incident_instance(
            &detail.group,
            detail.rule.filter.plain_text("instance").as_deref(),
            &events,
        );
        self.exclude_choices(&choices, instance, cx);
    }

    pub(super) fn edit_incident_rule(&mut self, cx: &mut Context<Self>) {
        if !self.incident_panel_open() || self.deny_viewer(cx) {
            return;
        }
        let rule_id = self
            .incident_panel
            .as_ref()
            .map(|panel| panel.rule_id.clone())
            .unwrap_or_default();
        let rule = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.alarms.rules.iter().find(|rule| rule.id == rule_id))
            .cloned();
        let Some(rule) = rule else {
            self.set_notice(i18n::t("incident_view.rule_gone"), theme().warn, cx);
            return;
        };
        self.form = Some(TextForm::edit_rule(&rule));
        self.prepare_rule_channels(cx);
        self.form_scroll = ScrollHandle::new();
        self.reset_form_preview();
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    pub(super) fn open_incident_in_audit(&mut self, cx: &mut Context<Self>) {
        if !self.incident_panel_open() {
            return;
        }
        let Some(filters) = self
            .incident_panel
            .as_ref()
            .and_then(IncidentPanel::detail)
            .map(|detail| incident_audit_filters(&detail.rule, &detail.group, &detail.range))
        else {
            self.set_notice(
                i18n::t("incident_view.detail_not_loaded"),
                theme().warn,
                cx,
            );
            return;
        };
        self.open_audit(filters, None, cx);
    }

    pub(super) fn export_incident_events(&mut self, cx: &mut Context<Self>) {
        if !self.incident_panel_open() {
            return;
        }
        let Some(id) = self.incident_panel.as_ref().map(|panel| panel.id.clone()) else {
            return;
        };
        let filename = i18n::t_fmt("incident_view.export_filename", &[("id", &id)]);
        self.open_save_chooser(
            filename,
            PendingSave::IncidentEvents { incident_id: id },
            cx,
        );
    }

    pub(super) fn start_incident_export(
        &mut self,
        id: String,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        self.set_notice(i18n::t("incident_view.exporting"), theme().accent, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::download_incident_events_csv(&api_base, &token, &tls, &id, &path)
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(path) => this.set_notice(
                    i18n::t_fmt(
                        "incident_view.exported",
                        &[("path", &path.display().to_string())],
                    ),
                    theme().success,
                    cx,
                ),
                Err(message) => this.set_notice(message, theme().danger, cx),
            });
        })
        .detach();
    }

    /// Downloads the signed evidence ZIP of this incident through the save
    /// dialog.
    pub(super) fn download_incident_evidence(&mut self, cx: &mut Context<Self>) {
        if !self.incident_panel_open() {
            return;
        }
        let Some(id) = self.incident_panel.as_ref().map(|panel| panel.id.clone()) else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        let path = api::evidence_incident_path(&id);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_evidence(&api_base, &token, &tls, &path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(download) => {
                        if !this
                            .incident_panel
                            .as_ref()
                            .is_some_and(|panel| panel.id == id)
                        {
                            return;
                        }
                        if this.save_dialog_open {
                            this.set_notice(
                                format!(
                                    "{}: {}",
                                    i18n::t("evidence.incident_failed"),
                                    i18n::t("app.save_dialog.already_open")
                                ),
                                theme().danger,
                                cx,
                            );
                        } else {
                            this.open_save_chooser(
                                download.filename,
                                PendingSave::IncidentEvidence {
                                    bytes: download.bytes,
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => this.set_notice(
                        format!("{}: {message}", i18n::t("evidence.incident_failed")),
                        theme().danger,
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn start_incident_evidence_save(
        &mut self,
        bytes: Vec<u8>,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_to_path(&path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(saved) => {
                        let file = super::evidence_model::saved_filename(&saved);
                        this.set_notice(
                            i18n::t_fmt("evidence.done", &[("file", &file)]),
                            theme().success,
                            cx,
                        );
                    }
                    Err(message) => this.set_notice(
                        format!("{}: {message}", i18n::t("evidence.incident_failed")),
                        theme().danger,
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- notes -------------------------------------------------------------

    pub(super) fn clear_incident_note_error(&mut self) {
        if let Some(panel) = self.incident_panel.as_mut() {
            panel.note_error = None;
        }
    }

    fn focus_incident_note(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        if let Some(panel) = self.incident_panel.as_mut() {
            panel.note_focused = true;
        }
        cx.notify();
    }

    pub(super) fn incident_note_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                if let Some(panel) = self.incident_panel.as_mut() {
                    panel.note_focused = false;
                }
                cx.notify();
            }
            "enter" if !event.is_held => self.submit_incident_note(cx),
            _ => {}
        }
    }

    fn submit_incident_note(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(panel) = self.incident_panel.as_mut() else {
            return;
        };
        if panel.note_busy {
            return;
        }
        let text = match api::validate_incident_note(&panel.note) {
            Ok(text) => text,
            Err(message) => {
                panel.note_error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        panel.note_busy = true;
        panel.note_error = None;
        let (id, generation) = (panel.id.clone(), panel.generation);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let post_id = id.clone();
            let result = executor
                .spawn(
                    async move { api::add_incident_note(&api_base, &token, &tls, &post_id, &text) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if matches!(&result, Err(message) if message == api::unauthorized_message()) {
                    this.on_unauthorized();
                    cx.notify();
                    return;
                }
                let Some(panel) = this
                    .incident_panel
                    .as_mut()
                    .filter(|panel| panel.id == id && panel.generation == generation)
                else {
                    return;
                };
                panel.note_busy = false;
                match result {
                    Ok(()) => {
                        panel.note.clear();
                        panel.note_edit.reset();
                        panel.note_error = None;
                        this.load_incident_panel(cx);
                    }
                    Err(message) => panel.note_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- rendering ---------------------------------------------------------

    pub(super) fn render_incident_panel(
        &self,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let panel = self.incident_panel.as_ref()?;
        let mut body = div().flex().flex_col().gap(px(10.0)).pb(px(12.0));
        body = body.child(self.render_incident_header(panel, now));
        body = body.child(self.render_incident_actions(panel, cx));
        if let Some(changes) = self.render_incident_changes(panel, cx) {
            body = body.child(changes);
        }
        body = body.child(self.render_incident_events(panel, now, cx));
        body = body.child(render_incident_breakdown(panel));
        body = body.child(self.render_incident_activity(panel, now, cx));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .mt(px(6.0))
                .pt(px(4.0))
                .border_t_1()
                .border_color(rgb(theme().line2))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .pb(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme().accent))
                                .child(i18n::t("incident_view.panel_title")),
                        )
                        .child(
                            action_button(
                                "incident-close",
                                i18n::t("incident_view.close"),
                                theme().muted,
                            )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.close_incident_detail(cx)),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("incident-panel-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&panel.scroll)
                        .child(body),
                ),
        )
    }

    fn render_incident_header(&self, panel: &IncidentPanel, now: DateTime<Utc>) -> Div {
        let detail = match &panel.detail {
            Load::Ready(detail) => detail,
            Load::Loading => return muted_line(i18n::t("incident_view.loading_detail")),
            Load::Failed(message) => {
                return error_line(&i18n::t_fmt(
                    "incident_view.detail_unavailable",
                    &[("message", message)],
                ))
            }
        };
        let incident = &detail.incident;
        let status_color = match incident.status.as_str() {
            "open" => theme().danger,
            "ack" => theme().warn,
            _ => theme().success,
        };
        let chips = group_chips(&detail.group, &detail.rule.group_by);
        let mut chip_row = div().flex().flex_wrap().items_center().gap(px(4.0));
        for chip in chips {
            chip_row = chip_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded_sm()
                    .bg(rgb(theme().bg3))
                    .border_1()
                    .border_color(rgb(theme().line2))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().text))
                    .child(chip),
            );
        }
        let duration = incident_duration_seconds(incident, now)
            .map(format::format_duration)
            .unwrap_or_else(|| "—".to_string());
        let peak = match &panel.breakdown {
            Load::Ready(breakdown) => i18n::t_fmt(
                "incident_view.peak_range",
                &[
                    (
                        "peak",
                        &series_peak(&breakdown.series.points).to_string(),
                    ),
                    ("events", &format::format_count(breakdown.total)),
                ],
            ),
            _ => i18n::t_fmt(
                "incident_view.events_window",
                &[(
                    "events",
                    &format::format_count(incident.event_count),
                )],
            ),
        };
        let window = i18n::t_fmt(
            "incident_view.window_line",
            &[
                (
                    "threshold",
                    &format::format_threshold(detail.rule.threshold, detail.rule.window_seconds),
                ),
                (
                    "window",
                    &format::format_duration(detail.rule.window_seconds),
                ),
            ],
        );
        let silence = if detail.rule.silence_minutes > 0 {
            i18n::t_fmt(
                "incident_view.silence_suffix",
                &[("minutes", &detail.rule.silence_minutes.to_string())],
            )
        } else {
            String::new()
        };
        let mut rule_text = vec![i18n::t_fmt(
            "incident_view.filter_line",
            &[("filter", &detail.rule.filter.summary())],
        )];
        rule_text.extend(detail.rule.conditions.texts(&format::zone_label()));
        let notified = match detail.notified_at.as_deref() {
            Some(at) => i18n::t_fmt(
                "incident_view.notified_by",
                &[
                    ("channel", non_empty(&detail.rule.notify_channel)),
                    ("at", &format::format_exact(at)),
                    ("silence", &silence),
                ],
            ),
            None => i18n::t_fmt(
                "incident_view.not_notified",
                &[
                    ("channel", non_empty(&detail.rule.notify_channel)),
                    ("silence", &silence),
                ],
            ),
        };
        let statements =
            incident_statements_summary(incident.event_count, detail.distinct_statements);
        let since_line = match &panel.events {
            Load::Ready(page) => {
                let events: Vec<Event> = page
                    .items
                    .iter()
                    .map(|item| item.event.clone())
                    .collect();
                incident_since_summary(detail.acknowledged_at.as_deref(), &events)
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        let opened = incident
            .opened_at
            .as_deref()
            .map(format::format_exact)
            .unwrap_or_else(|| "—".to_string());
        let last = incident
            .last_event_at
            .as_deref()
            .map(format::format_exact)
            .unwrap_or_else(|| "—".to_string());
        let closed = incident
            .closed_at
            .as_deref()
            .map(format::format_exact)
            .unwrap_or_else(|| "—".to_string());
        let times = i18n::t_fmt(
            "incident_view.times",
            &[
                ("opened", &opened),
                ("last", &last),
                ("closed", &closed),
                ("duration", &duration),
            ],
        );
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme().text))
                            .child(incident.rule_name.clone()),
                    )
                    .child(status_cell(
                        incident_status_label(&incident.status),
                        status_color,
                        None,
                    )),
            )
            .child(chip_row)
            .child(muted_line(&times))
            .child(muted_line(&statements))
            .when(!since_line.is_empty(), |header| {
                header.child(muted_line(&since_line))
            })
            .child(muted_line(&format!("{peak} · {window}")))
            .child(muted_line(&rule_text.join(" · ")))
            .child(muted_line(&notified))
    }

    fn render_incident_actions(&self, panel: &IncidentPanel, cx: &mut Context<Self>) -> Div {
        let can = self.can_mutate();
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                gated_button(
                    can,
                    "incident-detail-ack",
                    i18n::t("incident_view.ack"),
                    theme().success,
                )
                .on_click(cx.listener(|this, _, _, cx| this.panel_incident_action("ack", cx))),
            )
            .child(
                gated_button(
                    can,
                    "incident-detail-resolve",
                    i18n::t("incident_view.resolve"),
                    theme().accent,
                )
                .on_click(cx.listener(|this, _, _, cx| this.panel_incident_action("resolve", cx))),
            );
        for minutes in SILENCE_CHOICES {
            row = row.child(
                gated_button(
                    can,
                    SharedString::from(format!("incident-silence-{minutes}")),
                    i18n::t_fmt(
                        "incident_view.silence_button",
                        &[("minutes", &minutes.to_string())],
                    ),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.deny_viewer(cx) {
                        return;
                    }
                    this.silence_incident_rule(minutes, cx);
                })),
            );
        }
        if panel.detail().is_some() {
            row = row.child(
                gated_button(
                    can,
                    "incident-exclude",
                    i18n::t("incident_view.exclude"),
                    theme().warn,
                )
                .on_click(cx.listener(|this, _, _, cx| this.exclude_incident(cx))),
            );
        }
        row.child(
            gated_button(
                can,
                "incident-edit-rule",
                i18n::t("incident_view.edit_rule"),
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| this.edit_incident_rule(cx))),
        )
        .child(
            action_button(
                "incident-export",
                i18n::t("incident_view.export_csv"),
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| this.export_incident_events(cx))),
        )
        .child(
            action_button(
                "incident-evidence",
                i18n::t("evidence.incident_action"),
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| this.download_incident_evidence(cx))),
        )
        .child(
            action_button(
                "incident-open-audit",
                i18n::t("incident_view.open_in_audit"),
                theme().accent,
            )
            .on_click(cx.listener(|this, _, _, cx| this.open_incident_in_audit(cx))),
        )
    }

    fn render_incident_changes(
        &self,
        panel: &IncidentPanel,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let detail = panel.detail()?;
        if detail.changes.is_empty() {
            return None;
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(panel_title(i18n::t("incident_view.changes_title")));
        for change in &detail.changes {
            let mut row = div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .py(px(5.0))
                .border_b_1()
                .border_color(rgb(theme().line))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.0))
                        .child(muted_line(&change_time(change)))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme().text))
                                .child(change_location(change)),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().text))
                        .whitespace_normal()
                        .child(change_line(change)),
                );
            match change_rollback_text(change) {
                Some(sql) => {
                    let copy = sql.to_string();
                    row = row.child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(6.0))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(rgb(theme().line))
                                    .bg(rgb(theme().bg))
                                    .text_size(px(10.5))
                                    .text_color(rgb(theme().detail_text))
                                    .whitespace_normal()
                                    .child(sql.to_string()),
                            )
                            .child(
                                action_button(
                                    SharedString::from(format!(
                                        "incident-change-copy-{}",
                                        change.id
                                    )),
                                    i18n::t("incident_view.copy_rollback"),
                                    theme().text,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.copy_text("rollback", copy.clone(), cx);
                                    },
                                )),
                            ),
                    );
                }
                None => {
                    row = row.child(muted_line(i18n::t("incident_view.no_rollback")))
                }
            }
            section = section.child(row);
        }
        Some(section)
    }

    fn render_incident_events(
        &self,
        panel: &IncidentPanel,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(panel_title(i18n::t("incident_view.events_title")));
        let page = match &panel.events {
            Load::Loading => {
                return section.child(muted_line(i18n::t("incident_view.loading_events")))
            }
            Load::Failed(message) => {
                return section.child(error_line(&i18n::t_fmt(
                    "incident_view.events_unavailable",
                    &[("message", message)],
                )))
            }
            Load::Ready(page) => page,
        };
        let (prev, next) = events_pages(panel.events_offset, page.total);
        let range_text =
            format::format_event_page(panel.events_offset, api::INCIDENT_EVENTS_PAGE, page.total)
                .unwrap_or_else(|| format::format_showing(page.items.len(), page.total));
        let pager = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pb(px(4.0))
            .child(muted_line(&range_text))
            .child(match prev {
                Some(offset) => action_button(
                    "incident-events-prev",
                    i18n::t("incident_view.prev_events"),
                    theme().text,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.incident_events_page(offset, cx)),
                ),
                None => action_button(
                    "incident-events-prev",
                    i18n::t("incident_view.prev_events"),
                    theme().faint,
                ),
            })
            .child(match next {
                Some(offset) => action_button(
                    "incident-events-next",
                    i18n::t("incident_view.next_events"),
                    theme().text,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.incident_events_page(offset, cx)),
                ),
                None => action_button(
                    "incident-events-next",
                    i18n::t("incident_view.next_events"),
                    theme().faint,
                ),
            });
        section = section.child(pager);
        if page.items.is_empty() {
            return section.child(muted_line(i18n::t("incident_view.no_related_events")));
        }
        section = section.child(table_head_actions(
            &[
                (i18n::t("incident_view.col_time"), Some(150.0)),
                (i18n::t("incident_view.col_action"), Some(140.0)),
                (i18n::t("incident_view.col_rows"), Some(88.0)),
                ("PRINCIPAL", None),
                ("HOST", Some(110.0)),
                (i18n::t("incident_view.col_object"), None),
            ],
            &[],
        ));
        for event in &page.items {
            let open = panel.open_event.as_deref() == Some(event.id.as_str());
            let event_id = event.id.clone();
            section = section.child(
                selectable_row(format!("incident-event-{}", event.id), open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_incident_event(event_id.clone(), cx);
                    }))
                    .child(row_bar(open))
                    .child(row_gutter(open))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .flex_shrink(1.0)
                            .min_w_0()
                            .w(px(150.0))
                            .when(event.split_part, |cell| {
                                cell.child(split_part_marker(&event.id))
                            })
                            .child(cell_text(
                                &format::format_exact(&event.occurred_at),
                                theme().muted,
                                None,
                                false,
                                11.0,
                            )),
                    )
                    .child(cell_text(
                        &event.action,
                        if event.success {
                            theme().text
                        } else {
                            theme().danger
                        },
                        Some(140.0),
                        false,
                        11.0,
                    ))
                    .child(query_cell(event, Some(88.0)))
                    .child(cell_text(&event.principal, theme().text, None, false, 11.0))
                    .child(cell_text(
                        event.client_host.as_deref().unwrap_or("—"),
                        theme().muted,
                        Some(110.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        event.object_name.as_deref().unwrap_or("—"),
                        theme().muted,
                        None,
                        false,
                        11.0,
                    )),
            );
            if open {
                section = section.child(render_event_detail(
                    event,
                    self.event_detail
                        .as_ref()
                        .filter(|state| state.id == event.id),
                    now,
                    &self.detail_scroll,
                    self.can_mutate(),
                    cx,
                ));
            }
        }
        section
    }

    fn render_incident_activity(
        &self,
        panel: &IncidentPanel,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(panel_title(i18n::t("incident_view.activity_title")));
        if let Some(detail) = panel.detail() {
            for step in &detail.activity {
                let verb = match step.kind.as_str() {
                    "opened" => i18n::t("incident_view.verb_opened"),
                    "acknowledged" => i18n::t("incident_view.verb_acknowledged"),
                    "resolved" => i18n::t("incident_view.verb_resolved"),
                    other => other,
                };
                section = section.child(muted_line(&i18n::t_fmt(
                    "incident_view.activity_line",
                    &[
                        ("at", &format::format_relative(&step.at, now)),
                        ("verb", verb),
                        ("by", step.by.as_deref().unwrap_or("—")),
                    ],
                )));
            }
            for note in &detail.notes {
                section = section.child(
                    div()
                        .flex()
                        .flex_col()
                        .py(px(2.0))
                        .child(muted_line(&format!(
                            "{} · {}",
                            note.author,
                            format::format_exact(&note.created_at)
                        )))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(theme().text))
                                .child(note.text.clone()),
                        ),
                );
            }
        }
        if !self.can_mutate() {
            return section.child(muted_line(i18n::t("incident_view.admins_only_notes")));
        }
        let focused = panel.note_focused;
        let count = panel.note.chars().count();
        section = section.child(
            div()
                .id("incident-note-field")
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .px(px(8.0))
                .border_1()
                .border_color(rgb(if focused {
                    theme().sel_bar
                } else {
                    theme().line2
                }))
                .rounded_sm()
                .bg(rgb(theme().bg2))
                .cursor_pointer()
                .text_size(px(12.0))
                .text_color(rgb(theme().text))
                .child(self.text_field(
                    FieldId::IncidentNote,
                    i18n::t("incident_view.note_placeholder"),
                    cx,
                ))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .child(format!("{count}/{}", api::MAX_INCIDENT_NOTE_CHARS)),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus_incident_note(cx);
                })),
        );
        if panel.note_busy {
            section = section.child(muted_line(i18n::t("incident_view.saving_note")));
        }
        if let Some(error) = &panel.note_error {
            section = section.child(error_line(error));
        }
        section
    }
}

fn render_incident_breakdown(panel: &IncidentPanel) -> Div {
    let section = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(panel_title(i18n::t("incident_view.breakdown_title")));
    let breakdown = match &panel.breakdown {
        Load::Loading => {
            return section.child(muted_line(i18n::t("incident_view.loading_breakdown")))
        }
        Load::Failed(message) => {
            return section.child(error_line(&i18n::t_fmt(
                "incident_view.breakdown_unavailable",
                &[("message", message)],
            )))
        }
        Load::Ready(breakdown) => breakdown,
    };
    let tops = &breakdown.tops;
    let columns = [
        (i18n::t("incident_view.col_actions"), &tops.actions),
        (i18n::t("incident_view.col_objects"), &tops.objects),
        (i18n::t("incident_view.col_databases"), &tops.databases),
        (i18n::t("incident_view.col_client_hosts"), &tops.client_hosts),
        (i18n::t("incident_view.col_principals"), &tops.principals),
    ];
    let mut row = div().flex().flex_wrap().gap(px(16.0));
    for (title, items) in columns {
        let mut column = div()
            .flex()
            .flex_col()
            .w(px(150.0))
            .child(muted_line(title));
        if items.is_empty() {
            column = column.child(muted_line("—"));
        }
        for item in items {
            column = column.child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().text))
                    .child(div().truncate().child(item.value.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme().muted))
                            .child(format::format_count(item.count)),
                    ),
            );
        }
        row = row.child(column);
    }
    section
        .child(row)
        .child(render_series_chart(&breakdown.series))
}

/// Per-minute counts as divs; the threshold is a horizontal line across them.
fn render_series_chart(series: &api::IncidentSeries) -> Div {
    if series.points.is_empty() {
        return muted_line(i18n::t("incident_view.no_series"));
    }
    let bars = series_bars(&series.points, series.threshold);
    let mut chart = div()
        .relative()
        .flex()
        .items_end()
        .gap(px(1.0))
        .h(px(CHART_HEIGHT))
        .border_b_1()
        .border_color(rgb(theme().line2));
    for (fraction, point) in bars.bars.iter().zip(&series.points) {
        let breaching = series.threshold > 0 && point.count >= series.threshold;
        chart = chart.child(
            div()
                .flex_1()
                .min_w(px(1.0))
                .h(px(fraction * CHART_HEIGHT))
                .bg(rgb(if breaching {
                    theme().danger
                } else {
                    theme().accent
                })),
        );
    }
    if let Some(fraction) = bars.threshold {
        chart = chart.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(fraction * CHART_HEIGHT))
                .h(px(1.0))
                .bg(rgb(theme().warn)),
        );
    }
    let span = match (series.points.first(), series.points.last()) {
        (Some(first), Some(last)) => format!(
            "{} → {} · ",
            format::format_bucket_label(&first.at, series.bucket_seconds),
            format::format_bucket_label(&last.at, series.bucket_seconds)
        ),
        _ => String::new(),
    };
    let legend = i18n::t_fmt(
        "incident_view.series_legend",
        &[
            ("span", &span),
            ("bucket", &format::format_duration(series.bucket_seconds)),
            ("peak", &series_peak(&series.points).to_string()),
            (
                "threshold",
                &if series.threshold > 0 {
                    series.threshold.to_string()
                } else {
                    "—".to_string()
                },
            ),
        ],
    );
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(chart)
        .child(muted_line(&legend))
}

fn panel_title(text: &str) -> Div {
    div()
        .pb(px(3.0))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme().faint))
        .child(text.to_string())
}

fn muted_line(text: &str) -> Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(theme().muted))
        .child(text.to_string())
}

fn error_line(text: &str) -> Div {
    div()
        .text_size(px(11.0))
        .text_color(rgb(theme().danger))
        .child(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn points(counts: &[i64]) -> Vec<SeriesPoint> {
        counts
            .iter()
            .map(|count| SeriesPoint {
                at: String::new(),
                count: *count,
            })
            .collect()
    }

    fn incident(status: &str, opened: &str, closed: Option<&str>) -> Incident {
        serde_json::from_value(serde_json::json!({
            "id": "i", "status": status, "opened_at": opened, "closed_at": closed
        }))
        .unwrap()
    }

    fn at(text: &str) -> DateTime<Utc> {
        format::parse_time(text).unwrap()
    }

    #[test]
    fn change_helpers_show_before_after_nulls_and_rollback() {
        fn change(value: serde_json::Value) -> IncidentChange {
            serde_json::from_value(value).unwrap()
        }
        let added = change(serde_json::json!({
            "id": 1, "detected_at": "2026-03-05T10:00:00Z", "section": "databases",
            "database_name": "Ventas", "key": "trustworthy", "before": null,
            "after": "{\"trustworthy\":true}", "rollback": "ALTER DATABASE [Ventas] SET TRUSTWORTHY OFF;"
        }));
        assert_eq!(change_location(&added), "bases de datos · Ventas");
        assert_eq!(
            change_line(&added),
            "trustworthy: nuevo → {\"trustworthy\":true}"
        );
        assert_eq!(
            change_rollback_text(&added),
            Some("ALTER DATABASE [Ventas] SET TRUSTWORTHY OFF;")
        );
        format::set_zone(None);
        assert_eq!(change_time(&added), "2026-03-05 10:00:00 UTC");

        let removed = change(serde_json::json!({
            "id": 2, "detected_at": "2026-03-05T10:01:00Z", "section": "server_roles",
            "database_name": "", "key": "role_member", "before": "{\"member\":\"ana\"}",
            "after": null, "rollback": null
        }));
        assert_eq!(change_location(&removed), "roles del servidor");
        assert_eq!(
            change_line(&removed),
            "role_member: {\"member\":\"ana\"} → eliminado"
        );
        assert_eq!(change_rollback_text(&removed), None);

        let blank = change(serde_json::json!({
            "id": 3, "section": "server_config", "key": "xp_cmdshell",
            "before": "{\"value\":0}", "after": "{\"value\":1}", "rollback": "  "
        }));
        assert_eq!(change_rollback_text(&blank), None);
    }

    #[test]
    fn baseline_sections_have_readable_names() {
        assert_eq!(
            baseline_section_label("server_config"),
            "configuración del servidor"
        );
        assert_eq!(
            baseline_section_label("server_permissions"),
            "permisos del servidor"
        );
        assert_eq!(baseline_section_label("server_roles"), "roles del servidor");
        assert_eq!(
            baseline_section_label("logins"),
            "cuentas de inicio de sesión"
        );
        assert_eq!(baseline_section_label("databases"), "bases de datos");
        assert_eq!(
            baseline_section_label("db_permissions"),
            "permisos de base de datos"
        );
        assert_eq!(baseline_section_label("db_roles"), "roles de base de datos");
        assert_eq!(
            baseline_section_label("db_principals"),
            "usuarios de base de datos"
        );
        assert_eq!(baseline_section_label("future"), "future");
    }

    #[test]
    fn baseline_incident_without_related_events_keeps_its_changes() {
        let detail = api::parse_incident_detail(
            br#"{"id":"inc-b","rule_name":"Baseline changes",
                "status":"open","event_count":1,"rule":{"filter":{},"group_by":["instance_id"]},
                "changes":[{"id":1,"detected_at":"2026-03-05T10:00:00Z","section":"server_config",
                "database_name":"","key":"xp_cmdshell","before":"{\"value\":0}","after":null,
                "rollback":"EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"}]}"#,
        )
        .unwrap();
        assert_eq!(detail.changes.len(), 1);
        assert_eq!(
            change_line(&detail.changes[0]),
            "xp_cmdshell: {\"value\":0} → eliminado"
        );
        assert!(change_rollback_text(&detail.changes[0]).is_some());
    }

    #[test]
    fn chips_follow_group_by_order_then_extra_keys() {
        let group = group(&[
            ("client_host", "172.16.1.9"),
            ("principal", "EXAMPLE\\x"),
            ("action", "LOGIN_FAILED"),
        ]);
        let by = vec!["principal".to_string(), "client_host".to_string()];
        assert_eq!(
            group_chips(&group, &by),
            [
                "principal: EXAMPLE\\x",
                "host cliente: 172.16.1.9",
                "acción: LOGIN_FAILED"
            ]
        );
        assert!(group_chips(&BTreeMap::new(), &by).is_empty());
    }

    #[test]
    fn duration_runs_to_now_while_active_and_to_close_when_resolved() {
        let now = at("2026-03-05T12:00:00Z");
        let active = incident("open", "2026-03-05T10:00:00Z", None);
        assert_eq!(incident_duration_seconds(&active, now), Some(7200));
        let resolved = incident(
            "resolved",
            "2026-03-05T10:00:00Z",
            Some("2026-03-05T10:05:00Z"),
        );
        assert_eq!(incident_duration_seconds(&resolved, now), Some(300));
        let broken = incident("open", "garbage", None);
        assert_eq!(incident_duration_seconds(&broken, now), None);
    }

    fn event(id: &str, occurred_at: &str) -> Event {
        serde_json::from_value(serde_json::json!({
            "id": id, "occurred_at": occurred_at, "received_at": occurred_at,
            "instance_id": "sql-01", "engine": "sqlserver", "category": "login",
            "action": "LOGIN_FAILED", "principal": "sa", "success": false,
            "severity": "high", "session_id": "s1", "sequence_no": 1, "raw": "{}"
        }))
        .unwrap()
    }

    #[test]
    fn statements_summary_pairs_events_with_distinct_statements() {
        assert_eq!(
            incident_statements_summary(7, 3),
            "7 eventos · 3 sentencias distintas"
        );
        assert_eq!(
            incident_statements_summary(1234, 0),
            "1,234 eventos · 0 sentencias distintas"
        );
    }

    #[test]
    fn since_summary_counts_loaded_events_at_or_after_acknowledgement() {
        let events = [
            event("a", "2026-03-05T10:00:00Z"),
            event("b", "2026-03-05T10:05:00Z"),
            event("c", "2026-03-05T10:10:00Z"),
            event("d", "2026-03-05T10:20:00Z"),
        ];
        assert_eq!(
            incident_since_summary(Some("2026-03-05T10:05:00Z"), &events).as_deref(),
            Some("desde reconocimiento: 3 (sobre los eventos cargados)")
        );
        assert_eq!(incident_since_summary(None, &events), None);
        assert_eq!(
            incident_since_summary(Some("2026-03-05T10:05:00Z"), &[]).as_deref(),
            Some("desde reconocimiento: 0 (sobre los eventos cargados)")
        );
        assert_eq!(incident_since_summary(Some("garbage"), &events), None);
    }

    #[test]
    fn bars_share_one_scale_with_the_threshold_line() {
        let bars = series_bars(&points(&[0, 5, 10]), 20);
        assert_eq!(bars.bars, [0.0, 0.25, 0.5]);
        assert_eq!(bars.threshold, Some(1.0));
        let bars = series_bars(&points(&[10, 2]), 5);
        assert_eq!(bars.bars, [1.0, 0.2]);
        assert_eq!(bars.threshold, Some(0.5));
    }

    #[test]
    fn small_counts_stay_visible_and_empty_series_are_safe() {
        let bars = series_bars(&points(&[1, 1000]), 0);
        assert!(bars.bars[0] > 0.0 && bars.bars[0] < 0.05);
        assert_eq!(bars.threshold, None);
        let empty = series_bars(&[], 0);
        assert!(empty.bars.is_empty());
        assert_eq!(empty.threshold, None);
        assert_eq!(series_bars(&points(&[0, 0]), 0).bars, [0.0, 0.0]);
        assert_eq!(series_peak(&points(&[3, 9, 4])), 9);
        assert_eq!(series_peak(&[]), 0);
    }

    #[test]
    fn audit_filters_combine_rule_filter_group_and_range() {
        let rule: IncidentRule = serde_json::from_value(serde_json::json!({
            "filter": {"category": "login", "action": "LOGIN_FAILED", "success": false}
        }))
        .unwrap();
        let group = group(&[
            ("principal", "EXAMPLE\\x"),
            ("client_host", "172.16.1.9"),
            ("instance_id", "srv1"),
            ("database_name", "Ventas"),
        ]);
        let range = IncidentRange {
            from: "2026-03-05T09:50:00Z".into(),
            to: "2026-03-05T10:20:00Z".into(),
        };
        let filters = incident_audit_filters(&rule, &group, &range);
        assert_eq!(filters.category.as_deref(), Some("login"));
        assert_eq!(filters.q, "LOGIN_FAILED");
        assert_eq!(filters.success, Some(false));
        assert_eq!(filters.principal.as_deref(), Some("EXAMPLE\\x"));
        assert_eq!(filters.client_host.as_deref(), Some("172.16.1.9"));
        assert_eq!(filters.instance.as_deref(), Some("srv1"));
        assert_eq!(filters.database.as_deref(), Some("Ventas"));
        assert_eq!(filters.window, Some((range.from.clone(), range.to.clone())));
        let path = api::events_path(&filters, Utc::now(), 0);
        assert!(path.contains("from=2026-03-05T09%3A50%3A00Z"), "{path}");
    }

    #[test]
    fn audit_filters_without_a_range_keep_the_default_window() {
        let filters = incident_audit_filters(
            &IncidentRule::default(),
            &group(&[("action", "DROP")]),
            &IncidentRange::default(),
        );
        assert_eq!(filters.window, None);
        assert_eq!(filters.q, "DROP");
    }

    #[test]
    fn event_pages_step_by_the_page_size_and_stop_at_the_ends() {
        assert_eq!(events_pages(0, 0), (None, None));
        assert_eq!(events_pages(0, 50), (None, None));
        assert_eq!(events_pages(0, 51), (None, Some(50)));
        assert_eq!(events_pages(50, 120), (Some(0), Some(100)));
        assert_eq!(events_pages(100, 120), (Some(50), None));
    }

    #[test]
    fn incident_offers_every_known_value_with_the_group_ticked() {
        let group = group(&[
            ("action", "LOGIN_FAILED"),
            ("instance_id", "srv1"),
            ("principal", "sa"),
            ("client_host", ""),
        ]);
        let breakdown: IncidentBreakdown = serde_json::from_str(
            r#"{"tops":{"principals":[{"value":"sa"},{"value":"bob"}],"databases":[{"value":"Sales"}]}}"#,
        )
        .unwrap();
        assert_eq!(
            incident_choices(&group, Some(&breakdown), &[]),
            [
                ("principal", "sa".to_string(), true),
                ("action", "LOGIN_FAILED".to_string(), true),
                ("principal", "bob".to_string(), false),
                ("database", "Sales".to_string(), false),
            ]
        );
        assert_eq!(
            incident_instance(&group, Some("other"), &[]).as_deref(),
            Some("srv1")
        );
        let none = BTreeMap::new();
        assert_eq!(
            incident_instance(&none, Some("other"), &[]).as_deref(),
            Some("other")
        );
        assert_eq!(incident_instance(&none, None, &[]), None);
    }
}
