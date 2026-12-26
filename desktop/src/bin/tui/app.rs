//! Pure state and key handling for the TUI. Rendering is in `ui`, I/O in
//! `main`, so every rule here is unit-testable.

use std::time::Duration;

use chrono::{DateTime, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use sql_audit_desktop::api::{EventsResponse, IncidentDetail, LogsResponse, Overview};
use sql_audit_desktop::i18n;

use crate::screens::agents::{AgentsData, AgentsState};
use crate::screens::alarms::{AlarmDetailData, AlarmsData, AlarmsState};
use crate::screens::audit::AuditState;
use crate::screens::logs::LogsState;
use crate::screens::panel::{PanelData, PanelState};
use crate::screens::Load;
use crate::screens::{ScreenEffect, ScreenOutcome};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;
/// Same auto-refresh interval the GPUI console uses.
pub const DEFAULT_REFRESH_SECS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Panel,
    AuditLog,
    Alarms,
    Agents,
}

impl Screen {
    pub const ALL: [Screen; 4] = [
        Screen::Panel,
        Screen::AuditLog,
        Screen::Alarms,
        Screen::Agents,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Screen::Panel => i18n::t("tui.screen.panel"),
            Screen::AuditLog => i18n::t("tui.screen.audit_log"),
            Screen::Alarms => i18n::t("tui.screen.alarms"),
            Screen::Agents => i18n::t("tui.screen.agents"),
        }
    }

    pub fn number(self) -> char {
        match self {
            Screen::Panel => '1',
            Screen::AuditLog => '2',
            Screen::Alarms => '3',
            Screen::Agents => '4',
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|screen| *screen == self)
            .unwrap_or(0)
    }

    pub fn from_number(character: char) -> Option<Self> {
        match character {
            '1' => Some(Screen::Panel),
            '2' => Some(Screen::AuditLog),
            '3' => Some(Screen::Alarms),
            '4' => Some(Screen::Agents),
            _ => None,
        }
    }

    /// `--view` value of the command line.
    pub fn from_name(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "panel" | "1" => Some(Screen::Panel),
            "audit" | "audit-log" | "log" | "2" => Some(Screen::AuditLog),
            "alarms" | "alarmas" | "3" => Some(Screen::Alarms),
            "agents" | "agentes" | "4" => Some(Screen::Agents),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Nav,
    Content,
}

/// Counts shown next to the nav entries, from the overview response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NavCounts {
    pub events: i64,
    pub alarms: i64,
    pub agents_warn: i64,
    pub agents_critical: i64,
}

impl NavCounts {
    pub fn from_overview(overview: &Overview) -> Self {
        Self {
            events: overview.event_count.max(0),
            // The overview has no incident count yet; the Alarmas screen fills
            // this in when it fetches incidents.
            alarms: 0,
            agents_warn: overview.agents_health.warn.max(0),
            agents_critical: overview.agents_health.critical.max(0),
        }
    }

    pub fn for_screen(&self, screen: Screen) -> Option<String> {
        match screen {
            Screen::Panel => None,
            Screen::AuditLog => Some(self.events.to_string()),
            Screen::Alarms => Some(self.alarms.to_string()),
            Screen::Agents => Some(format!("{}/{}", self.agents_warn, self.agents_critical)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Editing,
    Help,
    ConfirmQuit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Switch(Screen),
    NextFocus,
    PrevFocus,
    MoveDown,
    MoveUp,
    Open,
    Filter,
    Close,
    Refresh,
    Help,
    Quit,
    ConfirmQuit,
    CancelQuit,
    Insert(char),
    Delete,
    Submit,
    /// A plain character the active screen may use as a shortcut.
    Char(char),
    /// Left/right: cycle a choice field (false = previous, true = next).
    Cycle(bool),
    /// Toggle the interface language between Spanish and English.
    ToggleLanguage,
    None,
}

/// Maps one key to one action. `q` always means quit; when text is being
/// edited the state asks for confirmation instead of quitting at once.
pub fn key_to_action(key: KeyEvent, mode: Mode) -> Action {
    match mode {
        Mode::Help => match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => Action::Close,
            KeyCode::Char('L') => Action::ToggleLanguage,
            _ => Action::None,
        },
        Mode::ConfirmQuit => match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => Action::ConfirmQuit,
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => Action::CancelQuit,
            _ => Action::None,
        },
        Mode::Editing => match key.code {
            KeyCode::Esc => Action::Close,
            KeyCode::Enter => Action::Submit,
            KeyCode::Backspace => Action::Delete,
            KeyCode::Tab => Action::NextFocus,
            KeyCode::BackTab => Action::PrevFocus,
            KeyCode::Left => Action::Cycle(false),
            KeyCode::Right => Action::Cycle(true),
            KeyCode::Char('q') if key.modifiers == KeyModifiers::NONE => Action::Quit,
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                Action::Insert(character)
            }
            _ => Action::None,
        },
        Mode::Normal => match key.code {
            KeyCode::Char(character) => match character {
                '1' | '2' | '3' | '4' => Screen::from_number(character)
                    .map(Action::Switch)
                    .unwrap_or(Action::None),
                'j' => Action::MoveDown,
                'k' => Action::MoveUp,
                '/' => Action::Filter,
                'r' => Action::Refresh,
                '?' => Action::Help,
                'L' => Action::ToggleLanguage,
                'q' => Action::Quit,
                other => Action::Char(other),
            },
            KeyCode::Tab => Action::NextFocus,
            KeyCode::BackTab => Action::PrevFocus,
            KeyCode::Down => Action::MoveDown,
            KeyCode::Up => Action::MoveUp,
            KeyCode::Left => Action::Cycle(false),
            KeyCode::Right => Action::Cycle(true),
            KeyCode::PageDown => Action::Char('n'),
            KeyCode::PageUp => Action::Char('p'),
            KeyCode::Enter => Action::Open,
            KeyCode::Esc => Action::Close,
            _ => Action::None,
        },
    }
}

/// Network work the event loop must do after one state change. Requests
/// carry whole filter structs, so the size difference is expected.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadRequest {
    Panel,
    Audit {
        filters: sql_audit_desktop::api::Filters,
        offset: usize,
    },
    AuditRelated {
        incident_id: String,
        offset: usize,
    },
    Alarms {
        rule_id: Option<String>,
        status: sql_audit_desktop::api::IncidentStatus,
    },
    AlarmDetail {
        incident_id: String,
    },
    AlarmEvents {
        incident_id: String,
        offset: usize,
    },
    Agents,
    AgentLogs {
        instance: Option<String>,
        before: Option<String>,
    },
    IncidentLink {
        incident_id: String,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainTask {
    Load(LoadRequest),
    CopyOsc52(String),
    ShowUrl(String),
}

/// Result of one request, fed back into the pure state.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum ScreenData {
    Panel(Result<PanelData, String>),
    Audit(Result<EventsResponse, String>),
    AuditRelated(Result<EventsResponse, String>),
    Alarms(Result<AlarmsData, String>),
    AlarmDetail(Result<AlarmDetailData, String>),
    AlarmEvents(Result<EventsResponse, String>),
    Agents(Result<AgentsData, String>),
    AgentLogs(Result<LogsResponse, String>),
    IncidentLink(Result<(IncidentDetail, EventsResponse), String>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MainEffect {
    pub refresh: bool,
    pub quit: bool,
    pub toggle_language: bool,
    pub tasks: Vec<MainTask>,
}

/// State of the four main screens plus the logs view opened from Agentes.
#[derive(Debug, Clone, Default)]
pub struct ScreenStates {
    pub panel: PanelState,
    pub audit: AuditState,
    pub alarms: AlarmsState,
    pub agents: AgentsState,
}

#[derive(Debug, Clone)]
pub struct MainState {
    pub screen: Screen,
    pub nav_index: usize,
    pub focus: Focus,
    pub detail_open: bool,
    pub help_open: bool,
    pub confirm_quit: bool,
    pub editing_filter: bool,
    pub filter: String,
    pub counts: NavCounts,
    pub connection: String,
    pub last_refresh: Option<DateTime<Utc>>,
    pub refresh_interval: Duration,
    pub quit: bool,
    /// A request is in flight: the status bar shows the loading hint.
    pub loading: bool,
    pub screens: ScreenStates,
    /// Agent logs view; while open it owns the keyboard.
    pub logs: Option<LogsState>,
}

impl MainState {
    pub fn new(connection: impl Into<String>, counts: NavCounts) -> Self {
        Self {
            screen: Screen::Panel,
            nav_index: 0,
            focus: Focus::Nav,
            detail_open: false,
            help_open: false,
            confirm_quit: false,
            editing_filter: false,
            filter: String::new(),
            counts,
            connection: connection.into(),
            last_refresh: None,
            refresh_interval: Duration::from_secs(DEFAULT_REFRESH_SECS),
            quit: false,
            loading: false,
            screens: ScreenStates::default(),
            logs: None,
        }
    }

    pub fn mode(&self) -> Mode {
        if self.confirm_quit {
            Mode::ConfirmQuit
        } else if self.help_open {
            Mode::Help
        } else if self.editing_filter || self.screen_editing() {
            Mode::Editing
        } else {
            Mode::Normal
        }
    }

    fn screen_editing(&self) -> bool {
        self.screens.audit.editing.is_some()
            || self.screens.alarms.editing.is_some()
            || self.logs.as_ref().map(|logs| logs.editing).unwrap_or(false)
    }

    fn apply_to_screen(&mut self, action: Action) -> ScreenOutcome {
        match self.screen {
            Screen::Panel => self.screens.panel.apply(action, &self.filter),
            Screen::AuditLog => self.screens.audit.apply(action),
            Screen::Alarms => self.screens.alarms.apply(action),
            Screen::Agents => self.screens.agents.apply(action, &self.filter),
        }
    }

    fn dispatch(&mut self, outcome: ScreenOutcome, effect: &mut MainEffect) {
        if let Some(screen_effect) = outcome.effect {
            self.apply_screen_effect(screen_effect, effect);
        }
    }

    fn apply_screen_effect(&mut self, screen_effect: ScreenEffect, effect: &mut MainEffect) {
        let load = match screen_effect {
            ScreenEffect::LoadAudit { filters, offset } => {
                Some(LoadRequest::Audit { filters, offset })
            }
            ScreenEffect::LoadAuditRelated {
                incident_id,
                offset,
            } => Some(LoadRequest::AuditRelated {
                incident_id,
                offset,
            }),
            ScreenEffect::LoadAlarms { rule_id, status } => {
                Some(LoadRequest::Alarms { rule_id, status })
            }
            ScreenEffect::LoadAlarmDetail { incident_id } => {
                Some(LoadRequest::AlarmDetail { incident_id })
            }
            ScreenEffect::LoadAlarmEvents {
                incident_id,
                offset,
            } => Some(LoadRequest::AlarmEvents {
                incident_id,
                offset,
            }),
            ScreenEffect::LoadAgentLogs { instance, before } => {
                if self.logs.is_none() {
                    self.logs = Some(LogsState::new(instance.clone()));
                }
                Some(LoadRequest::AgentLogs { instance, before })
            }
            ScreenEffect::OpenAgents { instance_id } => {
                self.screen = Screen::Agents;
                self.nav_index = Screen::Agents.index();
                self.focus = Focus::Content;
                self.screens.agents.filter_instance = Some(instance_id);
                self.screens.agents.selection.reset();
                Some(LoadRequest::Agents)
            }
            ScreenEffect::CloseLogs => {
                self.logs = None;
                None
            }
            ScreenEffect::CopyOsc52(sequence) => {
                effect.tasks.push(MainTask::CopyOsc52(sequence));
                None
            }
            ScreenEffect::ShowUrl(url) => {
                effect.tasks.push(MainTask::ShowUrl(url));
                None
            }
        };
        if let Some(load) = load {
            effect.tasks.push(MainTask::Load(load));
        }
    }

    /// Marks the data a request is about to replace as loading, so the event
    /// loop can draw the loading label before the synchronous request blocks.
    pub fn begin_load(&mut self, request: &LoadRequest) {
        self.loading = true;
        match request {
            LoadRequest::Panel => self.screens.panel.load = Load::Loading,
            LoadRequest::Audit { .. } => self.screens.audit.load = Load::Loading,
            LoadRequest::AuditRelated { .. } | LoadRequest::IncidentLink { .. } => {
                self.screens.audit.related.load = Some(Load::Loading)
            }
            LoadRequest::Alarms { .. } => self.screens.alarms.load = Load::Loading,
            LoadRequest::AlarmDetail { .. } => self.screens.alarms.detail = Load::Loading,
            // The related events live inside a loaded detail: keep it on
            // screen and let the status bar show the request in flight.
            LoadRequest::AlarmEvents { .. } => {}
            LoadRequest::Agents => self.screens.agents.load = Load::Loading,
            LoadRequest::AgentLogs { .. } => {
                if let Some(logs) = &mut self.logs {
                    logs.load = Load::Loading;
                }
            }
        }
    }

    /// Shows why the browser could not be opened, keeping the URL visible.
    pub fn browser_failed(&mut self, url: &str, reason: &str) {
        self.screens.audit.message = Some(crate::open::fallback_message(url, reason));
    }

    /// Load the active screen when it was never fetched.
    fn load_current(&mut self, effect: &mut MainEffect) {
        let request = match self.screen {
            Screen::Panel if self.screens.panel.load.is_loading() => Some(LoadRequest::Panel),
            Screen::AuditLog if self.screens.audit.load.is_loading() => Some(LoadRequest::Audit {
                filters: self.screens.audit.filters.to_api(),
                offset: 0,
            }),
            Screen::Alarms if self.screens.alarms.load.is_loading() => Some(LoadRequest::Alarms {
                rule_id: None,
                status: self.screens.alarms.filters.status,
            }),
            Screen::Agents if self.screens.agents.load.is_loading() => Some(LoadRequest::Agents),
            _ => None,
        };
        if let Some(request) = request {
            effect.tasks.push(MainTask::Load(request));
        }
    }

    /// Applies the `--view` / `--incident` start options.
    pub fn apply_start(&mut self, view: Option<Screen>, incident: Option<&str>) -> Vec<MainTask> {
        let mut effect = MainEffect::default();
        if let Some(view) = view {
            self.screen = view;
            self.nav_index = view.index();
            self.focus = Focus::Content;
        }
        if let Some(incident) = incident {
            self.screen = Screen::AuditLog;
            self.nav_index = Screen::AuditLog.index();
            self.focus = Focus::Content;
            effect.tasks.push(MainTask::Load(LoadRequest::IncidentLink {
                incident_id: incident.to_string(),
            }));
        } else {
            self.load_current(&mut effect);
        }
        effect.tasks
    }

    fn refresh_request(&self) -> LoadRequest {
        if let Some(logs) = &self.logs {
            return LoadRequest::AgentLogs {
                instance: logs.filter.instance.clone(),
                before: logs.cursors.get(logs.page).cloned().flatten(),
            };
        }
        match self.screen {
            Screen::Panel => LoadRequest::Panel,
            Screen::AuditLog => LoadRequest::Audit {
                filters: self.screens.audit.filters.to_api(),
                offset: self.screens.audit.offset,
            },
            Screen::Alarms => LoadRequest::Alarms {
                rule_id: None,
                status: self.screens.alarms.filters.status,
            },
            Screen::Agents => LoadRequest::Agents,
        }
    }

    pub fn apply(&mut self, action: Action, now: DateTime<Utc>) -> MainEffect {
        let mut effect = MainEffect::default();

        // The logs view is a modal over the main layout.
        if self.logs.is_some()
            && !matches!(
                action,
                Action::Quit | Action::ConfirmQuit | Action::CancelQuit | Action::Help
            )
        {
            let outcome = self.logs.as_mut().map(|logs| logs.apply(action));
            if let Some(outcome) = outcome {
                if outcome.handled {
                    self.dispatch(outcome, &mut effect);
                    return effect;
                }
            }
        }

        match action {
            Action::Switch(screen) => {
                self.screen = screen;
                self.nav_index = screen.index();
                self.detail_open = false;
                self.load_current(&mut effect);
            }
            Action::NextFocus | Action::PrevFocus => {
                if self.screen_editing() {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                } else if self.focus == Focus::Nav {
                    self.focus = Focus::Content;
                } else {
                    let outcome = self.apply_to_screen(action);
                    if outcome.handled {
                        self.dispatch(outcome, &mut effect);
                    } else {
                        self.focus = Focus::Nav;
                    }
                }
            }
            Action::MoveDown | Action::MoveUp => match self.focus {
                Focus::Nav => {
                    let delta = if action == Action::MoveDown {
                        1
                    } else {
                        Screen::ALL.len() - 1
                    };
                    self.nav_index = (self.nav_index + delta) % Screen::ALL.len();
                    self.screen = Screen::ALL[self.nav_index];
                    self.load_current(&mut effect);
                }
                Focus::Content => {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                }
            },
            Action::Open => match self.focus {
                Focus::Nav => self.focus = Focus::Content,
                Focus::Content => {
                    let outcome = self.apply_to_screen(action);
                    if outcome.handled {
                        self.dispatch(outcome, &mut effect);
                    } else {
                        self.detail_open = !self.detail_open;
                    }
                }
            },
            Action::Filter => {
                if matches!(self.screen, Screen::AuditLog | Screen::Alarms) {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                } else {
                    self.editing_filter = true;
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                }
            }
            Action::Insert(character) => {
                if self.screen_editing() {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                } else {
                    self.filter.push(character);
                }
            }
            Action::Delete => {
                if self.screen_editing() {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                } else {
                    self.filter.pop();
                }
            }
            Action::Submit => {
                if self.screen_editing() {
                    let outcome = self.apply_to_screen(action);
                    self.dispatch(outcome, &mut effect);
                } else {
                    self.editing_filter = false;
                }
            }
            Action::Cycle(forward) => {
                if self.focus == Focus::Content {
                    let outcome = self.apply_to_screen(Action::Cycle(forward));
                    self.dispatch(outcome, &mut effect);
                }
            }
            Action::Char(character) => {
                if self.focus == Focus::Content {
                    let outcome = self.apply_to_screen(Action::Char(character));
                    self.dispatch(outcome, &mut effect);
                }
            }
            Action::Close => {
                if self.confirm_quit {
                    self.confirm_quit = false;
                } else if self.help_open {
                    self.help_open = false;
                } else {
                    let outcome = self.apply_to_screen(action);
                    if outcome.handled {
                        self.dispatch(outcome, &mut effect);
                    } else if self.editing_filter {
                        self.editing_filter = false;
                    } else if self.detail_open {
                        self.detail_open = false;
                    }
                }
            }
            Action::Refresh => {
                self.last_refresh = Some(now);
                effect.refresh = true;
                effect.tasks.push(MainTask::Load(self.refresh_request()));
            }
            Action::Help => self.help_open = true,
            Action::ToggleLanguage => {
                effect.toggle_language = true;
            }
            Action::Quit => {
                if self.mode() == Mode::Editing {
                    self.confirm_quit = true;
                } else {
                    self.quit = true;
                    effect.quit = true;
                }
            }
            Action::ConfirmQuit => {
                self.confirm_quit = false;
                self.quit = true;
                effect.quit = true;
            }
            Action::CancelQuit => self.confirm_quit = false,
            Action::None => {}
        }
        effect
    }

    /// Feeds one fetched answer back into the screen states.
    pub fn apply_data(&mut self, data: ScreenData, now: DateTime<Utc>) -> MainEffect {
        let mut effect = MainEffect::default();
        match data {
            ScreenData::Panel(result) => {
                self.screens.panel.set_data(result);
                if let Some(data) = self.screens.panel.load.ready() {
                    self.counts = NavCounts::from_overview(&data.overview);
                    self.counts.alarms =
                        (data.dashboard.incidents.open + data.dashboard.incidents.ack).max(0);
                    self.mark_refreshed(now);
                }
            }
            ScreenData::Audit(result) => {
                self.screens.audit.set_events(result);
                if self.screens.audit.load.ready().is_some() {
                    self.mark_refreshed(now);
                }
            }
            ScreenData::AuditRelated(result) => self.screens.audit.set_related(result),
            ScreenData::Alarms(result) => {
                self.screens.alarms.set_data(result);
                if let Some(data) = self.screens.alarms.load.ready() {
                    self.counts.alarms = data.incidents.len() as i64;
                    self.mark_refreshed(now);
                }
            }
            ScreenData::AlarmDetail(result) => self.screens.alarms.set_detail(result),
            ScreenData::AlarmEvents(result) => self.screens.alarms.set_related_events(result),
            ScreenData::Agents(result) => {
                self.screens.agents.set_data(result);
                if self.screens.agents.load.ready().is_some() {
                    self.mark_refreshed(now);
                }
            }
            ScreenData::AgentLogs(result) => {
                if let Some(logs) = &mut self.logs {
                    logs.set_page(result);
                }
            }
            ScreenData::IncidentLink(result) => match result {
                Ok((detail, events)) => {
                    self.screens.audit.set_incident_link(&detail, events);
                    self.mark_refreshed(now);
                }
                Err(message) => {
                    self.screens.audit.message = Some(i18n::t_fmt(
                        "tui.app.incident_open_failed",
                        &[("message", &message)],
                    ));
                }
            },
        }
        self.loading = false;
        effect.refresh = false;
        effect
    }

    /// True when the auto-refresh interval elapsed since the last refresh.
    pub fn refresh_due(&self, now: DateTime<Utc>) -> bool {
        match self.last_refresh {
            Some(last) => now
                .signed_duration_since(last)
                .to_std()
                .map(|elapsed| elapsed >= self.refresh_interval)
                .unwrap_or(false),
            None => true,
        }
    }

    pub fn mark_refreshed(&mut self, now: DateTime<Utc>) {
        self.last_refresh = Some(now);
    }

    pub fn freshness(&self, now: DateTime<Utc>) -> String {
        match self.last_refresh {
            None => i18n::t("tui.app.freshness_no_data").to_string(),
            Some(last) => {
                let seconds = now.signed_duration_since(last).num_seconds().max(0);
                if seconds < 5 {
                    i18n::t("tui.app.freshness_now").to_string()
                } else {
                    i18n::t_fmt(
                        "tui.app.freshness_seconds",
                        &[("seconds", &seconds.to_string())],
                    )
                }
            }
        }
    }
}

/// One-line status bar. Hints are the first thing dropped when the terminal is
/// narrow; then the freshness label, and finally the connection label.
pub fn status_line(connection: &str, freshness: &str, hints: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let left = format!("{connection} · {freshness}");
    if left.chars().count() + 3 >= width {
        return truncate(&left, width);
    }
    let remaining = width - left.chars().count() - 3;
    let hints = truncate(hints, remaining);
    if hints.is_empty() {
        left
    } else {
        format!("{left} · {hints}")
    }
}

fn truncate(text: &str, width: usize) -> String {
    let length = text.chars().count();
    if length <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out: String = text.chars().take(width - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::Load;
    use sql_audit_desktop::api::Instance;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-03-04T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn loads(effect: &MainEffect) -> Vec<&LoadRequest> {
        effect
            .tasks
            .iter()
            .filter_map(|task| match task {
                MainTask::Load(request) => Some(request),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn digits_switch_screens_and_jk_move_the_nav() {
        assert_eq!(
            key_to_action(key(KeyCode::Char('3')), Mode::Normal),
            Action::Switch(Screen::Alarms)
        );
        assert_eq!(
            key_to_action(key(KeyCode::Char('j')), Mode::Normal),
            Action::MoveDown
        );
        assert_eq!(
            key_to_action(key(KeyCode::Up), Mode::Normal),
            Action::MoveUp
        );
    }

    #[test]
    fn every_documented_key_maps_to_its_action() {
        let cases = [
            (KeyCode::Tab, Action::NextFocus),
            (KeyCode::BackTab, Action::PrevFocus),
            (KeyCode::Enter, Action::Open),
            (KeyCode::Char('/'), Action::Filter),
            (KeyCode::Esc, Action::Close),
            (KeyCode::Char('r'), Action::Refresh),
            (KeyCode::Char('?'), Action::Help),
            (KeyCode::Char('q'), Action::Quit),
            (KeyCode::Char('x'), Action::Char('x')),
            (KeyCode::Left, Action::Cycle(false)),
            (KeyCode::Right, Action::Cycle(true)),
            (KeyCode::PageDown, Action::Char('n')),
            (KeyCode::PageUp, Action::Char('p')),
        ];
        for (code, expected) in cases {
            assert_eq!(key_to_action(key(code), Mode::Normal), expected, "{code:?}");
        }
    }

    #[test]
    fn q_while_editing_asks_before_quitting() {
        let mut state = MainState::new("http://cp:8080", NavCounts::default());
        state.apply(Action::Filter, now());
        assert_eq!(state.mode(), Mode::Editing);
        assert_eq!(
            key_to_action(key(KeyCode::Char('q')), state.mode()),
            Action::Quit
        );
        let effect = state.apply(Action::Quit, now());
        assert!(!effect.quit);
        assert!(state.confirm_quit);
        assert_eq!(state.mode(), Mode::ConfirmQuit);
        state.apply(Action::CancelQuit, now());
        assert!(!state.confirm_quit);
        // Still editing: q asks again, then y really quits.
        let effect = state.apply(Action::Quit, now());
        assert!(!effect.quit);
        assert!(state.confirm_quit);
        let effect = state.apply(Action::ConfirmQuit, now());
        assert!(effect.quit);
    }

    #[test]
    fn q_without_editing_quits_at_once() {
        let mut state = MainState::new("http://cp:8080", NavCounts::default());
        let effect = state.apply(Action::Quit, now());
        assert!(effect.quit);
        assert!(state.quit);
        assert!(!state.confirm_quit);
    }

    #[test]
    fn nav_counts_come_from_the_overview() {
        let overview = Overview {
            event_count: 120,
            agents_online: 4,
            agents_health: sql_audit_desktop::api::AgentsHealthCounts {
                warn: 2,
                critical: 1,
            },
            ..Overview::default()
        };
        let counts = NavCounts::from_overview(&overview);
        assert_eq!(counts.for_screen(Screen::Panel), None);
        assert_eq!(counts.for_screen(Screen::AuditLog).as_deref(), Some("120"));
        assert_eq!(counts.for_screen(Screen::Alarms).as_deref(), Some("0"));
        assert_eq!(counts.for_screen(Screen::Agents).as_deref(), Some("2/1"));
    }

    #[test]
    fn status_bar_keeps_connection_and_freshness_and_truncates_hints_first() {
        let connection = "conectado a http://cp:8080";
        let freshness = "hace 12 s";
        let hints = "? ayuda · r actualizar · q salir";
        let full = status_line(connection, freshness, hints, 80);
        assert_eq!(full, format!("{connection} · {freshness} · {hints}"));

        let narrow = status_line(connection, freshness, hints, 50);
        assert!(narrow.starts_with(&format!("{connection} · {freshness} · ")));
        assert!(narrow.ends_with('…'));
        assert!(!narrow.contains("q salir"));

        let tight = status_line(connection, freshness, hints, 40);
        assert_eq!(tight, format!("{connection} · {freshness}"));

        let tiny = status_line(connection, freshness, hints, 20);
        assert_eq!(tiny.chars().count(), 20);
        assert!(tiny.starts_with("conectado"));
    }

    #[test]
    fn auto_refresh_follows_the_interval() {
        let mut state = MainState::new("http://cp:8080", NavCounts::default());
        assert!(state.refresh_due(now()));
        state.mark_refreshed(now());
        assert!(!state.refresh_due(now()));
        let later = now() + chrono::Duration::seconds(DEFAULT_REFRESH_SECS as i64);
        assert!(state.refresh_due(later));
        state.refresh_interval = Duration::from_secs(60);
        assert!(!state.refresh_due(later));
        assert_eq!(
            state.freshness(now() + chrono::Duration::seconds(12)),
            "hace 12 s"
        );
    }

    #[test]
    fn switching_screens_loads_them_once() {
        let mut state = MainState::new("conectado", NavCounts::default());
        let effect = state.apply(Action::Switch(Screen::AuditLog), now());
        assert_eq!(
            loads(&effect),
            vec![&LoadRequest::Audit {
                filters: sql_audit_desktop::api::Filters {
                    grouped: false,
                    ..sql_audit_desktop::api::Filters::default()
                },
                offset: 0
            }]
        );
        state.apply_data(
            ScreenData::Audit(Ok(EventsResponse {
                items: vec![],
                total: 0,
                limit: 200,
                offset: 0,
            })),
            now(),
        );
        let effect = state.apply(Action::Switch(Screen::AuditLog), now());
        assert!(loads(&effect).is_empty());
        let effect = state.apply(Action::Switch(Screen::Agents), now());
        assert_eq!(loads(&effect), vec![&LoadRequest::Agents]);
    }

    #[test]
    fn startup_and_view_options_select_the_first_screen() {
        let mut state = MainState::new("conectado", NavCounts::default());
        assert_eq!(
            state.apply_start(None, None),
            vec![MainTask::Load(LoadRequest::Panel)]
        );
        let tasks = state.apply_start(Some(Screen::Agents), None);
        assert_eq!(state.screen, Screen::Agents);
        assert_eq!(tasks, vec![MainTask::Load(LoadRequest::Agents)]);
        let tasks = state.apply_start(None, Some("inc-7"));
        assert_eq!(state.screen, Screen::AuditLog);
        assert_eq!(
            tasks,
            vec![MainTask::Load(LoadRequest::IncidentLink {
                incident_id: "inc-7".into()
            })]
        );
    }

    #[test]
    fn screen_filter_typing_does_not_touch_the_main_filter() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.screen = Screen::AuditLog;
        state.focus = Focus::Content;
        state.apply(Action::Filter, now());
        state.apply(Action::Insert('a'), now());
        assert_eq!(state.filter, "");
        assert_eq!(state.screens.audit.filters.q, "a");
        assert_eq!(state.mode(), Mode::Editing);
        state.apply(Action::Submit, now());
        assert_eq!(state.mode(), Mode::Normal);
    }

    #[test]
    fn panel_filter_still_uses_the_main_text_field() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.focus = Focus::Content;
        state.apply(Action::Filter, now());
        state.apply(Action::Insert('s'), now());
        assert_eq!(state.filter, "s");
        assert!(state.editing_filter);
        state.apply(Action::Close, now());
        assert!(!state.editing_filter);
    }

    #[test]
    fn logs_view_owns_the_keyboard_until_it_closes() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.focus = Focus::Content;
        state.logs = Some(LogsState::new(Some("sql-01".into())));
        let effect = state.apply(Action::Close, now());
        assert!(loads(&effect).is_empty());
        assert!(state.logs.is_none());
        // Esc returned to the main layout: the next Esc goes to the screen.
        assert_eq!(state.apply(Action::Close, now()).tasks, vec![]);
    }

    #[test]
    fn panel_data_updates_the_nav_counts_and_freshness() {
        let mut state = MainState::new("conectado", NavCounts::default());
        let overview = Overview {
            event_count: 7,
            agents_health: sql_audit_desktop::api::AgentsHealthCounts {
                warn: 1,
                critical: 2,
            },
            ..Overview::default()
        };
        let dashboard: sql_audit_desktop::api::Dashboard =
            serde_json::from_str(r#"{"incidents":{"open":2,"ack":1}}"#).unwrap();
        state.apply_data(
            ScreenData::Panel(Ok(PanelData {
                overview,
                dashboard,
                agents: vec![],
                instances: Vec::<Instance>::new(),
            })),
            now(),
        );
        assert_eq!(state.counts.events, 7);
        assert_eq!(state.counts.alarms, 3);
        assert_eq!(state.counts.agents_critical, 2);
        assert_eq!(
            state.counts.for_screen(Screen::Agents).as_deref(),
            Some("1/2")
        );
        assert_eq!(state.freshness(now()), "ahora");
    }

    #[test]
    fn refresh_reloads_the_active_screen() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.screen = Screen::Alarms;
        let effect = state.apply(Action::Refresh, now());
        assert!(effect.refresh);
        assert_eq!(
            loads(&effect),
            vec![&LoadRequest::Alarms {
                rule_id: None,
                status: sql_audit_desktop::api::IncidentStatus::Active
            }]
        );
    }

    #[test]
    fn begin_load_marks_the_request_as_loading_and_data_clears_it() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.apply_data(
            ScreenData::Audit(Ok(EventsResponse {
                items: vec![],
                total: 0,
                limit: 200,
                offset: 0,
            })),
            now(),
        );
        assert!(matches!(state.screens.audit.load, Load::Ready(_)));
        assert!(!state.loading);

        state.begin_load(&LoadRequest::Audit {
            filters: sql_audit_desktop::api::Filters {
                grouped: false,
                ..sql_audit_desktop::api::Filters::default()
            },
            offset: 0,
        });
        assert!(state.screens.audit.load.is_loading());
        assert!(state.loading);

        state.apply_data(ScreenData::Audit(Err("sin conexión".into())), now());
        assert_eq!(state.screens.audit.load.error(), Some("sin conexión"));
        assert!(!state.loading);
    }

    #[test]
    fn begin_load_covers_the_other_data_slots() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.apply_data(
            ScreenData::Agents(Ok(AgentsData {
                agents: vec![],
                instances: vec![],
            })),
            now(),
        );
        state.begin_load(&LoadRequest::Agents);
        assert!(state.screens.agents.load.is_loading());

        state.apply_data(ScreenData::Alarms(Err("x".into())), now());
        state.begin_load(&LoadRequest::Alarms {
            rule_id: None,
            status: sql_audit_desktop::api::IncidentStatus::Active,
        });
        assert!(state.screens.alarms.load.is_loading());

        state.screens.audit.related.load = Some(Load::Ready(EventsResponse {
            items: vec![],
            total: 0,
            limit: 50,
            offset: 0,
        }));
        state.begin_load(&LoadRequest::AuditRelated {
            incident_id: "inc-1".into(),
            offset: 0,
        });
        assert!(matches!(
            state.screens.audit.related.load,
            Some(Load::Loading)
        ));

        state.logs = Some(LogsState::new(None));
        state.begin_load(&LoadRequest::AgentLogs {
            instance: None,
            before: None,
        });
        assert!(state.logs.as_ref().unwrap().load.is_loading());
    }

    #[test]
    fn browser_failure_message_keeps_the_url_visible() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.browser_failed("http://cp/events?q=ana", "xdg-open: no such file");
        let message = state.screens.audit.message.unwrap_or_default();
        assert!(message.contains("http://cp/events?q=ana"), "{message}");
        assert!(message.contains("xdg-open"), "{message}");
    }

    #[test]
    fn screen_data_lands_on_the_right_screen() {
        let mut state = MainState::new("conectado", NavCounts::default());
        state.apply_data(
            ScreenData::Agents(Ok(AgentsData {
                agents: vec![],
                instances: vec![],
            })),
            now(),
        );
        assert!(matches!(state.screens.agents.load, Load::Ready(_)));
        state.apply_data(ScreenData::Alarms(Err("sin conexión".into())), now());
        assert_eq!(state.screens.alarms.load.error(), Some("sin conexión"));
        assert_eq!(state.counts.alarms, 0);
    }

    #[test]
    fn uppercase_l_requests_a_language_toggle_without_clashing() {
        assert_eq!(
            key_to_action(key(KeyCode::Char('L')), Mode::Normal),
            Action::ToggleLanguage
        );
        assert_eq!(
            key_to_action(key(KeyCode::Char('l')), Mode::Normal),
            Action::Char('l')
        );
        let mut state = MainState::new("conectado", NavCounts::default());
        let effect = state.apply(Action::ToggleLanguage, now());
        assert!(effect.toggle_language);
        assert!(!effect.quit);
    }
}
