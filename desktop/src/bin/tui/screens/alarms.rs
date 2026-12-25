//! Alarmas screen (S6): incidents and rules tabs, filters, the incident table
//! and a read-only detail with related events, tops, activity and notes. The
//! stage-2 actions are shown disabled with a hint.

use chrono::{DateTime, Utc};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Row, Table, Wrap};
use ratatui::Frame;

use sql_audit_desktop::api::{
    AlarmRule, Event, EventsResponse, Incident, IncidentBreakdown, IncidentDetail, IncidentStatus,
    ValueCount, INCIDENT_EVENTS_PAGE,
};
use sql_audit_desktop::format;
use sql_audit_desktop::i18n;

use super::{
    hints, kv, muted, section, state_lines, Load, Pane, ScreenEffect, ScreenOutcome, Selection,
    WIDE_WIDTH,
};
use crate::app::Action;
use crate::ui::UiTheme;

/// Hint of the stage-2 actions, always visible but disabled.
pub fn actions_hint() -> &'static str {
    i18n::t("tui.alarms.actions_hint")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AlarmsTab {
    #[default]
    Incidents,
    Rules,
}

impl AlarmsTab {
    pub fn label(self) -> &'static str {
        match self {
            AlarmsTab::Incidents => i18n::t("tui.alarms.tab_incidents"),
            AlarmsTab::Rules => i18n::t("tui.alarms.tab_rules"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlarmField {
    Rule,
    Status,
}

impl AlarmField {
    pub const ALL: [AlarmField; 2] = [AlarmField::Rule, AlarmField::Status];

    pub fn label(self) -> &'static str {
        match self {
            AlarmField::Rule => i18n::t("tui.alarms.field_rule"),
            AlarmField::Status => i18n::t("tui.alarms.field_status"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            AlarmField::Rule => AlarmField::Status,
            AlarmField::Status => AlarmField::Rule,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlarmFilters {
    pub rule: String,
    pub status: IncidentStatus,
}

impl AlarmFilters {
    pub fn value(&self, field: AlarmField) -> String {
        match field {
            AlarmField::Rule => {
                if self.rule.is_empty() {
                    i18n::t("tui.alarms.all_rules").to_string()
                } else {
                    self.rule.clone()
                }
            }
            AlarmField::Status => self.status.label().to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AlarmsData {
    pub incidents: Vec<Incident>,
    pub rules: Vec<AlarmRule>,
}

/// Detail of one incident plus its breakdown and first page of events.
#[derive(Debug, Clone)]
pub struct AlarmDetailData {
    pub detail: IncidentDetail,
    pub breakdown: IncidentBreakdown,
    pub events: EventsResponse,
}

#[derive(Debug, Clone)]
pub struct AlarmsState {
    pub load: Load<AlarmsData>,
    pub tab: AlarmsTab,
    pub filters: AlarmFilters,
    pub editing: Option<AlarmField>,
    pub field: AlarmField,
    pub selection: Selection,
    pub pane: Pane,
    pub detail_open: bool,
    pub detail_scroll: u16,
    pub detail: Load<AlarmDetailData>,
    pub related_offset: usize,
    pub message: Option<String>,
}

impl Default for AlarmsState {
    fn default() -> Self {
        Self {
            load: Load::Loading,
            tab: AlarmsTab::Incidents,
            filters: AlarmFilters::default(),
            editing: None,
            field: AlarmField::Rule,
            selection: Selection::default(),
            pane: Pane::Table,
            detail_open: false,
            detail_scroll: 0,
            detail: Load::Loading,
            related_offset: 0,
            message: None,
        }
    }
}

impl AlarmsState {
    pub fn incidents(&self) -> &[Incident] {
        self.load
            .ready()
            .map(|data| data.incidents.as_slice())
            .unwrap_or(&[])
    }

    pub fn rules(&self) -> &[AlarmRule] {
        self.load
            .ready()
            .map(|data| data.rules.as_slice())
            .unwrap_or(&[])
    }

    /// Incidents matching the rule and status filters.
    pub fn filtered_incidents(&self) -> Vec<&Incident> {
        let needle = self.filters.rule.trim().to_lowercase();
        self.incidents()
            .iter()
            .filter(|incident| {
                needle.is_empty()
                    || incident.rule_name.to_lowercase().contains(&needle)
                    || incident.rule_id.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Rules matching the rule filter.
    pub fn filtered_rules(&self) -> Vec<&AlarmRule> {
        let needle = self.filters.rule.trim().to_lowercase();
        self.rules()
            .iter()
            .filter(|rule| {
                needle.is_empty()
                    || rule.name.to_lowercase().contains(&needle)
                    || rule.id.to_lowercase().contains(&needle)
            })
            .collect()
    }

    fn row_count(&self) -> usize {
        match self.tab {
            AlarmsTab::Incidents => self.filtered_incidents().len(),
            AlarmsTab::Rules => self.filtered_rules().len(),
        }
    }

    pub fn selected_incident(&self) -> Option<&Incident> {
        self.filtered_incidents()
            .get(self.selection.index())
            .copied()
    }

    pub fn selected_rule(&self) -> Option<&AlarmRule> {
        self.filtered_rules().get(self.selection.index()).copied()
    }

    pub fn set_data(&mut self, result: Result<AlarmsData, String>) {
        self.load = match result {
            Ok(data) => Load::Ready(data),
            Err(message) => Load::Error(message),
        };
        self.selection.clamp(self.row_count());
    }

    pub fn set_detail(&mut self, result: Result<AlarmDetailData, String>) {
        if let Ok(data) = &result {
            self.related_offset = data.events.offset;
        }
        self.detail = match result {
            Ok(data) => Load::Ready(data),
            Err(message) => Load::Error(message),
        };
    }

    pub fn set_related_events(&mut self, result: Result<EventsResponse, String>) {
        if let Ok(events) = &result {
            self.related_offset = events.offset;
        }
        if let Load::Ready(data) = &mut self.detail {
            match result {
                Ok(events) => data.events = events,
                Err(message) => self.detail = Load::Error(message),
            }
        }
    }

    fn reset_selection(&mut self) {
        self.selection.reset();
        self.detail_open = false;
    }

    fn disabled_action(&mut self) -> ScreenOutcome {
        self.message = Some(actions_hint().to_string());
        ScreenOutcome::handled()
    }

    fn open_detail(&mut self) -> ScreenOutcome {
        self.detail_open = !self.detail_open;
        self.detail_scroll = 0;
        if !self.detail_open {
            self.pane = Pane::Table;
            return ScreenOutcome::handled();
        }
        self.pane = Pane::Detail;
        match self.tab {
            AlarmsTab::Incidents => match self.selected_incident() {
                Some(incident) => ScreenOutcome::effect(ScreenEffect::LoadAlarmDetail {
                    incident_id: incident.id.clone(),
                }),
                None => ScreenOutcome::handled(),
            },
            AlarmsTab::Rules => ScreenOutcome::handled(),
        }
    }

    fn page_related(&mut self, forward: bool) -> ScreenOutcome {
        let Load::Ready(data) = &self.detail else {
            return ScreenOutcome::handled();
        };
        let incident_id = data.detail.incident.id.clone();
        let total = data.events.total;
        let next = if forward {
            super::next_page_offset(self.related_offset, total, INCIDENT_EVENTS_PAGE)
        } else {
            super::prev_page_offset(self.related_offset, INCIDENT_EVENTS_PAGE)
        };
        match next {
            Some(offset) => {
                self.related_offset = offset;
                ScreenOutcome::effect(ScreenEffect::LoadAlarmEvents {
                    incident_id,
                    offset,
                })
            }
            None => ScreenOutcome::handled(),
        }
    }

    fn load_effect(&self) -> ScreenOutcome {
        let rule_id = self.filters.rule.trim().to_string();
        ScreenOutcome::effect(ScreenEffect::LoadAlarms {
            rule_id: (!rule_id.is_empty()).then_some(rule_id),
            status: self.filters.status,
        })
    }

    pub fn apply(&mut self, action: Action) -> ScreenOutcome {
        match action {
            Action::NextFocus | Action::PrevFocus => {
                if self.editing.is_some() {
                    self.field = self.field.next();
                    self.editing = Some(self.field);
                    return ScreenOutcome::handled();
                }
                let panes: Vec<Pane> = if self.detail_open {
                    vec![Pane::Filters, Pane::Tabs, Pane::Table, Pane::Detail]
                } else {
                    vec![Pane::Filters, Pane::Tabs, Pane::Table]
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
                            match self.field {
                                AlarmField::Rule => AlarmField::Status,
                                AlarmField::Status => AlarmField::Rule,
                            }
                        }
                    }
                    Pane::Table => {
                        if down {
                            self.selection.down(self.row_count());
                        } else {
                            self.selection.up(self.row_count());
                        }
                    }
                    Pane::Tabs => {
                        self.tab = match self.tab {
                            AlarmsTab::Incidents => AlarmsTab::Rules,
                            AlarmsTab::Rules => AlarmsTab::Incidents,
                        };
                        self.reset_selection();
                    }
                    Pane::Detail => {
                        self.detail_scroll = if down {
                            self.detail_scroll.saturating_add(1)
                        } else {
                            self.detail_scroll.saturating_sub(1)
                        };
                    }
                }
                ScreenOutcome::handled()
            }
            Action::Filter => {
                self.pane = Pane::Filters;
                self.editing = Some(self.field);
                ScreenOutcome::handled()
            }
            Action::Insert(character) => {
                if self.editing == Some(AlarmField::Rule) {
                    self.filters.rule.push(character);
                    self.reset_selection();
                }
                ScreenOutcome::handled()
            }
            Action::Delete => {
                if self.editing == Some(AlarmField::Rule) {
                    self.filters.rule.pop();
                    self.reset_selection();
                }
                ScreenOutcome::handled()
            }
            Action::Cycle(forward) => {
                if self.editing == Some(AlarmField::Status) || self.field == AlarmField::Status {
                    self.filters.status = if forward {
                        self.filters.status.next()
                    } else {
                        let index = IncidentStatus::ALL
                            .iter()
                            .position(|status| *status == self.filters.status)
                            .unwrap_or(0);
                        IncidentStatus::ALL
                            [(index + IncidentStatus::ALL.len() - 1) % IncidentStatus::ALL.len()]
                    };
                    self.reset_selection();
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
            Action::Open => self.open_detail(),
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
            Action::Char('t') => {
                self.tab = match self.tab {
                    AlarmsTab::Incidents => AlarmsTab::Rules,
                    AlarmsTab::Rules => AlarmsTab::Incidents,
                };
                self.reset_selection();
                ScreenOutcome::handled()
            }
            Action::Char('a') | Action::Char('x') | Action::Char('s') | Action::Char('e') => {
                self.disabled_action()
            }
            Action::Char('n') => {
                if self.detail_open {
                    self.page_related(true)
                } else {
                    self.disabled_action()
                }
            }
            Action::Char('p') => {
                if self.detail_open {
                    self.page_related(false)
                } else {
                    ScreenOutcome::handled()
                }
            }
            Action::Refresh => self.load_effect(),
            _ => ScreenOutcome::none(),
        }
    }
}

/// Largest bucket count of an incident series: the peak shown in the detail.
pub fn series_peak(points: &[sql_audit_desktop::api::SeriesPoint]) -> i64 {
    points.iter().map(|point| point.count).max().unwrap_or(0)
}

fn status_label(status: &str) -> String {
    match status {
        "open" => i18n::t("tui.alarms.status_open").to_string(),
        "ack" | "acknowledged" => i18n::t("tui.alarms.status_ack").to_string(),
        "resolved" => i18n::t("tui.alarms.status_resolved").to_string(),
        "" => i18n::t("tui.alarms.status_none").to_string(),
        other => other.to_string(),
    }
}

fn status_style(theme: UiTheme, status: &str) -> Style {
    match status {
        "open" => theme.error(),
        "ack" | "acknowledged" => theme.warn(),
        "resolved" => theme.ok(),
        _ => theme.muted(),
    }
}

fn severity_label(events: &[Event]) -> String {
    let rank = |severity: &str| match severity.to_ascii_lowercase().as_str() {
        "critical" => 4,
        "error" => 3,
        "warning" | "warn" => 2,
        "info" => 1,
        _ => 0,
    };
    events
        .iter()
        .max_by_key(|event| rank(&event.severity))
        .map(|event| event.severity.clone())
        .filter(|severity| !severity.is_empty())
        .unwrap_or_else(|| "—".to_string())
}

fn value_lines(title: &str, values: &[ValueCount]) -> Vec<Line<'static>> {
    let mut lines = vec![section(title)];
    if values.is_empty() {
        lines.push(muted(format!("  {}", i18n::t("tui.alarms.no_data"))));
    }
    for value in values.iter().take(6) {
        lines.push(Line::from(format!(
            "  {}  {}",
            value.value,
            format::format_count(value.count)
        )));
    }
    lines
}

fn incident_detail_lines(state: &AlarmsState, theme: UiTheme) -> Vec<Line<'static>> {
    match &state.detail {
        Load::Loading => vec![muted(i18n::t("tui.alarms.detail_loading"))],
        Load::Error(message) => vec![Line::from(Span::styled(
            i18n::t_fmt("tui.alarms.detail_error", &[("message", message)]),
            theme.error(),
        ))],
        Load::Ready(data) => {
            let incident = &data.detail.incident;
            let rule = &data.detail.rule;
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        if rule.name.is_empty() {
                            incident.rule_name.clone()
                        } else {
                            rule.name.clone()
                        },
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                    Span::styled(
                        format!("[{}]", status_label(&incident.status)),
                        status_style(theme, &incident.status),
                    ),
                ]),
                kv(i18n::t("tui.alarms.detail_group"), &incident.group_key),
                kv(
                    i18n::t("tui.alarms.detail_severity"),
                    severity_label(&data.events.items),
                ),
                kv(
                    i18n::t("tui.alarms.detail_window"),
                    format::format_threshold(rule.threshold, rule.window_seconds),
                ),
                kv(
                    i18n::t("tui.alarms.detail_peak"),
                    format!(
                        "{}/min",
                        series_peak(&data.breakdown.series.points)
                    ),
                ),
                kv(
                    i18n::t("tui.alarms.detail_notified"),
                    data.detail
                        .notified_at
                        .clone()
                        .map(|at| format::format_exact(&at))
                        .unwrap_or_else(|| i18n::t("tui.alarms.not_notified").to_string()),
                ),
                kv(
                    i18n::t("tui.alarms.detail_notes"),
                    data.detail.notes.len().to_string(),
                ),
                Line::from(Span::styled(actions_hint().to_string(), theme.warn())),
                kv(
                    i18n::t("tui.alarms.detail_opened"),
                    incident
                        .opened_at
                        .as_deref()
                        .map(format::format_exact)
                        .unwrap_or_else(|| "—".to_string()),
                ),
                section(i18n::t("tui.alarms.section_activity")),
            ];
            if data.detail.activity.is_empty() {
                lines.push(muted(format!(
                    "  {}",
                    i18n::t("tui.alarms.no_activity")
                )));
            }
            for step in &data.detail.activity {
                let verb = match step.kind.as_str() {
                    "opened" => i18n::t("tui.alarms.activity_opened"),
                    "acknowledged" => i18n::t("tui.alarms.activity_acknowledged"),
                    "resolved" => i18n::t("tui.alarms.activity_resolved"),
                    other => other,
                };
                lines.push(Line::from(i18n::t_fmt(
                    "tui.alarms.activity_step",
                    &[
                        ("at", &format::format_exact(&step.at)),
                        ("verb", verb),
                        ("by", step.by.as_deref().unwrap_or("—")),
                    ],
                )));
            }
            lines.push(section(i18n::t("tui.alarms.section_notes")));
            if data.detail.notes.is_empty() {
                lines.push(muted(format!(
                    "  {}",
                    i18n::t("tui.alarms.no_notes")
                )));
            }
            for note in &data.detail.notes {
                lines.push(Line::from(format!(
                    "  {} · {}",
                    note.author,
                    format::format_exact(&note.created_at)
                )));
                lines.push(Line::from(format!("    {}", note.text)));
            }
            lines.push(section(i18n::t("tui.alarms.section_tops")));
            lines.extend(value_lines(
                i18n::t("tui.alarms.tops_actions"),
                &data.breakdown.tops.actions,
            ));
            lines.extend(value_lines(
                i18n::t("tui.alarms.tops_objects"),
                &data.breakdown.tops.objects,
            ));
            lines.extend(value_lines(
                i18n::t("tui.alarms.tops_databases"),
                &data.breakdown.tops.databases,
            ));
            lines.extend(value_lines(
                i18n::t("tui.alarms.tops_principals"),
                &data.breakdown.tops.principals,
            ));
            lines.push(section(i18n::t("tui.alarms.section_related")));
            lines.push(muted(super::related_page_line(
                data.events.offset,
                INCIDENT_EVENTS_PAGE,
                data.events.total,
            )));
            if data.events.items.is_empty() {
                lines.push(muted(format!(
                    "  {}",
                    i18n::t("tui.alarms.no_related_events")
                )));
            }
            for event in data.events.items.iter().take(20) {
                lines.push(Line::from(format!(
                    "  {} · {} · {} · {}",
                    format::format_exact(&event.occurred_at),
                    event.action,
                    event.principal,
                    event.database_name.clone().unwrap_or_else(|| "—".into()),
                )));
            }
            lines.push(hints(&[("n/p", i18n::t("tui.alarms.hint_related_page"))]));
            lines
        }
    }
}

fn rule_detail_lines(state: &AlarmsState) -> Vec<Line<'static>> {
    let Some(rule) = state.selected_rule() else {
        return vec![muted(i18n::t("tui.alarms.no_rule_selected"))];
    };
    let mut lines = vec![
        Line::from(Span::styled(
            rule.name.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        kv(i18n::t("tui.alarms.rule_id"), &rule.id),
        kv(
            i18n::t("tui.alarms.rule_enabled"),
            i18n::t(if rule.enabled {
                "tui.common.yes"
            } else {
                "tui.common.no"
            }),
        ),
        kv(
            i18n::t("tui.alarms.rule_threshold"),
            format::format_threshold(rule.threshold, rule.window_seconds),
        ),
        kv(
            i18n::t("tui.alarms.rule_silence"),
            format!("{} min", rule.silence_minutes),
        ),
        kv(
            i18n::t("tui.alarms.rule_group_by"),
            rule.group_by.join(", "),
        ),
        kv(i18n::t("tui.alarms.rule_channel"), &rule.notify_channel),
        section(i18n::t("tui.alarms.section_filter")),
        muted(format::pretty_raw_json(
            &serde_json::to_string(&rule.filter.0).unwrap_or_default(),
        )),
        section(i18n::t("tui.alarms.section_channels")),
    ];
    if rule.channels.is_empty() {
        lines.push(muted(format!(
            "  {}",
            i18n::t("tui.alarms.log_only_channel")
        )));
    }
    for channel in &rule.channels {
        lines.push(Line::from(format!("  {} · {}", channel.name, channel.kind)));
    }
    lines
}

fn filters_lines(state: &AlarmsState, theme: UiTheme) -> Vec<Line<'static>> {
    let mut spans = Vec::new();
    for field in AlarmField::ALL {
        let focused = state.pane == Pane::Filters && state.field == field;
        let editing = state.editing == Some(field);
        let style = if editing {
            theme.focus()
        } else if focused {
            theme.title()
        } else {
            Style::default()
        };
        spans.push(Span::styled(
            format!(
                "{}: {}{} ",
                field.label(),
                state.filters.value(field),
                if editing { "█" } else { "" }
            ),
            style,
        ));
    }
    vec![
        Line::from(spans),
        hints(&[
            ("Tab", i18n::t("tui.alarms.hint_focus")),
            ("/", i18n::t("tui.alarms.hint_filter")),
            ("t", i18n::t("tui.alarms.hint_tab")),
            ("Enter", i18n::t("tui.alarms.hint_detail")),
        ]),
    ]
}

pub fn render(
    frame: &mut Frame,
    area: Rect,
    state: &AlarmsState,
    theme: UiTheme,
    now: DateTime<Utc>,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(
            format!(" {} ", i18n::t("tui.alarms.title")),
            theme.title(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(3),
    ])
    .split(inner);

    let tabs = Line::from(vec![
        Span::styled(
            format!(" 1 {} ", AlarmsTab::Incidents.label()),
            if state.tab == AlarmsTab::Incidents {
                theme.focus()
            } else {
                Style::default()
            },
        ),
        Span::styled(
            format!(" 2 {} ", AlarmsTab::Rules.label()),
            if state.tab == AlarmsTab::Rules {
                theme.focus()
            } else {
                Style::default()
            },
        ),
        Span::raw(i18n::t("tui.alarms.tabs_switch_hint")),
    ]);
    frame.render_widget(Paragraph::new(tabs), rows[0]);

    let mut filter_lines = filters_lines(state, theme);
    if let Some(message) = &state.message {
        filter_lines.push(Line::from(Span::styled(message.clone(), theme.warn())));
    }
    frame.render_widget(
        Paragraph::new(filter_lines)
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(if state.pane == Pane::Filters {
                        theme.focus()
                    } else {
                        Style::default()
                    })
                    .title(format!(
                        " {} ",
                        i18n::t("tui.alarms.filters_title")
                    )),
            ),
        rows[1],
    );

    let empty = match state.tab {
        AlarmsTab::Incidents => {
            state.load.ready().is_some() && state.filtered_incidents().is_empty()
        }
        AlarmsTab::Rules => state.load.ready().is_some() && state.filtered_rules().is_empty(),
    };
    if let Some(lines) = state_lines(
        &state.load,
        |_| empty,
        match state.tab {
            AlarmsTab::Incidents => super::empty_lines(
                i18n::t("tui.alarms.empty_incidents"),
                i18n::t("tui.alarms.empty_incidents_hint"),
            ),
            AlarmsTab::Rules => super::empty_lines(
                i18n::t("tui.alarms.empty_rules"),
                i18n::t("tui.alarms.empty_rules_hint"),
            ),
        },
    ) {
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: true })
                .block(Block::default().borders(Borders::ALL).title(format!(
                    " {} ",
                    i18n::t("tui.alarms.block_title")
                ))),
            rows[2],
        );
        return;
    }

    let body = if state.detail_open {
        if rows[2].width >= WIDE_WIDTH {
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(rows[2])
        } else {
            Layout::vertical([Constraint::Min(4), Constraint::Min(8)]).split(rows[2])
        }
    } else {
        Layout::vertical([Constraint::Min(3), Constraint::Length(0)]).split(rows[2])
    };

    match state.tab {
        AlarmsTab::Incidents => {
            let header = Row::new(vec![
                i18n::t("tui.alarms.col_rule"),
                i18n::t("tui.alarms.col_status"),
                i18n::t("tui.alarms.col_events"),
                i18n::t("tui.alarms.col_opened"),
                i18n::t("tui.alarms.col_last"),
            ])
            .style(Style::default().add_modifier(Modifier::BOLD));
            let rows_data: Vec<Row> = state
                .filtered_incidents()
                .iter()
                .enumerate()
                .map(|(index, incident)| {
                    let style = if index == state.selection.index() {
                        Style::default().add_modifier(Modifier::REVERSED)
                    } else {
                        Style::default()
                    };
                    Row::new(vec![
                        incident.rule_name.clone(),
                        status_label(&incident.status),
                        format::format_count(incident.event_count),
                        incident
                            .opened_at
                            .as_deref()
                            .map(|at| format::format_relative(at, now))
                            .unwrap_or_else(|| "—".to_string()),
                        incident
                            .last_event_at
                            .as_deref()
                            .map(|at| format::format_relative(at, now))
                            .unwrap_or_else(|| "—".to_string()),
                    ])
                    .style(style)
                })
                .collect();
            frame.render_widget(
                Table::new(
                    rows_data,
                    [
                        Constraint::Min(12),
                        Constraint::Length(10),
                        Constraint::Length(7),
                        Constraint::Length(10),
                        Constraint::Length(10),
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
                            i18n::t_fmt(
                                "tui.alarms.incidents_title",
                                &[("count", &state.filtered_incidents().len().to_string())],
                            )
                        )),
                ),
                body[0],
            );
        }
        AlarmsTab::Rules => {
            let header = Row::new(vec![
                i18n::t("tui.alarms.col_rule"),
                i18n::t("tui.alarms.col_active"),
                i18n::t("tui.alarms.col_threshold"),
                i18n::t("tui.alarms.col_silence"),
                i18n::t("tui.alarms.col_channels"),
            ])
            .style(Style::default().add_modifier(Modifier::BOLD));
            let rows_data: Vec<Row> = state
                .filtered_rules()
                .iter()
                .enumerate()
                .map(|(index, rule)| {
                    let style = if index == state.selection.index() {
                        Style::default().add_modifier(Modifier::REVERSED)
                    } else {
                        Style::default()
                    };
                    Row::new(vec![
                        rule.name.clone(),
                        i18n::t(if rule.enabled {
                            "tui.common.yes"
                        } else {
                            "tui.common.no"
                        })
                        .to_string(),
                        format::format_threshold(rule.threshold, rule.window_seconds),
                        format!("{} min", rule.silence_minutes),
                        rule.channels.len().to_string(),
                    ])
                    .style(style)
                })
                .collect();
            frame.render_widget(
                Table::new(
                    rows_data,
                    [
                        Constraint::Min(12),
                        Constraint::Length(6),
                        Constraint::Length(12),
                        Constraint::Length(9),
                        Constraint::Length(7),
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
                            i18n::t_fmt(
                                "tui.alarms.rules_title",
                                &[("count", &state.filtered_rules().len().to_string())],
                            )
                        )),
                ),
                body[0],
            );
        }
    }

    if state.detail_open {
        let lines = match state.tab {
            AlarmsTab::Incidents => incident_detail_lines(state, theme),
            AlarmsTab::Rules => rule_detail_lines(state),
        };
        frame.render_widget(
            Paragraph::new(lines)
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
                            i18n::t("tui.alarms.detail_title")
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

    fn incident(id: &str, status: &str) -> Incident {
        Incident {
            id: id.into(),
            rule_id: "r1".into(),
            rule_name: "Ráfaga de logins".into(),
            group_key: "principal=ana".into(),
            status: status.into(),
            event_count: 9,
            opened_at: Some("2024-03-04T09:50:00Z".into()),
            last_event_at: Some("2024-03-04T09:59:00Z".into()),
            closed_at: None,
        }
    }

    fn rule() -> AlarmRule {
        serde_json::from_str(
            r#"{"id":"r1","name":"Ráfaga de logins","threshold":5,"window_seconds":600,"enabled":true,
                "group_by":["principal"],"silence_minutes":30,"notify_channel":"log",
                "filter":{"category":"login"},"channels":[{"id":"c1","name":"Correo","type":"email"}]}"#,
        )
        .unwrap()
    }

    fn event(id: &str, severity: &str) -> Event {
        Event {
            id: id.into(),
            occurred_at: "2024-03-04T09:58:00Z".into(),
            received_at: "2024-03-04T09:58:01Z".into(),
            instance_id: "sql-01".into(),
            database_name: Some("Billing".into()),
            engine: "sqlserver".into(),
            category: "login".into(),
            action: "LOGIN_FAILED".into(),
            principal: "ana".into(),
            client_host: None,
            object_name: None,
            application_name: None,
            statement: None,
            success: false,
            severity: severity.into(),
            session_id: "s1".into(),
            sequence_no: 1,
            raw: "{}".into(),
            query_rows: None,
            query_ms: None,
            query_unlinked: false,
        }
    }

    fn loaded() -> AlarmsState {
        let mut state = AlarmsState::default();
        state.set_data(Ok(AlarmsData {
            incidents: vec![incident("i1", "open"), incident("i2", "resolved")],
            rules: vec![rule()],
        }));
        state
    }

    fn detail_data() -> AlarmDetailData {
        let detail: IncidentDetail = serde_json::from_str(
            r#"{"id":"i1","rule_id":"r1","rule_name":"Ráfaga de logins","group_key":"principal=ana",
                "status":"open","event_count":9,"opened_at":"2024-03-04T09:50:00Z",
                "rule":{"name":"Ráfaga de logins","threshold":5,"window_seconds":600,
                        "group_by":["principal"],"silence_minutes":30,"notify_channel":"log"},
                "group":{"principal":"ana"},"range":{"from":"a","to":"b"},
                "notified_at":"2024-03-04T09:51:00Z",
                "activity":[{"type":"opened","at":"2024-03-04T09:50:00Z"}],
                "notes":[{"author":"ana","text":"revisado","created_at":"2024-03-04T09:55:00Z"}]}"#,
        )
        .unwrap();
        let breakdown: IncidentBreakdown = serde_json::from_str(
            r#"{"total":9,"tops":{"actions":[{"value":"LOGIN_FAILED","count":9}],
                "objects":[],"databases":[],"client_hosts":[],"principals":[{"value":"ana","count":9}]},
                "series":{"bucket_seconds":60,"threshold":5,"points":[{"at":"t1","count":3},{"at":"t2","count":7}]}}"#,
        )
        .unwrap();
        AlarmDetailData {
            detail,
            breakdown,
            events: EventsResponse {
                items: vec![event("e1", "warning"), event("e2", "error")],
                total: 60,
                limit: INCIDENT_EVENTS_PAGE,
                offset: 0,
            },
        }
    }

    fn alarms_load(rule_id: Option<&str>) -> ScreenEffect {
        ScreenEffect::LoadAlarms {
            rule_id: rule_id.map(str::to_string),
            status: IncidentStatus::Active,
        }
    }

    fn related_load(offset: usize) -> ScreenEffect {
        ScreenEffect::LoadAlarmEvents {
            incident_id: "i1".into(),
            offset,
        }
    }

    fn screen_text(state: &AlarmsState, width: u16, height: u16) -> String {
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
        let state = AlarmsState::default();
        assert!(screen_text(&state, 80, 24).contains("Cargando…"));

        let mut state = AlarmsState::default();
        state.set_data(Err("sin conexión".into()));
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("No se pudieron cargar los datos: sin conexión"));

        let mut state = AlarmsState::default();
        state.set_data(Ok(AlarmsData::default()));
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("Sin incidencias para estos filtros."));
        state.tab = AlarmsTab::Rules;
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("Sin reglas de alarma."));
    }

    #[test]
    fn loaded_alarms_show_tabs_filters_and_the_incident_table() {
        let state = loaded();
        let text = screen_text(&state, 80, 24);
        for expected in [
            "Incidencias",
            "Reglas",
            "Ráfaga de logins",
            "abierta",
            "resuelta",
            "Regla: todas",
            "Estado: abiertas + reconocidas",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
    }

    #[test]
    fn t_switches_tabs_and_resets_the_selection() {
        let mut state = loaded();
        state.selection.down(1);
        state.apply(Action::Char('t'));
        assert_eq!(state.tab, AlarmsTab::Rules);
        assert_eq!(state.selection.index(), 0);
        let text = screen_text(&state, 80, 24);
        assert!(text.contains("reglas · 1"));
        state.apply(Action::Char('t'));
        assert_eq!(state.tab, AlarmsTab::Incidents);
    }

    #[test]
    fn filter_edits_reset_the_selection_and_submit_reloads() {
        let mut state = loaded();
        state.selection.down(1);
        state.apply(Action::Filter);
        state.apply(Action::Insert('r'));
        assert_eq!(state.filters.rule, "r");
        assert_eq!(state.selection.index(), 0);
        let outcome = state.apply(Action::Submit);
        assert_eq!(outcome.effect, Some(alarms_load(Some("r"))));
        assert_eq!(state.editing, None);
    }

    #[test]
    fn status_filter_cycles_with_the_existing_presets() {
        let mut state = loaded();
        state.apply(Action::Filter);
        state.apply(Action::NextFocus);
        assert_eq!(state.field, AlarmField::Status);
        let before = state.filters.status;
        state.apply(Action::Cycle(true));
        assert_ne!(state.filters.status, before);
        assert_eq!(state.selection.index(), 0);
    }

    #[test]
    fn enter_opens_the_detail_and_requests_it() {
        let mut state = loaded();
        state.pane = Pane::Table;
        let outcome = state.apply(Action::Open);
        assert!(state.detail_open);
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::LoadAlarmDetail {
                incident_id: "i1".into()
            })
        );
        state.set_detail(Ok(detail_data()));
        let text = screen_text(&state, 160, 50);
        for expected in [
            "Severidad: error",
            "Ventana: ≥5 en 10m",
            "Pico: 7/min",
            "Notificada:",
            "Notas: 1",
            "revisado",
            "LOGIN_FAILED",
            "1–50 de 60",
            "acciones en la próxima versión",
            "e exclusión",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
        state.apply(Action::Close);
        assert!(!state.detail_open);
    }

    #[test]
    fn n_and_p_page_the_related_events_of_the_detail() {
        let mut state = loaded();
        state.apply(Action::Open);
        state.set_detail(Ok(detail_data()));
        let outcome = state.apply(Action::Char('n'));
        assert_eq!(outcome.effect, Some(related_load(INCIDENT_EVENTS_PAGE)));
        state.set_related_events(Ok(EventsResponse {
            items: vec![event("e3", "info")],
            total: 60,
            limit: INCIDENT_EVENTS_PAGE,
            offset: INCIDENT_EVENTS_PAGE,
        }));
        assert_eq!(state.related_offset, INCIDENT_EVENTS_PAGE);
        let outcome = state.apply(Action::Char('p'));
        assert_eq!(outcome.effect, Some(related_load(0)));
    }

    #[test]
    fn stage_two_actions_only_show_the_hint() {
        let mut state = loaded();
        for key in ['a', 'x', 's', 'e'] {
            state.message = None;
            let outcome = state.apply(Action::Char(key));
            assert!(outcome.handled);
            assert_eq!(state.message.as_deref(), Some(actions_hint()));
        }
        // Outside the detail, n is the (disabled) note action too.
        state.apply(Action::Char('n'));
        assert_eq!(state.message.as_deref(), Some(actions_hint()));
    }

    #[test]
    fn rules_tab_detail_shows_the_rule_settings() {
        let mut state = loaded();
        state.tab = AlarmsTab::Rules;
        state.pane = Pane::Table;
        state.apply(Action::Open);
        assert!(state.detail_open);
        let text = screen_text(&state, 160, 50);
        assert!(text.contains("Umbral: ≥5 en 10m"));
        assert!(text.contains("Correo · email"));
    }

    #[test]
    fn wide_alarms_show_the_detail_beside_the_table() {
        let mut state = loaded();
        state.apply(Action::Open);
        state.set_detail(Ok(detail_data()));
        let text = screen_text(&state, 160, 50);
        assert!(text.contains("detalle"));
        assert!(text.contains("Ráfaga de logins"));
        assert!(text.contains("TOPS"));
    }

    #[test]
    fn series_peak_is_the_largest_bucket() {
        let points: Vec<sql_audit_desktop::api::SeriesPoint> =
            serde_json::from_str(r#"[{"at":"a","count":2},{"at":"b","count":9}]"#).unwrap();
        assert_eq!(series_peak(&points), 9);
        assert_eq!(series_peak(&[]), 0);
    }
}
