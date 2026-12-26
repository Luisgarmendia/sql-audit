//! Audit log screen (S5): filters, paginated event table and a detail pane
//! with every field of the event. `e` expands the related events of the
//! incident the log was opened from, `c` copies the event JSON with OSC52 and
//! `o` shows the same filtered view as a browser URL when one is known.

use chrono::{DateTime, Utc};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Row, Table, Wrap};
use ratatui::Frame;
use serde_json::{json, Value};

use sql_audit_desktop::api::{
    self, Event, EventsResponse, Filters, IncidentDetail, RangePreset, EVENT_PAGE_LIMIT,
};
use sql_audit_desktop::format;
use sql_audit_desktop::i18n;

use super::{
    hints, kv, muted, section, state_lines, Load, Pane, ScreenEffect, ScreenOutcome, Selection,
    WIDE_WIDTH,
};
use crate::app::Action;
use crate::ui::UiTheme;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutcomeFilter {
    #[default]
    All,
    Ok,
    Failed,
}

impl OutcomeFilter {
    pub const ALL: [OutcomeFilter; 3] =
        [OutcomeFilter::All, OutcomeFilter::Ok, OutcomeFilter::Failed];

    pub fn label(self) -> &'static str {
        match self {
            OutcomeFilter::All => i18n::t("tui.audit.outcome_all"),
            OutcomeFilter::Ok => i18n::t("tui.audit.outcome_ok"),
            OutcomeFilter::Failed => i18n::t("tui.audit.outcome_failed"),
        }
    }

    pub fn success(self) -> Option<bool> {
        match self {
            OutcomeFilter::All => None,
            OutcomeFilter::Ok => Some(true),
            OutcomeFilter::Failed => Some(false),
        }
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|value| *value == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

pub const CATEGORIES: [&str; 6] = ["", "login", "ddl", "dml", "permission", "admin"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditField {
    Q,
    StatementQ,
    Range,
    Instance,
    Database,
    Category,
    Outcome,
}

impl AuditField {
    pub const ALL: [AuditField; 7] = [
        AuditField::Q,
        AuditField::StatementQ,
        AuditField::Range,
        AuditField::Instance,
        AuditField::Database,
        AuditField::Category,
        AuditField::Outcome,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AuditField::Q => i18n::t("tui.audit.field_q"),
            AuditField::StatementQ => i18n::t("tui.audit.field_statement"),
            AuditField::Range => i18n::t("tui.audit.field_range"),
            AuditField::Instance => i18n::t("tui.audit.field_instance"),
            AuditField::Database => i18n::t("tui.audit.field_database"),
            AuditField::Category => i18n::t("tui.audit.field_category"),
            AuditField::Outcome => i18n::t("tui.audit.field_outcome"),
        }
    }

    /// Choice fields cycle instead of accepting text.
    pub fn is_choice(self) -> bool {
        matches!(
            self,
            AuditField::Range | AuditField::Category | AuditField::Outcome
        )
    }

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|field| *field == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|field| *field == self)
            .unwrap_or(0);
        Self::ALL[(index + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilters {
    pub q: String,
    pub statement_q: String,
    pub range: RangePreset,
    pub instance: String,
    pub database: String,
    pub category: String,
    pub outcome: OutcomeFilter,
}

impl AuditFilters {
    pub fn value(&self, field: AuditField) -> String {
        match field {
            AuditField::Q => self.q.clone(),
            AuditField::StatementQ => self.statement_q.clone(),
            AuditField::Range => self.range.label().to_string(),
            AuditField::Instance => self.instance.clone(),
            AuditField::Database => self.database.clone(),
            AuditField::Category => {
                if self.category.is_empty() {
                    i18n::t("tui.audit.all_categories").to_string()
                } else {
                    self.category.clone()
                }
            }
            AuditField::Outcome => self.outcome.label().to_string(),
        }
    }

    pub fn text_mut(&mut self, field: AuditField) -> Option<&mut String> {
        match field {
            AuditField::Q => Some(&mut self.q),
            AuditField::StatementQ => Some(&mut self.statement_q),
            AuditField::Instance => Some(&mut self.instance),
            AuditField::Database => Some(&mut self.database),
            AuditField::Range | AuditField::Category | AuditField::Outcome => None,
        }
    }

    pub fn push(&mut self, field: AuditField, character: char) {
        if let Some(text) = self.text_mut(field) {
            text.push(character);
        }
    }

    pub fn pop(&mut self, field: AuditField) {
        if let Some(text) = self.text_mut(field) {
            text.pop();
        }
    }

    /// Cycles a choice field; text fields are left unchanged.
    pub fn cycle(&mut self, field: AuditField, forward: bool) {
        match field {
            AuditField::Range => self.range = cycle_slice(&RangePreset::ALL, self.range, forward),
            AuditField::Category => {
                let index = CATEGORIES
                    .iter()
                    .position(|value| *value == self.category)
                    .unwrap_or(0);
                let next = if forward {
                    (index + 1) % CATEGORIES.len()
                } else {
                    (index + CATEGORIES.len() - 1) % CATEGORIES.len()
                };
                self.category = CATEGORIES[next].to_string();
            }
            AuditField::Outcome => {
                self.outcome = if forward {
                    self.outcome.next()
                } else {
                    let index = OutcomeFilter::ALL
                        .iter()
                        .position(|value| *value == self.outcome)
                        .unwrap_or(0);
                    OutcomeFilter::ALL
                        [(index + OutcomeFilter::ALL.len() - 1) % OutcomeFilter::ALL.len()]
                };
            }
            _ => {}
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Query parameters of the audit log API.
    pub fn to_api(&self) -> Filters {
        let non_empty = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        Filters {
            instance: non_empty(&self.instance),
            database: non_empty(&self.database),
            category: non_empty(&self.category),
            q: self.q.trim().to_string(),
            statement_q: self.statement_q.trim().to_string(),
            success: self.outcome.success(),
            range: self.range,
            grouped: false,
            ..Filters::default()
        }
    }
}

fn cycle_slice<T: Copy + PartialEq>(values: &[T], current: T, forward: bool) -> T {
    let index = values
        .iter()
        .position(|value| *value == current)
        .unwrap_or(0);
    let next = if forward {
        (index + 1) % values.len()
    } else {
        (index + values.len() - 1) % values.len()
    };
    values[next]
}

/// OSC52 support of the terminal the TUI runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Osc52Support {
    pub term_allows: bool,
    pub tmux: bool,
    pub screen: bool,
}

impl Default for Osc52Support {
    fn default() -> Self {
        Self {
            term_allows: true,
            tmux: false,
            screen: false,
        }
    }
}

impl Osc52Support {
    pub fn from_env(term: Option<&str>, tmux: bool, screen: bool) -> Self {
        let term = term.map(str::trim).unwrap_or_default();
        Self {
            term_allows: !term.is_empty() && !term.eq_ignore_ascii_case("dumb"),
            tmux,
            screen,
        }
    }
}

/// Base64 (standard alphabet, padded) of the UTF-8 bytes of `text`.
pub fn base64(text: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (first << 16) | (second << 8) | third;
        out.push(ALPHABET[(value >> 18) as usize & 63] as char);
        out.push(ALPHABET[(value >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// OSC52 clipboard sequence, wrapped for tmux/screen passthrough when needed.
/// `None` when the terminal cannot accept it.
pub fn osc52_sequence(text: &str, support: Osc52Support) -> Option<String> {
    if !support.term_allows {
        return None;
    }
    let payload = base64(text);
    let sequence = format!("\x1b]52;c;{payload}\x07");
    if support.tmux {
        Some(format!("\x1bPtmux;\x1b{sequence}\x1b\\"))
    } else if support.screen {
        Some(format!("\x1bP{sequence}\x1b\\"))
    } else {
        Some(sequence)
    }
}

/// Normalized JSON of an event, with its engine payload when it parses.
pub fn event_json(event: &Event) -> String {
    let raw = if event.raw.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str::<Value>(&event.raw)
            .unwrap_or_else(|_| Value::String(event.raw.clone()))
    };
    let value = json!({
        "id": event.id,
        "occurred_at": event.occurred_at,
        "received_at": event.received_at,
        "instance_id": event.instance_id,
        "database_name": event.database_name,
        "engine": event.engine,
        "category": event.category,
        "action": event.action,
        "principal": event.principal,
        "client_host": event.client_host,
        "object_name": event.object_name,
        "application_name": event.application_name,
        "statement": event.statement,
        "success": event.success,
        "severity": event.severity,
        "session_id": event.session_id,
        "sequence_no": event.sequence_no,
        "raw": raw,
    });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
}

#[derive(Debug, Clone, Default)]
pub struct RelatedEvents {
    pub open: bool,
    pub load: Option<Load<EventsResponse>>,
    pub offset: usize,
}

impl RelatedEvents {
    pub fn total(&self) -> i64 {
        self.load
            .as_ref()
            .and_then(Load::ready)
            .map(|response| response.total)
            .unwrap_or(0)
    }

    pub fn items(&self) -> &[Event] {
        self.load
            .as_ref()
            .and_then(Load::ready)
            .map(|response| response.items.as_slice())
            .unwrap_or(&[])
    }
}

#[derive(Debug, Clone)]
pub struct AuditState {
    pub load: Load<EventsResponse>,
    pub filters: AuditFilters,
    pub editing: Option<AuditField>,
    pub field: AuditField,
    pub selection: Selection,
    pub offset: usize,
    pub pane: Pane,
    pub detail_open: bool,
    pub detail_scroll: u16,
    pub incident_id: Option<String>,
    pub incident_title: String,
    pub related: RelatedEvents,
    pub message: Option<String>,
    pub console_url: Option<String>,
    pub osc52: Osc52Support,
}

impl Default for AuditState {
    fn default() -> Self {
        Self {
            load: Load::Loading,
            filters: AuditFilters::default(),
            editing: None,
            field: AuditField::Q,
            selection: Selection::default(),
            offset: 0,
            pane: Pane::Table,
            detail_open: false,
            detail_scroll: 0,
            incident_id: None,
            incident_title: String::new(),
            related: RelatedEvents::default(),
            message: None,
            console_url: None,
            osc52: Osc52Support::default(),
        }
    }
}

impl AuditState {
    pub fn events(&self) -> &[Event] {
        self.load
            .ready()
            .map(|response| response.items.as_slice())
            .unwrap_or(&[])
    }

    pub fn selected_event(&self) -> Option<&Event> {
        self.events().get(self.selection.index())
    }

    pub fn total(&self) -> i64 {
        self.load
            .ready()
            .map(|response| response.total)
            .unwrap_or(0)
    }

    pub fn set_events(&mut self, result: Result<EventsResponse, String>) {
        self.load = match result {
            Ok(response) => {
                self.offset = response.offset;
                Load::Ready(response)
            }
            Err(message) => Load::Error(message),
        };
        self.selection.clamp(self.events().len());
    }

    pub fn set_related(&mut self, result: Result<EventsResponse, String>) {
        if let Ok(response) = &result {
            self.related.offset = response.offset;
        }
        self.related.load = Some(match result {
            Ok(response) => Load::Ready(response),
            Err(message) => Load::Error(message),
        });
    }

    /// Starts the log on an incident: keeps its id and title and the first
    /// page of related events, still collapsed until `e`.
    pub fn set_incident_link(&mut self, detail: &IncidentDetail, events: EventsResponse) {
        self.incident_id = Some(detail.incident.id.clone());
        self.incident_title = if detail.rule.name.trim().is_empty() {
            detail.incident.rule_name.clone()
        } else {
            detail.rule.name.clone()
        };
        self.related.offset = events.offset;
        self.related.load = Some(Load::Ready(events));
    }

    fn reset_paging(&mut self) {
        self.offset = 0;
        self.selection.reset();
    }

    fn filter_edited(&mut self) {
        self.reset_paging();
        self.message = None;
    }

    fn load_effect(&self) -> ScreenOutcome {
        ScreenOutcome::effect(ScreenEffect::LoadAudit {
            filters: self.filters.to_api(),
            offset: self.offset,
        })
    }

    pub fn apply(&mut self, action: Action) -> ScreenOutcome {
        match action {
            Action::NextFocus | Action::PrevFocus => {
                if self.editing.is_some() {
                    self.field = if action == Action::NextFocus {
                        self.field.next()
                    } else {
                        self.field.prev()
                    };
                    self.editing = Some(self.field);
                    return ScreenOutcome::handled();
                }
                let panes: Vec<Pane> = if self.detail_open {
                    vec![Pane::Filters, Pane::Table, Pane::Detail]
                } else {
                    vec![Pane::Filters, Pane::Table]
                };
                self.pane = if action == Action::NextFocus {
                    super::next_pane(self.pane, &panes)
                } else {
                    super::prev_pane(self.pane, &panes)
                };
                ScreenOutcome::handled()
            }
            Action::MoveDown | Action::MoveUp => {
                let down = action == Action::MoveDown;
                match self.pane {
                    Pane::Filters => {
                        self.field = if down {
                            self.field.next()
                        } else {
                            self.field.prev()
                        }
                    }
                    Pane::Table => {
                        if down {
                            self.selection.down(self.events().len());
                        } else {
                            self.selection.up(self.events().len());
                        }
                    }
                    Pane::Detail => {
                        self.detail_scroll = if down {
                            self.detail_scroll.saturating_add(1)
                        } else {
                            self.detail_scroll.saturating_sub(1)
                        };
                    }
                    Pane::Tabs => {}
                }
                ScreenOutcome::handled()
            }
            Action::Filter => {
                self.pane = Pane::Filters;
                self.editing = Some(self.field);
                ScreenOutcome::handled()
            }
            Action::Insert(character) => {
                let Some(field) = self.editing else {
                    return ScreenOutcome::none();
                };
                if !field.is_choice() {
                    self.filters.push(field, character);
                    self.filter_edited();
                }
                ScreenOutcome::handled()
            }
            Action::Delete => {
                let Some(field) = self.editing else {
                    return ScreenOutcome::none();
                };
                self.filters.pop(field);
                self.filter_edited();
                ScreenOutcome::handled()
            }
            Action::Cycle(forward) => {
                let field = self.editing.unwrap_or(self.field);
                if field.is_choice() {
                    self.filters.cycle(field, forward);
                    self.filter_edited();
                    if self.editing.is_none() {
                        return self.load_effect();
                    }
                }
                ScreenOutcome::handled()
            }
            Action::Submit => {
                let was_editing = self.editing.take().is_some();
                if was_editing {
                    self.load_effect()
                } else {
                    ScreenOutcome::handled()
                }
            }
            Action::Open => {
                if self.pane == Pane::Filters {
                    self.editing = Some(self.field);
                } else if self.selected_event().is_some() {
                    self.detail_open = !self.detail_open;
                    self.detail_scroll = 0;
                    self.pane = if self.detail_open {
                        Pane::Detail
                    } else {
                        Pane::Table
                    };
                }
                ScreenOutcome::handled()
            }
            Action::Close => {
                if self.editing.take().is_some() {
                    self.pane = Pane::Table;
                    return ScreenOutcome::handled();
                }
                if self.detail_open {
                    self.detail_open = false;
                    self.detail_scroll = 0;
                    self.pane = Pane::Table;
                    return ScreenOutcome::handled();
                }
                ScreenOutcome::none()
            }
            Action::Char('e') => self.expand(),
            Action::Char('c') => self.copy(),
            Action::Char('o') => self.open_url(),
            Action::Char('n') => self.page(true),
            Action::Char('p') => self.page(false),
            Action::Char('x') => {
                self.filters.clear();
                self.filter_edited();
                self.load_effect()
            }
            Action::Refresh => self.load_effect(),
            _ => ScreenOutcome::none(),
        }
    }

    fn expand(&mut self) -> ScreenOutcome {
        if self.incident_id.is_none() {
            self.message = Some(i18n::t("tui.audit.related_requires_incident").to_string());
            return ScreenOutcome::handled();
        }
        self.related.open = !self.related.open;
        if self.related.open && self.related.load.is_none() {
            return ScreenOutcome::effect(ScreenEffect::LoadAuditRelated {
                incident_id: self.incident_id.clone().unwrap_or_default(),
                offset: 0,
            });
        }
        ScreenOutcome::handled()
    }

    fn copy(&mut self) -> ScreenOutcome {
        let Some(event) = self.selected_event() else {
            self.message = Some(i18n::t("tui.audit.copy_select_event").to_string());
            return ScreenOutcome::handled();
        };
        let json = event_json(event);
        match osc52_sequence(&json, self.osc52) {
            Some(sequence) => {
                self.message = Some(i18n::t("tui.audit.copied_osc52").to_string());
                ScreenOutcome::effect(ScreenEffect::CopyOsc52(sequence))
            }
            None => {
                self.message = Some(i18n::t("tui.audit.osc52_unsupported").to_string());
                ScreenOutcome::handled()
            }
        }
    }

    fn open_url(&mut self) -> ScreenOutcome {
        match &self.console_url {
            Some(base) => {
                let url = console_url_for(base, &self.filters.to_api());
                self.message = Some(i18n::t_fmt("tui.audit.copy_url", &[("url", &url)]));
                ScreenOutcome::effect(ScreenEffect::ShowUrl(url))
            }
            None => {
                self.message = Some(i18n::t("tui.audit.no_browser_url").to_string());
                ScreenOutcome::handled()
            }
        }
    }

    fn page(&mut self, forward: bool) -> ScreenOutcome {
        if self.detail_open && self.related.open {
            let total = self.related.total();
            let next = if forward {
                super::next_page_offset(self.related.offset, total, api::INCIDENT_EVENTS_PAGE)
            } else {
                super::prev_page_offset(self.related.offset, api::INCIDENT_EVENTS_PAGE)
            };
            if let Some(offset) = next {
                return ScreenOutcome::effect(ScreenEffect::LoadAuditRelated {
                    incident_id: self.incident_id.clone().unwrap_or_default(),
                    offset,
                });
            }
            return ScreenOutcome::handled();
        }
        let next = if forward {
            api::next_event_offset(self.offset, self.total())
        } else {
            api::prev_event_offset(self.offset)
        };
        match next {
            Some(offset) => {
                self.offset = offset;
                self.selection.reset();
                ScreenOutcome::effect(ScreenEffect::LoadAudit {
                    filters: self.filters.to_api(),
                    offset,
                })
            }
            None => ScreenOutcome::handled(),
        }
    }
}

/// Browser console URL derived from the control-plane URL; `None` when no
/// URL is configured.
pub fn console_base(api_url: &str) -> Option<String> {
    let url = crate::profile::normalize_url(api_url);
    (!url.is_empty()).then_some(url)
}

/// Browser URL of the same filtered view.
pub fn console_url_for(base: &str, filters: &Filters) -> String {
    let mut query = Vec::new();
    let mut push = |key: &str, value: Option<&str>| {
        if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
            query.push(format!("{key}={}", api::encode_query_value(value)));
        }
    };
    push("instance", filters.instance.as_deref());
    push("database", filters.database.as_deref());
    push("category", filters.category.as_deref());
    push("q", Some(filters.q.as_str()));
    push("statement_q", Some(filters.statement_q.as_str()));
    if let Some(success) = filters.success {
        query.push(format!("success={success}"));
    }
    if filters.range != RangePreset::All {
        query.push(format!("range={}", filters.range.key()));
    }
    let base = base.trim_end_matches('/');
    if query.is_empty() {
        format!("{base}/events")
    } else {
        format!("{base}/events?{}", query.join("&"))
    }
}

fn event_time(event: &Event, now: DateTime<Utc>) -> String {
    format::format_relative(&event.occurred_at, now)
}

fn result_label(success: bool) -> &'static str {
    if success {
        i18n::t("tui.audit.result_ok")
    } else {
        i18n::t("tui.audit.result_fail")
    }
}

fn optional(value: &Option<String>) -> String {
    value.clone().unwrap_or_else(|| "—".to_string())
}

/// Every field of one event, with the attribution rows.
pub fn event_detail_lines(event: &Event) -> Vec<Line<'static>> {
    let mut lines = vec![
        kv(i18n::t("tui.audit.detail_id"), &event.id),
        kv(
            i18n::t("tui.audit.detail_time"),
            format::format_exact_detail(&event.occurred_at),
        ),
        kv(
            i18n::t("tui.audit.detail_received"),
            format::format_exact_detail(&event.received_at),
        ),
        kv(i18n::t("tui.audit.detail_category"), &event.category),
        kv(i18n::t("tui.audit.detail_action"), &event.action),
        section(i18n::t("tui.audit.section_attribution")),
        kv(i18n::t("tui.audit.detail_principal"), &event.principal),
        kv(i18n::t("tui.audit.detail_host"), optional(&event.client_host)),
        kv(
            i18n::t("tui.audit.detail_application"),
            optional(&event.application_name),
        ),
        kv(i18n::t("tui.audit.detail_instance"), &event.instance_id),
        kv(
            i18n::t("tui.audit.detail_database"),
            optional(&event.database_name),
        ),
        kv(i18n::t("tui.audit.detail_session"), &event.session_id),
        kv(
            i18n::t("tui.audit.detail_sequence"),
            event.sequence_no.to_string(),
        ),
        section(i18n::t("tui.audit.section_object_result")),
        kv(i18n::t("tui.audit.detail_object"), optional(&event.object_name)),
        kv(i18n::t("tui.audit.detail_engine"), &event.engine),
        kv(
            i18n::t("tui.audit.detail_result"),
            result_label(event.success),
        ),
        kv(i18n::t("tui.audit.detail_severity"), &event.severity),
        kv(
            i18n::t("tui.audit.detail_statement"),
            optional(&event.statement),
        ),
        section(i18n::t("tui.audit.section_json")),
    ];
    for line in format::pretty_raw_json(&event.raw).lines() {
        lines.push(Line::from(line.to_string()));
    }
    lines
}

fn table_rows(events: &[Event], now: DateTime<Utc>, selected: usize) -> Vec<Row<'static>> {
    events
        .iter()
        .enumerate()
        .map(|(index, event)| {
            let style = if index == selected {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            Row::new(vec![
                event_time(event, now),
                event.category.clone(),
                event.action.clone(),
                event.principal.clone(),
                event.object_name.clone().unwrap_or_else(|| "—".into()),
                event.database_name.clone().unwrap_or_else(|| "—".into()),
                result_label(event.success).to_string(),
            ])
            .style(style)
        })
        .collect()
}

fn filter_lines(state: &AuditState, theme: UiTheme) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for chunk in AuditField::ALL.chunks(2) {
        let mut spans = Vec::new();
        for field in chunk {
            let focused = state.pane == Pane::Filters && state.field == *field;
            let editing = state.editing == Some(*field);
            let style = if editing {
                theme.focus()
            } else if focused {
                theme.title()
            } else {
                Style::default()
            };
            let value = state.filters.value(*field);
            spans.push(Span::styled(
                format!(
                    "{}: {value}{} ",
                    field.label(),
                    if editing { "█" } else { "" }
                ),
                style,
            ));
        }
        lines.push(Line::from(spans));
    }
    lines.push(if state.editing.is_some() {
        hints(&[
            ("Tab", i18n::t("tui.audit.hint_next_filter")),
            ("←/→", i18n::t("tui.audit.hint_change_value")),
            ("Enter", i18n::t("tui.audit.hint_apply")),
            ("Esc", i18n::t("tui.audit.hint_cancel")),
        ])
    } else {
        hints(&[
            ("Tab", i18n::t("tui.audit.hint_focus")),
            ("/", i18n::t("tui.audit.hint_filter")),
            ("n/p", i18n::t("tui.audit.hint_page")),
            ("Enter", i18n::t("tui.audit.hint_detail")),
            ("e", i18n::t("tui.audit.hint_related")),
            ("c", i18n::t("tui.audit.hint_copy")),
            ("o", i18n::t("tui.audit.hint_url")),
        ])
    });
    lines
}

fn related_lines(state: &AuditState, theme: UiTheme) -> Vec<Line<'static>> {
    let mut lines = vec![section(i18n::t("tui.audit.section_related"))];
    if let Some(title) = (!state.incident_title.is_empty()).then_some(&state.incident_title) {
        lines.push(muted(i18n::t_fmt(
            "tui.audit.incident_line",
            &[("title", title)],
        )));
    }
    lines.push(muted(super::related_page_line(
        state.related.offset,
        api::INCIDENT_EVENTS_PAGE,
        state.related.total(),
    )));
    match &state.related.load {
        Some(Load::Loading) => {
            lines.push(muted(i18n::t("tui.audit.related_loading")))
        }
        Some(Load::Error(message)) => {
            lines.push(Line::from(Span::styled(
                i18n::t_fmt("tui.audit.related_error", &[("message", message)]),
                theme.error(),
            )));
        }
        Some(Load::Ready(_)) if state.related.items().is_empty() => {
            lines.push(muted(i18n::t("tui.audit.related_empty")));
        }
        Some(Load::Ready(_)) => {
            for event in state.related.items().iter().take(20) {
                lines.push(Line::from(format!(
                    "{} · {} · {} · {}",
                    format::format_exact(&event.occurred_at),
                    event.action,
                    event.principal,
                    event.object_name.clone().unwrap_or_else(|| "—".into()),
                )));
            }
        }
        None => {}
    }
    lines.push(hints(&[("n/p", i18n::t("tui.audit.hint_related_page"))]));
    lines
}

fn detail_lines(state: &AuditState, theme: UiTheme) -> Vec<Line<'static>> {
    let mut lines = match state.selected_event() {
        Some(event) => event_detail_lines(event),
        None => vec![muted(i18n::t("tui.audit.no_event_selected"))],
    };
    if state.incident_id.is_some() {
        lines.push(Line::from(""));
        lines.extend(related_lines(state, theme));
    }
    lines
}

pub fn render(
    frame: &mut Frame,
    area: Rect,
    state: &AuditState,
    theme: UiTheme,
    now: DateTime<Utc>,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(
            format!(" {} ", i18n::t("tui.audit.title")),
            theme.title(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let rows = Layout::vertical([Constraint::Length(4), Constraint::Min(3)]).split(inner);
    let mut filter_block = filter_lines(state, theme);
    if let Some(message) = &state.message {
        filter_block.push(Line::from(Span::styled(message.clone(), theme.warn())));
    }
    frame.render_widget(
        Paragraph::new(filter_block).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if state.pane == Pane::Filters {
                    theme.focus()
                } else {
                    Style::default()
                })
                .title(format!(" {} ", i18n::t("tui.audit.filters_title"))),
        ),
        rows[0],
    );

    let empty = state
        .load
        .ready()
        .map(|response| response.items.is_empty())
        .unwrap_or(false);
    let state_text = state_lines(
        &state.load,
        |_| empty,
        super::empty_lines(
            i18n::t("tui.audit.empty_events"),
            i18n::t("tui.audit.empty_events_hint"),
        ),
    );
    if let Some(lines) = state_text {
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: true })
                .block(Block::default().borders(Borders::ALL).title(format!(
                    " {} ",
                    i18n::t("tui.audit.events_title")
                ))),
            rows[1],
        );
        return;
    }

    let body = if state.detail_open {
        if rows[1].width >= WIDE_WIDTH {
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(rows[1])
        } else {
            Layout::vertical([Constraint::Min(5), Constraint::Min(7)]).split(rows[1])
        }
    } else {
        Layout::vertical([Constraint::Min(3), Constraint::Length(0)]).split(rows[1])
    };

    let page = format::format_event_page(state.offset, EVENT_PAGE_LIMIT, state.total())
        .unwrap_or_else(|| i18n::t("tui.audit.no_events_page").to_string());
    let header = Row::new(vec![
        i18n::t("tui.audit.col_time"),
        i18n::t("tui.audit.col_category"),
        i18n::t("tui.audit.col_action"),
        i18n::t("tui.audit.col_principal"),
        i18n::t("tui.audit.col_object"),
        i18n::t("tui.audit.col_database"),
        i18n::t("tui.audit.col_status"),
    ])
    .style(Style::default().add_modifier(Modifier::BOLD));
    let table = Table::new(
        table_rows(state.events(), now, state.selection.index()),
        [
            Constraint::Length(12),
            Constraint::Length(9),
            Constraint::Length(12),
            Constraint::Min(8),
            Constraint::Min(8),
            Constraint::Min(6),
            Constraint::Length(5),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(if state.pane == Pane::Table {
                theme.focus()
            } else {
                Style::default()
            })
            .title(format!(
                " {} ",
                i18n::t_fmt("tui.audit.title_page", &[("page", &page)])
            )),
    );
    frame.render_widget(table, body[0]);

    if state.detail_open {
        frame.render_widget(
            Paragraph::new(detail_lines(state, theme))
                .wrap(Wrap { trim: false })
                .scroll((state.detail_scroll, 0))
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(if state.pane == Pane::Detail {
                            theme.focus()
                        } else {
                            Style::default()
                        })
                        .title(format!(
                            " {} ",
                            i18n::t("tui.audit.detail_title")
                        )),
                ),
            body[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::ui::UiTheme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-03-04T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn event(id: &str, principal: &str, success: bool) -> Event {
        Event {
            id: id.into(),
            occurred_at: "2024-03-04T09:58:00Z".into(),
            received_at: "2024-03-04T09:58:01Z".into(),
            instance_id: "sql-01".into(),
            database_name: Some("Billing".into()),
            engine: "sqlserver".into(),
            category: "dml".into(),
            action: "UPDATE".into(),
            principal: principal.into(),
            client_host: Some("app-01".into()),
            object_name: Some("dbo.Clientes".into()),
            application_name: Some("ERP".into()),
            statement: Some("UPDATE dbo.Clientes SET x = 1".into()),
            success,
            severity: "info".into(),
            session_id: "session-9".into(),
            sequence_no: 12,
            raw: "{\"rows_affected\":1}".into(),
            query_rows: None,
            query_ms: None,
            query_unlinked: false,
        }
    }

    fn page(offset: usize, total: i64, items: Vec<Event>) -> EventsResponse {
        EventsResponse {
            items,
            total,
            limit: EVENT_PAGE_LIMIT,
            offset,
        }
    }

    fn loaded() -> AuditState {
        let mut state = AuditState::default();
        state.set_events(Ok(page(
            0,
            450,
            vec![event("e1", "ana", true), event("e2", "luis", false)],
        )));
        state
    }

    fn audit_load(offset: usize) -> ScreenEffect {
        ScreenEffect::LoadAudit {
            filters: Filters {
                grouped: false,
                ..Filters::default()
            },
            offset,
        }
    }

    fn related_load(offset: usize) -> ScreenEffect {
        ScreenEffect::LoadAuditRelated {
            incident_id: "inc-1".into(),
            offset,
        }
    }

    fn screen_text(state: &AuditState, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| super::render(frame, frame.area(), state, UiTheme { color: true }, now()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn loading_error_and_empty_states_are_plain_spanish() {
        let state = AuditState::default();
        assert!(screen_text(&state, 80, 24).contains("Cargando…"));

        let mut state = AuditState::default();
        state.set_events(Err("sin conexión".into()));
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("No se pudieron cargar los datos: sin conexión"));
        assert!(text.contains("Pulsa r para reintentar."));

        let mut state = AuditState::default();
        state.set_events(Ok(page(0, 0, vec![])));
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("Sin eventos para estos filtros."));
        assert!(text.contains("x para limpiarlos"));
    }

    #[test]
    fn loaded_log_shows_table_and_detail_with_attribution() {
        let mut state = loaded();
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("ana"));
        assert!(text.contains("hace 2 min"));
        assert!(text.contains("1–200 de 450"));

        state.apply(Action::Open);
        assert!(state.detail_open);
        let text = screen_text(&state, 160, 50);
        for expected in [
            "Principal: ana",
            "Host: app-01",
            "Aplicación: ERP",
            "Instancia: sql-01",
            "Sesión: session-9",
            "Secuencia: 12",
            "Objeto: dbo.Clientes",
            "UPDATE dbo.Clientes",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
    }

    #[test]
    fn detail_scrolls_with_j_and_k_at_80x24() {
        let mut state = loaded();
        state.apply(Action::Open);
        let top = screen_text(&state, 80, 24);
        assert!(!top.contains("rows_affected"));
        for _ in 0..20 {
            state.apply(Action::MoveDown);
        }
        assert_eq!(state.detail_scroll, 20);
        let scrolled = screen_text(&state, 80, 24);
        assert!(scrolled.contains("rows_affected"), "{scrolled}");
        for _ in 0..20 {
            state.apply(Action::MoveUp);
        }
        assert_eq!(state.detail_scroll, 0);
    }

    #[test]
    fn wide_log_puts_the_detail_beside_the_table() {
        let mut state = loaded();
        state.apply(Action::Open);
        let text = screen_text(&state, 160, 50);
        assert!(text.contains("detalle"));
        assert!(text.contains("Principal: ana"));
        assert!(text.contains("hora"));
    }

    #[test]
    fn filters_edit_text_cycle_choices_and_reset_paging() {
        let mut state = loaded();
        state.offset = 200;
        state.selection.down(1);
        state.apply(Action::Filter);
        assert_eq!(state.editing, Some(AuditField::Q));
        state.apply(Action::Insert('a'));
        state.apply(Action::Insert('n'));
        assert_eq!(state.filters.q, "an");
        assert_eq!(state.offset, 0);
        assert_eq!(state.selection.index(), 0);

        state.apply(Action::NextFocus);
        assert_eq!(state.field, AuditField::StatementQ);
        for field in [
            AuditField::Range,
            AuditField::Instance,
            AuditField::Database,
            AuditField::Category,
            AuditField::Outcome,
        ] {
            while state.field != field {
                state.apply(Action::NextFocus);
            }
            if field == AuditField::Range {
                let before = state.filters.range;
                state.apply(Action::Cycle(true));
                assert_ne!(state.filters.range, before);
            }
            if field == AuditField::Outcome {
                let before = state.filters.outcome;
                state.apply(Action::Cycle(true));
                assert_ne!(state.filters.outcome, before);
            }
            if field == AuditField::Category {
                state.apply(Action::Cycle(true));
                assert_eq!(state.filters.category, "login");
            }
        }

        state.apply(Action::Submit);
        assert_eq!(state.editing, None);
        assert_eq!(state.filters.to_api().q, "an");
    }

    #[test]
    fn escape_cancels_editing_then_closes_the_detail() {
        let mut state = loaded();
        state.apply(Action::Filter);
        assert!(state.editing.is_some());
        assert_eq!(state.apply(Action::Close).handled, true);
        assert_eq!(state.editing, None);

        state.apply(Action::Open);
        assert!(state.detail_open);
        state.apply(Action::Close);
        assert!(!state.detail_open);
        assert_eq!(state.apply(Action::Close).handled, false);
    }

    #[test]
    fn selection_follows_the_loaded_page() {
        let mut state = loaded();
        state.selection.down(2);
        state.selection.down(2);
        assert_eq!(state.selection.index(), 1);
        state.set_events(Ok(page(0, 1, vec![event("e1", "ana", true)])));
        assert_eq!(state.selection.index(), 0);
        assert_eq!(state.selected_event().unwrap().id, "e1");
    }

    #[test]
    fn n_and_p_page_the_table_and_stop_at_the_edges() {
        let mut state = loaded();
        let outcome = state.apply(Action::Char('n'));
        assert_eq!(outcome.effect, Some(audit_load(EVENT_PAGE_LIMIT)));
        assert_eq!(state.offset, EVENT_PAGE_LIMIT);
        state.set_events(Ok(page(
            EVENT_PAGE_LIMIT,
            450,
            vec![event("e3", "ana", true)],
        )));
        let outcome = state.apply(Action::Char('p'));
        assert_eq!(outcome.effect, Some(audit_load(0)));
        state.offset = 0;
        assert_eq!(state.apply(Action::Char('p')).effect, None);
    }

    #[test]
    fn e_expands_related_events_only_when_opened_from_an_incident() {
        let mut state = loaded();
        state.apply(Action::Char('e'));
        assert!(state
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("incidencia"));
        assert!(!state.related.open);

        state.incident_id = Some("inc-1".into());
        state.incident_title = "Ráfaga de logins".into();
        let outcome = state.apply(Action::Char('e'));
        assert!(state.related.open);
        assert_eq!(outcome.effect, Some(related_load(0)));
        state.set_related(Ok(page(0, 60, vec![event("e9", "ana", false)])));
        assert_eq!(state.related.total(), 60);
        state.apply(Action::Open);
        let text = screen_text(&state, 160, 50);
        assert!(text.contains("EVENTOS RELACIONADOS"));
        assert!(text.contains("Ráfaga de logins"));
        assert!(text.contains("1–50 de 60"));
        let outcome = state.apply(Action::Char('n'));
        assert_eq!(
            outcome.effect,
            Some(related_load(api::INCIDENT_EVENTS_PAGE))
        );
    }

    #[test]
    fn incident_link_fills_the_title_and_the_first_page() {
        let detail: IncidentDetail = serde_json::from_str(
            r#"{"id":"inc-1","rule_id":"r1","rule_name":"Regla","status":"open","rule":{"name":"Ráfaga"}}"#,
        )
        .unwrap();
        let mut state = AuditState::default();
        state.set_incident_link(&detail, page(0, 2, vec![event("e1", "ana", false)]));
        assert_eq!(state.incident_id.as_deref(), Some("inc-1"));
        assert_eq!(state.incident_title, "Ráfaga");
        assert_eq!(state.related.total(), 2);
        assert!(!state.related.open);
    }

    #[test]
    fn c_copies_the_json_with_osc52_or_explains_why_not() {
        let mut state = loaded();
        let outcome = state.apply(Action::Char('c'));
        match outcome.effect {
            Some(ScreenEffect::CopyOsc52(sequence)) => {
                assert!(sequence.starts_with("\x1b]52;c;"));
                assert!(sequence.ends_with('\x07'));
                let payload = sequence
                    .trim_start_matches("\x1b]52;c;")
                    .trim_end_matches('\x07');
                assert!(payload.starts_with("ewog"));
            }
            other => panic!("esperaba una copia OSC52, llegó {other:?}"),
        }

        let mut state = loaded();
        state.osc52 = Osc52Support {
            term_allows: false,
            ..Osc52Support::default()
        };
        let outcome = state.apply(Action::Char('c'));
        assert_eq!(outcome.effect, None);
        assert!(state
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("OSC52"));
    }

    #[test]
    fn o_shows_the_filtered_url_only_when_a_console_url_is_known() {
        let mut state = loaded();
        state.filters.q = "ana".into();
        state.filters.category = "dml".into();
        let outcome = state.apply(Action::Char('o'));
        assert_eq!(outcome.effect, None);
        assert!(state
            .message
            .as_deref()
            .unwrap_or_default()
            .contains("No hay URL"));

        state.console_url = Some("http://cp:8080/console/".into());
        let outcome = state.apply(Action::Char('o'));
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::ShowUrl(
                "http://cp:8080/console/events?category=dml&q=ana".into()
            ))
        );
    }

    #[test]
    fn console_base_is_derived_from_the_control_plane_url() {
        assert_eq!(
            console_base("http://cp:8080/"),
            Some("http://cp:8080".to_string())
        );
        assert_eq!(
            console_base("cp.example:8443"),
            Some("http://cp.example:8443".to_string())
        );
        assert_eq!(console_base("   "), None);

        let mut state = loaded();
        state.console_url = console_base("http://cp:8080/");
        assert_eq!(
            state.apply(Action::Char('o')).effect,
            Some(ScreenEffect::ShowUrl("http://cp:8080/events".into()))
        );
    }

    #[test]
    fn osc52_is_wrapped_for_tmux_and_screen_and_base64_matches() {
        assert_eq!(base64(""), "");
        assert_eq!(base64("hola"), "aG9sYQ==");
        assert_eq!(base64("abc"), "YWJj");
        assert_eq!(base64("ñ"), "w7E=");
        let support = Osc52Support::from_env(Some("dumb"), false, false);
        assert_eq!(osc52_sequence("hola", support), None);
        let support = Osc52Support::from_env(Some("xterm-256color"), true, false);
        let sequence = osc52_sequence("hola", support).unwrap();
        assert!(sequence.starts_with("\x1bPtmux;\x1b\x1b]52;c;aG9sYQ==\x07\x1b\\"));
        let support = Osc52Support::from_env(Some("screen-256color"), false, true);
        assert_eq!(
            osc52_sequence("hola", support).unwrap(),
            "\x1bP\x1b]52;c;aG9sYQ==\x07\x1b\\"
        );
    }

    #[test]
    fn event_json_keeps_the_normalized_fields_and_the_engine_payload() {
        let json = event_json(&event("e1", "ana", true));
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["id"], "e1");
        assert_eq!(value["principal"], "ana");
        assert_eq!(value["raw"]["rows_affected"], 1);
        assert_eq!(value["session_id"], "session-9");
    }

    #[test]
    fn audit_api_query_requests_flat_events_explicitly() {
        let mut filters = AuditFilters::default();
        filters.q = "ana".into();
        let api_filters = filters.to_api();
        assert!(!api_filters.grouped);
        let path = api::events_path(&api_filters, Utc::now(), 0);
        assert!(path.contains("grouped=0"), "{path}");
        assert!(!path.contains("grouped=1"), "{path}");
    }

    #[test]
    fn clearing_filters_resets_them_and_reloads() {
        let mut state = loaded();
        state.filters.q = "ana".into();
        state.filters.outcome = OutcomeFilter::Failed;
        let outcome = state.apply(Action::Char('x'));
        assert_eq!(state.filters, AuditFilters::default());
        assert_eq!(outcome.effect, Some(audit_load(0)));
    }
}
