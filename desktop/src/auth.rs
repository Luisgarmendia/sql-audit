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
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub const LOGIN_PATH: &str = "/api/auth/login";
pub const ME_PATH: &str = "/api/auth/me";
pub const LOGOUT_PATH: &str = "/api/auth/logout";

/// Hint shown wherever the viewer role cannot do something.
pub const VIEWER_HINT: &str = "Requiere rol Administrador";
pub const SESSION_EXPIRED: &str = "Sesión vencida";
pub const INVALID_CREDENTIALS: &str = "Usuario o contraseña incorrectos";
pub const NOT_IN_GROUP: &str = "El usuario no pertenece a un grupo autorizado";
pub const NOT_CONFIGURED: &str =
    "El inicio de sesión con directorio no está configurado: usa el token de administrador";
pub const LOCKED_OUT: &str =
    "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo";
pub const USERNAME_REQUIRED: &str = "Escribe el usuario";
pub const PASSWORD_REQUIRED: &str = "Escribe la contraseña";
pub const BIND_PASSWORD_REQUIRED: &str =
    "Al cambiar la URL o el DN de enlace hay que volver a escribir la contraseña de enlace";
pub const TOKEN_NOT_FOUND: &str = "No se encontró el token de administrador";
pub const TOKEN_REJECTED: &str = "El token de administrador no es válido";

const TIMEOUT: Duration = Duration::from_secs(15);

/// Field positions inside [`LoginForm::form`].
pub const USER: usize = 0;
pub const PASSWORD: usize = 1;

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
            Role::Admin => "Administrador",
            Role::Viewer => "Lector",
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
            Method::Ldap => "Directorio (LDAP)",
            Method::AdminToken => "Token de administrador",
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
                display_name: "Administrador".to_string(),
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
            .map_err(|err| format!("Fecha de vencimiento no válida ({raw}): {err}")),
    }
}

/// Parses `POST /api/auth/login`; the token is returned apart from the session
/// and an empty one is an error.
pub fn parse_login_response(body: &[u8]) -> Result<(String, Session), String> {
    let raw: RawLogin = serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de inicio de sesión no válida: {err}"))?;
    if raw.token.trim().is_empty() {
        return Err("Respuesta de inicio de sesión sin token".to_string());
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
    let raw: RawMe = serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de sesión no válida: {err}"))?;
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
        return Err(USERNAME_REQUIRED.to_string());
    }
    if password.is_empty() {
        return Err(PASSWORD_REQUIRED.to_string());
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

/// Exact `error` text of the server's bad-credentials answer (401).
pub const SERVER_INVALID_CREDENTIALS: &str = "invalid username or password";

/// Server error strings (login, directory settings and test) and their
/// Spanish text; checked in order against the raw message.
const KNOWN_ERRORS: &[(&str, &str)] = &[
    ("directory login is not configured", NOT_CONFIGURED),
    (SERVER_INVALID_CREDENTIALS, INVALID_CREDENTIALS),
    ("user is not in an allowed group", NOT_IN_GROUP),
    (
        "directory unavailable",
        "El directorio no está disponible: revisa la conexión con el servidor de directorio",
    ),
    (
        "directory is not configured",
        "El directorio no está configurado: guarda la URL y el DN base antes de probar",
    ),
    (
        "username and password are required",
        "Escribe el usuario y la contraseña",
    ),
    (
        "directory settings storage is not available",
        "El servidor no puede guardar la configuración del directorio (almacenamiento no disponible)",
    ),
    (
        "bind_password required when url or bind_dn changes",
        BIND_PASSWORD_REQUIRED,
    ),
    (
        "url must be ldaps://",
        "La URL debe ser ldaps://host[:puerto], o ldap://host[:puerto] con StartTLS",
    ),
    ("plain ldap:// requires start_tls", crate::ldap::PLAIN_LDAP),
    (
        "user_filter must contain {username}",
        "El filtro de usuario debe contener {username}",
    ),
    (
        "ca_pem must contain a PEM certificate",
        "La CA debe contener un certificado en formato PEM",
    ),
    (
        "session_hours must be between 1 and 720",
        crate::ldap::HOURS_INVALID,
    ),
    (
        "base_dn is required when enabled",
        "El DN base es obligatorio para habilitar el directorio",
    ),
    (
        "admin_group_dn or viewer_group_dn is required when enabled",
        "Indica al menos un grupo (administradores o lectores) para habilitar el directorio",
    ),
    (
        "invalid JSON body",
        "Petición no válida: JSON incorrecto o campo desconocido",
    ),
    (
        "request body too large",
        "La petición es demasiado grande",
    ),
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
        Some(seconds) => format!(
            "Demasiados intentos fallidos: espera {} antes de volver a intentarlo",
            wait_text(seconds)
        ),
        None => LOCKED_OUT.to_string(),
    }
}

/// Spanish text for the API errors the login and directory screens know;
/// anything else stays raw.
pub fn map_error(raw: &str) -> String {
    if raw.contains("HTTP 429") || raw.contains("too many failed login attempts") {
        return locked_out_message(retry_after_seconds(raw));
    }
    if raw.contains("HTTP 403") && raw.contains("forbidden") {
        return VIEWER_HINT.to_string();
    }
    if let Some((_, detail)) = raw.split_once("directory test failed: ") {
        return format!("Falló la prueba del directorio: {detail}");
    }
    match KNOWN_ERRORS.iter().find(|(needle, _)| raw.contains(needle)) {
        Some((_, text)) => (*text).to_string(),
        None => raw.to_string(),
    }
}

/// `POST /api/auth/login`. The password is consumed and zeroed, together with
/// the copy inside the request body, before this returns.
pub fn login(
    base: &str,
    tls: &TlsConfig,
    username: &str,
    mut password: String,
) -> Result<(String, Session), String> {
    let body = login_body(username, &password);
    wipe(&mut password);
    let mut body = body?;
    let result = api::send_request(base, "", tls, "POST", LOGIN_PATH, Some(&body), TIMEOUT);
    wipe_passwords(&mut body);
    match result {
        // A 401 on login is always "bad credentials".
        Err(message) if message == api::UNAUTHORIZED_MESSAGE => {
            Err(INVALID_CREDENTIALS.to_string())
        }
        Err(message) => Err(map_error(&message)),
        Ok(bytes) => parse_login_response(&bytes),
    }
}

/// `GET /api/auth/me`. `Unauthorized` means the token is no longer valid; any
/// other error (for example a server without the endpoint) is `Other`.
pub fn fetch_me(base: &str, token: &str, tls: &TlsConfig) -> Result<Session, FetchError> {
    match api::send_request(base, token, tls, "GET", ME_PATH, None, TIMEOUT) {
        Ok(bytes) => parse_me(&bytes).map_err(FetchError::Other),
        Err(message) if message == api::UNAUTHORIZED_MESSAGE => Err(FetchError::Unauthorized),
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
    UseToken,
}

pub struct LoginForm {
    pub form: MiniForm,
    pub busy: bool,
    pub message: Option<LoginMessage>,
}

impl Default for LoginForm {
    fn default() -> Self {
        Self {
            form: MiniForm::new(vec![
                MiniField::text("Usuario", ""),
                MiniField::text("Contraseña", "").secret(),
            ]),
            busy: false,
            message: None,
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

    /// Marks the request as running and moves the credentials out; the form
    /// no longer holds the password.
    pub fn begin(&mut self) -> (String, String) {
        self.busy = true;
        self.message = None;
        let username = self.form.value(USER).trim().to_string();
        let password = std::mem::take(&mut self.form.fields[PASSWORD].value);
        (username, password)
    }

    /// Ends a failed attempt: the password stays empty, the user stays typed.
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
        let field = &mut self.form.fields[PASSWORD];
        wipe(&mut field.value);
        field.edit.reset();
    }

    pub fn clear(&mut self) {
        for field in &mut self.form.fields {
            wipe(&mut field.value);
            field.edit.reset();
        }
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
        assert_eq!(login_body("  ", "x"), Err(USERNAME_REQUIRED.to_string()));
        assert_eq!(login_body("u", ""), Err(PASSWORD_REQUIRED.to_string()));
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
        assert_eq!(VIEWER_HINT, "Requiere rol Administrador");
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
            NOT_CONFIGURED
        );
        assert_eq!(
            map_error(&wrap(401, "invalid username or password")),
            INVALID_CREDENTIALS
        );
        assert_eq!(
            map_error(&wrap(403, "user is not in an allowed group")),
            NOT_IN_GROUP
        );
        assert_eq!(map_error(&wrap(403, "forbidden")), VIEWER_HINT);
        assert_eq!(map_error(&wrap(429, "locked")), LOCKED_OUT);
        assert_eq!(
            map_error(&wrap(
                400,
                "bind_password required when url or bind_dn changes"
            )),
            BIND_PASSWORD_REQUIRED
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
            crate::ldap::HOURS_INVALID
        );
        assert_eq!(
            map_error(&wrap(400, "plain ldap:// requires start_tls; x")),
            crate::ldap::PLAIN_LDAP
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
            LOCKED_OUT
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
        assert_eq!(form.message.as_ref().unwrap().text, USERNAME_REQUIRED);
        assert_eq!(form.form.active, USER);
        type_text(&mut form, "lf");
        assert_eq!(form.message, None);
        assert_eq!(press(&mut form, "enter"), LoginAction::Changed);
        assert_eq!(form.message.as_ref().unwrap().text, PASSWORD_REQUIRED);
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
        form.fail(INVALID_CREDENTIALS);
        assert!(!form.busy);
        assert_eq!(form.form.value(USER), "lf");
        assert_eq!(form.form.value(PASSWORD), "");
        assert_eq!(form.form.active, PASSWORD);
        assert_eq!(form.message.as_ref().unwrap().text, INVALID_CREDENTIALS);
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
            USERNAME_REQUIRED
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
                INVALID_CREDENTIALS,
            ),
            (
                "403 Forbidden",
                r#"{"error":"user is not in an allowed group"}"#,
                NOT_IN_GROUP,
            ),
            (
                "503 Service Unavailable",
                r#"{"error":"directory login is not configured"}"#,
                NOT_CONFIGURED,
            ),
            (
                "429 Too Many Requests",
                r#"{"error":"too many failed login attempts; try again later"}"#,
                LOCKED_OUT,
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
        assert_eq!(map_error(&err), INVALID_CREDENTIALS);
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
        assert_eq!(err, VIEWER_HINT);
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
}
