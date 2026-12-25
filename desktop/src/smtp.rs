//! SMTP (email) settings of the control plane: API shapes, request builders,
//! field validation and the pure state behind the Ajustes "Correo (SMTP)" form.
//!
//! No GPUI types live here, so the whole flow (load, edit, validate, save,
//! test send) is unit tested; `app/smtp_view.rs` only renders it and spawns
//! the blocking calls.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{self, TlsConfig};
use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub fn section_title() -> &'static str {
    i18n::t("smtp.section_title")
}
pub fn note() -> &'static str {
    i18n::t("smtp.note")
}
pub fn password_placeholder() -> &'static str {
    i18n::t("smtp.password_placeholder")
}

/// Label of the form field at `index`, resolved at render time.
pub fn field_label(index: usize) -> &'static str {
    match index {
        HOST => i18n::t("smtp.field_server"),
        PORT => i18n::t("smtp.field_port"),
        USER => i18n::t("smtp.field_user"),
        PASSWORD => i18n::t("smtp.field_password"),
        FROM => i18n::t("smtp.field_from"),
        TLS => i18n::t("smtp.field_tls"),
        TO => i18n::t("smtp.field_to"),
        _ => "",
    }
}
pub const SETTINGS_PATH: &str = "/api/settings/smtp";
pub const TEST_PATH: &str = "/api/settings/smtp/test";
pub const DEFAULT_PORT: i64 = 587;
pub const DEFAULT_TLS: &str = "starttls";
pub const TLS_MODES: [&str; 3] = ["starttls", "tls", "none"];

/// Field positions inside [`SmtpForm::form`].
pub const HOST: usize = 0;
pub const PORT: usize = 1;
pub const USER: usize = 2;
pub const PASSWORD: usize = 3;
pub const FROM: usize = 4;
pub const TLS: usize = 5;
pub const TO: usize = 6;

const TIMEOUT: Duration = Duration::from_secs(10);
/// A test send waits on the SMTP server, which takes far longer than a
/// control-plane call; a shorter client timeout would be reported as "control
/// plane unreachable".
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

fn port_invalid() -> &'static str {
    i18n::t("smtp.port_invalid")
}
fn tls_invalid() -> &'static str {
    i18n::t("smtp.tls_invalid")
}
fn host_required() -> &'static str {
    i18n::t("smtp.host_required")
}
fn recipient_required() -> &'static str {
    i18n::t("smtp.recipient_required")
}
fn recipient_invalid() -> &'static str {
    i18n::t("smtp.recipient_invalid")
}
fn unsaved_test() -> &'static str {
    i18n::t("smtp.unsaved_test")
}
fn unconfigured_test() -> &'static str {
    i18n::t("smtp.unconfigured_test")
}

/// `GET /api/settings/smtp` (also the `PUT` response). The password itself is
/// never returned, only whether one is stored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SmtpSettings {
    pub host: String,
    pub port: i64,
    pub user: String,
    pub password_set: bool,
    pub from: String,
    pub tls: String,
}

impl Default for SmtpSettings {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: DEFAULT_PORT,
            user: String::new(),
            password_set: false,
            from: String::new(),
            tls: DEFAULT_TLS.to_string(),
        }
    }
}

impl SmtpSettings {
    /// SMTP is enabled exactly when a host is saved.
    pub fn configured(&self) -> bool {
        !self.host.trim().is_empty()
    }

    pub fn status_label(&self) -> &'static str {
        if self.configured() {
            i18n::t("smtp.status_configured")
        } else {
            i18n::t("smtp.status_unconfigured")
        }
    }

    /// Port shown in the form: a server that never configured SMTP may
    /// report 0.
    fn form_port(&self) -> i64 {
        if self.port > 0 {
            self.port
        } else {
            DEFAULT_PORT
        }
    }

    fn form_tls(&self) -> &str {
        if TLS_MODES.contains(&self.tls.as_str()) {
            &self.tls
        } else {
            DEFAULT_TLS
        }
    }

    /// Recipient prefilled in the test field: the sender, else the user.
    fn default_recipient(&self) -> &str {
        let from = self.from.trim();
        if from.is_empty() {
            self.user.trim()
        } else {
            from
        }
    }
}

/// Raw values of the editable settings fields.
#[derive(Clone)]
pub struct Draft {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub from: String,
    pub tls: String,
}

impl Draft {
    /// What the form shows for `settings`: normalized, trimmed, no password.
    fn from_settings(settings: &SmtpSettings) -> Self {
        Self {
            host: settings.host.trim().to_string(),
            port: settings.form_port().to_string(),
            user: settings.user.trim().to_string(),
            password: String::new(),
            from: settings.from.trim().to_string(),
            tls: settings.form_tls().to_string(),
        }
    }
}

pub fn parse_settings(body: &[u8]) -> Result<SmtpSettings, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "smtp.invalid_response",
            &[("err", &err.to_string())],
        )
    })
}

pub fn parse_port(raw: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|port| (1..=65535).contains(port))
        .ok_or_else(|| port_invalid().to_string())
}

/// Checks a draft before `PUT`. An empty host disables SMTP, so the rest is
/// only checked once a host is given; a typed password without a host means
/// the user is enabling SMTP and forgot the server.
pub fn validate(draft: &Draft) -> Result<(), String> {
    if !TLS_MODES.contains(&draft.tls.as_str()) {
        return Err(tls_invalid().to_string());
    }
    if draft.host.trim().is_empty() {
        return if draft.password.is_empty() {
            Ok(())
        } else {
            Err(host_required().to_string())
        };
    }
    parse_port(&draft.port).map(|_| ())
}

/// Builds the `PUT /api/settings/smtp` body. An empty password is sent as
/// `""`, which keeps the stored one; a disabling save with an unusable port
/// still sends the default so the number is always valid.
pub fn update_body(draft: &Draft) -> Result<Value, String> {
    validate(draft)?;
    Ok(json!({
        "host": draft.host.trim(),
        "port": parse_port(&draft.port).unwrap_or(DEFAULT_PORT),
        "user": draft.user.trim(),
        "password": draft.password,
        "from": draft.from.trim(),
        "tls": draft.tls,
    }))
}

/// Builds the `POST /api/settings/smtp/test` body.
pub fn test_body(to: &str) -> Result<Value, String> {
    let to = to.trim();
    if to.is_empty() {
        return Err(recipient_required().to_string());
    }
    let valid = !to.chars().any(char::is_whitespace)
        && to.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        });
    if !valid {
        return Err(recipient_invalid().to_string());
    }
    Ok(json!({ "to": to }))
}

/// Only an explicit `{"ok":true}` counts as a sent test mail; anything else
/// is an error so a failed send is never reported as delivered.
pub fn parse_test_response(body: &[u8]) -> Result<(), String> {
    let invalid = |detail: String| i18n::t_fmt("smtp.invalid_test_response", &[("detail", &detail)]);
    let value: Value = serde_json::from_slice(body).map_err(|err| invalid(err.to_string()))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    match value
        .get("error")
        .and_then(Value::as_str)
        .filter(|error| !error.is_empty())
    {
        Some(error) => Err(error.to_string()),
        None => Err(invalid(i18n::t("smtp.missing_ok").to_string())),
    }
}

pub fn placeholder(index: usize) -> Option<&'static str> {
    match index {
        HOST => Some(i18n::t("smtp.host_placeholder")),
        PASSWORD => Some(password_placeholder()),
        _ => None,
    }
}

pub fn fetch(base: &str, token: &str, tls: &TlsConfig) -> Result<SmtpSettings, String> {
    parse_settings(&api::send_request(
        base,
        token,
        tls,
        "GET",
        SETTINGS_PATH,
        None,
        TIMEOUT,
    )?)
}

pub fn update(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<SmtpSettings, String> {
    parse_settings(&api::send_request(
        base,
        token,
        tls,
        "PUT",
        SETTINGS_PATH,
        Some(body),
        TIMEOUT,
    )?)
}

pub fn send_test(base: &str, token: &str, tls: &TlsConfig, body: &Value) -> Result<(), String> {
    parse_test_response(&api::send_request(
        base,
        token,
        tls,
        "POST",
        TEST_PATH,
        Some(body),
        TEST_TIMEOUT,
    )?)
}

/// Inline result of the last save / test send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub ok: bool,
}

impl Message {
    pub fn ok(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ok: true,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: false,
        }
    }
}

/// What the view must do after a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Ignored,
    Changed,
    Save,
    Test,
}

pub struct SmtpForm {
    pub form: MiniForm,
    pub focused: bool,
    pub settings: Option<SmtpSettings>,
    pub load_error: Option<String>,
    pub loading: bool,
    pub saving: bool,
    pub testing: bool,
    pub message: Option<Message>,
    generation: u64,
}

impl Default for SmtpForm {
    fn default() -> Self {
        Self {
            form: MiniForm::new(vec![
                MiniField::text(field_label(HOST), ""),
                MiniField::text(field_label(PORT), DEFAULT_PORT.to_string()).digits(5),
                MiniField::text(field_label(USER), ""),
                MiniField::text(field_label(PASSWORD), "").secret(),
                MiniField::text(field_label(FROM), ""),
                MiniField::choice(
                    field_label(TLS),
                    DEFAULT_TLS,
                    TLS_MODES.iter().map(|mode| mode.to_string()).collect(),
                ),
                MiniField::text(field_label(TO), ""),
            ]),
            focused: false,
            settings: None,
            load_error: None,
            loading: false,
            saving: false,
            testing: false,
            message: None,
            generation: 0,
        }
    }
}

impl SmtpForm {
    /// Starts a load and returns its ticket; `None` while a save is in
    /// flight (the save response is the authoritative state). Any older
    /// in-flight load becomes stale.
    pub fn start_load(&mut self) -> Option<u64> {
        if self.saving {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        Some(self.generation)
    }

    pub fn finish_load(&mut self, generation: u64, result: Result<SmtpSettings, String>) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(settings) => self.apply_loaded(settings),
            Err(message) => self.load_error = Some(message),
        }
    }

    /// Adopts `settings` as the saved state. The form follows them unless it
    /// holds unsaved edits, which a background refresh must not clobber.
    pub fn apply_loaded(&mut self, settings: SmtpSettings) {
        let keep_edits = self.is_dirty();
        let replace_recipient = self.recipient_untouched();
        self.settings = Some(settings);
        self.load_error = None;
        if !keep_edits {
            self.load_into_form(replace_recipient);
        }
    }

    /// Whether a saved field differs from the form or a new password is typed.
    /// The test recipient is not a saved setting.
    pub fn is_dirty(&self) -> bool {
        let Some(settings) = &self.settings else {
            return false;
        };
        let saved = Draft::from_settings(settings);
        let now = self.draft();
        now.host.trim() != saved.host
            || now.port.trim() != saved.port
            || now.user.trim() != saved.user
            || now.from.trim() != saved.from
            || now.tls != saved.tls
            || !now.password.is_empty()
    }

    /// The server reports whether a password is stored; it never returns it.
    pub fn password_configured(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|settings| settings.password_set)
    }

    pub fn tls(&self) -> &str {
        self.form.value(TLS)
    }

    fn draft(&self) -> Draft {
        Draft {
            host: self.form.value(HOST).to_string(),
            port: self.form.value(PORT).to_string(),
            user: self.form.value(USER).to_string(),
            password: self.form.value(PASSWORD).to_string(),
            from: self.form.value(FROM).to_string(),
            tls: self.form.value(TLS).to_string(),
        }
    }

    /// True while the test recipient is blank or still the prefilled one, so
    /// a reload may refresh it without discarding an address the user typed.
    fn recipient_untouched(&self) -> bool {
        let to = self.form.value(TO).trim();
        to.is_empty()
            || self
                .settings
                .as_ref()
                .is_some_and(|settings| to == settings.default_recipient())
    }

    fn load_into_form(&mut self, replace_recipient: bool) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let saved = Draft::from_settings(&settings);
        self.form.fields[HOST].set_value(saved.host);
        self.form.fields[PORT].set_value(saved.port);
        self.form.fields[USER].set_value(saved.user);
        self.form.fields[PASSWORD].set_value("");
        self.form.fields[FROM].set_value(saved.from);
        self.form.fields[TLS].value = saved.tls;
        if replace_recipient {
            self.form.fields[TO].set_value(settings.default_recipient());
        }
    }

    /// Validates the form and marks the save as running. `None` when it is
    /// already running or the form is invalid (the error shows inline).
    pub fn begin_save(&mut self) -> Option<Value> {
        if self.saving {
            return None;
        }
        match update_body(&self.draft()) {
            Ok(body) => {
                self.saving = true;
                self.loading = false;
                // An in-flight load would carry the pre-save settings.
                self.generation = self.generation.wrapping_add(1);
                self.message = None;
                Some(body)
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                None
            }
        }
    }

    /// Adopts the server's answer on success (the password field is wiped);
    /// on failure the edits stay so the user can fix them.
    pub fn finish_save(&mut self, result: Result<SmtpSettings, String>) -> bool {
        self.saving = false;
        match result {
            Ok(settings) => {
                let replace_recipient = self.recipient_untouched();
                let text = if settings.configured() {
                    i18n::t("smtp.saved")
                } else {
                    i18n::t("smtp.disabled")
                };
                self.settings = Some(settings);
                self.load_error = None;
                self.load_into_form(replace_recipient);
                self.message = Some(Message::ok(text));
                true
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                false
            }
        }
    }

    /// The test mail uses the server's stored settings, so it needs saved,
    /// configured settings; `None` (with the reason inline) otherwise.
    pub fn begin_test(&mut self) -> Option<Value> {
        if self.testing || self.saving {
            return None;
        }
        let body = if self.is_dirty() {
            Err(unsaved_test().to_string())
        } else if !self.settings.as_ref().is_some_and(SmtpSettings::configured) {
            Err(unconfigured_test().to_string())
        } else {
            test_body(self.form.value(TO))
        };
        match body {
            Ok(body) => {
                self.testing = true;
                self.message = None;
                Some(body)
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                None
            }
        }
    }

    pub fn finish_test(&mut self, result: Result<(), String>) -> bool {
        self.testing = false;
        match result {
            Ok(()) => {
                self.message = Some(Message::ok(i18n::t("smtp.test_sent")));
                true
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                false
            }
        }
    }

    pub fn set_error(&mut self, text: &str) {
        self.message = Some(Message::error(text));
    }

    /// Discards every edit (including the typed password) and leaves the form.
    pub fn revert(&mut self) {
        self.focused = false;
        self.message = None;
        self.load_into_form(true);
    }

    /// Leaving or entering the view: drop edits, focus and the last results.
    pub fn close(&mut self) {
        self.revert();
        self.load_error = None;
    }

    pub fn focus(&mut self, index: usize) {
        self.form.set_active(index);
        self.focused = true;
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    /// Picks a security mode from the dropdown; unknown modes are refused.
    pub fn choose_tls(&mut self, value: &str) -> bool {
        if !TLS_MODES.contains(&value) {
            return false;
        }
        self.form.fields[TLS].value = value.to_string();
        self.message = None;
        self.focus(TLS);
        true
    }

    /// A text field changed (typed, pasted, deleted): the last result is stale.
    pub fn edited(&mut self) {
        self.message = None;
    }

    /// Handles one key press while the form has the keyboard. Enter saves,
    /// except in the test recipient field where it sends the test mail; Esc
    /// discards the edits.
    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> KeyAction {
        if self.saving {
            return KeyAction::Ignored;
        }
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored => KeyAction::Ignored,
            KeyOutcome::Moved => KeyAction::Changed,
            KeyOutcome::Cancel => {
                self.revert();
                KeyAction::Changed
            }
            KeyOutcome::Submit if self.form.active == TO => KeyAction::Test,
            KeyOutcome::Submit => KeyAction::Save,
            KeyOutcome::Edited => {
                self.message = None;
                KeyAction::Changed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;
    use crate::text_edit::Cmd;

    fn saved(host: &str, from: &str, user: &str, password_set: bool) -> SmtpSettings {
        SmtpSettings {
            host: host.to_string(),
            port: 587,
            user: user.to_string(),
            password_set,
            from: from.to_string(),
            tls: "starttls".to_string(),
        }
    }

    fn configured() -> SmtpSettings {
        saved("smtp.example.com", "audit@example.com", "alerts", true)
    }

    fn draft(host: &str, port: &str, user: &str, password: &str, from: &str, tls: &str) -> Draft {
        Draft {
            host: host.to_string(),
            port: port.to_string(),
            user: user.to_string(),
            password: password.to_string(),
            from: from.to_string(),
            tls: tls.to_string(),
        }
    }

    /// A form that loaded `settings` from the server.
    fn loaded(settings: SmtpSettings) -> SmtpForm {
        let mut state = SmtpForm::default();
        let generation = state.start_load().unwrap();
        state.finish_load(generation, Ok(settings));
        state
    }

    /// Backspace goes through the shared text input, like in the app; every
    /// other key through the form.
    fn press(state: &mut SmtpForm, key: &str) -> KeyAction {
        if key == "backspace" {
            edit(state, Cmd::Backspace, None);
            return KeyAction::Changed;
        }
        state.handle_key(key, false, false, false, || None)
    }

    fn type_text(state: &mut SmtpForm, text: &str) {
        let active = state.form.active;
        if state.form.fields[active].editor().insert(text) {
            state.edited();
        }
    }

    fn edit(state: &mut SmtpForm, cmd: Cmd, paste: Option<&str>) {
        let active = state.form.active;
        let out = state.form.fields[active]
            .editor()
            .run(cmd, || paste.map(str::to_string));
        if out.changed {
            state.edited();
        }
    }

    fn focus_and_type(state: &mut SmtpForm, index: usize, text: &str) {
        state.focus(index);
        type_text(state, text);
    }

    // ---- API shapes and request builders ---------------------------------

    #[test]
    fn settings_json_parses_password_set_and_applies_defaults() {
        let full = parse_settings(
            br#"{"host":"smtp.example.com","port":465,"user":"alerts","password_set":true,"from":"audit@example.com","tls":"tls"}"#,
        )
        .unwrap();
        assert_eq!(
            full,
            SmtpSettings {
                host: "smtp.example.com".to_string(),
                port: 465,
                user: "alerts".to_string(),
                password_set: true,
                from: "audit@example.com".to_string(),
                tls: "tls".to_string(),
            }
        );

        let unconfigured = parse_settings(
            br#"{"host":"","port":587,"user":"","password_set":false,"from":"","tls":"starttls"}"#,
        )
        .unwrap();
        assert_eq!(unconfigured, SmtpSettings::default());
        assert!(!unconfigured.password_set);

        let empty = parse_settings(b"{}").unwrap();
        assert_eq!(empty.host, "");
        assert_eq!(empty.port, 587);
        assert_eq!(empty.tls, "starttls");
        assert!(!empty.password_set);
        assert_eq!(empty, SmtpSettings::default());

        let err = parse_settings(b"not json").unwrap_err();
        assert!(
            err.starts_with("Respuesta de configuración SMTP no válida: "),
            "{err}"
        );
    }

    #[test]
    fn status_depends_on_whether_a_host_is_saved() {
        assert!(!SmtpSettings::default().configured());
        assert_eq!(SmtpSettings::default().status_label(), "sin configurar");
        assert!(configured().configured());
        assert_eq!(configured().status_label(), "configurado");
        assert_eq!(saved("   ", "", "", false).status_label(), "sin configurar");
    }

    #[test]
    fn update_body_carries_every_field_and_keeps_an_empty_password_empty() {
        let body = update_body(&draft(
            " smtp.example.com ",
            " 465 ",
            " alerts ",
            "",
            " audit@example.com ",
            "tls",
        ))
        .unwrap();
        assert_eq!(
            body,
            json!({
                "host": "smtp.example.com",
                "port": 465,
                "user": "alerts",
                "password": "",
                "from": "audit@example.com",
                "tls": "tls",
            })
        );
    }

    #[test]
    fn update_body_sends_a_typed_password_verbatim() {
        let body = update_body(&draft(
            "smtp.example.com",
            "587",
            "alerts",
            " p@ss word ",
            "",
            "starttls",
        ))
        .unwrap();
        assert_eq!(body["password"], " p@ss word ");
    }

    #[test]
    fn update_body_accepts_each_tls_mode_and_rejects_others() {
        for mode in ["starttls", "tls", "none"] {
            let body = update_body(&draft("smtp.example.com", "25", "", "", "", mode)).unwrap();
            assert_eq!(body["tls"], mode);
        }
        assert_eq!(
            update_body(&draft("smtp.example.com", "25", "", "", "", "ssl")).unwrap_err(),
            "La seguridad debe ser starttls, tls o none"
        );
    }

    #[test]
    fn port_must_be_between_1_and_65535() {
        for port in ["1", "587", "65535", " 25 "] {
            assert!(
                validate(&draft("smtp.example.com", port, "", "", "", "starttls")).is_ok(),
                "{port}"
            );
        }
        for port in [
            "",
            "0",
            "65536",
            "-1",
            "58 7",
            "abc",
            "99999999999999999999",
        ] {
            assert_eq!(
                validate(&draft("smtp.example.com", port, "", "", "", "starttls")).unwrap_err(),
                "El puerto debe ser un número entre 1 y 65535",
                "{port}"
            );
        }
        assert_eq!(parse_port("2525").unwrap(), 2525);
    }

    #[test]
    fn host_is_required_when_the_draft_enables_smtp() {
        // A typed password with no server means the user is configuring SMTP.
        let message = "El servidor es obligatorio para habilitar el correo (déjalo vacío solo para deshabilitar SMTP)";
        assert_eq!(
            validate(&draft("", "587", "u", "secret", "f@x.com", "starttls")).unwrap_err(),
            message
        );
        assert_eq!(
            validate(&draft("   ", "587", "", "secret", "", "starttls")).unwrap_err(),
            message
        );
        // Without a new password an empty host is a deliberate disable, even
        // when the other fields still hold the old values or are blank.
        assert!(validate(&draft("", "587", "u", "", "f@x.com", "starttls")).is_ok());
        assert!(validate(&draft("", "", "", "", "", "starttls")).is_ok());
    }

    #[test]
    fn empty_host_disables_smtp_and_still_sends_a_valid_port() {
        assert_eq!(
            update_body(&draft("", "", "", "", "", "starttls")).unwrap(),
            json!({"host":"","port":587,"user":"","password":"","from":"","tls":"starttls"})
        );
        assert_eq!(
            update_body(&draft("", "99999", "u", "", "f@x.com", "none")).unwrap()["port"],
            587
        );
        assert_eq!(
            update_body(&draft("", "2525", "u", "", "f@x.com", "none")).unwrap()["port"],
            2525
        );
    }

    #[test]
    fn test_body_requires_a_valid_recipient() {
        assert_eq!(test_body(" ops@x.com ").unwrap(), json!({"to":"ops@x.com"}));
        assert_eq!(
            test_body("ops@localhost").unwrap(),
            json!({"to":"ops@localhost"})
        );
        assert_eq!(
            test_body("  ").unwrap_err(),
            "Indica el correo al que enviar la prueba"
        );
        for bad in [
            "ops",
            "@x.com",
            "ops@",
            "a@b@c",
            "ops @x.com",
            "a@x.com, b@y.com",
        ] {
            assert_eq!(
                test_body(bad).unwrap_err(),
                "El destinatario debe ser un correo válido (usuario@dominio)",
                "{bad}"
            );
        }
    }

    #[test]
    fn test_response_must_confirm_ok_and_surfaces_errors() {
        assert!(parse_test_response(br#"{"ok":true}"#).is_ok());
        assert_eq!(
            parse_test_response(br#"{"ok":false,"error":"535 auth failed"}"#).unwrap_err(),
            "535 auth failed"
        );
        assert_eq!(
            parse_test_response(br#"{"error":"boom"}"#).unwrap_err(),
            "boom"
        );
        for body in [&br#"{}"#[..], b"", b"nope", br#"{"ok":"yes"}"#] {
            let err = parse_test_response(body).unwrap_err();
            assert!(
                err.starts_with("Respuesta de prueba SMTP no válida"),
                "{err}"
            );
        }
    }

    #[test]
    fn password_and_host_fields_have_placeholders() {
        assert_eq!(
            placeholder(PASSWORD),
            Some("dejar vacío para mantener la actual")
        );
        assert_eq!(
            password_placeholder(),
            "dejar vacío para mantener la actual"
        );
        assert!(placeholder(HOST).is_some());
        assert_eq!(placeholder(PORT), None);
        assert_eq!(section_title(), "Correo (SMTP)");
        assert_eq!(
            note(),
            "Las reglas con canal Email requieren SMTP configurado. La contraseña se guarda cifrada y no se muestra."
        );
    }

    // ---- loading ----------------------------------------------------------

    #[test]
    fn a_fresh_form_has_defaults_and_nothing_loaded() {
        let state = SmtpForm::default();
        let labels: Vec<&str> = state
            .form
            .fields
            .iter()
            .map(|field| field.label.as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Servidor",
                "Puerto",
                "Usuario",
                "Contraseña",
                "Remitente",
                "Seguridad (TLS)",
                "Para"
            ]
        );
        assert_eq!(state.form.value(PORT), "587");
        assert_eq!(state.form.value(TLS), "starttls");
        assert_eq!(state.form.fields[TLS].choices, ["starttls", "tls", "none"]);
        assert!(state.settings.is_none());
        assert!(!state.focused && !state.loading && !state.saving && !state.testing);
        assert!(!state.is_dirty());
        assert!(!state.password_configured());
    }

    #[test]
    fn loading_fills_the_form_but_never_the_password() {
        let mut state = SmtpForm::default();
        let generation = state.start_load().unwrap();
        assert!(state.loading);
        state.finish_load(
            generation,
            Ok(SmtpSettings {
                host: "smtp.example.com".to_string(),
                port: 465,
                user: "alerts".to_string(),
                password_set: true,
                from: "audit@example.com".to_string(),
                tls: "tls".to_string(),
            }),
        );
        assert!(!state.loading);
        assert_eq!(state.form.value(HOST), "smtp.example.com");
        assert_eq!(state.form.value(PORT), "465");
        assert_eq!(state.form.value(USER), "alerts");
        assert_eq!(state.form.value(PASSWORD), "");
        assert_eq!(state.form.value(FROM), "audit@example.com");
        assert_eq!(state.form.value(TLS), "tls");
        assert_eq!(state.tls(), "tls");
        assert!(state.password_configured());
        assert_eq!(state.form.value(TO), "audit@example.com");
        assert!(!state.is_dirty());
        assert!(state.load_error.is_none());
    }

    #[test]
    fn test_recipient_is_prefilled_with_from_then_user() {
        let state = loaded(saved(
            "smtp.example.com",
            "audit@example.com",
            "alerts",
            false,
        ));
        assert_eq!(state.form.value(TO), "audit@example.com");
        let state = loaded(saved("smtp.example.com", "", "alerts@example.com", false));
        assert_eq!(state.form.value(TO), "alerts@example.com");
        let state = loaded(SmtpSettings::default());
        assert_eq!(state.form.value(TO), "");
        assert!(!state.password_configured());
    }

    #[test]
    fn unconfigured_server_values_fall_back_to_form_defaults() {
        let state = loaded(SmtpSettings {
            port: 0,
            tls: String::new(),
            ..SmtpSettings::default()
        });
        assert_eq!(state.form.value(PORT), "587");
        assert_eq!(state.form.value(TLS), "starttls");
        assert!(!state.is_dirty());
    }

    #[test]
    fn reload_keeps_unsaved_edits_but_refreshes_the_saved_status() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, HOST, "2");
        assert_eq!(state.form.value(HOST), "smtp.example.com2");
        assert!(state.is_dirty());

        let generation = state.start_load().unwrap();
        state.finish_load(
            generation,
            Ok(saved(
                "mail.example.com",
                "audit@example.com",
                "alerts",
                true,
            )),
        );
        assert_eq!(state.form.value(HOST), "smtp.example.com2");
        assert_eq!(state.settings.as_ref().unwrap().host, "mail.example.com");
        assert!(state.is_dirty());

        state.revert();
        assert_eq!(state.form.value(HOST), "mail.example.com");
        assert!(!state.is_dirty());
    }

    #[test]
    fn a_clean_form_follows_the_server_on_reload() {
        let mut state = loaded(configured());
        state.focus(HOST);
        let generation = state.start_load().unwrap();
        state.finish_load(
            generation,
            Ok(saved(
                "mail.example.com",
                "other@example.com",
                "alerts",
                false,
            )),
        );
        assert_eq!(state.form.value(HOST), "mail.example.com");
        assert_eq!(state.form.value(TO), "other@example.com");
        assert!(!state.password_configured());
        assert!(!state.is_dirty());
    }

    #[test]
    fn dirty_means_a_saved_field_or_a_new_password_changed() {
        let mut state = loaded(configured());
        assert!(!state.is_dirty());
        // The test recipient is not part of the saved settings.
        focus_and_type(&mut state, TO, "x");
        assert!(!state.is_dirty());
        // Whitespace-only differences are not edits.
        focus_and_type(&mut state, HOST, " ");
        assert!(!state.is_dirty());
        focus_and_type(&mut state, PASSWORD, "s");
        assert!(state.is_dirty());
        press(&mut state, "backspace");
        assert!(!state.is_dirty());
        assert!(state.choose_tls("none"));
        assert!(state.is_dirty());
    }

    #[test]
    fn a_custom_test_recipient_survives_reloads() {
        let mut state = loaded(configured());
        state.focus(TO);
        for _ in 0..30 {
            press(&mut state, "backspace");
        }
        type_text(&mut state, "ops@x.com");
        let generation = state.start_load().unwrap();
        state.finish_load(generation, Ok(configured()));
        assert_eq!(state.form.value(TO), "ops@x.com");
    }

    #[test]
    fn stale_or_competing_loads_are_ignored() {
        let mut state = SmtpForm::default();
        let first = state.start_load().unwrap();
        let second = state.start_load().unwrap();
        state.finish_load(first, Ok(configured()));
        assert!(state.settings.is_none());
        assert!(state.loading);

        state.finish_load(second, Err("sin conexión".to_string()));
        assert!(!state.loading);
        assert_eq!(state.load_error.as_deref(), Some("sin conexión"));
        assert!(state.settings.is_none());
    }

    #[test]
    fn a_failed_reload_keeps_the_last_good_settings_and_a_good_one_clears_the_error() {
        let mut state = loaded(configured());
        let generation = state.start_load().unwrap();
        state.finish_load(generation, Err("HTTP 503".to_string()));
        assert_eq!(state.load_error.as_deref(), Some("HTTP 503"));
        assert_eq!(state.settings, Some(configured()));
        assert_eq!(state.form.value(HOST), "smtp.example.com");

        let generation = state.start_load().unwrap();
        state.finish_load(generation, Ok(configured()));
        assert!(state.load_error.is_none());
    }

    #[test]
    fn loads_do_not_start_while_saving() {
        let mut state = loaded(configured());
        assert!(state.begin_save().is_some());
        assert!(state.saving);
        assert_eq!(state.start_load(), None);
    }

    #[test]
    fn closing_the_view_drops_edits_focus_and_results() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, HOST, "x");
        focus_and_type(&mut state, PASSWORD, "secret");
        state.set_error("algo falló");
        state.load_error = Some("error previo".to_string());
        state.close();
        assert!(!state.focused);
        assert!(state.message.is_none());
        assert!(state.load_error.is_none());
        assert_eq!(state.form.value(HOST), "smtp.example.com");
        assert_eq!(state.form.value(PASSWORD), "");
        assert!(!state.is_dirty());
    }

    // ---- saving -----------------------------------------------------------

    #[test]
    fn saving_validates_first_and_reports_the_error_inline() {
        let mut state = loaded(configured());
        state.focus(PORT);
        for _ in 0..3 {
            press(&mut state, "backspace");
        }
        type_text(&mut state, "0");
        assert!(state.begin_save().is_none());
        assert!(!state.saving);
        assert_eq!(
            state.message,
            Some(Message {
                text: "El puerto debe ser un número entre 1 y 65535".to_string(),
                ok: false
            })
        );
        // Fixing the field clears the stale error.
        type_text(&mut state, "5");
        assert!(state.message.is_none());
    }

    #[test]
    fn a_successful_save_adopts_the_response_and_wipes_the_password() {
        let mut state = loaded(saved(
            "smtp.example.com",
            "audit@example.com",
            "alerts",
            false,
        ));
        focus_and_type(&mut state, PASSWORD, "s3cret");
        focus_and_type(&mut state, HOST, "2");
        let body = state.begin_save().unwrap();
        assert!(state.saving);
        assert_eq!(
            body,
            json!({
                "host": "smtp.example.com2",
                "port": 587,
                "user": "alerts",
                "password": "s3cret",
                "from": "audit@example.com",
                "tls": "starttls",
            })
        );
        // A second submit while the request is in flight is ignored.
        assert!(state.begin_save().is_none());

        let ok = state.finish_save(Ok(SmtpSettings {
            host: "smtp.example.com2".to_string(),
            password_set: true,
            ..saved("", "audit@example.com", "alerts", true)
        }));
        assert!(ok);
        assert!(!state.saving);
        assert_eq!(state.form.value(PASSWORD), "");
        assert!(state.password_configured());
        assert_eq!(state.form.value(HOST), "smtp.example.com2");
        assert!(!state.is_dirty());
        assert_eq!(
            state.message,
            Some(Message {
                text: "Configuración SMTP guardada".to_string(),
                ok: true
            })
        );
    }

    #[test]
    fn a_rejected_save_keeps_the_edits_and_shows_the_server_error() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, FROM, "x");
        focus_and_type(&mut state, PASSWORD, "s3cret");
        assert!(state.begin_save().is_some());
        let error = "El plano de control devolvió HTTP 400 para /api/settings/smtp: from is not a valid address";
        assert!(!state.finish_save(Err(error.to_string())));
        assert!(!state.saving);
        assert_eq!(
            state.message,
            Some(Message {
                text: error.to_string(),
                ok: false
            })
        );
        assert_eq!(state.form.value(FROM), "audit@example.comx");
        assert_eq!(state.form.value(PASSWORD), "s3cret");
        assert!(state.is_dirty());
        assert_eq!(state.settings, Some(configured()));
    }

    #[test]
    fn clearing_the_host_and_saving_disables_smtp() {
        let mut state = loaded(configured());
        state.focus(HOST);
        for _ in 0..40 {
            press(&mut state, "backspace");
        }
        assert_eq!(state.form.value(HOST), "");
        let body = state.begin_save().unwrap();
        assert_eq!(body["host"], "");
        assert_eq!(body["password"], "");
        assert!(state.finish_save(Ok(saved("", "audit@example.com", "alerts", true))));
        assert_eq!(
            state.settings.as_ref().unwrap().status_label(),
            "sin configurar"
        );
        assert_eq!(
            state.message,
            Some(Message {
                text: "SMTP deshabilitado".to_string(),
                ok: true
            })
        );
        assert_eq!(state.form.value(HOST), "");
    }

    // ---- test send --------------------------------------------------------

    #[test]
    fn test_send_uses_the_prefilled_recipient_and_reports_the_outcome() {
        let mut state = loaded(configured());
        let body = state.begin_test().unwrap();
        assert_eq!(body, json!({"to":"audit@example.com"}));
        assert!(state.testing);
        assert!(state.message.is_none());
        // No second test while one is running.
        assert!(state.begin_test().is_none());

        assert!(state.finish_test(Ok(())));
        assert!(!state.testing);
        assert_eq!(
            state.message,
            Some(Message {
                text: "Correo de prueba enviado".to_string(),
                ok: true
            })
        );

        assert!(state.begin_test().is_some());
        assert!(!state.finish_test(Err("535 authentication failed".to_string())));
        assert!(!state.testing);
        assert_eq!(
            state.message,
            Some(Message {
                text: "535 authentication failed".to_string(),
                ok: false
            })
        );
    }

    #[test]
    fn test_send_needs_saved_settings_a_server_and_a_valid_recipient() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, HOST, "x");
        assert!(state.begin_test().is_none());
        assert!(!state.testing);
        assert_eq!(
            state.message.as_ref().map(|m| (m.text.as_str(), m.ok)),
            Some(("Guarda los cambios antes de probar el envío", false))
        );

        let mut state = loaded(SmtpSettings::default());
        assert!(state.begin_test().is_none());
        assert_eq!(
            state.message.as_ref().map(|m| (m.text.as_str(), m.ok)),
            Some((
                "Configura y guarda un servidor SMTP antes de probar el envío",
                false
            ))
        );

        let mut state = loaded(configured());
        state.focus(TO);
        for _ in 0..30 {
            press(&mut state, "backspace");
        }
        type_text(&mut state, "not-an-address");
        assert!(state.begin_test().is_none());
        assert_eq!(
            state.message.as_ref().map(|m| m.text.as_str()),
            Some("El destinatario debe ser un correo válido (usuario@dominio)")
        );
    }

    #[test]
    fn test_send_is_blocked_while_saving() {
        let mut state = loaded(configured());
        assert!(state.begin_save().is_some());
        assert!(state.begin_test().is_none());
        assert!(!state.testing);
    }

    // ---- keyboard ---------------------------------------------------------

    #[test]
    fn typing_edits_the_active_text_field_and_tab_moves_between_fields() {
        let mut state = loaded(SmtpSettings::default());
        state.focus(HOST);
        assert!(state.focused);
        type_text(&mut state, "smtp.x.com");
        assert_eq!(state.form.value(HOST), "smtp.x.com");
        assert_eq!(press(&mut state, "tab"), KeyAction::Changed);
        assert_eq!(state.form.active, PORT);
        assert_eq!(
            state.handle_key("tab", true, false, false, || None),
            KeyAction::Changed
        );
        assert_eq!(state.form.active, HOST);
        assert_eq!(press(&mut state, "backspace"), KeyAction::Changed);
        assert_eq!(state.form.value(HOST), "smtp.x.co");
        // Tab walks every field, including the test recipient, then wraps.
        for expected in [PORT, USER, PASSWORD, FROM, TLS, TO, HOST] {
            press(&mut state, "tab");
            assert_eq!(state.form.active, expected);
        }
    }

    #[test]
    fn altgr_characters_are_typed_instead_of_treated_as_shortcuts() {
        let mut state = loaded(configured());
        state.focus(FROM);
        // Spanish layout: "@" is AltGr+2, which Windows reports as Ctrl+Alt.
        assert_eq!(
            state.handle_key("2", false, true, true, || None),
            KeyAction::Ignored,
            "a real Ctrl+Alt shortcut must not type"
        );
        let (primary, alt) = crate::inputs::typing_modifiers("2", Some("@"), true, false, true);
        assert_eq!(
            state.handle_key("2", false, primary, alt, || None),
            KeyAction::Ignored
        );
        type_text(&mut state, "@");
        assert_eq!(state.form.value(FROM), "audit@example.com@");
    }

    #[test]
    fn the_port_field_only_accepts_up_to_five_digits() {
        let mut state = loaded(configured());
        state.focus(PORT);
        for _ in 0..3 {
            press(&mut state, "backspace");
        }
        type_text(&mut state, "a2b5c2d5e");
        assert_eq!(state.form.value(PORT), "2525");
        type_text(&mut state, "123456");
        assert_eq!(state.form.value(PORT), "25251");
        edit(&mut state, Cmd::Paste, Some("x9 9y"));
        assert_eq!(state.form.value(PORT), "25251");
        for _ in 0..5 {
            press(&mut state, "backspace");
        }
        edit(&mut state, Cmd::Paste, Some("4 6 5"));
        assert_eq!(state.form.value(PORT), "465");
    }

    #[test]
    fn the_security_field_cycles_through_the_three_modes() {
        let mut state = loaded(configured());
        state.focus(TLS);
        assert_eq!(state.tls(), "starttls");
        assert_eq!(press(&mut state, "right"), KeyAction::Changed);
        assert_eq!(state.tls(), "tls");
        press(&mut state, "right");
        assert_eq!(state.tls(), "none");
        press(&mut state, "right");
        assert_eq!(state.tls(), "starttls");
        press(&mut state, "left");
        assert_eq!(state.tls(), "none");
        assert_eq!(press(&mut state, "space"), KeyAction::Changed);
        assert_eq!(state.tls(), "starttls");
        // Free text never lands in the choice.
        assert_eq!(
            state.handle_key("x", false, false, false, || None),
            KeyAction::Ignored
        );
        assert_eq!(state.tls(), "starttls");
    }

    #[test]
    fn choosing_a_mode_from_the_dropdown_accepts_only_known_modes() {
        let mut state = loaded(configured());
        for mode in ["none", "tls", "starttls"] {
            assert!(state.choose_tls(mode));
            assert_eq!(state.tls(), mode);
            assert!(state.focused);
            assert_eq!(state.form.active, TLS);
        }
        assert!(!state.choose_tls("ssl"));
        assert_eq!(state.tls(), "starttls");
    }

    #[test]
    fn enter_saves_from_settings_fields_and_sends_a_test_from_the_recipient_field() {
        let mut state = loaded(configured());
        for index in [HOST, PORT, USER, PASSWORD, FROM, TLS] {
            state.focus(index);
            assert_eq!(press(&mut state, "enter"), KeyAction::Save, "{index}");
        }
        state.focus(TO);
        assert_eq!(press(&mut state, "enter"), KeyAction::Test);
    }

    #[test]
    fn escape_discards_edits_and_leaves_the_form() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, HOST, "zzz");
        focus_and_type(&mut state, PASSWORD, "secret");
        focus_and_type(&mut state, TO, "other@x.com");
        assert_eq!(press(&mut state, "escape"), KeyAction::Changed);
        assert!(!state.focused);
        assert_eq!(state.form.value(HOST), "smtp.example.com");
        assert_eq!(state.form.value(PASSWORD), "");
        assert_eq!(state.form.value(TO), "audit@example.com");
        assert!(!state.is_dirty());
    }

    #[test]
    fn editing_clears_the_previous_result_but_moving_does_not() {
        let mut state = loaded(configured());
        state.set_error("falló");
        state.focus(HOST);
        press(&mut state, "tab");
        assert!(state.message.is_some());
        type_text(&mut state, "5");
        assert!(state.message.is_none());
    }

    #[test]
    fn keys_are_ignored_while_a_save_is_in_flight() {
        let mut state = loaded(configured());
        state.focus(HOST);
        assert!(state.begin_save().is_some());
        assert_eq!(
            state.handle_key("x", false, false, false, || None),
            KeyAction::Ignored
        );
        assert_eq!(press(&mut state, "enter"), KeyAction::Ignored);
        assert_eq!(state.form.value(HOST), "smtp.example.com");
    }

    #[test]
    fn blur_only_drops_focus() {
        let mut state = loaded(configured());
        focus_and_type(&mut state, HOST, "x");
        state.blur();
        assert!(!state.focused);
        assert_eq!(state.form.value(HOST), "smtp.example.comx");
    }

    // ---- wire contract ----------------------------------------------------

    /// Serves one canned HTTP response on loopback and returns the raw
    /// request it received.
    fn serve_once(
        status: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let read = stream.read(&mut buf).unwrap_or(0);
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if request_complete(&request) {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (base, handle)
    }

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn request_body(request: &str) -> Value {
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(body).unwrap()
    }

    #[test]
    fn fetch_reads_settings_from_the_contract_route() {
        let (base, server) = serve_once(
            "200 OK",
            r#"{"host":"smtp.example.com","port":465,"user":"alerts","password_set":true,"from":"audit@example.com","tls":"tls"}"#,
        );
        let settings = fetch(&base, "tok", &TlsConfig::default()).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /api/settings/smtp HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer tok\r\n"));
        assert_eq!(settings.host, "smtp.example.com");
        assert_eq!(settings.port, 465);
        assert!(settings.password_set);
        assert_eq!(settings.tls, "tls");
    }

    #[test]
    fn update_puts_the_body_and_returns_the_saved_settings() {
        let (base, server) = serve_once(
            "200 OK",
            r#"{"host":"smtp.example.com","port":587,"user":"alerts","password_set":true,"from":"","tls":"starttls"}"#,
        );
        let body = update_body(&draft(
            "smtp.example.com",
            "587",
            "alerts",
            "s3cret",
            "",
            "starttls",
        ))
        .unwrap();
        let settings = update(&base, "tok", &TlsConfig::default(), &body).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("PUT /api/settings/smtp HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer tok\r\n"));
        assert_eq!(request_body(&request), body);
        assert!(settings.password_set);
        assert_eq!(settings.host, "smtp.example.com");
    }

    #[test]
    fn update_surfaces_the_server_400_error() {
        let (base, server) = serve_once(
            "400 Bad Request",
            r#"{"error":"port must be between 1 and 65535"}"#,
        );
        let body = update_body(&draft("smtp.example.com", "587", "", "", "", "starttls")).unwrap();
        let err = update(&base, "tok", &TlsConfig::default(), &body).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("HTTP 400"), "{err}");
        assert!(err.contains("port must be between 1 and 65535"), "{err}");
    }

    #[test]
    fn send_test_posts_the_recipient_and_requires_ok_true() {
        let (base, server) = serve_once("200 OK", r#"{"ok":true}"#);
        let body = test_body("ops@x.com").unwrap();
        send_test(&base, "tok", &TlsConfig::default(), &body).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /api/settings/smtp/test HTTP/1.1\r\n"),
            "{request}"
        );
        assert_eq!(request_body(&request), json!({"to":"ops@x.com"}));

        let (base, server) = serve_once(
            "502 Bad Gateway",
            r#"{"error":"dial tcp: connection refused"}"#,
        );
        let err = send_test(&base, "tok", &TlsConfig::default(), &body).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("connection refused"), "{err}");

        let (base, server) = serve_once("200 OK", r#"{"ok":false,"error":"relay denied"}"#);
        let err = send_test(&base, "tok", &TlsConfig::default(), &body).unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "relay denied");
    }

    #[test]
    fn contract_constants_match_the_api() {
        assert_eq!(SETTINGS_PATH, "/api/settings/smtp");
        assert_eq!(TEST_PATH, "/api/settings/smtp/test");
        assert_eq!(TLS_MODES, ["starttls", "tls", "none"]);
        assert_eq!(DEFAULT_PORT, 587);
        assert_eq!(DEFAULT_TLS, "starttls");
    }
}
