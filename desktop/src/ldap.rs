//! Directory (AD/LDAP) settings of the control plane: API shapes, request
//! builders, validation and the pure state behind the Ajustes "Directorio
//! (LDAP)" form. Mirrors `smtp.rs`.
//!
//! No GPUI types live here; `app/ldap_view.rs` only renders it and spawns the
//! blocking calls.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{self, TlsConfig};
use crate::auth::{self, Role};
use crate::backup::wipe;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};
use crate::smtp::Message;

pub const SECTION_TITLE: &str = "Directorio (LDAP)";
pub const NOTE: &str = "Inicio de sesión de usuarios con Active Directory / LDAP. La contraseña de enlace se guarda cifrada y no se muestra. Enter guarda (en «CA» inserta una línea; Ctrl+Enter guarda).";
pub const SKIP_VERIFY_WARNING: &str = "¡Peligro! Omitir la verificación del certificado permite que cualquiera en la red suplante al servidor de directorio y capture las contraseñas.";
pub const PASSWORD_PLACEHOLDER: &str = "dejar vacío para mantener la actual";
pub const SETTINGS_PATH: &str = "/api/settings/ldap";
pub const TEST_PATH: &str = "/api/settings/ldap/test";
pub const DEFAULT_FILTER: &str = "(&(objectClass=user)(sAMAccountName={username}))";
pub const DEFAULT_SESSION_HOURS: i64 = 8;
/// The server rejects longer sessions (30 days).
pub const MAX_SESSION_HOURS: i64 = 720;
pub const YES: &str = "sí";
pub const NO: &str = "no";

/// Field positions inside [`LdapForm::form`].
pub const ENABLED: usize = 0;
pub const URL: usize = 1;
pub const START_TLS: usize = 2;
pub const SKIP_VERIFY: usize = 3;
pub const CA_PEM: usize = 4;
pub const BIND_DN: usize = 5;
pub const BIND_PASSWORD: usize = 6;
pub const BASE_DN: usize = 7;
pub const USER_FILTER: usize = 8;
pub const ADMIN_GROUP: usize = 9;
pub const VIEWER_GROUP: usize = 10;
pub const SESSION_HOURS: usize = 11;
pub const TEST_USER: usize = 12;
pub const TEST_PASSWORD: usize = 13;

const TIMEOUT: Duration = Duration::from_secs(10);
/// A test login walks the directory (bind, search, group chain).
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

const URL_REQUIRED: &str = "La URL del servidor es obligatoria para habilitar el directorio";
pub(crate) const PLAIN_LDAP: &str =
    "ldap:// sin StartTLS se rechaza (las contraseñas viajarían en claro): usa ldaps:// o activa StartTLS";
pub(crate) const HOURS_INVALID: &str =
    "Las horas de sesión deben ser un número entero entre 1 y 720";
const UNSAVED_TEST: &str = "Guarda los cambios antes de probar el inicio de sesión";
const UNCONFIGURED_TEST: &str = "Configura y guarda la URL del servidor antes de probar";

/// `GET /api/settings/ldap` (also the `PUT` response). The bind password is
/// never returned, only whether one is stored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct LdapSettings {
    pub enabled: bool,
    pub url: String,
    pub start_tls: bool,
    pub insecure_skip_verify: bool,
    pub ca_pem: String,
    pub bind_dn: String,
    pub bind_password_set: bool,
    pub base_dn: String,
    pub user_filter: String,
    pub admin_group_dn: String,
    pub viewer_group_dn: String,
    pub session_hours: i64,
}

impl Default for LdapSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            url: String::new(),
            start_tls: false,
            insecure_skip_verify: false,
            ca_pem: String::new(),
            bind_dn: String::new(),
            bind_password_set: false,
            base_dn: String::new(),
            user_filter: DEFAULT_FILTER.to_string(),
            admin_group_dn: String::new(),
            viewer_group_dn: String::new(),
            session_hours: DEFAULT_SESSION_HOURS,
        }
    }
}

impl LdapSettings {
    /// A URL is saved, so a test login has something to talk to.
    pub fn configured(&self) -> bool {
        !self.url.trim().is_empty()
    }

    pub fn status_label(&self) -> &'static str {
        match (self.enabled, self.configured()) {
            (true, _) => "habilitado",
            (false, true) => "configurado, deshabilitado",
            (false, false) => "sin configurar",
        }
    }

    fn form_hours(&self) -> i64 {
        if self.session_hours > 0 {
            self.session_hours
        } else {
            DEFAULT_SESSION_HOURS
        }
    }

    fn form_filter(&self) -> &str {
        if self.user_filter.trim().is_empty() {
            DEFAULT_FILTER
        } else {
            self.user_filter.trim()
        }
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        YES
    } else {
        NO
    }
}

/// CA text as stored: `\r\n` normalized, no trailing blank space.
fn normalize_pem(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Raw values of the editable settings fields.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    pub enabled: bool,
    pub url: String,
    pub start_tls: bool,
    pub skip_verify: bool,
    pub ca_pem: String,
    pub bind_dn: String,
    pub bind_password: String,
    pub base_dn: String,
    pub user_filter: String,
    pub admin_group: String,
    pub viewer_group: String,
    pub session_hours: String,
}

impl Draft {
    /// What the form shows for `settings`: no bind password.
    fn from_settings(settings: &LdapSettings) -> Self {
        Self {
            enabled: settings.enabled,
            url: settings.url.trim().to_string(),
            start_tls: settings.start_tls,
            skip_verify: settings.insecure_skip_verify,
            ca_pem: normalize_pem(&settings.ca_pem),
            bind_dn: settings.bind_dn.trim().to_string(),
            bind_password: String::new(),
            base_dn: settings.base_dn.trim().to_string(),
            user_filter: settings.form_filter().to_string(),
            admin_group: settings.admin_group_dn.trim().to_string(),
            viewer_group: settings.viewer_group_dn.trim().to_string(),
            session_hours: settings.form_hours().to_string(),
        }
    }

    fn trimmed(&self) -> Self {
        let mut copy = self.clone();
        copy.url = copy.url.trim().to_string();
        copy.ca_pem = normalize_pem(&copy.ca_pem).trim().to_string();
        copy.bind_dn = copy.bind_dn.trim().to_string();
        copy.base_dn = copy.base_dn.trim().to_string();
        copy.user_filter = copy.user_filter.trim().to_string();
        copy.admin_group = copy.admin_group.trim().to_string();
        copy.viewer_group = copy.viewer_group.trim().to_string();
        copy.session_hours = copy.session_hours.trim().to_string();
        copy
    }
}

pub fn parse_settings(body: &[u8]) -> Result<LdapSettings, String> {
    serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de configuración del directorio no válida: {err}"))
}

pub fn parse_hours(raw: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|hours| (1..=MAX_SESSION_HOURS).contains(hours))
        .ok_or_else(|| HOURS_INVALID.to_string())
}

/// Checks a draft before `PUT`: plain `ldap://` needs StartTLS (the server
/// rejects it too), an enabled directory needs a URL and the hours a number.
pub fn validate(draft: &Draft) -> Result<(), String> {
    let draft = draft.trimmed();
    if draft.enabled && draft.url.is_empty() {
        return Err(URL_REQUIRED.to_string());
    }
    if draft.url.to_ascii_lowercase().starts_with("ldap://") && !draft.start_tls {
        return Err(PLAIN_LDAP.to_string());
    }
    parse_hours(&draft.session_hours).map(|_| ())
}

/// Builds the `PUT /api/settings/ldap` body. An empty bind password is sent
/// as `""`, which keeps the stored one.
pub fn update_body(draft: &Draft) -> Result<Value, String> {
    validate(draft)?;
    let trimmed = draft.trimmed();
    Ok(json!({
        "enabled": trimmed.enabled,
        "url": trimmed.url,
        "start_tls": trimmed.start_tls,
        "insecure_skip_verify": trimmed.skip_verify,
        "ca_pem": trimmed.ca_pem,
        "bind_dn": trimmed.bind_dn,
        "bind_password": draft.bind_password,
        "base_dn": trimmed.base_dn,
        "user_filter": trimmed.user_filter,
        "admin_group_dn": trimmed.admin_group,
        "viewer_group_dn": trimmed.viewer_group,
        "session_hours": parse_hours(&trimmed.session_hours)?,
    }))
}

/// Builds the `POST /api/settings/ldap/test` body.
pub fn test_body(username: &str, password: &str) -> Result<Value, String> {
    auth::login_body(username, password)
}

/// The account a successful test resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestUser {
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

impl TestUser {
    /// "Luis (jdoe) · rol Administrador".
    pub fn text(&self) -> String {
        let name = if self.display_name.trim().is_empty() {
            self.username.clone()
        } else {
            format!("{} ({})", self.display_name, self.username)
        };
        format!("{name} · rol {}", self.role.label())
    }
}

/// Only an explicit `{"ok":true,"user":{…}}` counts as a working login;
/// anything else is an error (the API's `error`, mapped to Spanish when known).
pub fn parse_test_response(body: &[u8]) -> Result<TestUser, String> {
    let invalid =
        |detail: String| format!("Respuesta de prueba del directorio no válida: {detail}");
    let value: Value = serde_json::from_slice(body).map_err(|err| invalid(err.to_string()))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        let user = value
            .get("user")
            .ok_or_else(|| invalid("falta \"user\"".to_string()))?;
        let text = |key: &str| {
            user.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        return Ok(TestUser {
            username: text("username"),
            display_name: text("display_name"),
            role: Role::parse(&text("role")),
        });
    }
    match value
        .get("error")
        .and_then(Value::as_str)
        .filter(|error| !error.is_empty())
    {
        Some(error) => Err(auth::map_error(error)),
        None => Err(invalid("falta \"ok\": true".to_string())),
    }
}

pub fn placeholder(index: usize) -> Option<&'static str> {
    match index {
        URL => Some("ldaps://dc.example.com:636"),
        CA_PEM => Some("opcional · certificado(s) CA en formato PEM"),
        BIND_PASSWORD => Some(PASSWORD_PLACEHOLDER),
        BIND_DN => Some("CN=svc-audit,OU=Servicios,DC=example,DC=com"),
        BASE_DN => Some("DC=example,DC=com"),
        ADMIN_GROUP | VIEWER_GROUP => Some("CN=Grupo,OU=Grupos,DC=example,DC=com"),
        _ => None,
    }
}

pub fn is_secret(index: usize) -> bool {
    matches!(index, BIND_PASSWORD | TEST_PASSWORD)
}

pub fn fetch(base: &str, token: &str, tls: &TlsConfig) -> Result<LdapSettings, String> {
    parse_settings(&send(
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
) -> Result<LdapSettings, String> {
    parse_settings(&send(
        base,
        token,
        tls,
        "PUT",
        SETTINGS_PATH,
        Some(body),
        TIMEOUT,
    )?)
}

/// Sends the test login and zeroes the password in `body` afterwards.
pub fn send_test(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &mut Value,
) -> Result<TestUser, String> {
    let result = send(
        base,
        token,
        tls,
        "POST",
        TEST_PATH,
        Some(body),
        TEST_TIMEOUT,
    );
    auth::wipe_passwords(body);
    parse_test_response(&result?)
}

fn send(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    api::send_request(base, token, tls, method, path, body, timeout)
        .map_err(|message| auth::map_error(&message))
}

/// What the view must do after a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Ignored,
    Changed,
    Save,
    Test,
}

pub struct LdapForm {
    pub form: MiniForm,
    pub focused: bool,
    pub settings: Option<LdapSettings>,
    pub load_error: Option<String>,
    pub loading: bool,
    pub saving: bool,
    pub testing: bool,
    pub message: Option<Message>,
    generation: u64,
}

impl Default for LdapForm {
    fn default() -> Self {
        let toggle =
            |label: &str| MiniField::choice(label, NO, vec![YES.to_string(), NO.to_string()]);
        Self {
            form: MiniForm::new(vec![
                toggle("Habilitado"),
                MiniField::text("URL del servidor", ""),
                toggle("StartTLS"),
                toggle("Omitir verificación TLS"),
                MiniField::text("CA (PEM)", ""),
                MiniField::text("DN de enlace", ""),
                MiniField::text("Contraseña de enlace", ""),
                MiniField::text("DN base", ""),
                MiniField::text("Filtro de usuario", DEFAULT_FILTER),
                MiniField::text("Grupo administradores", ""),
                MiniField::text("Grupo lectores", ""),
                MiniField::text("Horas de sesión", DEFAULT_SESSION_HOURS.to_string()),
                MiniField::text("Usuario de prueba", ""),
                MiniField::text("Contraseña de prueba", ""),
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

impl LdapForm {
    pub fn start_load(&mut self) -> Option<u64> {
        if self.saving {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        Some(self.generation)
    }

    pub fn finish_load(&mut self, generation: u64, result: Result<LdapSettings, String>) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(settings) => self.apply_loaded(settings),
            Err(message) => self.load_error = Some(message),
        }
    }

    /// Adopts `settings` as the saved state; unsaved edits are kept.
    pub fn apply_loaded(&mut self, settings: LdapSettings) {
        let keep_edits = self.is_dirty();
        self.settings = Some(settings);
        self.load_error = None;
        if !keep_edits {
            self.load_into_form();
        }
    }

    /// Whether a saved field differs from the form or a new bind password is
    /// typed. The test user and password are not saved settings.
    pub fn is_dirty(&self) -> bool {
        let Some(settings) = &self.settings else {
            return false;
        };
        let saved = Draft::from_settings(settings);
        let mut now = self.draft().trimmed();
        // The form never holds the saved password, so a typed one is a change.
        let typed_password = !now.bind_password.is_empty();
        now.bind_password.clear();
        now != saved || typed_password
    }

    /// The server reports whether a bind password is stored.
    pub fn password_configured(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|settings| settings.bind_password_set)
    }

    pub fn skip_verify(&self) -> bool {
        self.form.value(SKIP_VERIFY) == YES
    }

    fn draft(&self) -> Draft {
        Draft {
            enabled: self.form.value(ENABLED) == YES,
            url: self.form.value(URL).to_string(),
            start_tls: self.form.value(START_TLS) == YES,
            skip_verify: self.skip_verify(),
            ca_pem: self.form.value(CA_PEM).to_string(),
            bind_dn: self.form.value(BIND_DN).to_string(),
            bind_password: self.form.value(BIND_PASSWORD).to_string(),
            base_dn: self.form.value(BASE_DN).to_string(),
            user_filter: self.form.value(USER_FILTER).to_string(),
            admin_group: self.form.value(ADMIN_GROUP).to_string(),
            viewer_group: self.form.value(VIEWER_GROUP).to_string(),
            session_hours: self.form.value(SESSION_HOURS).to_string(),
        }
    }

    fn load_into_form(&mut self) {
        let Some(settings) = self.settings.clone() else {
            return;
        };
        let saved = Draft::from_settings(&settings);
        let fields = &mut self.form.fields;
        fields[ENABLED].value = yes_no(saved.enabled).to_string();
        fields[URL].value = saved.url;
        fields[START_TLS].value = yes_no(saved.start_tls).to_string();
        fields[SKIP_VERIFY].value = yes_no(saved.skip_verify).to_string();
        fields[CA_PEM].value = saved.ca_pem;
        fields[BIND_DN].value = saved.bind_dn;
        wipe(&mut fields[BIND_PASSWORD].value);
        fields[BASE_DN].value = saved.base_dn;
        fields[USER_FILTER].value = saved.user_filter;
        fields[ADMIN_GROUP].value = saved.admin_group;
        fields[VIEWER_GROUP].value = saved.viewer_group;
        fields[SESSION_HOURS].value = saved.session_hours;
    }

    /// Validates the form and marks the save as running.
    pub fn begin_save(&mut self) -> Option<Value> {
        if self.saving {
            return None;
        }
        match update_body(&self.draft()) {
            Ok(body) => {
                self.saving = true;
                self.loading = false;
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

    /// Adopts the server's answer on success (the bind password is wiped); on
    /// failure the edits stay so the user can fix them.
    pub fn finish_save(&mut self, result: Result<LdapSettings, String>) -> bool {
        self.saving = false;
        match result {
            Ok(settings) => {
                self.settings = Some(settings);
                self.load_error = None;
                self.load_into_form();
                self.message = Some(Message::ok("Configuración del directorio guardada"));
                true
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                false
            }
        }
    }

    /// The test login uses the server's stored settings, so it needs saved
    /// settings with a URL. The typed test password moves into the body and
    /// the field is zeroed.
    pub fn begin_test(&mut self) -> Option<Value> {
        if self.testing || self.saving {
            return None;
        }
        let precheck = if self.is_dirty() {
            Err(UNSAVED_TEST.to_string())
        } else if !self.settings.as_ref().is_some_and(LdapSettings::configured) {
            Err(UNCONFIGURED_TEST.to_string())
        } else {
            Ok(())
        };
        let mut password = std::mem::take(&mut self.form.fields[TEST_PASSWORD].value);
        let body = precheck.and_then(|()| test_body(self.form.value(TEST_USER), &password));
        wipe(&mut password);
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

    pub fn finish_test(&mut self, result: Result<TestUser, String>) -> bool {
        self.testing = false;
        match result {
            Ok(user) => {
                self.message = Some(Message::ok(&format!(
                    "Inicio de sesión correcto: {}",
                    user.text()
                )));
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

    /// Discards every edit (including typed passwords) and leaves the form.
    pub fn revert(&mut self) {
        self.focused = false;
        self.message = None;
        wipe(&mut self.form.fields[TEST_PASSWORD].value);
        self.load_into_form();
    }

    /// Leaving or entering the view: drop edits, focus and the last results.
    pub fn close(&mut self) {
        self.revert();
        self.load_error = None;
    }

    /// Drops everything, saved settings included (logout / expiry).
    pub fn reset(&mut self) {
        for field in &mut self.form.fields {
            wipe(&mut field.value);
        }
        *self = Self::default();
    }

    pub fn focus(&mut self, index: usize) {
        self.form.set_active(index);
        self.focused = true;
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    /// Mouse click on a field: choices flip, text fields take the cursor.
    pub fn click(&mut self, index: usize) {
        self.focus(index);
        if self.form.fields[index].is_choice() {
            self.form.cycle_choice(index, 1);
            self.message = None;
        }
    }

    /// Handles one key press while the form has the keyboard. Enter saves
    /// (tests in the test fields, adds a line in «CA»); Ctrl+Enter always
    /// saves; Esc discards the edits.
    pub fn handle_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> KeyAction {
        if self.saving {
            return KeyAction::Ignored;
        }
        if primary && key == "enter" {
            return KeyAction::Save;
        }
        if self.form.active == CA_PEM {
            if key == "enter" && !alt {
                self.form.fields[CA_PEM].value.push('\n');
                self.message = None;
                return KeyAction::Changed;
            }
            if primary && key.eq_ignore_ascii_case("v") {
                let Some(text) = paste() else {
                    return KeyAction::Ignored;
                };
                self.form.fields[CA_PEM]
                    .value
                    .push_str(&normalize_pem(&text));
                self.message = None;
                return KeyAction::Changed;
            }
        }
        let active = self.form.active;
        match self
            .form
            .handle_key(key, key_char, shift, primary, alt, paste)
        {
            KeyOutcome::Ignored => KeyAction::Ignored,
            KeyOutcome::Moved => KeyAction::Changed,
            KeyOutcome::Cancel => {
                self.revert();
                KeyAction::Changed
            }
            KeyOutcome::Submit if matches!(active, TEST_USER | TEST_PASSWORD) => KeyAction::Test,
            KeyOutcome::Submit => KeyAction::Save,
            KeyOutcome::Edited => {
                self.message = None;
                if active == SESSION_HOURS {
                    let hours = &mut self.form.fields[SESSION_HOURS].value;
                    hours.retain(|ch| ch.is_ascii_digit());
                    hours.truncate(4);
                }
                KeyAction::Changed
            }
        }
    }
}

impl Drop for LdapForm {
    fn drop(&mut self) {
        for field in &mut self.form.fields {
            wipe(&mut field.value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> LdapSettings {
        LdapSettings {
            enabled: true,
            url: "ldaps://dc.example.com:636".to_string(),
            bind_dn: "CN=svc,DC=example,DC=com".to_string(),
            bind_password_set: true,
            base_dn: "DC=example,DC=com".to_string(),
            admin_group_dn: "CN=Admins,DC=example,DC=com".to_string(),
            viewer_group_dn: "CN=Lectores,DC=example,DC=com".to_string(),
            ..LdapSettings::default()
        }
    }

    fn loaded() -> LdapForm {
        let mut form = LdapForm::default();
        form.apply_loaded(saved());
        form
    }

    fn type_text(form: &mut LdapForm, text: &str) {
        for ch in text.chars() {
            let s = ch.to_string();
            form.handle_key(&s, Some(&s), false, false, false, || None);
        }
    }

    fn press(form: &mut LdapForm, key: &str) -> KeyAction {
        form.handle_key(key, None, false, false, false, || None)
    }

    fn draft() -> Draft {
        Draft::from_settings(&saved())
    }

    #[test]
    fn settings_parse_with_defaults_for_missing_fields() {
        let settings = parse_settings(br#"{"enabled":true,"url":"ldaps://x:636"}"#).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.user_filter, DEFAULT_FILTER);
        assert_eq!(settings.session_hours, 8);
        assert!(parse_settings(b"nope").is_err());
        assert_eq!(LdapSettings::default().status_label(), "sin configurar");
        assert_eq!(saved().status_label(), "habilitado");
    }

    #[test]
    fn update_body_has_every_s4_field_and_keeps_the_password_empty_by_default() {
        let body = update_body(&draft()).unwrap();
        assert_eq!(
            body,
            json!({
                "enabled": true,
                "url": "ldaps://dc.example.com:636",
                "start_tls": false,
                "insecure_skip_verify": false,
                "ca_pem": "",
                "bind_dn": "CN=svc,DC=example,DC=com",
                "bind_password": "",
                "base_dn": "DC=example,DC=com",
                "user_filter": DEFAULT_FILTER,
                "admin_group_dn": "CN=Admins,DC=example,DC=com",
                "viewer_group_dn": "CN=Lectores,DC=example,DC=com",
                "session_hours": 8,
            })
        );
        let mut changed = draft();
        changed.bind_password = "nueva".to_string();
        changed.ca_pem =
            " -----BEGIN CERTIFICATE-----\r\nAAA\r\n-----END CERTIFICATE----- \r\n".to_string();
        let body = update_body(&changed).unwrap();
        assert_eq!(body["bind_password"], "nueva");
        assert_eq!(
            body["ca_pem"],
            "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----"
        );
    }

    #[test]
    fn validation_rejects_plain_ldap_missing_url_and_bad_hours() {
        let mut d = draft();
        d.url = "ldap://dc.example.com".to_string();
        assert_eq!(validate(&d), Err(PLAIN_LDAP.to_string()));
        d.start_tls = true;
        assert_eq!(validate(&d), Ok(()));
        d.url = "LDAP://dc".to_string();
        d.start_tls = false;
        assert_eq!(validate(&d), Err(PLAIN_LDAP.to_string()));
        let mut d = draft();
        d.url.clear();
        assert_eq!(validate(&d), Err(URL_REQUIRED.to_string()));
        d.enabled = false;
        assert_eq!(validate(&d), Ok(()));
        for bad in ["", "0", "-1", "x", "1.5", "721"] {
            let mut d = draft();
            d.session_hours = bad.to_string();
            assert_eq!(validate(&d), Err(HOURS_INVALID.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn test_body_needs_user_and_password() {
        assert_eq!(
            test_body(" lf ", "pw"),
            Ok(json!({"username": "lf", "password": "pw"}))
        );
        assert_eq!(
            test_body("", "pw"),
            Err(auth::USERNAME_REQUIRED.to_string())
        );
        assert_eq!(
            test_body("lf", ""),
            Err(auth::PASSWORD_REQUIRED.to_string())
        );
    }

    #[test]
    fn test_response_resolves_the_user_or_maps_the_error() {
        let user = parse_test_response(
            br#"{"ok":true,"user":{"username":"lf","display_name":"Luis","role":"viewer"}}"#,
        )
        .unwrap();
        assert_eq!(user.text(), "Luis (lf) · rol Lector");
        assert_eq!(
            parse_test_response(br#"{"error":"invalid username or password"}"#),
            Err(auth::INVALID_CREDENTIALS.to_string())
        );
        assert_eq!(
            parse_test_response(br#"{"error":"ldap: dial tcp: timeout"}"#),
            Err("ldap: dial tcp: timeout".to_string())
        );
        assert!(parse_test_response(br#"{"ok":false}"#).is_err());
        assert!(parse_test_response(br#"{"ok":true}"#).is_err());
        assert!(parse_test_response(b"x").is_err());
    }

    #[test]
    fn loading_fills_the_form_and_edits_make_it_dirty() {
        let mut form = loaded();
        assert!(!form.is_dirty());
        assert_eq!(form.form.value(ENABLED), YES);
        assert_eq!(form.form.value(START_TLS), NO);
        assert_eq!(form.form.value(SESSION_HOURS), "8");
        assert!(form.password_configured());
        form.focus(BASE_DN);
        type_text(&mut form, "X");
        assert!(form.is_dirty());
        // A refresh must not clobber unsaved edits.
        form.apply_loaded(saved());
        assert!(form.form.value(BASE_DN).ends_with('X'));
    }

    #[test]
    fn typing_a_bind_password_is_a_change_and_save_wipes_it() {
        let mut form = loaded();
        form.focus(BIND_PASSWORD);
        type_text(&mut form, "secreto");
        assert!(form.is_dirty());
        let body = form.begin_save().unwrap();
        assert_eq!(body["bind_password"], "secreto");
        assert!(form.finish_save(Ok(saved())));
        assert_eq!(form.form.value(BIND_PASSWORD), "");
        assert!(!form.is_dirty());
        assert_eq!(
            form.message.as_ref().map(|m| (m.text.as_str(), m.ok)),
            Some(("Configuración del directorio guardada", true))
        );
    }

    #[test]
    fn a_failed_save_keeps_the_edits() {
        let mut form = loaded();
        form.focus(BIND_PASSWORD);
        type_text(&mut form, "x");
        form.begin_save().unwrap();
        assert!(!form.finish_save(Err("boom".to_string())));
        assert_eq!(form.form.value(BIND_PASSWORD), "x");
        assert!(!form.message.as_ref().unwrap().ok);
        assert!(!form.saving);
    }

    #[test]
    fn invalid_save_shows_the_error_without_starting() {
        let mut form = loaded();
        form.focus(URL);
        for _ in 0..40 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, "ldap://dc");
        assert_eq!(form.begin_save(), None);
        assert!(!form.saving);
        assert_eq!(form.message.as_ref().unwrap().text, PLAIN_LDAP);
    }

    #[test]
    fn choices_toggle_with_space_and_click() {
        let mut form = loaded();
        form.focus(START_TLS);
        assert_eq!(press(&mut form, "space"), KeyAction::Changed);
        assert_eq!(form.form.value(START_TLS), YES);
        form.click(SKIP_VERIFY);
        assert!(form.skip_verify());
        form.click(SKIP_VERIFY);
        assert!(!form.skip_verify());
    }

    #[test]
    fn enter_saves_tests_or_adds_a_line_in_the_ca_field() {
        let mut form = loaded();
        form.focus(BASE_DN);
        assert_eq!(press(&mut form, "enter"), KeyAction::Save);
        form.focus(TEST_USER);
        assert_eq!(press(&mut form, "enter"), KeyAction::Test);
        form.focus(TEST_PASSWORD);
        assert_eq!(press(&mut form, "enter"), KeyAction::Test);
        form.focus(CA_PEM);
        assert_eq!(press(&mut form, "enter"), KeyAction::Changed);
        assert_eq!(form.form.value(CA_PEM), "\n");
        assert_eq!(
            form.handle_key("enter", None, false, true, false, || None),
            KeyAction::Save
        );
    }

    #[test]
    fn ca_paste_keeps_every_line() {
        let mut form = loaded();
        form.focus(CA_PEM);
        let action = form.handle_key("v", None, false, true, false, || {
            Some("-----BEGIN-----\r\nAAA\r\n-----END-----\r\n".to_string())
        });
        assert_eq!(action, KeyAction::Changed);
        assert_eq!(
            form.form.value(CA_PEM),
            "-----BEGIN-----\nAAA\n-----END-----\n"
        );
    }

    #[test]
    fn altgr_characters_reach_the_fields() {
        let mut form = loaded();
        form.focus(TEST_USER);
        let (primary, alt) = crate::inputs::typing_modifiers("2", Some("@"), true, false, true);
        assert_eq!(
            form.handle_key("2", Some("@"), false, primary, alt, || None),
            KeyAction::Changed
        );
        assert_eq!(form.form.value(TEST_USER), "@");
    }

    #[test]
    fn session_hours_accept_only_four_digits() {
        let mut form = loaded();
        form.focus(SESSION_HOURS);
        press(&mut form, "backspace");
        type_text(&mut form, "12ab345");
        assert_eq!(form.form.value(SESSION_HOURS), "1234");
    }

    #[test]
    fn test_needs_saved_settings_and_zeroes_the_test_password() {
        let mut form = loaded();
        form.focus(TEST_USER);
        type_text(&mut form, "lf");
        form.focus(TEST_PASSWORD);
        type_text(&mut form, "pw");
        // Unsaved edit: refused, but the password is still gone.
        form.focus(BASE_DN);
        type_text(&mut form, "X");
        assert_eq!(form.begin_test(), None);
        assert_eq!(form.message.as_ref().unwrap().text, UNSAVED_TEST);
        assert_eq!(form.form.value(TEST_PASSWORD), "");
        form.revert();
        form.focus(TEST_PASSWORD);
        type_text(&mut form, "pw");
        let body = form.begin_test().unwrap();
        assert_eq!(body, json!({"username": "lf", "password": "pw"}));
        assert!(form.testing);
        assert_eq!(form.form.value(TEST_PASSWORD), "");
        assert!(form.finish_test(Ok(TestUser {
            username: "lf".to_string(),
            display_name: "Luis".to_string(),
            role: Role::Admin,
        })));
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Inicio de sesión correcto: Luis (lf) · rol Administrador"
        );
        assert!(!form.finish_test(Err("x".to_string())));
    }

    #[test]
    fn test_without_a_saved_url_is_refused() {
        let mut form = LdapForm::default();
        form.apply_loaded(LdapSettings::default());
        form.focus(TEST_USER);
        type_text(&mut form, "lf");
        form.focus(TEST_PASSWORD);
        type_text(&mut form, "pw");
        assert_eq!(form.begin_test(), None);
        assert_eq!(form.message.as_ref().unwrap().text, UNCONFIGURED_TEST);
    }

    #[test]
    fn escape_discards_edits_and_secrets() {
        let mut form = loaded();
        form.focus(BIND_PASSWORD);
        type_text(&mut form, "x");
        assert_eq!(press(&mut form, "escape"), KeyAction::Changed);
        assert!(!form.focused);
        assert_eq!(form.form.value(BIND_PASSWORD), "");
        assert!(!form.is_dirty());
    }

    #[test]
    fn stale_loads_are_ignored() {
        let mut form = LdapForm::default();
        let first = form.start_load().unwrap();
        let second = form.start_load().unwrap();
        form.finish_load(first, Ok(saved()));
        assert!(form.settings.is_none());
        form.finish_load(second, Err("x".to_string()));
        assert_eq!(form.load_error.as_deref(), Some("x"));
    }
}
