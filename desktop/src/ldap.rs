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
use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};
use crate::smtp::Message;

pub fn section_title() -> &'static str {
    i18n::t("ldap.section_title")
}
pub fn note() -> &'static str {
    i18n::t("ldap.note")
}
pub fn skip_verify_warning() -> &'static str {
    i18n::t("ldap.skip_verify_warning")
}
pub fn password_placeholder() -> &'static str {
    i18n::t("ldap.password_placeholder")
}
pub const SETTINGS_PATH: &str = "/api/settings/ldap";
pub const TEST_PATH: &str = "/api/settings/ldap/test";
pub const GROUPS_PATH: &str = "/api/settings/ldap/groups";
pub const DEFAULT_FILTER: &str = "(&(objectClass=user)(sAMAccountName={username}))";
pub const DEFAULT_SESSION_HOURS: i64 = 8;
/// The server rejects longer sessions (30 days).
pub const MAX_SESSION_HOURS: i64 = 720;
pub const YES: &str = "sí";
pub const NO: &str = "no";

/// Field positions inside [`LdapForm::form`], in Tab order. `ADV_URL` to
/// `SESSION_HOURS` are the "Avanzado" fields, hidden unless `ADVANCED` is on.
pub const ENABLED: usize = 0;
pub const SERVER: usize = 1;
pub const SECURITY: usize = 2;
pub const BASE_DN: usize = 3;
pub const BIND_USER: usize = 4;
pub const BIND_PASSWORD: usize = 5;
pub const ADMIN_GROUP: usize = 6;
pub const VIEWER_GROUP: usize = 7;
pub const ADVANCED: usize = 8;
pub const ADV_URL: usize = 9;
pub const USER_FILTER: usize = 10;
pub const CA_PEM: usize = 11;
pub const SKIP_VERIFY: usize = 12;
pub const SESSION_HOURS: usize = 13;
pub const TEST_USER: usize = 14;
pub const TEST_PASSWORD: usize = 15;

const TIMEOUT: Duration = Duration::from_secs(10);
/// A test login walks the directory (bind, search, group chain).
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

fn url_required() -> &'static str {
    i18n::t("ldap.url_required")
}
pub(crate) fn server_format() -> &'static str {
    i18n::t("ldap.server_format")
}
pub fn group_query_short() -> &'static str {
    i18n::t("ldap.group_query_short")
}
pub fn group_query_long() -> &'static str {
    i18n::t("ldap.group_query_long")
}
pub fn group_needs_save() -> &'static str {
    i18n::t("ldap.group_needs_save")
}
pub fn group_not_found() -> &'static str {
    i18n::t("ldap.group_not_found")
}
fn group_found() -> &'static str {
    i18n::t("ldap.group_found")
}
fn plain_ldap() -> &'static str {
    i18n::t("ldap.plain_ldap")
}
fn hours_invalid() -> &'static str {
    i18n::t("ldap.hours_invalid")
}
/// Kept as a constant for `auth.rs` (outside this module's translation
/// surface); `plain_ldap` is the localized text used here.
#[allow(dead_code)]
pub(crate) const PLAIN_LDAP: &str =
    "ldap:// sin StartTLS se rechaza (las contraseñas viajarían en claro): usa ldaps:// o activa StartTLS";
/// Kept as a constant for `auth.rs`; `hours_invalid` is the localized text.
#[allow(dead_code)]
pub(crate) const HOURS_INVALID: &str =
    "Las horas de sesión deben ser un número entero entre 1 y 720";
pub fn server_label() -> &'static str {
    i18n::t("ldap.field_server")
}
pub const SERVER_PLACEHOLDER: &str = "dc01.example.local";
pub fn server_help() -> &'static str {
    i18n::t("ldap.server_help")
}
pub fn saved_disabled() -> &'static str {
    i18n::t("ldap.saved_disabled")
}
pub fn password_changed() -> &'static str {
    i18n::t("ldap.password_changed")
}
/// Text of the server's rejection for a changed endpoint without a password.
const SERVER_PASSWORD_REQUIRED: &str = "bind_password required when url or bind_dn changes";
fn unsaved_test() -> &'static str {
    i18n::t("ldap.unsaved_test")
}
fn unconfigured_test() -> &'static str {
    i18n::t("ldap.unconfigured_test")
}

/// Connection security choices of the main form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Ldaps,
    StartTls,
}

impl Security {
    const ALL: [Security; 2] = [Security::Ldaps, Security::StartTls];

    pub fn label(self) -> &'static str {
        match self {
            Security::Ldaps => i18n::t("ldap.security_ldaps"),
            Security::StartTls => "StartTLS",
        }
    }

    fn parse(label: &str) -> Self {
        // The form may still hold a value created before a live language
        // switch, so the stored Spanish label is accepted too.
        Self::ALL
            .into_iter()
            .find(|security| {
                security.label() == label
                    || (*security == Security::Ldaps && label == "LDAPS (recomendado)")
            })
            .unwrap_or(Security::Ldaps)
    }

    fn scheme(self) -> &'static str {
        if self == Security::Ldaps {
            "ldaps"
        } else {
            "ldap"
        }
    }

    fn port(self) -> u16 {
        if self == Security::Ldaps {
            636
        } else {
            389
        }
    }
}

/// `ldaps://host:636`, `ldap://host:389`; a `host:port` keeps its port.
pub fn build_url(server: &str, security: Security) -> String {
    let server = server.trim();
    if server.is_empty() {
        return String::new();
    }
    let port = if server.contains(':') {
        String::new()
    } else {
        format!(":{}", security.port())
    };
    format!("{}://{server}{port}", security.scheme())
}

/// Inverse of [`build_url`] for a saved URL; `None` when it has a form the
/// simple fields cannot express (no port, path, userinfo, IPv6, upper case
/// scheme, `ldaps` with StartTLS…), so it is shown as-is in Avanzado.
pub fn decompose_url(url: &str, start_tls: bool) -> Option<(String, Security)> {
    let (scheme, rest) = url.split_once("://")?;
    let security = match (scheme, start_tls) {
        ("ldaps", false) => Security::Ldaps,
        ("ldap", true) => Security::StartTls,
        _ => return None,
    };
    if rest.contains(|c: char| matches!(c, '/' | '@' | '[' | '?' | '#') || c.is_whitespace()) {
        return None;
    }
    let (host, port) = rest.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    if host.is_empty() || host.contains(':') {
        return None;
    }
    let server = if port == security.port() {
        host.to_string()
    } else {
        format!("{host}:{port}")
    };
    Some((server, security))
}

/// Suggested DN base for a domain or server. Rule: the port is ignored; IPs
/// and single-label names give nothing; all labels become `DC=` parts
/// (`example.local` → `DC=example,DC=local`), except that with three or
/// more labels a first label that looks like a machine name (contains a digit
/// or starts with "dc", any case) is dropped (`dc01.example.local` →
/// `DC=example,DC=local`). Never applied silently: see [`LdapForm`].
pub fn derive_base_dn(server: &str) -> Option<String> {
    let host = server.trim().split(':').next().unwrap_or_default();
    let mut labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|label| label.is_empty()) {
        return None;
    }
    if labels
        .iter()
        .all(|label| label.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let first = labels[0];
    let machine = first.chars().any(|c| c.is_ascii_digit())
        || first.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("dc"));
    if labels.len() >= 3 && machine {
        labels.remove(0);
    }
    Some(
        labels
            .iter()
            .map(|label| format!("DC={label}"))
            .collect::<Vec<_>>()
            .join(","),
    )
}

/// Longest group query the API accepts, in characters.
const MAX_GROUP_QUERY: usize = 128;

/// Spanish text for each stable `code` of the test and group-search errors.
fn code_message(code: &str) -> Option<&'static str> {
    Some(match code {
        "query_too_short" => group_query_short(),
        "query_too_long" => group_query_long(),
        "not_configured" => i18n::t("ldap.err_not_configured"),
        "credentials_required" => i18n::t("ldap.err_credentials_required"),
        "ambiguous_user" => i18n::t("ldap.err_ambiguous_user"),
        "invalid_credentials" => auth::INVALID_CREDENTIALS,
        "not_in_group" => i18n::t("ldap.err_not_in_group"),
        "unreachable" => i18n::t("ldap.err_unreachable"),
        "tls" => i18n::t("ldap.err_tls"),
        "bind_failed" => i18n::t("ldap.err_bind_failed"),
        "directory_error" => i18n::t("ldap.err_directory_error"),
        "unavailable" => i18n::t("ldap.err_unavailable"),
        _ => return None,
    })
}

/// Plain-language text for an API error: the `code` when known, else the
/// existing message mapping (raw text when unmapped).
pub fn map_directory_error(error: &api::ApiError) -> String {
    if error.message.contains(SERVER_PASSWORD_REQUIRED) {
        return password_changed().to_string();
    }
    match error.code.as_deref().and_then(code_message) {
        Some(message) => message.to_string(),
        None => auth::map_error(&error.message),
    }
}

/// A failed directory call: the plain-language `text` and, for a `tls`
/// hostname mismatch, the DNS names the certificate is valid for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirError {
    pub text: String,
    pub cert_hosts: Vec<String>,
}

impl From<String> for DirError {
    fn from(text: String) -> Self {
        Self {
            text,
            cert_hosts: Vec::new(),
        }
    }
}

/// [`map_directory_error`] plus `cert_hosts`, kept only for code `tls`.
pub fn directory_error(error: &api::ApiError) -> DirError {
    let tls = error.code.as_deref() == Some("tls");
    DirError {
        text: map_directory_error(error),
        cert_hosts: if tls {
            error.cert_hosts.clone()
        } else {
            Vec::new()
        },
    }
}

/// "El certificado es para <host>, no para <server>".
fn cert_message(host: &str, server: &str) -> String {
    i18n::t_fmt("ldap.cert_message", &[("host", host), ("server", server)])
}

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
            (true, _) => i18n::t("ldap.status_enabled"),
            (false, true) => i18n::t("ldap.status_configured_disabled"),
            (false, false) => i18n::t("ldap.status_unconfigured"),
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
    pub server: String,
    pub security: Security,
    /// A saved URL the simple fields cannot express, used as-is when set.
    pub custom_url: String,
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
        let url = settings.url.trim();
        let (server, security, custom_url) = match decompose_url(url, settings.start_tls) {
            Some((server, security)) => (server, security, String::new()),
            None => {
                let security = if settings.start_tls {
                    Security::StartTls
                } else {
                    Security::Ldaps
                };
                (String::new(), security, url.to_string())
            }
        };
        Self {
            enabled: settings.enabled,
            security,
            custom_url,
            skip_verify: settings.insecure_skip_verify,
            ca_pem: normalize_pem(&settings.ca_pem),
            bind_dn: settings.bind_dn.trim().to_string(),
            bind_password: String::new(),
            base_dn: match settings.base_dn.trim() {
                "" => derive_base_dn(&server).unwrap_or_default(),
                stored => stored.to_string(),
            },
            server,
            user_filter: settings.form_filter().to_string(),
            admin_group: settings.admin_group_dn.trim().to_string(),
            viewer_group: settings.viewer_group_dn.trim().to_string(),
            session_hours: settings.form_hours().to_string(),
        }
    }

    /// The URL that is saved: the custom one, else built from the fields.
    fn url(&self) -> String {
        match self.custom_url.trim() {
            "" => build_url(&self.server, self.security),
            custom => custom.to_string(),
        }
    }

    fn trimmed(&self) -> Self {
        let mut copy = self.clone();
        copy.server = copy.server.trim().to_string();
        copy.custom_url = copy.custom_url.trim().to_string();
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

/// Whether any "Avanzado" value differs from its default, so the section
/// starts open: custom URL, filter, CA, skipped verification or session hours.
pub fn advanced_non_default(draft: &Draft) -> bool {
    !draft.custom_url.is_empty()
        || draft.user_filter != DEFAULT_FILTER
        || !draft.ca_pem.is_empty()
        || draft.skip_verify
        || draft.session_hours != DEFAULT_SESSION_HOURS.to_string()
}

/// A group search result: `name` is the CN, `dn` the stored value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Group {
    pub name: String,
    pub dn: String,
}

/// `GET /api/settings/ldap/groups`; `truncated` means more matches exist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct GroupSearch {
    pub groups: Vec<Group>,
    pub truncated: bool,
}

pub fn parse_groups(body: &[u8]) -> Result<GroupSearch, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "ldap.invalid_groups_response",
            &[("err", &err.to_string())],
        )
    })
}

/// What to search for a group field: the text itself, or the CN of a typed
/// DN (`CN=Admins,DC=x` → `Admins`, to check that it exists).
fn group_query(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.contains('=') {
        return Some(text.to_string());
    }
    let rest = text.get(..3).filter(|p| p.eq_ignore_ascii_case("cn="))?;
    Some(text[rest.len()..].split(',').next()?.trim().to_string())
}

pub fn parse_settings(body: &[u8]) -> Result<LdapSettings, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "ldap.invalid_settings_response",
            &[("err", &err.to_string())],
        )
    })
}

pub fn parse_hours(raw: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|hours| (1..=MAX_SESSION_HOURS).contains(hours))
        .ok_or_else(|| hours_invalid().to_string())
}

/// Checks a draft before `PUT`: the server is a bare host, plain `ldap://`
/// needs StartTLS (the server rejects it too), an enabled directory needs a
/// server and the hours a number.
pub fn validate(draft: &Draft) -> Result<(), String> {
    let draft = draft.trimmed();
    let not_a_host = draft
        .server
        .contains(|c: char| matches!(c, '/' | '@') || c.is_whitespace());
    if not_a_host && draft.custom_url.is_empty() {
        return Err(server_format().to_string());
    }
    let url = draft.url();
    if draft.enabled && url.is_empty() {
        return Err(url_required().to_string());
    }
    if url.to_ascii_lowercase().starts_with("ldap://") && draft.security != Security::StartTls {
        return Err(plain_ldap().to_string());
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
        "url": trimmed.url(),
        "start_tls": trimmed.security == Security::StartTls,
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
        i18n::t_fmt(
            "ldap.test_user_line",
            &[("name", &name), ("role", self.role.label())],
        )
    }
}

/// Only an explicit `{"ok":true,"user":{…}}` counts as a working login;
/// anything else is an error (the API's `error`, mapped to Spanish when known).
pub fn parse_test_response(body: &[u8]) -> Result<TestUser, String> {
    let invalid = |detail: String| {
        i18n::t_fmt("ldap.invalid_test_response", &[("detail", &detail)])
    };
    let value: Value = serde_json::from_slice(body).map_err(|err| invalid(err.to_string()))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        let user = value
            .get("user")
            .ok_or_else(|| invalid(i18n::t("ldap.missing_user").to_string()))?;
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
        None => Err(invalid(i18n::t("ldap.missing_ok").to_string())),
    }
}

/// Hint of an empty field; the DN base shows what is used when left empty.
pub fn placeholder(index: usize, server: &str) -> Option<String> {
    let text = match index {
        SERVER => SERVER_PLACEHOLDER,
        ADV_URL => i18n::t("ldap.placeholder_adv_url"),
        CA_PEM => i18n::t("ldap.placeholder_ca_pem"),
        BIND_PASSWORD => password_placeholder(),
        TEST_USER => i18n::t("ldap.placeholder_test_user"),
        TEST_PASSWORD => i18n::t("ldap.placeholder_test_password"),
        BIND_USER => i18n::t("ldap.placeholder_bind_user"),
        BASE_DN => {
            return Some(derive_base_dn(server).unwrap_or_else(|| "DC=example,DC=com".into()))
        }
        ADMIN_GROUP | VIEWER_GROUP => i18n::t("ldap.placeholder_group"),
        _ => return None,
    };
    Some(text.to_string())
}

/// Label of the form field at `index`, resolved at render time.
pub fn field_label(index: usize) -> &'static str {
    match index {
        ENABLED => i18n::t("ldap.field_enabled"),
        SERVER => i18n::t("ldap.field_server"),
        SECURITY => i18n::t("ldap.field_security"),
        BASE_DN => i18n::t("ldap.field_base_dn"),
        BIND_USER => i18n::t("ldap.field_bind_user"),
        BIND_PASSWORD => i18n::t("ldap.field_bind_password"),
        ADMIN_GROUP => i18n::t("ldap.field_admin_group"),
        VIEWER_GROUP => i18n::t("ldap.field_viewer_group"),
        ADVANCED => i18n::t("ldap.field_advanced"),
        ADV_URL => i18n::t("ldap.field_adv_url"),
        USER_FILTER => i18n::t("ldap.field_user_filter"),
        CA_PEM => i18n::t("ldap.field_ca_pem"),
        SKIP_VERIFY => i18n::t("ldap.field_skip_verify"),
        SESSION_HOURS => i18n::t("ldap.field_session_hours"),
        TEST_USER => i18n::t("ldap.field_test_user"),
        TEST_PASSWORD => i18n::t("ldap.field_test_password"),
        _ => "",
    }
}

/// Text shown for a choice field value, resolved in the current locale.
pub fn choice_display(index: usize, value: &str) -> String {
    match index {
        ENABLED | ADVANCED | SKIP_VERIFY => {
            if value == YES {
                i18n::t("ldap.value_yes")
            } else {
                i18n::t("ldap.value_no")
            }
            .to_string()
        }
        SECURITY => Security::parse(value).label().to_string(),
        _ => value.to_string(),
    }
}

pub fn fetch(base: &str, token: &str, tls: &TlsConfig) -> Result<LdapSettings, String> {
    let body =
        send(base, token, tls, "GET", SETTINGS_PATH, None, TIMEOUT).map_err(|error| error.text)?;
    parse_settings(&body)
}

pub fn update(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<LdapSettings, DirError> {
    let body = send(base, token, tls, "PUT", SETTINGS_PATH, Some(body), TIMEOUT)?;
    parse_settings(&body).map_err(DirError::from)
}

/// Sends the test login and zeroes the password in `body` afterwards.
pub fn send_test(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &mut Value,
) -> Result<TestUser, DirError> {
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
    parse_test_response(&result?).map_err(DirError::from)
}

fn send(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Vec<u8>, DirError> {
    api::send_request_coded(base, token, tls, method, path, body, timeout)
        .map_err(|error| directory_error(&error))
}

/// Searches AD groups by name with the saved server and service account.
pub fn search_groups(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    query: &str,
) -> Result<GroupSearch, DirError> {
    let path = format!("{GROUPS_PATH}?q={}", api::encode_query_value(query));
    let body = send(base, token, tls, "GET", &path, None, TEST_TIMEOUT)?;
    parse_groups(&body).map_err(DirError::from)
}

/// What the view must do after a key press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Ignored,
    Changed,
    Save,
    Test,
    /// Enter in a group field holding a name to look up.
    Search,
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
    /// Matches of the last group search, shown under `group_field`.
    pub groups: Vec<Group>,
    pub truncated: bool,
    pub group_cursor: usize,
    pub group_field: usize,
    pub searching: bool,
    /// The DN base shown is the suggested one (marked "sugerido").
    pub base_suggested: bool,
    /// The save was sent with "Habilitado" off because no group is chosen.
    downgraded: bool,
    /// The service password must be typed again (changed server or account):
    /// the password field is highlighted.
    pub password_error: bool,
    /// First certificate host of a `tls` mismatch, offered as "Usar <host>".
    pub cert_host: Option<String>,
    /// A typed DN being checked: the search found it or not.
    verify_dn: Option<String>,
    group_generation: u64,
    generation: u64,
}

impl Default for LdapForm {
    fn default() -> Self {
        let toggle =
            |label: &str| MiniField::choice(label, NO, vec![YES.to_string(), NO.to_string()]);
        Self {
            form: MiniForm::new(vec![
                toggle(field_label(ENABLED)),
                MiniField::text(field_label(SERVER), ""),
                MiniField::choice(
                    field_label(SECURITY),
                    Security::Ldaps.label(),
                    Security::ALL.map(|s| s.label().to_string()).to_vec(),
                ),
                MiniField::text(field_label(BASE_DN), ""),
                MiniField::text(field_label(BIND_USER), ""),
                MiniField::text(field_label(BIND_PASSWORD), "").secret(),
                MiniField::text(field_label(ADMIN_GROUP), ""),
                MiniField::text(field_label(VIEWER_GROUP), ""),
                toggle(field_label(ADVANCED)),
                MiniField::text(field_label(ADV_URL), ""),
                MiniField::text(field_label(USER_FILTER), DEFAULT_FILTER),
                MiniField::text(field_label(CA_PEM), "").multiline(),
                toggle(field_label(SKIP_VERIFY)),
                MiniField::text(field_label(SESSION_HOURS), DEFAULT_SESSION_HOURS.to_string())
                    .digits(4),
                MiniField::text(field_label(TEST_USER), ""),
                MiniField::text(field_label(TEST_PASSWORD), "").secret(),
            ]),
            focused: false,
            settings: None,
            load_error: None,
            loading: false,
            saving: false,
            testing: false,
            message: None,
            groups: Vec::new(),
            truncated: false,
            group_cursor: 0,
            group_field: ADMIN_GROUP,
            searching: false,
            base_suggested: false,
            downgraded: false,
            password_error: false,
            cert_host: None,
            verify_dn: None,
            group_generation: 0,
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
            server: self.form.value(SERVER).to_string(),
            security: Security::parse(self.form.value(SECURITY)),
            custom_url: self.form.value(ADV_URL).to_string(),
            skip_verify: self.skip_verify(),
            ca_pem: self.form.value(CA_PEM).to_string(),
            bind_dn: self.form.value(BIND_USER).to_string(),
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
        fields[SERVER].set_value(saved.server.clone());
        fields[SECURITY].value = saved.security.label().to_string();
        fields[ADV_URL].set_value(saved.custom_url.clone());
        fields[ADVANCED].value = yes_no(advanced_non_default(&saved)).to_string();
        fields[SKIP_VERIFY].value = yes_no(saved.skip_verify).to_string();
        fields[CA_PEM].set_value(saved.ca_pem);
        fields[BIND_USER].set_value(saved.bind_dn);
        wipe(&mut fields[BIND_PASSWORD].value);
        fields[BIND_PASSWORD].edit.reset();
        fields[BASE_DN].set_value(saved.base_dn.clone());
        fields[USER_FILTER].set_value(saved.user_filter);
        fields[ADMIN_GROUP].set_value(saved.admin_group);
        fields[VIEWER_GROUP].set_value(saved.viewer_group);
        fields[SESSION_HOURS].set_value(saved.session_hours);
        self.base_suggested = settings.base_dn.trim().is_empty() && !saved.base_dn.is_empty();
        self.clear_groups();
    }

    fn advanced_open(&self) -> bool {
        self.form.value(ADVANCED) == YES
    }

    /// Fields of the closed "Avanzado" section are skipped by Tab and arrows.
    pub fn is_visible(&self, index: usize) -> bool {
        self.advanced_open() || !(ADV_URL..=SESSION_HOURS).contains(&index)
    }

    fn clear_groups(&mut self) {
        self.groups.clear();
        self.truncated = false;
        self.group_cursor = 0;
        self.verify_dn = None;
        self.group_generation = self.group_generation.wrapping_add(1);
        self.searching = false;
    }

    /// Whether the saved server and service account (with a stored password)
    /// are what the form shows, so the backend can search the directory.
    fn search_ready(&self) -> bool {
        let Some(settings) = &self.settings else {
            return false;
        };
        let (saved, now) = (Draft::from_settings(settings), self.draft().trimmed());
        settings.configured()
            && settings.bind_password_set
            && !settings.bind_dn.trim().is_empty()
            && saved.url() == now.url()
            && saved.bind_dn == now.bind_dn
            && now.bind_password.is_empty()
    }

    /// Starts a group search from the text of `field`: a name (≥2 chars) or a
    /// typed DN, looked up by its CN to check it exists. Returns the query and
    /// the generation to hand to [`Self::finish_group_search`].
    pub fn begin_group_search(&mut self, field: usize) -> Option<(String, u64)> {
        let text = self.form.value(field).trim().to_string();
        let query = group_query(&text).unwrap_or_default();
        let refusal = if self.searching {
            return None;
        } else if !self.search_ready() {
            group_needs_save()
        } else if query.chars().count() < 2 {
            group_query_short()
        } else if query.chars().count() > MAX_GROUP_QUERY {
            group_query_long()
        } else {
            self.clear_groups();
            self.searching = true;
            self.group_field = field;
            self.clear_message();
            self.verify_dn = text.contains('=').then_some(text);
            return Some((query, self.group_generation));
        };
        self.message = Some(Message::error(refusal));
        None
    }

    pub fn finish_group_search(&mut self, generation: u64, result: Result<GroupSearch, DirError>) {
        if generation != self.group_generation {
            return;
        }
        self.searching = false;
        match (result, self.verify_dn.take()) {
            (Err(error), _) => self.fail(error),
            (Ok(found), Some(dn)) => {
                let exists = found.groups.iter().any(|g| g.dn.eq_ignore_ascii_case(&dn));
                self.message = Some(if exists {
                    Message::ok(group_found())
                } else {
                    Message::error(group_not_found())
                });
            }
            (Ok(found), None) if found.groups.is_empty() => {
                self.message = Some(Message::error(i18n::t("ldap.no_groups_found")));
            }
            (Ok(found), None) => {
                self.groups = found.groups;
                self.truncated = found.truncated;
            }
        }
    }

    /// Puts the DN of result `index` in the group field it was searched from.
    pub fn pick_group(&mut self, index: usize) {
        if let Some(group) = self.groups.get(index).cloned() {
            self.form.fields[self.group_field].set_value(group.dn);
            self.clear_groups();
            self.clear_message();
        }
    }

    /// Fills the DN base with the suggestion while it is empty or still the
    /// previous suggestion; typing in it makes it the user's own value.
    fn sync_base_suggestion(&mut self) {
        if self.form.active == BASE_DN {
            self.base_suggested = false;
            return;
        }
        let suggestion = derive_base_dn(self.form.value(SERVER)).unwrap_or_default();
        if self.form.value(BASE_DN).trim().is_empty() || self.base_suggested {
            self.form.fields[BASE_DN].set_value(suggestion.clone());
            self.base_suggested = !suggestion.is_empty();
        }
    }

    /// Validates the form and marks the save as running.
    pub fn begin_save(&mut self) -> Option<Value> {
        if self.saving {
            return None;
        }
        let mut draft = self.draft();
        // Saving the server and account never needs a group: enabling waits.
        self.downgraded = draft.enabled
            && draft.admin_group.trim().is_empty()
            && draft.viewer_group.trim().is_empty();
        if self.downgraded {
            draft.enabled = false;
        }
        match update_body(&draft) {
            Ok(_) if self.password_required(&draft) => {
                self.clear_message();
                self.password_error = true;
                self.message = Some(Message::error(password_changed()));
                None
            }
            Ok(body) => {
                self.saving = true;
                self.loading = false;
                self.generation = self.generation.wrapping_add(1);
                self.clear_message();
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
    pub fn finish_save(&mut self, result: Result<LdapSettings, DirError>) -> bool {
        self.saving = false;
        match result {
            Ok(settings) => {
                self.clear_message();
                self.settings = Some(settings);
                self.load_error = None;
                let was_open = self.advanced_open();
                self.load_into_form();
                if was_open {
                    self.form.fields[ADVANCED].value = YES.to_string();
                }
                self.message = Some(Message::ok(if self.downgraded {
                    saved_disabled()
                } else {
                    i18n::t("ldap.saved")
                }));
                self.downgraded = false;
                true
            }
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }

    /// The saved service password would be sent to a changed server or
    /// account without the operator typing it again (the API refuses it).
    fn password_required(&self, draft: &Draft) -> bool {
        let Some(settings) = &self.settings else {
            return false;
        };
        let (saved, now) = (Draft::from_settings(settings), draft.trimmed());
        settings.bind_password_set
            && now.bind_password.is_empty()
            && (saved.url() != now.url() || saved.bind_dn != now.bind_dn)
    }

    fn clear_message(&mut self) {
        self.message = None;
        self.cert_host = None;
        self.password_error = false;
    }

    /// Shows a failed call; a certificate host mismatch names both hosts and
    /// offers the certificate's host (see [`Self::use_cert_host`]).
    fn fail(&mut self, error: DirError) {
        self.clear_message();
        let host = error.cert_hosts.into_iter().find(|host| !host.is_empty());
        self.message = Some(Message::error(match &host {
            Some(host) => cert_message(host, self.form.value(SERVER).trim()),
            None => error.text,
        }));
        self.cert_host = host;
    }

    /// "Usar <host>": puts the certificate's host in the server field.
    pub fn use_cert_host(&mut self) {
        if let Some(host) = self.cert_host.take() {
            self.form.fields[SERVER].set_value(host);
            self.edited();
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
            Err(unsaved_test().to_string())
        } else if !self.settings.as_ref().is_some_and(LdapSettings::configured) {
            Err(unconfigured_test().to_string())
        } else {
            Ok(())
        };
        let mut password = std::mem::take(&mut self.form.fields[TEST_PASSWORD].value);
        let body = precheck.and_then(|()| test_body(self.form.value(TEST_USER), &password));
        wipe(&mut password);
        match body {
            Ok(body) => {
                self.testing = true;
                self.clear_message();
                Some(body)
            }
            Err(text) => {
                self.message = Some(Message::error(text));
                None
            }
        }
    }

    pub fn finish_test(&mut self, result: Result<TestUser, DirError>) -> bool {
        self.testing = false;
        match result {
            Ok(user) => {
                self.message = Some(Message::ok(&i18n::t_fmt(
                    "ldap.test_ok",
                    &[("user", &user.text())],
                )));
                true
            }
            Err(error) => {
                self.fail(error);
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
        self.clear_message();
        wipe(&mut self.form.fields[TEST_PASSWORD].value);
        self.form.fields[TEST_PASSWORD].edit.reset();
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
            field.edit.reset();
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
            self.clear_message();
        }
    }

    /// A text field changed (typed, pasted, deleted): the last result is stale.
    pub fn edited(&mut self) {
        self.clear_message();
        self.clear_groups();
        self.sync_base_suggestion();
    }

    /// Handles one key press while the form has the keyboard. Enter saves
    /// (tests in the test fields, searches a group name in the group fields;
    /// in «CA» the text input takes it as a line break); Ctrl+Enter always
    /// saves; Esc closes the group list, else discards the edits. With a
    /// group list open, Up/Down choose and Enter picks.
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
        if primary && key == "enter" {
            return KeyAction::Save;
        }
        let active = self.form.active;
        if !self.groups.is_empty() && active == self.group_field && !primary && !alt {
            let last = self.groups.len() - 1;
            match key {
                "down" => self.group_cursor = (self.group_cursor + 1).min(last),
                "up" => self.group_cursor = self.group_cursor.saturating_sub(1),
                "enter" => self.pick_group(self.group_cursor),
                "escape" => self.clear_groups(),
                _ => return self.handle_form_key(key, shift, primary, alt, paste),
            }
            return KeyAction::Changed;
        }
        self.handle_form_key(key, shift, primary, alt, paste)
    }

    fn handle_form_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> KeyAction {
        let active = self.form.active;
        let searchable = matches!(active, ADMIN_GROUP | VIEWER_GROUP)
            && !self.form.value(active).trim().is_empty();
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored => KeyAction::Ignored,
            KeyOutcome::Moved => {
                // Skip the hidden "Avanzado" fields in the direction of travel.
                let step = if shift && key == "tab" || key == "up" {
                    -1
                } else {
                    1
                };
                while !self.is_visible(self.form.active) {
                    self.form.move_active(step);
                }
                KeyAction::Changed
            }
            KeyOutcome::Cancel => {
                self.revert();
                KeyAction::Changed
            }
            KeyOutcome::Submit if matches!(active, TEST_USER | TEST_PASSWORD) => KeyAction::Test,
            KeyOutcome::Submit if searchable => KeyAction::Search,
            KeyOutcome::Submit if active == ADVANCED => {
                self.form.cycle_choice(ADVANCED, 1);
                KeyAction::Changed
            }
            KeyOutcome::Submit => KeyAction::Save,
            KeyOutcome::Edited => {
                self.edited();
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
    use crate::text_edit::Cmd;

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

    /// Backspace goes through the shared text input, like in the app; every
    /// other key through the form.
    fn press(form: &mut LdapForm, key: &str) -> KeyAction {
        if key == "backspace" {
            edit(form, Cmd::Backspace, None);
            return KeyAction::Changed;
        }
        form.handle_key(key, false, false, false, || None)
    }

    fn type_text(form: &mut LdapForm, text: &str) {
        let active = form.form.active;
        if form.form.fields[active].editor().insert(text) {
            form.edited();
        }
    }

    fn edit(form: &mut LdapForm, cmd: Cmd, paste: Option<&str>) {
        let active = form.form.active;
        let out = form.form.fields[active]
            .editor()
            .run(cmd, || paste.map(str::to_string));
        if out.changed {
            form.edited();
        }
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
        d.custom_url = "ldap://dc.example.com".to_string();
        assert_eq!(validate(&d), Err(PLAIN_LDAP.to_string()));
        d.security = Security::StartTls;
        assert_eq!(validate(&d), Ok(()));
        d.custom_url = "LDAP://dc".to_string();
        d.security = Security::Ldaps;
        assert_eq!(validate(&d), Err(PLAIN_LDAP.to_string()));
        let mut d = draft();
        d.server.clear();
        assert_eq!(validate(&d), Err(url_required().to_string()));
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
        assert_eq!(form.form.value(SECURITY), Security::Ldaps.label());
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
        assert!(!form.finish_save(Err("boom".to_string().into())));
        assert_eq!(form.form.value(BIND_PASSWORD), "x");
        assert!(!form.message.as_ref().unwrap().ok);
        assert!(!form.saving);
    }

    #[test]
    fn invalid_save_shows_the_error_without_starting() {
        let mut form = loaded();
        form.focus(ADV_URL);
        type_text(&mut form, "ldap://dc");
        assert_eq!(form.begin_save(), None);
        assert!(!form.saving);
        assert_eq!(form.message.as_ref().unwrap().text, PLAIN_LDAP);
    }

    #[test]
    fn choices_toggle_with_space_and_click() {
        let mut form = loaded();
        form.focus(SECURITY);
        assert_eq!(press(&mut form, "space"), KeyAction::Changed);
        assert_eq!(form.form.value(SECURITY), Security::StartTls.label());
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
        // The text input owns plain Enter there: it is a line break.
        type_text(&mut form, "\n");
        assert_eq!(form.form.value(CA_PEM), "\n");
        assert_eq!(
            form.handle_key("enter", false, true, false, || None),
            KeyAction::Save
        );
    }

    #[test]
    fn ca_paste_keeps_every_line() {
        let mut form = loaded();
        form.focus(CA_PEM);
        edit(
            &mut form,
            Cmd::Paste,
            Some("-----BEGIN-----\r\nAAA\r\n-----END-----\r\n"),
        );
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
            form.handle_key("2", false, primary, alt, || None),
            KeyAction::Ignored
        );
        type_text(&mut form, "@");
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
        assert_eq!(form.message.as_ref().unwrap().text, unsaved_test());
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
        assert!(!form.finish_test(Err("x".to_string().into())));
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
        assert_eq!(form.message.as_ref().unwrap().text, unconfigured_test());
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
    fn urls_build_and_decompose_round_trip() {
        for (url, start_tls, server, security) in [
            (
                "ldaps://dc.example.com:636",
                false,
                "dc.example.com",
                Security::Ldaps,
            ),
            (
                "ldap://dc.example.com:389",
                true,
                "dc.example.com",
                Security::StartTls,
            ),
            (
                "ldaps://dc.example.com:3269",
                false,
                "dc.example.com:3269",
                Security::Ldaps,
            ),
        ] {
            let parts = decompose_url(url, start_tls);
            assert_eq!(parts, Some((server.to_string(), security)), "{url}");
            assert_eq!(build_url(server, security), url);
        }
        for (url, start_tls) in [
            ("ldaps://dc", false),
            ("ldap://dc:389", false),
            ("LDAPS://dc:636", false),
            ("ldaps://dc:636", true),
            ("ldaps://[::1]:636", false),
            ("ldaps://dc:636/x", false),
            ("http://dc:389", false),
            ("dc:636", false),
        ] {
            assert_eq!(decompose_url(url, start_tls), None, "{url}");
        }
    }

    #[test]
    fn base_dn_comes_from_the_domain() {
        let dn = Some("DC=example,DC=local".to_string());
        assert_eq!(derive_base_dn("example.local"), dn);
        for host in [
            "dc01.example.local:636",
            "DC.example.local",
            "srv2.example.local",
        ] {
            assert_eq!(derive_base_dn(host), dn, "{host}");
        }
        // No machine-like first label: every label is kept.
        assert_eq!(
            derive_base_dn("corp.example.local"),
            Some("DC=corp,DC=example,DC=local".to_string())
        );
        // Two labels are a domain even when they look like a machine.
        assert_eq!(
            derive_base_dn("dc01.local"),
            Some("DC=dc01,DC=local".to_string())
        );
        assert_eq!(derive_base_dn("localhost"), None);
        assert_eq!(derive_base_dn("10.0.0.5"), None);
        assert_eq!(derive_base_dn(""), None);
    }

    #[test]
    fn empty_base_dn_is_filled_from_the_server_on_save() {
        let mut d = Draft::from_settings(&LdapSettings {
            url: "ldaps://dc01.example.local:636".to_string(),
            admin_group_dn: "CN=A,DC=example,DC=local".to_string(),
            ..LdapSettings::default()
        });
        assert_eq!(update_body(&d).unwrap()["base_dn"], "DC=example,DC=local");
        d.base_dn = "DC=otro".to_string();
        assert_eq!(update_body(&d).unwrap()["base_dn"], "DC=otro");
    }

    #[test]
    fn suggested_base_dn_is_shown_marked_and_saved_as_shown() {
        let mut form = LdapForm::default();
        form.apply_loaded(LdapSettings::default());
        form.focus(SERVER);
        type_text(&mut form, "dc01.example.local");
        assert_eq!(form.form.value(BASE_DN), "DC=example,DC=local");
        assert!(form.base_suggested);
        // Typing a DN base makes it the user's own: the server no longer rewrites it.
        form.focus(BASE_DN);
        type_text(&mut form, "X");
        assert!(!form.base_suggested);
        form.focus(SERVER);
        type_text(&mut form, "2");
        assert!(form.form.value(BASE_DN).ends_with('X'));
        // An empty saved base is prefilled on load and does not make it dirty.
        let mut form = LdapForm::default();
        form.apply_loaded(LdapSettings {
            url: "ldaps://dc01.example.local:636".to_string(),
            ..LdapSettings::default()
        });
        assert!(form.base_suggested && !form.is_dirty());
        assert_eq!(form.form.value(BASE_DN), "DC=example,DC=local");
    }

    #[test]
    fn server_must_be_a_bare_host_and_custom_url_wins() {
        let mut d = draft();
        d.server = "ldaps://dc".to_string();
        assert_eq!(validate(&d), Err(server_format().to_string()));
        d.server.clear();
        d.custom_url = "ldaps://dc.example.com".to_string();
        assert_eq!(validate(&d), Ok(()));
        assert_eq!(update_body(&d).unwrap()["url"], "ldaps://dc.example.com");
    }

    fn coded(message: &str, code: Option<&str>) -> api::ApiError {
        api::ApiError {
            message: message.to_string(),
            code: code.map(str::to_string),
            cert_hosts: Vec::new(),
        }
    }

    fn without_groups() -> LdapForm {
        let mut form = loaded();
        for field in [ADMIN_GROUP, VIEWER_GROUP] {
            form.focus(field);
            for _ in 0..60 {
                press(&mut form, "backspace");
            }
        }
        form
    }

    #[test]
    fn saving_enabled_without_a_group_saves_disabled_and_enables_group_search() {
        let mut form = without_groups();
        assert_eq!(form.form.value(ENABLED), YES);
        let body = form.begin_save().unwrap();
        assert_eq!(body["enabled"], false);
        assert_eq!(body["url"], "ldaps://dc.example.com:636");
        let after = LdapSettings {
            enabled: false,
            admin_group_dn: String::new(),
            viewer_group_dn: String::new(),
            ..saved()
        };
        assert!(form.finish_save(Ok(after)));
        let message = form.message.as_ref().unwrap();
        assert_eq!(message.text, saved_disabled());
        assert!(message.ok);
        assert_eq!(form.form.value(ENABLED), NO);
        form.focus(ADMIN_GROUP);
        type_text(&mut form, "aud");
        assert!(form.begin_group_search(ADMIN_GROUP).is_some());
        // With a group the enabled flag is sent as typed and the usual message shows.
        let mut form = loaded();
        assert_eq!(form.begin_save().unwrap()["enabled"], true);
        assert!(form.finish_save(Ok(saved())));
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Configuración del directorio guardada"
        );
    }

    #[test]
    fn changed_server_or_account_without_password_blocks_the_save() {
        let mut form = loaded();
        form.focus(SERVER);
        type_text(&mut form, "x");
        assert_eq!(form.begin_save(), None);
        assert!(!form.saving);
        assert!(form.password_error);
        assert_eq!(form.message.as_ref().unwrap().text, password_changed());
        assert!(!form.message.as_ref().unwrap().ok);
        // Typing the password lifts the block and the highlight.
        form.focus(BIND_PASSWORD);
        type_text(&mut form, "pw");
        assert!(!form.password_error);
        assert_eq!(form.begin_save().unwrap()["bind_password"], "pw");
        let mut form = loaded();
        form.focus(BIND_USER);
        type_text(&mut form, "x");
        assert_eq!(form.begin_save(), None);
        assert_eq!(form.message.as_ref().unwrap().text, password_changed());
        // Nothing stored yet to protect: no block.
        let mut form = LdapForm::default();
        form.apply_loaded(LdapSettings {
            bind_password_set: false,
            ..saved()
        });
        form.focus(SERVER);
        type_text(&mut form, "x");
        assert!(form.begin_save().is_some());
        // An unrelated edit keeps saving without a password.
        let mut form = loaded();
        form.focus(BASE_DN);
        type_text(&mut form, "X");
        assert!(form.begin_save().is_some());
    }

    #[test]
    fn server_password_message_maps_to_the_same_text() {
        for (message, code) in [
            ("bind_password required when url or bind_dn changes", None),
            (
                "HTTP 400: bind_password required when url or bind_dn changes",
                Some("x"),
            ),
        ] {
            assert_eq!(map_directory_error(&coded(message, code)), password_changed());
        }
    }

    #[test]
    fn server_field_texts_follow_the_spec() {
        assert_eq!(LdapForm::default().form.fields[SERVER].label, server_label());
        assert_eq!(server_label(), "Servidor (controlador de dominio)");
        assert_eq!(
            placeholder(SERVER, "").as_deref(),
            Some("dc01.example.local")
        );
        assert_eq!(
            server_help(),
            "Usá el nombre que figura en el certificado del controlador de dominio, no solo el dominio."
        );
    }

    #[test]
    fn tls_mismatch_offers_the_certificate_host_and_fills_the_server() {
        let mut error = coded("HTTP 502 raw", Some("tls"));
        error.cert_hosts = vec!["dc01.example.edu".to_string(), "b.edu".to_string()];
        let dir = directory_error(&error);
        assert_eq!(dir.cert_hosts, error.cert_hosts);
        // Hosts of any other code are ignored.
        let mut other = coded("x", Some("unreachable"));
        other.cert_hosts = vec!["h".to_string()];
        assert!(directory_error(&other).cert_hosts.is_empty());

        let mut form = loaded();
        form.focus(SERVER);
        for _ in 0..30 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, "example.edu");
        form.finish_save(Err(dir));
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "El certificado es para dc01.example.edu, no para example.edu"
        );
        assert_eq!(form.cert_host.as_deref(), Some("dc01.example.edu"));
        form.use_cert_host();
        assert_eq!(form.form.value(SERVER), "dc01.example.edu");
        assert_eq!(form.cert_host, None);
        assert!(form.message.is_none());
        // Without hosts the plain tls text shows and nothing is offered.
        form.finish_save(Err(directory_error(&coded("x", Some("tls")))));
        assert_eq!(form.cert_host, None);
        assert!(form.message.as_ref().unwrap().text.contains("certificado"));
    }

    #[test]
    fn enter_in_a_group_field_checks_a_dn_and_enter_on_advanced_toggles() {
        let mut form = loaded();
        form.focus(ADMIN_GROUP);
        assert_eq!(press(&mut form, "enter"), KeyAction::Search);
        assert_eq!(
            form.handle_key("enter", false, true, false, || None),
            KeyAction::Save
        );
        for _ in 0..60 {
            press(&mut form, "backspace");
        }
        assert_eq!(press(&mut form, "enter"), KeyAction::Save);
        form.focus(ADVANCED);
        assert_eq!(press(&mut form, "enter"), KeyAction::Changed);
        assert_eq!(form.form.value(ADVANCED), YES);
    }

    #[test]
    fn error_codes_map_to_plain_spanish() {
        for code in [
            "query_too_short",
            "query_too_long",
            "not_configured",
            "credentials_required",
            "ambiguous_user",
            "invalid_credentials",
            "not_in_group",
            "unreachable",
            "tls",
            "bind_failed",
            "directory_error",
            "unavailable",
        ] {
            let text = map_directory_error(&coded("HTTP 502 raw english", Some(code)));
            assert!(!text.contains("raw english"), "{code}: {text}");
        }
        assert!(map_directory_error(&coded("x", Some("unreachable"))).contains("firewall"));
        // An unknown or missing code falls back to the message, never showing a code.
        assert_eq!(
            map_directory_error(&coded("directory is not configured", Some("new_code"))),
            auth::map_error("directory is not configured")
        );
        assert_eq!(
            map_directory_error(&coded("boom", Some("new_code"))),
            "boom"
        );
        assert_eq!(map_directory_error(&coded("boom", None)), "boom");
    }

    #[test]
    fn advanced_expands_only_for_non_default_values() {
        assert!(!advanced_non_default(&Draft::from_settings(&saved())));
        let tweak = |f: fn(&mut LdapSettings)| {
            let mut s = saved();
            f(&mut s);
            advanced_non_default(&Draft::from_settings(&s))
        };
        assert!(!tweak(|s| s.base_dn = "DC=otro".to_string()));
        assert!(tweak(|s| s.user_filter = "(cn={username})".to_string()));
        assert!(tweak(|s| s.ca_pem = "x".to_string()));
        assert!(tweak(|s| s.insecure_skip_verify = true));
        assert!(tweak(|s| s.session_hours = 12));
        assert!(tweak(|s| s.url = "ldaps://dc".to_string()));
        let mut form = loaded();
        assert_eq!(form.form.value(ADVANCED), NO);
        form.apply_loaded(LdapSettings {
            session_hours: 12,
            ..saved()
        });
        form.revert();
        assert_eq!(form.form.value(ADVANCED), YES);
    }

    #[test]
    fn saved_settings_round_trip_into_the_same_body() {
        let mut s = saved();
        s.start_tls = true;
        s.url = "ldap://dc.example.com:389".to_string();
        s.insecure_skip_verify = true;
        s.session_hours = 12;
        let mut form = LdapForm::default();
        form.apply_loaded(s);
        assert_eq!(form.form.value(SERVER), "dc.example.com");
        assert_eq!(form.form.value(SECURITY), Security::StartTls.label());
        let body = form.begin_save().unwrap();
        assert_eq!(body["url"], "ldap://dc.example.com:389");
        assert_eq!(body["start_tls"], true);
        assert_eq!(body["bind_dn"], "CN=svc,DC=example,DC=com");
        assert_eq!(body["session_hours"], 12);
        assert!(!form.is_dirty());
    }

    #[test]
    fn tab_skips_hidden_advanced_fields() {
        let mut form = loaded();
        form.focus(ADVANCED - 1);
        press(&mut form, "tab");
        assert_eq!(form.form.active, ADVANCED);
        press(&mut form, "tab");
        assert_eq!(form.form.active, TEST_USER);
        form.focus(ADVANCED);
        press(&mut form, "space");
        press(&mut form, "tab");
        assert_eq!(form.form.active, ADV_URL);
    }

    #[test]
    fn group_search_needs_saved_account_and_two_chars() {
        let mut form = loaded();
        form.focus(ADMIN_GROUP);
        for _ in 0..40 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, "a");
        assert_eq!(form.begin_group_search(ADMIN_GROUP), None);
        assert_eq!(form.message.as_ref().unwrap().text, group_query_short());
        type_text(&mut form, "d");
        form.focus(SERVER);
        type_text(&mut form, "x");
        assert_eq!(form.begin_group_search(ADMIN_GROUP), None);
        assert_eq!(form.message.as_ref().unwrap().text, group_needs_save());
    }

    #[test]
    fn group_search_refuses_queries_over_128_chars_without_calling_the_api() {
        let mut form = loaded();
        form.focus(ADMIN_GROUP);
        for _ in 0..40 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, &"ñ".repeat(129));
        assert_eq!(form.begin_group_search(ADMIN_GROUP), None);
        assert_eq!(form.message.as_ref().unwrap().text, group_query_long());
        assert!(!form.searching);
        for _ in 0..140 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, &"ñ".repeat(128));
        assert!(form.begin_group_search(ADMIN_GROUP).is_some());
    }

    #[test]
    fn group_search_lists_picks_and_flags_unknown_dns() {
        let mut form = loaded();
        form.focus(VIEWER_GROUP);
        for _ in 0..60 {
            press(&mut form, "backspace");
        }
        type_text(&mut form, "audit");
        assert_eq!(press(&mut form, "enter"), KeyAction::Search);
        let (query, generation) = form.begin_group_search(VIEWER_GROUP).unwrap();
        assert_eq!(query, "audit");
        let found = parse_groups(
            br#"{"groups":[{"name":"Auditores","dn":"CN=Auditores,DC=x"},{"name":"Audit2","dn":"CN=Audit2,DC=x"}],"truncated":true}"#,
        )
        .unwrap();
        form.finish_group_search(generation, Ok(found));
        assert_eq!(form.groups.len(), 2);
        assert!(form.truncated);
        press(&mut form, "down");
        assert_eq!(press(&mut form, "enter"), KeyAction::Changed);
        assert_eq!(form.form.value(VIEWER_GROUP), "CN=Audit2,DC=x");
        assert!(form.groups.is_empty());
        // A typed DN is looked up by its CN and flagged when absent.
        let (query, generation) = form.begin_group_search(VIEWER_GROUP).unwrap();
        assert_eq!(query, "Audit2");
        form.finish_group_search(generation, Ok(GroupSearch::default()));
        assert_eq!(form.message.as_ref().unwrap().text, group_not_found());
        assert!(!form.message.as_ref().unwrap().ok);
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
