//! Login screen state: URL and hidden token fields, the save option and the
//! probe action. I/O lives in `main`; this module only decides what to do.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use sql_audit_desktop::api::{self, Overview};
use sql_audit_desktop::i18n::Lang;

use crate::profile::ConnectionProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Url,
    Token,
    Save,
    Probe,
}

impl Field {
    pub const ALL: [Field; 4] = [Field::Url, Field::Token, Field::Save, Field::Probe];
}

/// Something the event loop must do after a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionEvent {
    None,
    /// Call the overview endpoint and feed the result back.
    Probe,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeStatus {
    /// The probe is in flight.
    Loading,
    /// Overview came back: version and event count.
    Ok { version: String, events: i64 },
    /// Plain-language failure.
    Error(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionForm {
    pub url: String,
    pub token: String,
    pub focus: usize,
    pub save: bool,
    pub status: Option<ProbeStatus>,
    ca_cert: Option<String>,
    lang: Option<Lang>,
}

impl std::fmt::Debug for ConnectionForm {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectionForm")
            .field("url", &self.url)
            .field("token", &crate::profile::masked_token(&self.token))
            .field("focus", &self.focus)
            .field("save", &self.save)
            .field("status", &self.status)
            .field("lang", &self.lang)
            .finish()
    }
}

impl ConnectionForm {
    pub fn new(profile: Option<&ConnectionProfile>) -> Self {
        Self {
            url: profile
                .map(|profile| profile.url.clone())
                .unwrap_or_default(),
            token: profile
                .map(|profile| profile.token.clone())
                .unwrap_or_default(),
            focus: 0,
            save: profile.is_none(),
            status: None,
            ca_cert: profile.and_then(|profile| profile.ca_cert.clone()),
            lang: profile.and_then(|profile| profile.lang),
        }
    }

    pub fn field(&self) -> Field {
        Field::ALL[self.focus.min(Field::ALL.len() - 1)]
    }

    /// Token as rendered: never the real value.
    pub fn token_display(&self) -> String {
        let length = self.token.chars().count().min(12);
        "•".repeat(length)
    }

    pub fn profile(&self) -> ConnectionProfile {
        let mut profile = ConnectionProfile::new(&self.url, &self.token);
        profile.ca_cert = self.ca_cert.clone();
        profile.lang = self.lang;
        profile
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> ConnectionEvent {
        match key.code {
            KeyCode::Esc => return ConnectionEvent::Quit,
            KeyCode::Tab => {
                self.focus = (self.focus + 1) % Field::ALL.len();
                return ConnectionEvent::None;
            }
            KeyCode::BackTab => {
                self.focus = (self.focus + Field::ALL.len() - 1) % Field::ALL.len();
                return ConnectionEvent::None;
            }
            KeyCode::Enter => {
                return match self.field() {
                    Field::Save => {
                        self.save = !self.save;
                        ConnectionEvent::None
                    }
                    Field::Probe => ConnectionEvent::Probe,
                    Field::Url | Field::Token => {
                        self.focus = (self.focus + 1) % Field::ALL.len();
                        ConnectionEvent::None
                    }
                };
            }
            KeyCode::Backspace => {
                match self.field() {
                    Field::Url => {
                        self.url.pop();
                    }
                    Field::Token => {
                        self.token.pop();
                    }
                    Field::Save | Field::Probe => {}
                }
                return ConnectionEvent::None;
            }
            KeyCode::Char(' ') if matches!(self.field(), Field::Save) => {
                self.save = !self.save;
                return ConnectionEvent::None;
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                match self.field() {
                    Field::Url => self.url.push(character),
                    Field::Token => self.token.push(character),
                    Field::Save | Field::Probe => {}
                }
            }
            _ => {}
        }
        ConnectionEvent::None
    }

    /// Records the probe answer. Returns the overview when login succeeded.
    pub fn apply_probe(&mut self, result: Result<Overview, String>) -> Option<Overview> {
        match result {
            Ok(overview) => {
                self.status = Some(ProbeStatus::Ok {
                    version: api::control_plane_version_line(overview.version.as_deref()),
                    events: overview.event_count,
                });
                Some(overview)
            }
            Err(error) => {
                self.status = Some(ProbeStatus::Error(error));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_and_backtab_cycle_through_every_field() {
        let mut form = ConnectionForm::new(None);
        let mut seen = vec![form.field()];
        for _ in 0..Field::ALL.len() {
            form.handle_key(key(KeyCode::Tab));
            seen.push(form.field());
        }
        assert_eq!(
            seen,
            vec![
                Field::Url,
                Field::Token,
                Field::Save,
                Field::Probe,
                Field::Url
            ]
        );
        form.handle_key(key(KeyCode::BackTab));
        assert_eq!(form.field(), Field::Probe);
    }

    #[test]
    fn typing_edits_the_focused_field_and_backspace_removes() {
        let mut form = ConnectionForm::new(None);
        for character in "http://cp:8080".chars() {
            form.handle_key(key(KeyCode::Char(character)));
        }
        assert_eq!(form.url, "http://cp:8080");
        form.handle_key(key(KeyCode::Backspace));
        assert_eq!(form.url, "http://cp:808");
        form.handle_key(key(KeyCode::Tab));
        for character in "abc".chars() {
            form.handle_key(key(KeyCode::Char(character)));
        }
        assert_eq!(form.token, "abc");
        assert_eq!(form.token_display(), "•••");
    }

    #[test]
    fn enter_on_probar_requests_a_probe_and_on_guardar_toggles_it() {
        let mut form = ConnectionForm::new(None);
        form.focus = 3;
        assert_eq!(form.handle_key(key(KeyCode::Enter)), ConnectionEvent::Probe);
        form.focus = 2;
        let before = form.save;
        assert_eq!(form.handle_key(key(KeyCode::Enter)), ConnectionEvent::None);
        assert_eq!(form.save, !before);
        form.handle_key(key(KeyCode::Enter));
        assert_eq!(form.save, before);
    }

    #[test]
    fn escape_quits() {
        let mut form = ConnectionForm::new(None);
        assert_eq!(form.handle_key(key(KeyCode::Esc)), ConnectionEvent::Quit);
    }

    #[test]
    fn probe_success_reports_the_control_plane_version_and_failure_stays_plain() {
        let mut form = ConnectionForm::new(None);
        let overview = Overview {
            event_count: 42,
            version: Some("1.2.3".into()),
            ..Overview::default()
        };
        assert!(form.apply_probe(Ok(overview)).is_some());
        assert_eq!(
            form.status,
            Some(ProbeStatus::Ok {
                version: "plano de control v1.2.3".into(),
                events: 42,
            })
        );

        let mut form = ConnectionForm::new(None);
        assert!(form
            .apply_probe(Err("No se pudo conectar con el plano de control".into()))
            .is_none());
        assert_eq!(
            form.status,
            Some(ProbeStatus::Error(
                "No se pudo conectar con el plano de control".into()
            ))
        );
    }
}
