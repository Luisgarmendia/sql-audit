//! Per-user login (AD/LDAP) of the control plane: API shapes, request
//! builders, role gating, session expiry, error mapping and the pure state
//! behind the login screen.
//!
//! No GPUI types live here, so the whole flow is unit tested; `app/auth_view.rs`
//! only renders it and spawns the blocking calls. The session token lives in
//! memory only: nothing in this module writes it to disk.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{self, FetchError, TlsConfig};
use crate::backup::wipe;
use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub const LOGIN_PATH: &str = "/api/auth/login";
pub const ME_PATH: &str = "/api/auth/me";
pub const LOGOUT_PATH: &str = "/api/auth/logout";

/// Hint shown wherever the viewer role cannot do something.
pub fn viewer_hint() -> &'static str {
    i18n::t("auth.viewer_hint")
}
pub fn session_expired() -> &'static str {
    i18n::t("auth.session_expired")
}
pub fn invalid_credentials() -> &'static str {
    i18n::t("auth.invalid_credentials")
}
pub fn not_in_group() -> &'static str {
    i18n::t("auth.not_in_group")
}
pub fn not_configured() -> &'static str {
    i18n::t("auth.not_configured")
}
pub fn locked_out() -> &'static str {
    i18n::t("auth.locked_out")
}
pub fn username_required() -> &'static str {
    i18n::t("auth.username_required")
}
pub fn password_required() -> &'static str {
    i18n::t("auth.password_required")
}
pub fn bind_password_required() -> &'static str {
    i18n::t("auth.bind_password_required")
}
pub fn token_not_found() -> &'static str {
    i18n::t("auth.token_not_found")
}
pub fn token_rejected() -> &'static str {
    i18n::t("auth.token_rejected")
}
pub fn mfa_required() -> &'static str {
    i18n::t("security.mfa_required")
}
pub fn mfa_invalid() -> &'static str {
    i18n::t("security.mfa_invalid")
}

/// Maximum length accepted for a TOTP or recovery code.
pub const MFA_CODE_MAX_CHARS: usize = 128;

/// Normalizes and validates a verification code: a 6-digit TOTP code or a
/// recovery code (letters/digits with optional dashes, at least 8 chars).
pub fn validate_mfa_code(raw: &str) -> Result<String, &'static str> {
    let code = raw.trim();
    if code.is_empty() {
        return Err("security.mfa_err_code_required");
    }
    if code.chars().count() > MFA_CODE_MAX_CHARS
        || code.chars().any(char::is_whitespace)
        || !code.is_ascii()
    {
        return Err("security.mfa_err_code_invalid");
    }
    let all_digits = code.bytes().all(|byte| byte.is_ascii_digit());
    let totp = code.len() == 6 && all_digits;
    let recovery = code.len() >= 8
        && !all_digits
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if !totp && !recovery {
        return Err("security.mfa_err_code_invalid");
    }
    Ok(code.to_string())
}

const TIMEOUT: Duration = Duration::from_secs(15);

/// Field positions inside [`LoginForm::form`]. `CODE` exists only during the
/// MFA step.
pub const USER: usize = 0;
pub const PASSWORD: usize = 1;
pub const CODE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    Viewer,
}

impl Role {
    /// Unknown roles get the least privilege.
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("admin") {
            Role::Admin
        } else {
            Role::Viewer
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Admin => i18n::t("auth.role_admin"),
            Role::Viewer => i18n::t("auth.role_viewer"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Ldap,
    AdminToken,
}

impl Method {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("ldap") {
            Method::Ldap
        } else {
            Method::AdminToken
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Method::Ldap => i18n::t("auth.method_ldap"),
            Method::AdminToken => i18n::t("auth.method_admin_token"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

impl User {
    /// Name shown in the user menu: the display name, else the username.
    pub fn shown_name(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.username
        } else {
            &self.display_name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub user: User,
    pub method: Method,
    pub expires_at: Option<DateTime<Utc>>,
}

impl Session {
    /// What a server without `/api/auth/me` implies for a working token.
    pub fn admin_token() -> Self {
        Self {
            user: User {
                username: "admin".to_string(),
                display_name: i18n::t("auth.admin_display_name").to_string(),
                role: Role::Admin,
            },
            method: Method::AdminToken,
            expires_at: None,
        }
    }

    /// A session without an expiry (the admin token) never expires.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires| expires <= now)
    }

    /// Login method line of the account menu (the role is the row's badge).
    pub fn method_line(&self) -> &'static str {
        self.method.label()
    }
}

/// True unless the session is a known viewer. Before `/api/auth/me` answers
/// the role is unknown and the server stays the authority (it answers 403).
pub fn can_mutate(session: Option<&Session>) -> bool {
    !matches!(session, Some(session) if session.user.role == Role::Viewer)
}

/// Strips `DOMAIN\` and `@realm` like the server does, so the login screen can
/// show which account will be looked up.
pub fn normalize_username(input: &str) -> String {
    let trimmed = input.trim();
    let name = trimmed.rsplit_once('\\').map_or(trimmed, |(_, name)| name);
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    name.trim().to_string()
}

/// `Some(account)` when the typed text differs from the account that will be
/// searched (so the screen shows "Se buscará: jdoe").
pub fn normalized_hint(input: &str) -> Option<String> {
    let normalized = normalize_username(input);
    (!normalized.is_empty() && normalized != input.trim()).then_some(normalized)
}

#[derive(Debug, Deserialize)]
struct RawUser {
    #[serde(default)]
    username: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    role: String,
}

impl RawUser {
    fn into_user(self) -> User {
        User {
            username: self.username,
            display_name: self.display_name,
            role: Role::parse(&self.role),
        }
    }
}

#[derive(Debug, Deserialize)]
struct RawLogin {
    #[serde(default)]
    token: String,
    #[serde(default)]
    expires_at: Option<String>,
    user: RawUser,
}

#[derive(Debug, Deserialize)]
struct RawMe {
    user: RawUser,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    method: String,
}

fn parse_expiry(raw: Option<&str>) -> Result<Option<DateTime<Utc>>, String> {
    match raw.map(str::trim).filter(|raw| !raw.is_empty()) {
        None => Ok(None),
        Some(raw) => DateTime::parse_from_rfc3339(raw)
            .map(|time| Some(time.with_timezone(&Utc)))
            .map_err(|err| {
                i18n::t_fmt(
                    "auth.expiry_invalid",
                    &[("raw", raw), ("err", &err.to_string())],
                )
            }),
    }
}

/// Parses `POST /api/auth/login`; the token is returned apart from the session
/// and an empty one is an error.
pub fn parse_login_response(body: &[u8]) -> Result<(String, Session), String> {
    let raw: RawLogin = serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "auth.login_response_invalid",
            &[("err", &err.to_string())],
        )
    })?;
    if raw.token.trim().is_empty() {
        return Err(i18n::t("auth.login_response_no_token").to_string());
    }
    let session = Session {
        user: raw.user.into_user(),
        method: Method::Ldap,
        expires_at: parse_expiry(raw.expires_at.as_deref())?,
    };
    Ok((raw.token, session))
}

/// Parses `GET /api/auth/me`.
pub fn parse_me(body: &[u8]) -> Result<Session, String> {
    let raw: RawMe = serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("auth.me_response_invalid", &[("err", &err.to_string())])
    })?;
    Ok(Session {
        user: raw.user.into_user(),
        method: Method::parse(&raw.method),
        expires_at: parse_expiry(raw.expires_at.as_deref())?,
    })
}

/// Builds the `POST /api/auth/login` body. The username is sent as typed
/// (trimmed): the server normalizes it. The password is never trimmed.
pub fn login_body(username: &str, password: &str) -> Result<Value, String> {
    let username = username.trim();
    if username.is_empty() {
        return Err(i18n::t("auth.username_required").to_string());
    }
    if password.is_empty() {
        return Err(i18n::t("auth.password_required").to_string());
    }
    Ok(json!({ "username": username, "password": password }))
}

/// Zeroes the `password` and `bind_password` strings inside a request body.
pub fn wipe_passwords(body: &mut Value) {
    for key in ["password", "bind_password"] {
        if let Some(Value::String(secret)) = body.get_mut(key) {
            wipe(secret);
        }
    }
}

/// Zeroes the `code` string inside a request body.
pub fn wipe_code(body: &mut Value) {
    if let Some(Value::String(code)) = body.get_mut("code") {
        wipe(code);
    }
}

/// Builds the `POST /api/auth/login` body with the optional MFA code.
pub fn login_body_with_code(
    username: &str,
    password: &str,
    code: Option<&str>,
) -> Result<Value, String> {
    let mut body = login_body(username, password)?;
    if let Some(code) = code.map(str::trim).filter(|code| !code.is_empty()) {
        body["code"] = json!(code);
    }
    Ok(body)
}

/// Exact `error` text of the server's bad-credentials answer (401).
pub const SERVER_INVALID_CREDENTIALS: &str = "invalid username or password";
/// Machine error codes of the LDAP login MFA step (401).
pub const MFA_REQUIRED_ERROR: &str = "mfa_required";
pub const MFA_INVALID_ERROR: &str = "mfa_invalid";

/// Result of a login attempt: a full session, or the MFA challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginResult {
    Success { token: String, session: Session },
    MfaRequired,
    MfaInvalid,
}

/// Server error strings (login, directory settings and test) and their
/// i18n keys; checked in order against the raw message.
const KNOWN_ERRORS: &[(&str, &str)] = &[
    ("directory login is not configured", "auth.not_configured"),
    (SERVER_INVALID_CREDENTIALS, "auth.invalid_credentials"),
    ("user is not in an allowed group", "auth.not_in_group"),
    ("directory unavailable", "auth.dir_unavailable"),
    ("directory is not configured", "auth.dir_not_configured"),
    (
        "username and password are required",
        "auth.username_password_required",
    ),
    (
        "directory settings storage is not available",
        "auth.dir_storage_unavailable",
    ),
    (
        "bind_password required when url or bind_dn changes",
        "auth.bind_password_required",
    ),
    ("url must be ldaps://", "auth.url_must_be_ldaps"),
    ("plain ldap:// requires start_tls", "auth.plain_ldap"),
    (
        "user_filter must contain {username}",
        "auth.user_filter_username",
    ),
    (
        "ca_pem must contain a PEM certificate",
        "auth.ca_pem_required",
    ),
    (
        "session_hours must be between 1 and 720",
        "auth.session_hours_invalid",
    ),
    (
        "base_dn is required when enabled",
        "auth.base_dn_required",
    ),
    (
        "admin_group_dn or viewer_group_dn is required when enabled",
        "auth.groups_required",
    ),
    ("invalid JSON body", "auth.invalid_json_body"),
    ("request body too large", "auth.request_too_large"),
];

/// Seconds of the `Retry-After: N` the API layer appends to a 429 message.
fn retry_after_seconds(raw: &str) -> Option<u64> {
    let (_, rest) = raw.split_once("Retry-After:")?;
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// "45 s", "5 min", "1 min 30 s".
pub fn wait_text(seconds: u64) -> String {
    let (minutes, rest) = (seconds / 60, seconds % 60);
    match (minutes, rest) {
        (0, rest) => format!("{rest} s"),
        (minutes, 0) => format!("{minutes} min"),
        (minutes, rest) => format!("{minutes} min {rest} s"),
    }
}

/// Lockout text, with the wait when the server said how long.
pub fn locked_out_message(retry_after: Option<u64>) -> String {
    match retry_after {
        Some(seconds) => {
            let wait = wait_text(seconds);
            i18n::t_fmt("auth.locked_out_wait", &[("wait", &wait)])
        }
        None => i18n::t("auth.locked_out").to_string(),
    }
}

/// Localized text for the API errors the login and directory screens know;
/// anything else stays raw.
pub fn map_error(raw: &str) -> String {
    if raw.contains("HTTP 429") || raw.contains("too many failed login attempts") {
        return locked_out_message(retry_after_seconds(raw));
    }
    if raw.contains("HTTP 403") && raw.contains("forbidden") {
        return i18n::t("auth.viewer_hint").to_string();
    }
    if let Some((_, detail)) = raw.split_once("directory test failed: ") {
        return i18n::t_fmt("auth.directory_test_failed", &[("detail", detail)]);
    }
    match KNOWN_ERRORS.iter().find(|(needle, _)| raw.contains(needle)) {
        Some((_, key)) => i18n::t(key).to_string(),
        None => raw.to_string(),
    }
}

/// `POST /api/auth/login` with an optional MFA code. The password is borrowed
/// (the caller owns and wipes it); the request body copies are wiped here.
pub fn login_with_code(
    base: &str,
    tls: &TlsConfig,
    username: &str,
    password: &str,
    code: Option<&str>,
) -> Result<LoginResult, String> {
    let mut body = login_body_with_code(username, password, code)?;
    let result = api::send_request_coded(base, "", tls, "POST", LOGIN_PATH, Some(&body), TIMEOUT);
    wipe_passwords(&mut body);
    wipe_code(&mut body);
    match result {
        Ok(bytes) => parse_login_response(&bytes).map(|(token, session)| LoginResult::Success {
            token,
            session,
        }),
        Err(error) => {
            if error.code.as_deref() == Some(MFA_REQUIRED_ERROR) {
                Ok(LoginResult::MfaRequired)
            } else if error.code.as_deref() == Some(MFA_INVALID_ERROR) {
                Ok(LoginResult::MfaInvalid)
            } else if error.message == api::unauthorized_message() {
                Err(i18n::t("auth.invalid_credentials").to_string())
            } else {
                Err(map_error(&error.message))
            }
        }
    }
}

/// `POST /api/auth/login` without MFA. The password is consumed and zeroed,
/// together with the copy inside the request body, before this returns.
pub fn login(
    base: &str,
    tls: &TlsConfig,
    username: &str,
    mut password: String,
) -> Result<(String, Session), String> {
    let result = login_with_code(base, tls, username, &password, None);
    wipe(&mut password);
    match result? {
        LoginResult::Success { token, session } => Ok((token, session)),
        LoginResult::MfaRequired => Err(mfa_required().to_string()),
        LoginResult::MfaInvalid => Err(mfa_invalid().to_string()),
    }
}

/// `GET /api/auth/me`. `Unauthorized` means the token is no longer valid; any
/// other error (for example a server without the endpoint) is `Other`.
pub fn fetch_me(base: &str, token: &str, tls: &TlsConfig) -> Result<Session, FetchError> {
    match api::send_request(base, token, tls, "GET", ME_PATH, None, TIMEOUT) {
        Ok(bytes) => parse_me(&bytes).map_err(FetchError::Other),
        Err(message) if message == api::unauthorized_message() => Err(FetchError::Unauthorized),
        Err(message) => Err(FetchError::Other(map_error(&message))),
    }
}

/// `POST /api/auth/logout`: revokes the session on the server.
pub fn logout(base: &str, token: &str, tls: &TlsConfig) -> Result<(), String> {
    api::send_request(base, token, tls, "POST", LOGOUT_PATH, None, TIMEOUT).map(|_| ())
}

/// Inline line under the login form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginMessage {
    pub text: String,
    pub error: bool,
}

/// What the view must do after a key press on the login screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginAction {
    Ignored,
    Changed,
    /// Both fields filled: the credentials can be taken and sent.
    Submit,
    /// MFA step: the code is valid and can be sent.
    SubmitMfa,
    UseToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStep {
    Credentials,
    Mfa,
}

pub struct LoginForm {
    pub form: MiniForm,
    pub busy: bool,
    pub message: Option<LoginMessage>,
    step: LoginStep,
    pending_username: String,
    pending_password: String,
}

impl Default for LoginForm {
    fn default() -> Self {
        Self {
            form: MiniForm::new(vec![
                MiniField::text(i18n::t("auth.field_username"), ""),
                MiniField::text(i18n::t("auth.field_password"), "").secret(),
            ]),
            busy: false,
            message: None,
            step: LoginStep::Credentials,
            pending_username: String::new(),
            pending_password: String::new(),
        }
    }
}

impl LoginForm {
    /// Typing in a text field drops the last error.
    pub fn edited(&mut self) {
        self.message = None;
    }

    pub fn set_error(&mut self, text: impl Into<String>) {
        self.message = Some(LoginMessage {
            text: text.into(),
            error: true,
        });
    }

    pub fn set_info(&mut self, text: impl Into<String>) {
        self.message = Some(LoginMessage {
            text: text.into(),
            error: false,
        });
    }

    /// Handles one key press. Enter submits, Tab/↑/↓ move, Ctrl+T picks the
    /// admin token. Typed characters (AltGr ones included) fill the active
    /// field; nothing is accepted while a request is in flight.
    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> LoginAction {
        if self.busy {
            return LoginAction::Ignored;
        }
        if primary && key.eq_ignore_ascii_case("t") {
            return LoginAction::UseToken;
        }
        if self.is_mfa() {
            return match key {
                "escape" => {
                    self.back_from_mfa();
                    LoginAction::Changed
                }
                "enter" => {
                    let checked = validate_mfa_code(self.form.value(CODE));
                    match checked {
                        Ok(_) => {
                            self.message = None;
                            LoginAction::SubmitMfa
                        }
                        Err(key) => {
                            self.set_error(i18n::t(key));
                            self.form.set_active(CODE);
                            LoginAction::Changed
                        }
                    }
                }
                "tab" | "up" | "down" | "left" | "right" => {
                    self.form.set_active(CODE);
                    LoginAction::Ignored
                }
                _ => LoginAction::Ignored,
            };
        }
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored | KeyOutcome::Cancel => LoginAction::Ignored,
            KeyOutcome::Moved => LoginAction::Changed,
            KeyOutcome::Edited => {
                self.message = None;
                LoginAction::Changed
            }
            KeyOutcome::Submit => {
                let checked = login_body(self.form.value(USER), self.form.value(PASSWORD));
                match checked {
                    Ok(mut body) => {
                        wipe_passwords(&mut body);
                        self.message = None;
                        LoginAction::Submit
                    }
                    Err(text) => {
                        self.set_error(text);
                        // Send the user to the empty field.
                        let empty = if self.form.value(USER).trim().is_empty() {
                            USER
                        } else {
                            PASSWORD
                        };
                        self.form.set_active(empty);
                        LoginAction::Changed
                    }
                }
            }
        }
    }

    pub fn step(&self) -> LoginStep {
        self.step
    }

    pub fn is_mfa(&self) -> bool {
        self.step == LoginStep::Mfa
    }

    /// Account being verified during the MFA step.
    pub fn mfa_account(&self) -> &str {
        &self.pending_username
    }

    fn ensure_code_field(&mut self) {
        if self.form.fields.len() <= CODE {
            self.form.fields.push(
                MiniField::text(i18n::t("security.mfa_login_field"), "")
                    .with_hint(i18n::t("security.mfa_code_hint")),
            );
        }
    }

    fn remove_code_field(&mut self) {
        while self.form.fields.len() > CODE {
            if let Some(mut field) = self.form.fields.pop() {
                wipe(&mut field.value);
                field.edit.reset();
            }
        }
    }

    fn wipe_pending(&mut self) {
        self.pending_username.clear();
        wipe(&mut self.pending_password);
    }

    /// Enters the MFA step after the server answered `mfa_required`. The
    /// username and password stay only in memory until success, cancel or
    /// reset.
    pub fn enter_mfa(&mut self, username: String, password: String) {
        self.wipe_pending();
        self.pending_username = username.trim().to_string();
        self.pending_password = password;
        self.clear_password();
        self.remove_code_field();
        self.ensure_code_field();
        self.step = LoginStep::Mfa;
        self.busy = false;
        self.message = None;
        self.form.set_active(CODE);
    }

    /// Returns to the credentials step, dropping the pending password.
    pub fn back_from_mfa(&mut self) {
        self.wipe_pending();
        self.remove_code_field();
        self.step = LoginStep::Credentials;
        self.busy = false;
        self.message = None;
        self.form.set_active(PASSWORD);
    }

    /// Marks the request as running and moves the credentials out; the form
    /// no longer holds the password.
    pub fn begin(&mut self) -> (String, String) {
        self.busy = true;
        self.message = None;
        let username = self.form.value(USER).trim().to_string();
        let password = std::mem::take(&mut self.form.fields[PASSWORD].value);
        (username, password)
    }

    /// Marks the MFA verification as running and moves the code and pending
    /// credentials out; the caller passes them back on failure.
    pub fn begin_mfa(&mut self) -> Option<(String, String, String)> {
        if self.step != LoginStep::Mfa || self.busy {
            return None;
        }
        self.busy = true;
        self.message = None;
        self.ensure_code_field();
        let code = self
            .form
            .fields
            .get_mut(CODE)
            .map(|field| {
                let code = std::mem::take(&mut field.value);
                field.edit.reset();
                code
            })
            .unwrap_or_default();
        let username = std::mem::take(&mut self.pending_username);
        let password = std::mem::take(&mut self.pending_password);
        Some((username, password, code))
    }

    /// Ends a failed MFA attempt: keeps the MFA step, restores the pending
    /// credentials in memory and shows the error.
    pub fn mfa_failed(
        &mut self,
        username: String,
        password: String,
        text: impl Into<String>,
    ) {
        self.pending_username = username;
        self.pending_password = password;
        self.step = LoginStep::Mfa;
        self.busy = false;
        self.ensure_code_field();
        if let Some(field) = self.form.fields.get_mut(CODE) {
            wipe(&mut field.value);
            field.edit.reset();
        }
        self.form.set_active(CODE);
        self.set_error(text);
    }

    /// Ends a failed credentials attempt: the password stays empty, the user
    /// stays typed.
    pub fn fail(&mut self, text: impl Into<String>) {
        self.busy = false;
        self.clear_password();
        self.form.set_active(PASSWORD);
        self.set_error(text);
    }

    /// Ends a successful attempt: nothing typed remains.
    pub fn succeed(&mut self) {
        self.busy = false;
        self.message = None;
        self.clear();
    }

    pub fn clear_password(&mut self) {
        if let Some(field) = self.form.fields.get_mut(PASSWORD) {
            wipe(&mut field.value);
            field.edit.reset();
        }
    }

    pub fn clear(&mut self) {
        for field in &mut self.form.fields {
            wipe(&mut field.value);
            field.edit.reset();
        }
        self.remove_code_field();
        self.wipe_pending();
        self.step = LoginStep::Credentials;
        self.form.set_active(USER);
    }
}

impl Drop for LoginForm {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn user(role: Role) -> User {
        User {
            username: "jdoe".to_string(),
            display_name: "Luis Fernández".to_string(),
            role,
        }
    }

    fn type_text(form: &mut LoginForm, text: &str) {
        let active = form.form.active;
        if form.form.fields[active].editor().insert(text) {
            form.edited();
        }
    }

    fn press(form: &mut LoginForm, key: &str) -> LoginAction {
        form.handle_key(key, false, false, false, || None)
    }

    #[test]
    fn method_line_names_only_the_login_method() {
        let session = Session {
            user: user(Role::Admin),
            method: Method::AdminToken,
            expires_at: None,
        };
        assert_eq!(session.method_line(), "Token de administrador");
        assert!(!session.method_line().contains(Role::Admin.label()));
        let ldap = Session {
            method: Method::Ldap,
            ..session
        };
        assert_eq!(ldap.method_line(), "Directorio (LDAP)");
    }

    #[test]
    fn login_body_trims_the_user_and_keeps_the_password_as_typed() {
        assert_eq!(
            login_body("  CONTOSO\\jdoe ", " p@ss "),
            Ok(json!({"username": "CONTOSO\\jdoe", "password": " p@ss "}))
        );
        assert_eq!(login_body("  ", "x"), Err("Escribe el usuario".to_string()));
        assert_eq!(
            login_body("u", ""),
            Err("Escribe la contraseña".to_string())
        );
    }

    #[test]
    fn username_normalisation_matches_the_server_rules() {
        assert_eq!(normalize_username("CONTOSO\\jdoe"), "jdoe");
        assert_eq!(normalize_username("jdoe@contoso.local"), "jdoe");
        assert_eq!(normalize_username("  jdoe "), "jdoe");
        assert_eq!(normalize_username("DOM\\user@realm"), "user");
        assert_eq!(normalized_hint("CONTOSO\\jdoe").as_deref(), Some("jdoe"));
        assert_eq!(
            normalized_hint("jdoe@contoso.local").as_deref(),
            Some("jdoe")
        );
        assert_eq!(normalized_hint("jdoe"), None);
        assert_eq!(normalized_hint(" jdoe "), None);
        assert_eq!(normalized_hint(""), None);
        assert_eq!(normalized_hint("DOM\\"), None);
    }

    #[test]
    fn login_response_gives_token_user_and_expiry() {
        let body = br#"{"token":"abc","expires_at":"2026-12-16T20:00:00Z","user":{"username":"lf","display_name":"Luis","role":"admin"}}"#;
        let (token, session) = parse_login_response(body).unwrap();
        assert_eq!(token, "abc");
        assert_eq!(session.method, Method::Ldap);
        assert_eq!(session.user.role, Role::Admin);
        assert_eq!(session.user.shown_name(), "Luis");
        assert_eq!(session.expires_at, Some(at("2026-12-16T20:00:00Z")));
        assert_eq!(session.method_line(), "Directorio (LDAP)");
    }

    #[test]
    fn login_response_without_token_or_with_bad_body_is_an_error() {
        assert!(
            parse_login_response(br#"{"token":"","user":{"username":"a","role":"admin"}}"#)
                .is_err()
        );
        assert!(parse_login_response(b"nope").is_err());
        assert!(parse_login_response(
            br#"{"token":"t","expires_at":"manana","user":{"username":"a","role":"admin"}}"#
        )
        .is_err());
    }

    #[test]
    fn me_response_reads_method_and_unknown_roles_are_viewers() {
        let me = parse_me(
            br#"{"user":{"username":"u","display_name":"","role":"auditor"},"expires_at":"2026-12-16T20:00:00Z","method":"ldap"}"#,
        )
        .unwrap();
        assert_eq!(me.user.role, Role::Viewer);
        assert_eq!(me.user.shown_name(), "u");
        assert_eq!(me.method_line(), "Directorio (LDAP)");
        let token =
            parse_me(br#"{"user":{"username":"admin","role":"admin"},"method":"admin_token"}"#)
                .unwrap();
        assert_eq!(token.method, Method::AdminToken);
        assert_eq!(token.expires_at, None);
        assert_eq!(token.method_line(), "Token de administrador");
    }

    #[test]
    fn viewer_cannot_mutate_but_admin_and_unknown_can() {
        let viewer = Session {
            user: user(Role::Viewer),
            method: Method::Ldap,
            expires_at: None,
        };
        let admin = Session {
            user: user(Role::Admin),
            method: Method::Ldap,
            expires_at: None,
        };
        assert!(!can_mutate(Some(&viewer)));
        assert!(can_mutate(Some(&admin)));
        assert!(can_mutate(Some(&Session::admin_token())));
        assert!(can_mutate(None));
        assert_eq!(viewer_hint(), "Requiere rol Administrador");
    }

    #[test]
    fn sessions_expire_at_their_expiry_and_the_admin_token_never_does() {
        let session = Session {
            user: user(Role::Admin),
            method: Method::Ldap,
            expires_at: Some(at("2026-12-16T20:00:00Z")),
        };
        assert!(!session.is_expired(at("2026-12-16T19:59:59Z")));
        assert!(session.is_expired(at("2026-12-16T20:00:00Z")));
        assert!(session.is_expired(at("2027-01-01T00:00:00Z")));
        assert!(!Session::admin_token().is_expired(at("2099-01-01T00:00:00Z")));
    }

    #[test]
    fn known_errors_are_spanish_and_unknown_ones_stay_raw() {
        let wrap = |code: u16, body: &str| {
            format!("El plano de control devolvió HTTP {code} para /x: {body}")
        };
        assert_eq!(
            map_error(&wrap(503, "directory login is not configured")),
            "El inicio de sesión con directorio no está configurado: usa el token de administrador"
        );
        assert_eq!(
            map_error(&wrap(401, "invalid username or password")),
            "Usuario o contraseña incorrectos"
        );
        assert_eq!(
            map_error(&wrap(403, "user is not in an allowed group")),
            "El usuario no pertenece a un grupo autorizado"
        );
        assert_eq!(
            map_error(&wrap(403, "forbidden")),
            "Requiere rol Administrador"
        );
        assert_eq!(
            map_error(&wrap(429, "locked")),
            "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo"
        );
        assert_eq!(
            map_error(&wrap(
                400,
                "bind_password required when url or bind_dn changes"
            )),
            "Al cambiar la URL o el DN de enlace hay que volver a escribir la contraseña de enlace"
        );
        let other = wrap(500, "boom");
        assert_eq!(map_error(&other), other);
    }

    #[test]
    fn every_directory_settings_error_of_the_server_is_spanish() {
        let wrap = |code: u16, body: &str| {
            format!("El plano de control devolvió HTTP {code} para /api/settings/ldap: {body}")
        };
        for server in [
            "url must be ldaps://host[:port] or ldap://host[:port] with start_tls",
            "plain ldap:// requires start_tls; credentials would travel in clear",
            "user_filter must contain {username}",
            "ca_pem must contain a PEM certificate",
            "session_hours must be between 1 and 720",
            "base_dn is required when enabled",
            "admin_group_dn or viewer_group_dn is required when enabled",
            "bind_password required when url or bind_dn changes",
            "directory settings storage is not available",
            "invalid JSON body",
            "request body too large",
            "directory is not configured",
            "username and password are required",
            "directory unavailable",
        ] {
            let mapped = map_error(&wrap(400, server));
            assert_ne!(mapped, wrap(400, server), "{server}");
            assert!(!mapped.contains("HTTP"), "{server}: {mapped}");
        }
        assert_eq!(
            map_error(&wrap(400, "session_hours must be between 1 and 720")),
            "Las horas de sesión deben ser un número entero entre 1 y 720"
        );
        assert_eq!(
            map_error(&wrap(400, "plain ldap:// requires start_tls; x")),
            "ldap:// sin StartTLS se rechaza (las contraseñas viajarían en claro): usa ldaps:// o activa StartTLS"
        );
        assert_eq!(
            map_error(&wrap(502, "directory test failed: dial tcp: i/o timeout")),
            "Falló la prueba del directorio: dial tcp: i/o timeout"
        );
        let unknown = wrap(400, "something new");
        assert_eq!(map_error(&unknown), unknown);
    }

    #[test]
    fn lockout_shows_the_wait_from_retry_after() {
        let raw = |detail: &str| {
            format!("El plano de control devolvió HTTP 429 para /api/auth/login: {detail}")
        };
        assert_eq!(
            map_error(&raw(
                "too many failed login attempts; try again later; Retry-After: 300"
            )),
            "Demasiados intentos fallidos: espera 5 min antes de volver a intentarlo"
        );
        assert_eq!(
            map_error(&raw("too many failed login attempts; Retry-After: 90")),
            "Demasiados intentos fallidos: espera 1 min 30 s antes de volver a intentarlo"
        );
        assert_eq!(
            map_error(&raw("too many failed login attempts; Retry-After: 45")),
            "Demasiados intentos fallidos: espera 45 s antes de volver a intentarlo"
        );
        assert_eq!(
            map_error(&raw("too many failed login attempts")),
            "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo"
        );
    }

    #[test]
    fn the_admin_token_me_answer_has_a_null_expiry_and_never_expires() {
        let me = parse_me(
            br#"{"user":{"username":"admin","display_name":"Administrator","role":"admin"},"expires_at":null,"method":"admin_token"}"#,
        )
        .unwrap();
        assert_eq!(me.expires_at, None);
        assert_eq!(me.method, Method::AdminToken);
        assert_eq!(me.user.role, Role::Admin);
        assert_eq!(me.user.shown_name(), "Administrator");
        assert!(!me.is_expired(at("2099-01-01T00:00:00Z")));
    }

    #[test]
    fn enter_with_a_missing_field_shows_the_error_and_focuses_it() {
        let mut form = LoginForm::default();
        assert_eq!(press(&mut form, "enter"), LoginAction::Changed);
        assert_eq!(form.message.as_ref().unwrap().text, "Escribe el usuario");
        assert_eq!(form.form.active, USER);
        type_text(&mut form, "lf");
        assert_eq!(form.message, None);
        assert_eq!(press(&mut form, "enter"), LoginAction::Changed);
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Escribe la contraseña"
        );
        assert_eq!(form.form.active, PASSWORD);
        assert!(!form.busy);
    }

    #[test]
    fn tab_moves_enter_submits_and_ctrl_t_picks_the_token() {
        let mut form = LoginForm::default();
        type_text(&mut form, "jdoe");
        assert_eq!(press(&mut form, "tab"), LoginAction::Changed);
        assert_eq!(form.form.active, PASSWORD);
        type_text(&mut form, "secreto");
        assert_eq!(press(&mut form, "enter"), LoginAction::Submit);
        assert_eq!(
            form.handle_key("t", false, true, false, || None),
            LoginAction::UseToken
        );
    }

    #[test]
    fn altgr_characters_are_typed_in_both_fields() {
        let mut form = LoginForm::default();
        let (primary, alt) = crate::inputs::typing_modifiers("2", Some("@"), true, false, true);
        assert_eq!((primary, alt), (false, false));
        type_text(&mut form, "@");
        form.form.set_active(PASSWORD);
        let (primary, alt) = crate::inputs::typing_modifiers("º", Some("\\"), true, false, true);
        assert_eq!((primary, alt), (false, false));
        type_text(&mut form, "\\");
        assert_eq!(form.form.value(USER), "@");
        assert_eq!(form.form.value(PASSWORD), "\\");
    }

    #[test]
    fn the_password_leaves_the_form_when_the_request_starts_and_after_a_failure() {
        let mut form = LoginForm::default();
        type_text(&mut form, "lf");
        press(&mut form, "tab");
        type_text(&mut form, "secreto");
        let (user, mut password) = form.begin();
        assert_eq!((user.as_str(), password.as_str()), ("lf", "secreto"));
        assert!(form.busy);
        assert_eq!(form.form.value(PASSWORD), "");
        // No input while the request runs.
        assert_eq!(press(&mut form, "enter"), LoginAction::Ignored);
        assert_eq!(
            form.handle_key("x", false, false, false, || None),
            LoginAction::Ignored
        );
        wipe(&mut password);
        assert!(password.is_empty());
        form.fail("Usuario o contraseña incorrectos");
        assert!(!form.busy);
        assert_eq!(form.form.value(USER), "lf");
        assert_eq!(form.form.value(PASSWORD), "");
        assert_eq!(form.form.active, PASSWORD);
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Usuario o contraseña incorrectos"
        );
    }

    #[test]
    fn success_clears_everything_typed() {
        let mut form = LoginForm::default();
        type_text(&mut form, "lf");
        form.succeed();
        assert_eq!(form.form.value(USER), "");
        assert_eq!(form.form.value(PASSWORD), "");
        assert_eq!(form.message, None);
    }

    #[test]
    fn request_body_password_is_zeroed() {
        let mut body = json!({"username": "u", "password": "secreto", "bind_password": "otro"});
        wipe_passwords(&mut body);
        assert_eq!(
            body,
            json!({"username": "u", "password": "", "bind_password": ""})
        );
    }

    #[test]
    fn login_validates_before_sending_anything() {
        // Nothing listens on port 1: only validation can answer this fast.
        let tls = TlsConfig::default();
        assert_eq!(
            login("http://127.0.0.1:1", &tls, " ", "secreto".to_string()).unwrap_err(),
            "Escribe el usuario"
        );
    }

    // ---- HTTP contract against a one-shot mock server --------------------

    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve_once(
        status: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        serve_once_with(status, "", body)
    }

    fn serve_once_with(
        status: &'static str,
        extra_headers: &'static str,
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
                let text = String::from_utf8_lossy(&request).into_owned();
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if rest.len() >= length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (base, handle)
    }

    #[test]
    fn login_posts_the_credentials_without_an_authorization_header() {
        let (base, server) = serve_once(
            "200 OK",
            r#"{"token":"opaque","expires_at":"2026-12-16T20:00:00Z","user":{"username":"lf","display_name":"Luis","role":"viewer"}}"#,
        );
        let (token, session) = login(
            &base,
            &TlsConfig::default(),
            "CONTOSO\\lf",
            "secreto".to_string(),
        )
        .unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /api/auth/login HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        let (_, sent) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(sent).unwrap(),
            json!({"username": "CONTOSO\\lf", "password": "secreto"})
        );
        assert_eq!(token, "opaque");
        assert_eq!(session.user.role, Role::Viewer);
    }

    #[test]
    fn login_failures_are_spanish() {
        for (status, body, expected) in [
            (
                "401 Unauthorized",
                r#"{"error":"invalid username or password"}"#,
                "Usuario o contraseña incorrectos",
            ),
            (
                "403 Forbidden",
                r#"{"error":"user is not in an allowed group"}"#,
                "El usuario no pertenece a un grupo autorizado",
            ),
            (
                "503 Service Unavailable",
                r#"{"error":"directory login is not configured"}"#,
                "El inicio de sesión con directorio no está configurado: usa el token de administrador",
            ),
            (
                "429 Too Many Requests",
                r#"{"error":"too many failed login attempts; try again later"}"#,
                "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo",
            ),
            (
                "502 Bad Gateway",
                r#"{"error":"directory unavailable"}"#,
                "El directorio no está disponible: revisa la conexión con el servidor de directorio",
            ),
        ] {
            let (base, server) = serve_once(status, body);
            let err = login(&base, &TlsConfig::default(), "lf", "pw".to_string()).unwrap_err();
            server.join().unwrap();
            assert_eq!(err, expected, "{status}");
        }
    }

    #[test]
    fn login_429_reads_the_retry_after_header() {
        let (base, server) = serve_once_with(
            "429 Too Many Requests",
            "Retry-After: 300\r\n",
            r#"{"error":"too many failed login attempts; try again later"}"#,
        );
        let err = login(&base, &TlsConfig::default(), "lf", "pw".to_string()).unwrap_err();
        server.join().unwrap();
        assert_eq!(
            err,
            "Demasiados intentos fallidos: espera 5 min antes de volver a intentarlo"
        );
    }

    #[test]
    fn a_401_with_bad_credentials_is_not_a_rejected_token() {
        // Directory test with wrong credentials, sent with a valid token.
        let (base, server) = serve_once(
            "401 Unauthorized",
            r#"{"error":"invalid username or password"}"#,
        );
        let err = api::send_request(
            &base,
            "tok",
            &TlsConfig::default(),
            "POST",
            "/api/settings/ldap/test",
            Some(&json!({})),
            Duration::from_secs(5),
        )
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(map_error(&err), "Usuario o contraseña incorrectos");
    }

    #[test]
    fn me_sends_the_bearer_token_and_a_401_is_unauthorized() {
        let (base, server) = serve_once(
            "200 OK",
            r#"{"user":{"username":"lf","role":"admin"},"method":"admin_token"}"#,
        );
        let session = fetch_me(&base, "tok", &TlsConfig::default()).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("GET /api/auth/me HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer tok\r\n"));
        assert_eq!(session.method, Method::AdminToken);

        let (base, server) = serve_once("401 Unauthorized", r#"{"error":"unauthorized"}"#);
        assert_eq!(
            fetch_me(&base, "old", &TlsConfig::default()),
            Err(FetchError::Unauthorized)
        );
        server.join().unwrap();
    }

    #[test]
    fn a_viewer_403_on_any_call_reads_requires_admin() {
        let (base, server) = serve_once("403 Forbidden", r#"{"error":"forbidden"}"#);
        let err = api::send_request(
            &base,
            "tok",
            &TlsConfig::default(),
            "POST",
            "/api/rules",
            Some(&json!({})),
            Duration::from_secs(5),
        )
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "Requiere rol Administrador");
    }

    #[test]
    fn logout_posts_to_the_contract_route() {
        let (base, server) = serve_once("200 OK", "{}");
        logout(&base, "tok", &TlsConfig::default()).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /api/auth/logout HTTP/1.1\r\n"),
            "{request}"
        );
    }

    #[test]
    fn localized_messages_keep_spanish_and_provide_english() {
        let entry = |table: &'static [(&'static str, &'static str)],
                     key: &str|
         -> Option<&'static str> {
            table
                .iter()
                .find(|(entry_key, _)| *entry_key == key)
                .map(|(_, value)| *value)
        };
        for (key, es, en) in [
            (
                "auth.viewer_hint",
                "Requiere rol Administrador",
                "Requires the Administrator role",
            ),
            ("auth.session_expired", "Sesión vencida", "Session expired"),
            (
                "auth.invalid_credentials",
                "Usuario o contraseña incorrectos",
                "Invalid username or password",
            ),
            (
                "auth.not_in_group",
                "El usuario no pertenece a un grupo autorizado",
                "The user does not belong to an authorized group",
            ),
            (
                "auth.not_configured",
                "El inicio de sesión con directorio no está configurado: usa el token de administrador",
                "Directory login is not configured: use the administrator token",
            ),
            (
                "auth.locked_out",
                "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo",
                "Too many failed attempts: wait a few minutes before trying again",
            ),
            (
                "auth.username_required",
                "Escribe el usuario",
                "Enter the username",
            ),
            (
                "auth.password_required",
                "Escribe la contraseña",
                "Enter the password",
            ),
            (
                "auth.bind_password_required",
                "Al cambiar la URL o el DN de enlace hay que volver a escribir la contraseña de enlace",
                "After changing the URL or bind DN you must re-enter the bind password",
            ),
            (
                "auth.token_not_found",
                "No se encontró el token de administrador",
                "Administrator token not found",
            ),
            (
                "auth.token_rejected",
                "El token de administrador no es válido",
                "The administrator token is not valid",
            ),
        ] {
            assert_eq!(entry(i18n::tables::auth::ES, key), Some(es), "{key} ES");
            assert_eq!(entry(i18n::tables::auth::EN, key), Some(en), "{key} EN");
        }
        assert_eq!(viewer_hint(), "Requiere rol Administrador");
        assert_eq!(session_expired(), "Sesión vencida");
        assert_eq!(invalid_credentials(), "Usuario o contraseña incorrectos");
        assert_eq!(
            not_in_group(),
            "El usuario no pertenece a un grupo autorizado"
        );
        assert_eq!(
            not_configured(),
            "El inicio de sesión con directorio no está configurado: usa el token de administrador"
        );
        assert_eq!(
            locked_out(),
            "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo"
        );
        assert_eq!(username_required(), "Escribe el usuario");
        assert_eq!(password_required(), "Escribe la contraseña");
        assert_eq!(
            bind_password_required(),
            "Al cambiar la URL o el DN de enlace hay que volver a escribir la contraseña de enlace"
        );
        assert_eq!(token_not_found(), "No se encontró el token de administrador");
        assert_eq!(token_rejected(), "El token de administrador no es válido");
    }

    #[test]
    fn login_with_code_detects_mfa_required_and_invalid_and_posts_the_code() {
        let tls = TlsConfig::default();
        let (base, server) = serve_once("401 Unauthorized", r#"{"error":"mfa_required"}"#);
        assert_eq!(
            login_with_code(&base, &tls, "CONTOSO\\lf", "secreto", None),
            Ok(LoginResult::MfaRequired)
        );
        let request = server.join().unwrap();
        let (_, sent) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(sent).unwrap(),
            json!({"username":"CONTOSO\\lf","password":"secreto"})
        );

        let (base, server) = serve_once("401 Unauthorized", r#"{"error":"mfa_invalid"}"#);
        assert_eq!(
            login_with_code(&base, &tls, "lf", "secreto", Some(" 123456 ")),
            Ok(LoginResult::MfaInvalid)
        );
        let request = server.join().unwrap();
        let (_, sent) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(sent).unwrap(),
            json!({"username":"lf","password":"secreto","code":"123456"})
        );

        let (base, server) = serve_once(
            "200 OK",
            r#"{"token":"opaque","user":{"username":"lf","display_name":"Luis","role":"admin"}}"#,
        );
        let outcome = login_with_code(&base, &tls, "lf", "secreto", Some("AAAA-BBBB")).unwrap();
        let request = server.join().unwrap();
        let (_, sent) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(sent).unwrap(),
            json!({"username":"lf","password":"secreto","code":"AAAA-BBBB"})
        );
        match outcome {
            LoginResult::Success { token, session } => {
                assert_eq!(token, "opaque");
                assert_eq!(session.user.role, Role::Admin);
            }
            other => panic!("unexpected outcome: {other:?}"),
        }

        let (base, server) = serve_once(
            "401 Unauthorized",
            r#"{"error":"invalid username or password"}"#,
        );
        assert_eq!(
            login_with_code(&base, &tls, "lf", "mal", None).unwrap_err(),
            "Usuario o contraseña incorrectos"
        );
        server.join().unwrap();
    }

    #[test]
    fn login_body_with_code_adds_optional_code_and_wipes_it() {
        assert_eq!(
            login_body_with_code("lf", "pw", Some(" 123456 ")),
            Ok(json!({"username":"lf","password":"pw","code":"123456"}))
        );
        assert_eq!(
            login_body_with_code("lf", "pw", Some("   ")),
            Ok(json!({"username":"lf","password":"pw"}))
        );
        assert_eq!(
            login_body_with_code("lf", "pw", None),
            Ok(json!({"username":"lf","password":"pw"}))
        );
        let mut body = json!({"username":"lf","password":"pw","code":"123456"});
        wipe_passwords(&mut body);
        wipe_code(&mut body);
        assert_eq!(body, json!({"username":"lf","password":"","code":""}));
    }

    #[test]
    fn code_validation_accepts_totp_and_recovery_codes() {
        assert_eq!(validate_mfa_code(" 123456 "), Ok("123456".to_string()));
        assert_eq!(
            validate_mfa_code("AAAA-BBBB"),
            Ok("AAAA-BBBB".to_string())
        );
        assert_eq!(validate_mfa_code("abcd1234"), Ok("abcd1234".to_string()));
        for (raw, key) in [
            ("", "security.mfa_err_code_required"),
            ("   ", "security.mfa_err_code_required"),
            ("12345", "security.mfa_err_code_invalid"),
            ("1234567", "security.mfa_err_code_invalid"),
            ("12345a1", "security.mfa_err_code_invalid"),
            ("abc", "security.mfa_err_code_invalid"),
            ("12 3456", "security.mfa_err_code_invalid"),
            ("ñandu", "security.mfa_err_code_invalid"),
        ] {
            assert_eq!(validate_mfa_code(raw), Err(key), "{raw:?}");
        }
        let long = "A".repeat(MFA_CODE_MAX_CHARS + 1);
        assert_eq!(
            validate_mfa_code(&long),
            Err("security.mfa_err_code_invalid")
        );
    }

    #[test]
    fn login_form_mfa_step_keeps_credentials_in_memory_until_success() {
        let mut form = LoginForm::default();
        assert_eq!(form.step(), LoginStep::Credentials);
        enter_mfa(&mut form, "lf", "secreto");
        assert!(form.is_mfa());
        assert_eq!(form.step(), LoginStep::Mfa);
        assert_eq!(form.pending_username, "lf");
        assert_eq!(form.pending_password, "secreto");
        assert_eq!(form.form.value(PASSWORD), "");
        assert_eq!(form.form.value(USER), "lf");
        assert_eq!(form.form.active, CODE);
        assert_eq!(form.mfa_account(), "lf");

        assert_eq!(press(&mut form, "enter"), LoginAction::Changed);
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Escribe el código de verificación"
        );
        assert_eq!(form.form.active, CODE);
        type_text(&mut form, "12345");
        assert_eq!(press(&mut form, "enter"), LoginAction::Changed);
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Código no válido: usa 6 dígitos o un código de recuperación"
        );
        form.form.fields[CODE].set_value("");
        type_text(&mut form, "123456");
        assert_eq!(press(&mut form, "enter"), LoginAction::SubmitMfa);
        assert!(!form.busy);

        let (username, mut password, mut code) = form.begin_mfa().unwrap();
        assert_eq!(username, "lf");
        assert_eq!(password, "secreto");
        assert_eq!(code, "123456");
        assert!(form.busy);
        assert_eq!(form.form.value(CODE), "");
        assert_eq!(form.begin_mfa(), None);
        wipe(&mut password);
        wipe(&mut code);

        form.mfa_failed(username, "secreto".to_string(), mfa_invalid());
        assert!(!form.busy);
        assert!(form.is_mfa());
        assert_eq!(form.pending_username, "lf");
        assert_eq!(form.pending_password, "secreto");
        assert_eq!(
            form.message.as_ref().unwrap().text,
            "Código de verificación incorrecto"
        );
        assert_eq!(form.form.active, CODE);

        assert_eq!(press(&mut form, "escape"), LoginAction::Changed);
        assert_eq!(form.step(), LoginStep::Credentials);
        assert!(form.pending_username.is_empty());
        assert!(form.pending_password.is_empty());
        assert_eq!(form.form.fields.len(), 2);
        assert_eq!(form.form.active, PASSWORD);

        enter_mfa(&mut form, "lf", "secreto");
        form.succeed();
        assert_eq!(form.step(), LoginStep::Credentials);
        assert!(form.pending_username.is_empty());
        assert!(form.pending_password.is_empty());
        assert_eq!(form.form.fields.len(), 2);
        assert_eq!(form.form.value(USER), "");
        assert_eq!(form.message, None);
    }

    fn enter_mfa(form: &mut LoginForm, username: &str, password: &str) {
        form.form.fields[USER].set_value(username);
        form.form.fields[PASSWORD].set_value(password);
        let (user, password) = form.begin();
        form.enter_mfa(user, password);
    }
}
