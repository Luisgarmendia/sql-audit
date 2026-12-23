//! Pure state and key handling for the TUI. Rendering is in `ui`, I/O in
//! `main`, so every rule here is unit-testable.

use std::time::Duration;

use chrono::{DateTime, Utc};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use sql_audit_desktop::api::Overview;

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
            Screen::Panel => "Panel",
            Screen::AuditLog => "Audit log",
            Screen::Alarms => "Alarmas",
            Screen::Agents => "Agentes",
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
            // this in when it fetches incidents (T4).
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
    None,
}

/// Maps one key to one action. `q` always means quit; when text is being
/// edited the state asks for confirmation instead of quitting at once.
pub fn key_to_action(key: KeyEvent, mode: Mode) -> Action {
    match mode {
        Mode::Help => match key.code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => Action::Close,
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
                'q' => Action::Quit,
                _ => Action::None,
            },
            KeyCode::Tab => Action::NextFocus,
            KeyCode::BackTab => Action::PrevFocus,
            KeyCode::Down => Action::MoveDown,
            KeyCode::Up => Action::MoveUp,
            KeyCode::Enter => Action::Open,
            KeyCode::Esc => Action::Close,
            _ => Action::None,
        },
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MainEffect {
    pub refresh: bool,
    pub quit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainState {
    pub screen: Screen,
    pub nav_index: usize,
    pub content_index: usize,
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
}

impl MainState {
    pub fn new(connection: impl Into<String>, counts: NavCounts) -> Self {
        Self {
            screen: Screen::Panel,
            nav_index: 0,
            content_index: 0,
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
        }
    }

    pub fn mode(&self) -> Mode {
        if self.confirm_quit {
            Mode::ConfirmQuit
        } else if self.help_open {
            Mode::Help
        } else if self.editing_filter {
            Mode::Editing
        } else {
            Mode::Normal
        }
    }

    pub fn apply(&mut self, action: Action, now: DateTime<Utc>) -> MainEffect {
        let mut effect = MainEffect::default();
        match action {
            Action::Switch(screen) => {
                self.screen = screen;
                self.nav_index = screen.index();
                self.detail_open = false;
            }
            Action::NextFocus => {
                self.focus = match self.focus {
                    Focus::Nav => Focus::Content,
                    Focus::Content => Focus::Nav,
                }
            }
            Action::PrevFocus => {
                self.focus = match self.focus {
                    Focus::Nav => Focus::Content,
                    Focus::Content => Focus::Nav,
                }
            }
            Action::MoveDown => match self.focus {
                Focus::Nav => {
                    self.nav_index = (self.nav_index + 1) % Screen::ALL.len();
                    self.screen = Screen::ALL[self.nav_index];
                }
                Focus::Content => self.content_index = self.content_index.saturating_add(1),
            },
            Action::MoveUp => match self.focus {
                Focus::Nav => {
                    self.nav_index = (self.nav_index + Screen::ALL.len() - 1) % Screen::ALL.len();
                    self.screen = Screen::ALL[self.nav_index];
                }
                Focus::Content => self.content_index = self.content_index.saturating_sub(1),
            },
            Action::Open => match self.focus {
                Focus::Nav => self.focus = Focus::Content,
                Focus::Content => self.detail_open = !self.detail_open,
            },
            Action::Filter => self.editing_filter = true,
            Action::Close => {
                if self.confirm_quit {
                    self.confirm_quit = false;
                } else if self.help_open {
                    self.help_open = false;
                } else if self.editing_filter {
                    self.editing_filter = false;
                } else if self.detail_open {
                    self.detail_open = false;
                }
            }
            Action::Refresh => {
                self.last_refresh = Some(now);
                effect.refresh = true;
            }
            Action::Help => self.help_open = true,
            Action::Quit => {
                if self.editing_filter {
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
            Action::Insert(character) => self.filter.push(character),
            Action::Delete => {
                self.filter.pop();
            }
            Action::Submit => self.editing_filter = false,
            Action::None => {}
        }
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
            None => "sin datos".to_string(),
            Some(last) => {
                let seconds = now.signed_duration_since(last).num_seconds().max(0);
                if seconds < 5 {
                    "ahora".to_string()
                } else {
                    format!("hace {seconds} s")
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

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-03-04T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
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
            (KeyCode::Char('x'), Action::None),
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

        // At 40 columns the hints no longer fit at all.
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
}
