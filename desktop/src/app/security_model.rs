//! Scoped API tokens, active sessions and admin audit trail for Ajustes:
//! pure form state, validation, payloads, labels, copy/confirm transitions,
//! secret-shown-once state and generation-guarded transitions. No GPUI types.

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use serde_json::{json, Value};

use crate::api;
use crate::auth;
use crate::backup::wipe;
use crate::format;
use crate::i18n;
use crate::text_edit::EditState;

pub const NAME_FIELD: usize = 0;
pub const EXPIRY_FIELD: usize = 1;
pub const FIELD_COUNT: usize = 2;
/// Verification-code field of the MFA subsection.
pub const MFA_CODE_FIELD: usize = 2;
/// Account-password field for MFA confirm/disable re-authentication.
pub const MFA_PASSWORD_FIELD: usize = 3;
pub const MAX_NAME_RUNES: usize = 100;
pub const MAX_EXPIRY_DAYS: i64 = 3650;
pub const SCOPES: [&str; 2] = ["read", "admin"];
pub const DEFAULT_SCOPE: &str = "read";
pub const DEFAULT_EXPIRY_DAYS: &str = "0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Bad,
    Muted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenForm {
    pub name: String,
    pub scope: String,
    pub expiry_days: String,
    pub name_edit: EditState,
    pub expiry_edit: EditState,
}

impl Default for TokenForm {
    fn default() -> Self {
        Self::new()
    }
}

impl TokenForm {
    pub fn new() -> Self {
        Self {
            name: String::new(),
            scope: DEFAULT_SCOPE.to_string(),
            expiry_days: DEFAULT_EXPIRY_DAYS.to_string(),
            name_edit: EditState::default(),
            expiry_edit: EditState::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenErrors {
    pub name: Option<&'static str>,
    pub scope: Option<&'static str>,
    pub expiry_days: Option<&'static str>,
}

impl TokenErrors {
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.scope.is_none() && self.expiry_days.is_none()
    }
}

fn parse_expiry_days(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let days = raw.parse::<i64>().ok()?;
    (0..=MAX_EXPIRY_DAYS).contains(&days).then_some(days)
}

pub fn validate_token_form(form: &TokenForm) -> TokenErrors {
    let mut errors = TokenErrors::default();
    let name = form.name.trim();
    let runes = name.chars().count();
    if runes == 0 || runes > MAX_NAME_RUNES {
        errors.name = Some("security.err.name");
    }
    if !SCOPES.contains(&form.scope.trim()) {
        errors.scope = Some("security.err.scope");
    }
    if parse_expiry_days(&form.expiry_days).is_none() {
        errors.expiry_days = Some("security.err.expiry");
    }
    errors
}

#[derive(Debug, Clone, PartialEq)]
pub struct TokenPayload {
    pub ok: bool,
    pub errors: TokenErrors,
    pub body: Value,
}

/// Validation result plus the `POST /api/auth/tokens` body. Expiry days turn
/// into an RFC 3339 instant from `now`; 0 omits `expires_at` (never expires).
pub fn build_token_payload(form: &TokenForm, now: DateTime<Utc>) -> TokenPayload {
    let errors = validate_token_form(form);
    let mut body = serde_json::Map::new();
    body.insert("name".to_string(), json!(form.name.trim()));
    body.insert("scope".to_string(), json!(form.scope.trim()));
    if let Some(days) = parse_expiry_days(&form.expiry_days).filter(|days| *days > 0) {
        let expires = now + ChronoDuration::days(days);
        body.insert(
            "expires_at".to_string(),
            json!(expires.to_rfc3339_opts(SecondsFormat::Secs, true)),
        );
    }
    TokenPayload {
        ok: errors.is_empty(),
        errors,
        body: Value::Object(body),
    }
}

pub fn scope_label(scope: &str) -> String {
    match scope.trim() {
        "read" => i18n::t("security.scope_read").to_string(),
        "admin" => i18n::t("security.scope_admin").to_string(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TokenState {
    #[default]
    Active,
    Revoked,
    Expired,
}

impl TokenState {
    pub fn label(self) -> &'static str {
        match self {
            TokenState::Active => i18n::t("security.token_state_active"),
            TokenState::Revoked => i18n::t("security.token_state_revoked"),
            TokenState::Expired => i18n::t("security.token_state_expired"),
        }
    }

    pub fn level(self) -> Level {
        match self {
            TokenState::Active => Level::Ok,
            TokenState::Revoked => Level::Bad,
            TokenState::Expired => Level::Warn,
        }
    }
}

pub fn token_state(token: &api::AuthToken, now: DateTime<Utc>) -> TokenState {
    let revoked = token
        .revoked_at
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    if revoked {
        return TokenState::Revoked;
    }
    if let Some(raw) = token
        .expires_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if let Ok(time) = DateTime::parse_from_rfc3339(raw) {
            if time.with_timezone(&Utc) <= now {
                return TokenState::Expired;
            }
        }
    }
    TokenState::Active
}

fn dash() -> String {
    i18n::t("security.token_dash").to_string()
}

fn format_or_dash(value: Option<&str>) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => format::format_exact(value),
        None => dash(),
    }
}

fn format_or_never(value: Option<&str>) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => format::format_exact(value),
        None => i18n::t("security.token_never_expires").to_string(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenRow {
    pub name: String,
    pub scope: String,
    pub created: String,
    pub expires: String,
    pub last_used: String,
    pub state: TokenState,
    pub state_label: String,
}

pub fn token_row(token: &api::AuthToken, now: DateTime<Utc>) -> TokenRow {
    let state = token_state(token, now);
    let name = token.name.trim();
    TokenRow {
        name: if name.is_empty() {
            dash()
        } else {
            name.to_string()
        },
        scope: scope_label(&token.scope),
        created: format_or_dash(Some(&token.created_at)),
        expires: format_or_never(token.expires_at.as_deref()),
        last_used: format_or_never(token.last_used_at.as_deref()),
        state,
        state_label: state.label().to_string(),
    }
}

fn session_shown_user(session: &api::AuthSession) -> String {
    let display = session.display_name.trim();
    if !display.is_empty() {
        return display.to_string();
    }
    let username = session.username.trim();
    if !username.is_empty() {
        return username.to_string();
    }
    session.id.clone()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionRow {
    pub user: String,
    pub role: String,
    pub created: String,
    pub expires: String,
    pub last_seen: String,
    pub current: bool,
}

pub fn session_row(session: &api::AuthSession) -> SessionRow {
    SessionRow {
        user: session_shown_user(session),
        role: auth::Role::parse(&session.role).label().to_string(),
        created: format_or_dash(Some(&session.created_at)),
        expires: format_or_never(session.expires_at.as_deref()),
        last_seen: format_or_dash(session.last_seen_at.as_deref()),
        current: session.current,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditRow {
    pub at: String,
    pub actor: String,
    pub method: String,
    pub path: String,
    pub status: String,
}

pub fn audit_row(entry: &api::AuditEntry) -> AuditRow {
    let at = entry.at.trim();
    let actor = entry.actor.trim();
    let method = entry.method.trim();
    let path = entry.path.trim();
    AuditRow {
        at: if at.is_empty() {
            dash()
        } else {
            format::format_exact_detail(at)
        },
        actor: if actor.is_empty() {
            dash()
        } else {
            actor.to_string()
        },
        method: if method.is_empty() {
            dash()
        } else {
            method.to_ascii_uppercase()
        },
        path: if path.is_empty() {
            dash()
        } else {
            path.to_string()
        },
        status: if entry.status > 0 {
            entry.status.to_string()
        } else {
            dash()
        },
    }
}

pub fn status_level(status: i64) -> Level {
    match status {
        200..=399 => Level::Ok,
        400..=499 => Level::Warn,
        500..=599 => Level::Bad,
        _ => Level::Muted,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecurityConfirm {
    RotateToken(String),
    RevokeToken(String),
    RevokeSession(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityMessage {
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretReveal {
    pub token_id: String,
    pub name: String,
    pub secret: String,
    pub copied: bool,
}

/// MFA applies only to directory (LDAP) login sessions.
pub fn mfa_available(method: auth::Method) -> bool {
    method == auth::Method::Ldap
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MfaPhase {
    Unknown,
    NotEnrolled,
    Pending,
    Enrolled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfaEnrollmentReveal {
    pub secret: String,
    pub otpauth_uri: String,
    pub recovery_codes: Vec<String>,
    pub secret_copied: bool,
    pub uri_copied: bool,
    pub codes_copied: bool,
}

impl MfaEnrollmentReveal {
    pub fn recovery_codes_text(&self) -> String {
        self.recovery_codes.join("\n")
    }
}

/// The server invalidates every session when MFA is confirmed or disabled.
pub fn mfa_confirm_ends_session(result: &Result<api::MfaEnrolled, String>) -> bool {
    matches!(result, Ok(reply) if reply.enrolled)
}

pub fn mfa_disable_ends_session(result: &Result<api::MfaEnrolled, String>) -> bool {
    matches!(result, Ok(reply) if !reply.enrolled)
}

pub fn mfa_session_changed_notice() -> &'static str {
    i18n::t("security.mfa_session_changed")
}

/// Localized error for an MFA endpoint failure; unknown details keep the
/// generic MFA wrapper.
pub fn map_mfa_error(error: &str) -> String {
    if error.contains("HTTP 429") || error.contains("too many failed attempts") {
        auth::map_error(error)
    } else if error.contains(auth::SERVER_INVALID_CREDENTIALS) {
        auth::invalid_credentials().to_string()
    } else if error.contains("mfa requires a directory session") {
        i18n::t("security.mfa_unavailable").to_string()
    } else if error.contains("mfa is already enrolled") {
        i18n::t("security.mfa_err_already").to_string()
    } else if error.contains("invalid code") {
        i18n::t("security.mfa_err_invalid_code").to_string()
    } else if error.contains("no pending enrollment") {
        i18n::t("security.mfa_err_no_pending").to_string()
    } else if error.contains("mfa is not enrolled") {
        i18n::t("security.mfa_err_not_enrolled").to_string()
    } else {
        i18n::t_fmt("security.mfa_err_failed", &[("error", error)])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfaState {
    pub status: Option<api::MfaStatus>,
    pub loading: bool,
    pub error: Option<String>,
    pub busy: bool,
    pub reveal: Option<MfaEnrollmentReveal>,
    pub code: String,
    pub code_edit: EditState,
    pub password: String,
    pub password_edit: EditState,
    pub message: Option<SecurityMessage>,
    generation: u64,
    action_generation: u64,
}

impl Default for MfaState {
    fn default() -> Self {
        Self::new()
    }
}

impl MfaState {
    pub fn new() -> Self {
        Self {
            status: None,
            loading: false,
            error: None,
            busy: false,
            reveal: None,
            code: String::new(),
            code_edit: EditState::default(),
            password: String::new(),
            password_edit: EditState::default(),
            message: None,
            generation: 0,
            action_generation: 0,
        }
    }

    pub fn phase(&self) -> MfaPhase {
        match &self.status {
            Some(status) if status.enrolled => MfaPhase::Enrolled,
            Some(status) if status.pending => MfaPhase::Pending,
            Some(_) => MfaPhase::NotEnrolled,
            None => MfaPhase::Unknown,
        }
    }

    pub fn input_visible(&self) -> bool {
        matches!(self.phase(), MfaPhase::Pending | MfaPhase::Enrolled)
    }

    fn clear_code(&mut self) {
        wipe(&mut self.code);
        self.code_edit.reset();
    }

    fn clear_password(&mut self) {
        wipe(&mut self.password);
        self.password_edit.reset();
    }

    pub fn edited(&mut self) {
        self.message = None;
    }

    pub fn start_status_load(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.error = None;
        self.generation
    }

    pub fn finish_status_load(
        &mut self,
        generation: u64,
        result: Result<api::MfaStatus, String>,
    ) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(status) => {
                if !status.pending {
                    self.reveal = None;
                }
                self.status = Some(status);
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
    }

    pub fn abort_status_load(&mut self, generation: u64) {
        if generation == self.generation {
            self.loading = false;
        }
    }

    fn start_action(&mut self) -> Option<u64> {
        if self.busy || self.loading {
            return None;
        }
        self.action_generation = self.action_generation.wrapping_add(1);
        self.busy = true;
        self.message = None;
        Some(self.action_generation)
    }

    pub fn start_enroll(&mut self) -> Option<u64> {
        self.start_action()
    }

    pub fn finish_enroll(
        &mut self,
        generation: u64,
        result: Result<api::MfaEnrollment, String>,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.busy = false;
        match result {
            Ok(enrollment) => {
                self.status = Some(api::MfaStatus {
                    enrolled: false,
                    pending: true,
                });
                self.reveal = Some(MfaEnrollmentReveal {
                    secret: enrollment.secret,
                    otpauth_uri: enrollment.otpauth_uri,
                    recovery_codes: enrollment.recovery_codes,
                    secret_copied: false,
                    uri_copied: false,
                    codes_copied: false,
                });
                self.error = None;
                self.clear_code();
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: i18n::t("security.mfa_enroll_started").to_string(),
                });
            }
            Err(error) => {
                self.message = Some(SecurityMessage {
                    ok: false,
                    text: map_mfa_error(&error),
                });
            }
        }
        true
    }

    fn validate_password(&self) -> Result<(), &'static str> {
        if self.password.is_empty() {
            return Err(auth::password_required());
        }
        Ok(())
    }

    pub fn prepare_confirm(&mut self) -> Result<Option<(u64, String, String)>, &'static str> {
        if self.busy || self.loading {
            return Ok(None);
        }
        let code = auth::validate_mfa_code(&self.code)?;
        self.validate_password()?;
        let Some(generation) = self.start_action() else {
            return Ok(None);
        };
        let password = std::mem::take(&mut self.password);
        self.clear_code();
        self.clear_password();
        Ok(Some((generation, code, password)))
    }

    pub fn prepare_disable(&mut self) -> Result<Option<(u64, String, String)>, &'static str> {
        if self.busy || self.loading {
            return Ok(None);
        }
        let code = auth::validate_mfa_code(&self.code)?;
        self.validate_password()?;
        let Some(generation) = self.start_action() else {
            return Ok(None);
        };
        let password = std::mem::take(&mut self.password);
        self.clear_code();
        self.clear_password();
        Ok(Some((generation, code, password)))
    }

    pub fn finish_confirm(
        &mut self,
        generation: u64,
        result: Result<api::MfaEnrolled, String>,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.busy = false;
        match result {
            Ok(reply) if reply.enrolled => {
                self.status = Some(api::MfaStatus {
                    enrolled: true,
                    pending: false,
                });
                self.reveal = None;
                self.error = None;
                self.clear_code();
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: i18n::t("security.mfa_enabled").to_string(),
                });
            }
            Ok(_) => {
                self.message = Some(SecurityMessage {
                    ok: false,
                    text: i18n::t("security.mfa_err_unexpected").to_string(),
                });
            }
            Err(error) => {
                self.message = Some(SecurityMessage {
                    ok: false,
                    text: map_mfa_error(&error),
                });
            }
        }
        true
    }

    pub fn finish_disable(
        &mut self,
        generation: u64,
        result: Result<api::MfaEnrolled, String>,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.busy = false;
        match result {
            Ok(reply) if !reply.enrolled => {
                self.status = Some(api::MfaStatus {
                    enrolled: false,
                    pending: false,
                });
                self.reveal = None;
                self.error = None;
                self.clear_code();
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: i18n::t("security.mfa_disabled").to_string(),
                });
            }
            Ok(_) => {
                self.message = Some(SecurityMessage {
                    ok: false,
                    text: i18n::t("security.mfa_err_unexpected").to_string(),
                });
            }
            Err(error) => {
                self.message = Some(SecurityMessage {
                    ok: false,
                    text: map_mfa_error(&error),
                });
            }
        }
        true
    }

    pub fn abort_action(&mut self, generation: u64) {
        if generation == self.action_generation {
            self.busy = false;
        }
    }

    pub fn set_code_error(&mut self, key: &'static str) {
        self.message = Some(SecurityMessage {
            ok: false,
            text: i18n::t(key).to_string(),
        });
    }

    pub fn mark_secret_copied(&mut self) {
        if let Some(reveal) = self.reveal.as_mut() {
            reveal.secret_copied = true;
        }
    }

    pub fn mark_uri_copied(&mut self) {
        if let Some(reveal) = self.reveal.as_mut() {
            reveal.uri_copied = true;
        }
    }

    pub fn mark_codes_copied(&mut self) {
        if let Some(reveal) = self.reveal.as_mut() {
            reveal.codes_copied = true;
        }
    }

    pub fn dismiss_reveal(&mut self) {
        self.reveal = None;
    }

    /// Leaving Ajustes drops transient MFA state and secrets.
    pub fn leave(&mut self) {
        self.loading = false;
        self.busy = false;
        self.error = None;
        self.message = None;
        self.reveal = None;
        self.clear_code();
        self.clear_password();
        self.generation = self.generation.wrapping_add(1);
        self.action_generation = self.action_generation.wrapping_add(1);
    }
}

pub fn token_created_message(name: &str) -> String {
    i18n::t_fmt("security.token_created", &[("name", name)])
}

pub fn token_rotated_message(name: &str) -> String {
    i18n::t_fmt("security.token_rotated", &[("name", name)])
}

pub fn token_revoked_message(name: &str) -> String {
    i18n::t_fmt("security.token_revoked", &[("name", name)])
}

pub fn session_revoked_message(user: &str) -> String {
    i18n::t_fmt("security.session_revoked", &[("user", user)])
}

pub fn create_failed_message(error: &str) -> String {
    i18n::t_fmt("security.create_failed", &[("error", error)])
}

pub fn rotate_failed_message(error: &str) -> String {
    i18n::t_fmt("security.rotate_failed", &[("error", error)])
}

pub fn revoke_token_failed_message(error: &str) -> String {
    i18n::t_fmt("security.revoke_token_failed", &[("error", error)])
}

pub fn revoke_session_failed_message(error: &str) -> String {
    i18n::t_fmt("security.revoke_session_failed", &[("error", error)])
}

fn is_forbidden(error: &str) -> bool {
    error == auth::viewer_hint()
}

/// Maps a rotate failure: 409 already revoked and 404 missing become localized
/// reasons; anything else keeps its server detail.
pub fn map_rotate_error(error: &str) -> String {
    if error.contains("HTTP 409") {
        i18n::t("security.err.rotate_revoked").to_string()
    } else if error.contains("HTTP 404") {
        i18n::t("security.err.not_found").to_string()
    } else {
        error.to_string()
    }
}

/// Maps a revoke failure: a 404 becomes the localized "no longer exists".
pub fn map_revoke_error(error: &str) -> String {
    if error.contains("HTTP 404") {
        i18n::t("security.err.not_found").to_string()
    } else {
        error.to_string()
    }
}

pub struct SecurityState {
    pub tokens: Option<Vec<api::AuthToken>>,
    pub tokens_error: Option<String>,
    pub tokens_loading: bool,
    tokens_generation: u64,
    pub sessions: Option<Vec<api::AuthSession>>,
    pub sessions_error: Option<String>,
    pub sessions_loading: bool,
    sessions_generation: u64,
    pub audit: Option<Vec<api::AuditEntry>>,
    pub audit_has_more: bool,
    pub audit_error: Option<String>,
    pub audit_loading: bool,
    audit_generation: u64,
    pub form: TokenForm,
    pub form_errors: TokenErrors,
    pub focused_field: Option<usize>,
    pub creating: bool,
    create_generation: u64,
    pub action_busy: bool,
    action_generation: u64,
    pub confirm: Option<SecurityConfirm>,
    pub secret: Option<SecretReveal>,
    pub message: Option<SecurityMessage>,
    pub mfa: MfaState,
    pub denied: bool,
}

impl Default for SecurityState {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityState {
    pub fn new() -> Self {
        Self {
            tokens: None,
            tokens_error: None,
            tokens_loading: false,
            tokens_generation: 0,
            sessions: None,
            sessions_error: None,
            sessions_loading: false,
            sessions_generation: 0,
            audit: None,
            audit_has_more: false,
            audit_error: None,
            audit_loading: false,
            audit_generation: 0,
            form: TokenForm::new(),
            form_errors: TokenErrors::default(),
            focused_field: None,
            creating: false,
            create_generation: 0,
            action_busy: false,
            action_generation: 0,
            confirm: None,
            secret: None,
            message: None,
            mfa: MfaState::new(),
            denied: false,
        }
    }

    fn note_failure(&mut self, error: &str) {
        if is_forbidden(error) {
            self.denied = true;
            self.secret = None;
        }
    }

    pub fn start_tokens_load(&mut self) -> u64 {
        self.tokens_generation = self.tokens_generation.wrapping_add(1);
        self.tokens_loading = true;
        self.tokens_error = None;
        self.tokens_generation
    }

    pub fn finish_tokens_load(
        &mut self,
        generation: u64,
        result: Result<Vec<api::AuthToken>, String>,
    ) {
        if generation != self.tokens_generation {
            return;
        }
        self.tokens_loading = false;
        match result {
            Ok(tokens) => {
                self.tokens = Some(tokens);
                self.tokens_error = None;
            }
            Err(error) => {
                self.note_failure(&error);
                self.tokens_error = Some(error);
            }
        }
    }

    pub fn abort_tokens_load(&mut self, generation: u64) {
        if generation == self.tokens_generation {
            self.tokens_loading = false;
        }
    }

    pub fn start_sessions_load(&mut self) -> u64 {
        self.sessions_generation = self.sessions_generation.wrapping_add(1);
        self.sessions_loading = true;
        self.sessions_error = None;
        self.sessions_generation
    }

    pub fn finish_sessions_load(
        &mut self,
        generation: u64,
        result: Result<Vec<api::AuthSession>, String>,
    ) {
        if generation != self.sessions_generation {
            return;
        }
        self.sessions_loading = false;
        match result {
            Ok(sessions) => {
                self.sessions = Some(sessions);
                self.sessions_error = None;
            }
            Err(error) => {
                self.note_failure(&error);
                self.sessions_error = Some(error);
            }
        }
    }

    pub fn abort_sessions_load(&mut self, generation: u64) {
        if generation == self.sessions_generation {
            self.sessions_loading = false;
        }
    }

    pub fn start_audit_refresh(&mut self) -> u64 {
        self.audit_generation = self.audit_generation.wrapping_add(1);
        self.audit_loading = true;
        self.audit_error = None;
        self.audit_generation
    }

    pub fn finish_audit_refresh(
        &mut self,
        generation: u64,
        result: Result<api::AuditPage, String>,
    ) {
        if generation != self.audit_generation {
            return;
        }
        self.audit_loading = false;
        match result {
            Ok(page) => {
                self.audit = Some(page.entries);
                self.audit_has_more = page.has_more;
                self.audit_error = None;
            }
            Err(error) => {
                self.note_failure(&error);
                self.audit_error = Some(error);
            }
        }
    }

    pub fn abort_audit_load(&mut self, generation: u64) {
        if generation == self.audit_generation {
            self.audit_loading = false;
        }
    }

    /// Cursor for the next audit page: the oldest loaded entry id.
    pub fn audit_before_id(&self) -> Option<String> {
        let entries = self.audit.as_ref()?;
        entries.iter().rev().find_map(|entry| {
            let id = entry.id.trim();
            (!id.is_empty()).then(|| id.to_string())
        })
    }

    pub fn start_audit_more(&mut self) -> Option<u64> {
        if !self.audit_has_more || self.audit_loading || self.audit_before_id().is_none() {
            return None;
        }
        self.audit_generation = self.audit_generation.wrapping_add(1);
        self.audit_loading = true;
        self.audit_error = None;
        Some(self.audit_generation)
    }

    pub fn finish_audit_more(&mut self, generation: u64, result: Result<api::AuditPage, String>) {
        if generation != self.audit_generation {
            return;
        }
        self.audit_loading = false;
        match result {
            Ok(page) => {
                let entries = self.audit.get_or_insert_with(Vec::new);
                for entry in page.entries {
                    let seen = !entry.id.trim().is_empty()
                        && entries.iter().any(|existing| existing.id == entry.id);
                    if !seen {
                        entries.push(entry);
                    }
                }
                self.audit_has_more = page.has_more;
                self.audit_error = None;
            }
            Err(error) => {
                self.note_failure(&error);
                self.audit_error = Some(error);
            }
        }
    }

    pub fn start_create(&mut self) -> Option<u64> {
        if self.creating || self.action_busy {
            return None;
        }
        self.create_generation = self.create_generation.wrapping_add(1);
        self.creating = true;
        self.message = None;
        self.form_errors = TokenErrors::default();
        self.confirm = None;
        Some(self.create_generation)
    }

    pub fn finish_create(
        &mut self,
        generation: u64,
        result: Result<api::TokenSecret, String>,
    ) -> bool {
        if generation != self.create_generation {
            return false;
        }
        self.creating = false;
        match result {
            Ok(reply) => {
                let mut token = reply.token;
                let name = if !token.name.trim().is_empty() {
                    token.name.trim().to_string()
                } else if !token.id.trim().is_empty() {
                    token.id.clone()
                } else {
                    self.form.name.trim().to_string()
                };
                if token.name.trim().is_empty() {
                    token.name = name.clone();
                }
                if let Some(tokens) = self.tokens.as_mut() {
                    if let Some(existing) = tokens.iter_mut().find(|item| item.id == token.id) {
                        *existing = token.clone();
                    } else {
                        tokens.insert(0, token.clone());
                    }
                }
                self.form_errors = TokenErrors::default();
                self.secret = Some(SecretReveal {
                    token_id: token.id.clone(),
                    name: name.clone(),
                    secret: reply.secret,
                    copied: false,
                });
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: token_created_message(&name),
                });
            }
            Err(error) => {
                self.note_failure(&error);
                let text = if is_forbidden(&error) {
                    error
                } else {
                    create_failed_message(&error)
                };
                self.message = Some(SecurityMessage { ok: false, text });
            }
        }
        true
    }

    pub fn abort_create(&mut self, generation: u64) {
        if generation == self.create_generation {
            self.creating = false;
        }
    }

    pub fn start_action(&mut self) -> Option<u64> {
        if self.action_busy || self.creating {
            return None;
        }
        self.action_generation = self.action_generation.wrapping_add(1);
        self.action_busy = true;
        self.message = None;
        self.confirm = None;
        Some(self.action_generation)
    }

    pub fn finish_rotate(
        &mut self,
        generation: u64,
        result: Result<api::TokenSecret, String>,
        fallback_id: &str,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.action_busy = false;
        match result {
            Ok(reply) => {
                let mut token = reply.token;
                let fallback = fallback_id.trim();
                if token.id.trim().is_empty() {
                    token.id = fallback.to_string();
                }
                let name = if !token.name.trim().is_empty() {
                    token.name.trim().to_string()
                } else if !token.id.trim().is_empty() {
                    token.id.clone()
                } else {
                    fallback.to_string()
                };
                if token.name.trim().is_empty() {
                    token.name = name.clone();
                }
                if let Some(tokens) = self.tokens.as_mut() {
                    if let Some(existing) = tokens.iter_mut().find(|item| item.id == token.id) {
                        *existing = token.clone();
                    } else {
                        tokens.insert(0, token.clone());
                    }
                }
                self.form_errors = TokenErrors::default();
                self.secret = Some(SecretReveal {
                    token_id: token.id.clone(),
                    name: name.clone(),
                    secret: reply.secret,
                    copied: false,
                });
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: token_rotated_message(&name),
                });
            }
            Err(error) => {
                self.note_failure(&error);
                let text = if is_forbidden(&error) {
                    error
                } else {
                    let mapped = map_rotate_error(&error);
                    if error.contains("HTTP 409") || error.contains("HTTP 404") {
                        mapped
                    } else {
                        rotate_failed_message(&mapped)
                    }
                };
                self.message = Some(SecurityMessage { ok: false, text });
            }
        }
        true
    }

    pub fn finish_revoke_token(
        &mut self,
        generation: u64,
        result: Result<api::AuthToken, String>,
        fallback_id: &str,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.action_busy = false;
        match result {
            Ok(mut token) => {
                if token.id.trim().is_empty() {
                    token.id = fallback_id.trim().to_string();
                }
                let id = token.id.clone();
                let name = if !token.name.trim().is_empty() {
                    token.name.trim().to_string()
                } else {
                    id.clone()
                };
                if token.name.trim().is_empty() {
                    token.name = name.clone();
                }
                if let Some(tokens) = self.tokens.as_mut() {
                    if let Some(existing) = tokens.iter_mut().find(|item| item.id == id) {
                        *existing = token;
                    } else {
                        tokens.push(token);
                    }
                }
                if self
                    .secret
                    .as_ref()
                    .is_some_and(|secret| secret.token_id == id)
                {
                    self.secret = None;
                }
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: token_revoked_message(&name),
                });
            }
            Err(error) => {
                self.note_failure(&error);
                let text = if is_forbidden(&error) {
                    error
                } else {
                    let mapped = map_revoke_error(&error);
                    if error.contains("HTTP 404") {
                        mapped
                    } else {
                        revoke_token_failed_message(&mapped)
                    }
                };
                self.message = Some(SecurityMessage { ok: false, text });
            }
        }
        true
    }

    pub fn finish_revoke_session(
        &mut self,
        generation: u64,
        result: Result<(), String>,
        id: &str,
    ) -> bool {
        if generation != self.action_generation {
            return false;
        }
        self.action_busy = false;
        match result {
            Ok(()) => {
                let user = self
                    .sessions
                    .as_ref()
                    .and_then(|sessions| sessions.iter().find(|session| session.id == id))
                    .map(session_shown_user)
                    .unwrap_or_else(|| id.to_string());
                if let Some(sessions) = self.sessions.as_mut() {
                    sessions.retain(|session| session.id != id);
                }
                self.message = Some(SecurityMessage {
                    ok: true,
                    text: session_revoked_message(&user),
                });
            }
            Err(error) => {
                self.note_failure(&error);
                let text = if is_forbidden(&error) {
                    error
                } else {
                    let mapped = map_revoke_error(&error);
                    if error.contains("HTTP 404") {
                        mapped
                    } else {
                        revoke_session_failed_message(&mapped)
                    }
                };
                self.message = Some(SecurityMessage { ok: false, text });
            }
        }
        true
    }

    pub fn abort_action(&mut self, generation: u64) {
        if generation == self.action_generation {
            self.action_busy = false;
        }
    }

    pub fn apply_form_errors(&mut self, errors: TokenErrors) {
        self.form_errors = errors;
        self.message = None;
    }

    pub fn edited(&mut self, slot: usize) {
        self.message = None;
        match slot {
            NAME_FIELD => self.form_errors.name = None,
            EXPIRY_FIELD => self.form_errors.expiry_days = None,
            MFA_CODE_FIELD | MFA_PASSWORD_FIELD => self.mfa.edited(),
            _ => {}
        }
    }

    pub fn set_scope(&mut self, scope: &str) -> bool {
        let scope = scope.trim();
        if !SCOPES.contains(&scope) {
            return false;
        }
        self.form.scope = scope.to_string();
        self.form_errors.scope = None;
        self.message = None;
        true
    }

    pub fn focus_field(&mut self, slot: Option<usize>) {
        self.focused_field = slot.filter(|slot| {
            *slot < FIELD_COUNT || *slot == MFA_CODE_FIELD || *slot == MFA_PASSWORD_FIELD
        });
    }

    pub fn blur(&mut self) {
        self.focused_field = None;
    }

    pub fn request_confirm(&mut self, confirm: SecurityConfirm) {
        self.confirm = Some(confirm);
        self.message = None;
    }

    pub fn clear_confirm(&mut self) {
        self.confirm = None;
    }

    pub fn confirm_matches(&self, confirm: &SecurityConfirm) -> bool {
        self.confirm.as_ref() == Some(confirm)
    }

    pub fn take_confirm_if(&mut self, confirm: &SecurityConfirm) -> bool {
        if self.confirm_matches(confirm) {
            self.confirm = None;
            true
        } else {
            false
        }
    }

    fn token_name(&self, id: &str) -> String {
        self.tokens
            .as_ref()
            .and_then(|tokens| tokens.iter().find(|token| token.id == id))
            .map(|token| {
                let name = token.name.trim();
                if name.is_empty() {
                    id.to_string()
                } else {
                    name.to_string()
                }
            })
            .unwrap_or_else(|| id.to_string())
    }

    fn session_user(&self, id: &str) -> String {
        self.sessions
            .as_ref()
            .and_then(|sessions| sessions.iter().find(|session| session.id == id))
            .map(session_shown_user)
            .unwrap_or_else(|| id.to_string())
    }

    pub fn confirm_prompt(&self) -> Option<String> {
        match self.confirm.as_ref()? {
            SecurityConfirm::RotateToken(id) => {
                let name = self.token_name(id);
                Some(i18n::t_fmt(
                    "security.token_rotate_prompt",
                    &[("name", &name)],
                ))
            }
            SecurityConfirm::RevokeToken(id) => {
                let name = self.token_name(id);
                Some(i18n::t_fmt(
                    "security.token_revoke_prompt",
                    &[("name", &name)],
                ))
            }
            SecurityConfirm::RevokeSession(id) => {
                let user = self.session_user(id);
                Some(i18n::t_fmt(
                    "security.session_revoke_prompt",
                    &[("user", &user)],
                ))
            }
        }
    }

    pub fn secret(&self) -> Option<&SecretReveal> {
        self.secret.as_ref()
    }

    pub fn mark_secret_copied(&mut self) {
        if let Some(secret) = self.secret.as_mut() {
            secret.copied = true;
        }
    }

    pub fn dismiss_secret(&mut self) {
        self.secret = None;
    }

    /// Leaving Ajustes drops transient focus, confirmation, notices and the
    /// one-time secret; cached lists stay. In-flight loads are ignored.
    pub fn leave(&mut self) {
        self.focused_field = None;
        self.confirm = None;
        self.message = None;
        self.secret = None;
        self.tokens_loading = false;
        self.sessions_loading = false;
        self.audit_loading = false;
        self.tokens_generation = self.tokens_generation.wrapping_add(1);
        self.sessions_generation = self.sessions_generation.wrapping_add(1);
        self.audit_generation = self.audit_generation.wrapping_add(1);
        self.mfa.leave();
    }

    /// Logout or session loss: drop everything, including edits and secrets.
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap()
    }

    fn token(id: &str, name: &str) -> api::AuthToken {
        api::AuthToken {
            id: id.to_string(),
            name: name.to_string(),
            scope: "read".to_string(),
            created_at: "2026-05-01T08:00:00Z".to_string(),
            expires_at: Some("2026-06-01T08:00:00Z".to_string()),
            revoked_at: None,
            last_used_at: None,
        }
    }

    fn session(id: &str, name: &str) -> api::AuthSession {
        api::AuthSession {
            id: id.to_string(),
            username: "jdoe".to_string(),
            display_name: name.to_string(),
            role: "admin".to_string(),
            created_at: "2026-05-01T08:00:00Z".to_string(),
            expires_at: Some("2026-06-01T20:00:00Z".to_string()),
            last_seen_at: Some("2026-05-01T09:00:00Z".to_string()),
            current: true,
        }
    }

    fn entry(id: &str) -> api::AuditEntry {
        api::AuditEntry {
            id: id.to_string(),
            at: "2026-05-03T08:00:00Z".to_string(),
            actor: "admin".to_string(),
            method: "post".to_string(),
            path: "/api/auth/tokens".to_string(),
            status: 201,
        }
    }

    #[test]
    fn form_defaults_validation_and_payload_expiry() {
        let mut form = TokenForm::new();
        assert_eq!(form, TokenForm::default());
        assert_eq!(form.name, "");
        assert_eq!(form.scope, "read");
        assert_eq!(form.expiry_days, "0");

        let errors = validate_token_form(&form);
        assert_eq!(errors.name, Some("security.err.name"));
        assert!(!errors.is_empty());

        for (name, ok) in [
            ("CI", true),
            ("  CI  ", true),
            (&"a".repeat(100), true),
            (&"é".repeat(100), true),
            (&"a".repeat(101), false),
            ("", false),
            ("   ", false),
        ] {
            form.name = name.to_string();
            assert_eq!(
                validate_token_form(&form).name.is_none(),
                ok,
                "name {name:?}"
            );
        }

        form.name = "  CI  ".to_string();
        form.scope = "admin".to_string();
        form.expiry_days = " 7 ".to_string();
        assert!(validate_token_form(&form).is_empty());
        let payload = build_token_payload(&form, now());
        assert!(payload.ok, "{:?}", payload.errors);
        assert_eq!(
            payload.body,
            json!({
                "name": "CI",
                "scope": "admin",
                "expires_at": "2026-06-08T12:00:00Z",
            })
        );

        form.expiry_days = "0".to_string();
        let payload = build_token_payload(&form, now());
        assert!(payload.ok);
        assert_eq!(payload.body, json!({"name": "CI", "scope": "admin"}));
        assert!(payload.body.get("expires_at").is_none());

        form.scope = "write".to_string();
        assert_eq!(
            validate_token_form(&form).scope,
            Some("security.err.scope")
        );
        form.scope = "read".to_string();

        for (raw, ok) in [
            ("0", true),
            ("1", true),
            ("3650", true),
            (" 30 ", true),
            ("-1", false),
            ("3651", false),
            ("abc", false),
            ("", false),
            ("1.5", false),
        ] {
            form.expiry_days = raw.to_string();
            assert_eq!(
                validate_token_form(&form).expiry_days.is_none(),
                ok,
                "expiry {raw:?}"
            );
        }
    }

    #[test]
    fn labels_format_tokens_sessions_and_audit() {
        assert_eq!(scope_label("read"), "lectura");
        assert_eq!(scope_label("admin"), "administrador");
        assert_eq!(scope_label("other"), "other");

        let active = token("1", "CI");
        assert_eq!(token_state(&active, now()), TokenState::Expired);
        assert_eq!(TokenState::Active.label(), "activo");
        assert_eq!(TokenState::Active.level(), Level::Ok);
        assert_eq!(TokenState::Expired.label(), "caducado");
        assert_eq!(TokenState::Expired.level(), Level::Warn);
        assert_eq!(TokenState::Revoked.label(), "revocado");
        assert_eq!(TokenState::Revoked.level(), Level::Bad);

        let mut future = token("1", "CI");
        future.expires_at = Some("2026-07-01T08:00:00Z".to_string());
        assert_eq!(token_state(&future, now()), TokenState::Active);
        let mut revoked = future.clone();
        revoked.revoked_at = Some("2026-05-03T08:00:00Z".to_string());
        assert_eq!(token_state(&revoked, now()), TokenState::Revoked);

        let row = token_row(&future, now());
        assert_eq!(row.name, "CI");
        assert_eq!(row.scope, "lectura");
        assert_eq!(row.created, format::format_exact("2026-05-01T08:00:00Z"));
        assert_eq!(row.expires, format::format_exact("2026-07-01T08:00:00Z"));
        assert_eq!(row.last_used, "nunca");
        assert_eq!(row.state, TokenState::Active);
        assert_eq!(row.state_label, "activo");

        let mut never = future.clone();
        never.created_at = String::new();
        never.expires_at = None;
        let row = token_row(&never, now());
        assert_eq!(row.created, "—");
        assert_eq!(row.expires, "nunca");
        assert_eq!(row.last_used, "nunca");

        let s = session("s-1", "Jane Doe");
        let row = session_row(&s);
        assert_eq!(row.user, "Jane Doe");
        assert_eq!(row.role, "Administrador");
        assert_eq!(row.created, format::format_exact("2026-05-01T08:00:00Z"));
        assert_eq!(row.expires, format::format_exact("2026-06-01T20:00:00Z"));
        assert_eq!(row.last_seen, format::format_exact("2026-05-01T09:00:00Z"));
        assert!(row.current);

        let mut viewer = s.clone();
        viewer.display_name = "  ".to_string();
        viewer.role = "viewer".to_string();
        viewer.expires_at = None;
        viewer.last_seen_at = None;
        viewer.created_at = String::new();
        viewer.current = false;
        let row = session_row(&viewer);
        assert_eq!(row.user, "jdoe");
        assert_eq!(row.role, "Lector");
        assert_eq!(row.created, "—");
        assert_eq!(row.expires, "nunca");
        assert_eq!(row.last_seen, "—");
        assert!(!row.current);

        let row = audit_row(&entry("9"));
        assert_eq!(row.at, format::format_exact_detail("2026-05-03T08:00:00Z"));
        assert_eq!(row.actor, "admin");
        assert_eq!(row.method, "POST");
        assert_eq!(row.path, "/api/auth/tokens");
        assert_eq!(row.status, "201");
        assert_eq!(status_level(201), Level::Ok);
        assert_eq!(status_level(302), Level::Ok);
        assert_eq!(status_level(404), Level::Warn);
        assert_eq!(status_level(503), Level::Bad);
        assert_eq!(status_level(0), Level::Muted);
        let mut blank = entry("10");
        blank.at = String::new();
        blank.actor = String::new();
        blank.method = String::new();
        blank.path = String::new();
        blank.status = 0;
        let row = audit_row(&blank);
        assert_eq!(row.at, "—");
        assert_eq!(row.actor, "—");
        assert_eq!(row.method, "—");
        assert_eq!(row.path, "—");
        assert_eq!(row.status, "—");
    }

    #[test]
    fn state_generation_guards_tokens_sessions_audit() {
        let mut state = SecurityState::new();
        let g1 = state.start_tokens_load();
        assert!(state.tokens_loading);
        let g2 = state.start_tokens_load();
        assert_ne!(g1, g2);
        assert_eq!(state.tokens_error, None);
        state.finish_tokens_load(g1, Ok(vec![token("1", "CI")]));
        assert!(state.tokens_loading, "stale load ignored");
        assert!(state.tokens.is_none());
        state.finish_tokens_load(g2, Ok(vec![token("1", "CI")]));
        assert!(!state.tokens_loading);
        assert_eq!(state.tokens.as_ref().unwrap().len(), 1);
        assert!(!state.denied);
        let g3 = state.start_tokens_load();
        state.finish_tokens_load(g3, Err("boom".into()));
        assert_eq!(state.tokens_error.as_deref(), Some("boom"));
        assert!(state.tokens.is_some(), "failed reload keeps tokens");
        let g4 = state.start_tokens_load();
        state.abort_tokens_load(g4);
        assert!(!state.tokens_loading);
        let g5 = state.start_tokens_load();
        state.finish_tokens_load(g5, Err(auth::viewer_hint().into()));
        assert!(state.denied);

        let s1 = state.start_sessions_load();
        let s2 = state.start_sessions_load();
        assert_ne!(s1, s2);
        state.finish_sessions_load(s1, Ok(vec![session("s-1", "Jane")]));
        assert!(state.sessions.is_none());
        state.finish_sessions_load(s2, Ok(vec![session("s-1", "Jane")]));
        assert_eq!(state.sessions.as_ref().unwrap().len(), 1);
        assert!(!state.sessions_loading);
        let s3 = state.start_sessions_load();
        state.abort_sessions_load(s3);
        assert!(!state.sessions_loading);

        let a1 = state.start_audit_refresh();
        let a2 = state.start_audit_refresh();
        assert_ne!(a1, a2);
        let first = api::AuditPage {
            entries: vec![entry("9"), entry("8")],
            has_more: true,
        };
        state.finish_audit_refresh(a1, Ok(first.clone()));
        assert!(state.audit.is_none(), "stale refresh ignored");
        state.finish_audit_refresh(a2, Ok(first));
        assert_eq!(state.audit.as_ref().unwrap().len(), 2);
        assert!(state.audit_has_more);
        assert_eq!(state.audit_before_id().as_deref(), Some("8"));

        let m1 = state.start_audit_more().expect("more is possible");
        assert!(state.audit_loading);
        state.finish_audit_more(
            m1,
            Ok(api::AuditPage {
                entries: vec![entry("8"), entry("7")],
                has_more: false,
            }),
        );
        assert!(!state.audit_loading);
        let ids: Vec<&str> = state
            .audit
            .as_ref()
            .unwrap()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, vec!["9", "8", "7"]);
        assert!(!state.audit_has_more);
        assert_eq!(state.audit_before_id().as_deref(), Some("7"));
        assert_eq!(state.start_audit_more(), None);

        let a3 = state.start_audit_refresh();
        state.finish_audit_refresh(
            a3,
            Ok(api::AuditPage {
                entries: vec![entry("9")],
                has_more: true,
            }),
        );
        let m2 = state.start_audit_more().unwrap();
        state.finish_audit_more(m2, Err("more failed".into()));
        assert_eq!(state.audit_error.as_deref(), Some("more failed"));
        assert_eq!(state.audit.as_ref().unwrap().len(), 1);
        let m3 = state.start_audit_more().unwrap();
        state.abort_audit_load(m3);
        assert!(!state.audit_loading);
    }

    #[test]
    fn state_create_rotate_revoke_and_secret_once() {
        let mut state = SecurityState::new();
        state.tokens = Some(vec![token("1", "CI")]);
        state.sessions = Some(vec![session("s-1", "Jane")]);

        let c1 = state.start_create().expect("first create starts");
        assert!(state.creating);
        assert_eq!(state.start_create(), None);
        assert_eq!(state.start_action(), None);
        let reply = api::TokenSecret {
            token: token("2", "New"),
            secret: "sqlaudit_pat_secret".into(),
        };
        assert!(!state.finish_create(c1 + 1, Ok(reply.clone())));
        assert!(state.creating, "stale create ignored");
        assert!(state.finish_create(c1, Ok(reply)));
        assert!(!state.creating);
        assert_eq!(state.tokens.as_ref().unwrap().len(), 2);
        assert_eq!(state.tokens.as_ref().unwrap()[0].id, "2");
        let secret = state.secret().unwrap();
        assert_eq!(secret.token_id, "2");
        assert_eq!(secret.name, "New");
        assert_eq!(secret.secret, "sqlaudit_pat_secret");
        assert!(!secret.copied);
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: true,
                text: "Token creado: New".into()
            })
        );
        state.mark_secret_copied();
        assert!(state.secret().unwrap().copied);
        state.dismiss_secret();
        assert!(state.secret.is_none());

        let failed = state.start_create().unwrap();
        state.finish_create(failed, Err("duplicate name".into()));
        assert!(!state.creating);
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "No se pudo crear el token: duplicate name".into()
            })
        );
        let aborted = state.start_create().unwrap();
        state.abort_create(aborted);
        assert!(!state.creating);

        let r1 = state.start_action().expect("first action starts");
        assert!(state.action_busy);
        assert_eq!(state.start_action(), None);
        let rotated = api::TokenSecret {
            token: token("1", "CI"),
            secret: "sqlaudit_pat_new".into(),
        };
        assert!(!state.finish_rotate(r1 + 1, Ok(rotated.clone()), "1"));
        assert!(state.action_busy, "stale rotate ignored");
        assert!(state.finish_rotate(r1, Ok(rotated), "1"));
        assert!(!state.action_busy);
        assert_eq!(state.secret().unwrap().secret, "sqlaudit_pat_new");
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: true,
                text: "Token rotado: CI".into()
            })
        );

        let r2 = state.start_action().unwrap();
        state.finish_rotate(
            r2,
            Err(
                "El plano de control devolvió HTTP 409 para /api/auth/tokens/1/rotate: revoked"
                    .into(),
            ),
            "1",
        );
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "El token ya está revocado y no se puede rotar".into()
            })
        );
        let r3 = state.start_action().unwrap();
        state.finish_rotate(r3, Err("boom".into()), "1");
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "No se pudo rotar el token: boom".into()
            })
        );
        let r4 = state.start_action().unwrap();
        state.finish_rotate(r4, Err("HTTP 404".into()), "1");
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "El token o la sesión ya no existe".into()
            })
        );

        // Revoking the token whose secret is on screen clears the secret.
        let revoke = state.start_action().unwrap();
        let mut revoked = token("1", "CI");
        revoked.revoked_at = Some("2026-06-01T12:00:00Z".into());
        assert!(state.finish_revoke_token(revoke, Ok(revoked), "1"));
        assert!(state.secret.is_none());
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: true,
                text: "Token revocado: CI".into()
            })
        );
        assert_eq!(
            state.tokens.as_ref().unwrap()[1].revoked_at.as_deref(),
            Some("2026-06-01T12:00:00Z")
        );
        let revoke = state.start_action().unwrap();
        state.finish_revoke_token(revoke, Err("boom".into()), "1");
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "No se pudo revocar el token: boom".into()
            })
        );

        let revoke = state.start_action().unwrap();
        assert!(state.finish_revoke_session(revoke, Ok(()), "s-1"));
        assert!(state.sessions.as_ref().unwrap().is_empty());
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: true,
                text: "Sesión revocada: Jane".into()
            })
        );
        let revoke = state.start_action().unwrap();
        state.finish_revoke_session(revoke, Err("boom".into()), "s-1");
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: "No se pudo revocar la sesión: boom".into()
            })
        );

        let forbidden = state.start_action().unwrap();
        state.finish_rotate(forbidden, Err(auth::viewer_hint().into()), "1");
        assert!(state.denied);
        assert_eq!(
            state.message,
            Some(SecurityMessage {
                ok: false,
                text: auth::viewer_hint().into()
            })
        );
        let aborted = state.start_action().unwrap();
        state.abort_action(aborted);
        assert!(!state.action_busy);
    }

    #[test]
    fn state_confirm_form_and_leave_transitions() {
        let mut state = SecurityState::new();
        state.tokens = Some(vec![token("1", "CI")]);
        state.sessions = Some(vec![session("s-1", "Jane")]);

        state.focus_field(Some(EXPIRY_FIELD));
        assert_eq!(state.focused_field, Some(EXPIRY_FIELD));
        state.focus_field(Some(99));
        assert_eq!(state.focused_field, None);
        state.focus_field(Some(NAME_FIELD));
        state.blur();
        assert_eq!(state.focused_field, None);

        state.apply_form_errors(TokenErrors {
            name: Some("security.err.name"),
            scope: Some("security.err.scope"),
            expiry_days: Some("security.err.expiry"),
        });
        state.message = Some(SecurityMessage {
            ok: false,
            text: "old".into(),
        });
        state.edited(NAME_FIELD);
        assert_eq!(state.form_errors.name, None);
        assert_eq!(state.form_errors.scope, Some("security.err.scope"));
        assert_eq!(state.message, None);
        state.edited(EXPIRY_FIELD);
        assert_eq!(state.form_errors.expiry_days, None);
        assert!(!state.set_scope("bogus"));
        assert_eq!(state.form.scope, "read");
        assert_eq!(state.form_errors.scope, Some("security.err.scope"));
        assert!(state.set_scope("admin"));
        assert_eq!(state.form.scope, "admin");
        assert_eq!(state.form_errors.scope, None);

        let rotate = SecurityConfirm::RotateToken("1".into());
        assert!(!state.confirm_matches(&rotate));
        assert_eq!(state.confirm_prompt(), None);
        state.request_confirm(rotate.clone());
        assert!(state.confirm_matches(&rotate));
        assert_eq!(
            state.confirm_prompt().as_deref(),
            Some("Pulsa de nuevo para rotar «CI». El token anterior dejará de funcionar.")
        );
        assert!(!state.take_confirm_if(&SecurityConfirm::RevokeToken("1".into())));
        assert!(state.take_confirm_if(&rotate));
        assert!(!state.confirm_matches(&rotate));

        let revoke_session = SecurityConfirm::RevokeSession("s-1".into());
        state.request_confirm(revoke_session.clone());
        assert_eq!(
            state.confirm_prompt().as_deref(),
            Some("Pulsa de nuevo para revocar la sesión de «Jane».")
        );
        state.clear_confirm();
        assert_eq!(state.confirm_prompt(), None);

        let revoke_missing = SecurityConfirm::RevokeToken("ghost".into());
        state.request_confirm(revoke_missing);
        assert_eq!(
            state.confirm_prompt().as_deref(),
            Some("Pulsa de nuevo para revocar «ghost». No se puede deshacer.")
        );

        state.secret = Some(SecretReveal {
            token_id: "1".into(),
            name: "CI".into(),
            secret: "sqlaudit_pat_secret".into(),
            copied: false,
        });
        state.message = Some(SecurityMessage {
            ok: true,
            text: "Token creado: CI".into(),
        });
        let generation = state.start_tokens_load();
        assert!(state.tokens_loading);
        state.leave();
        assert_eq!(state.focused_field, None);
        assert_eq!(state.confirm, None);
        assert_eq!(state.message, None);
        assert!(state.secret.is_none());
        assert!(!state.tokens_loading);
        state.finish_tokens_load(generation, Ok(vec![token("9", "Stale")]));
        assert_eq!(state.tokens.as_ref().unwrap()[0].id, "1");

        state.denied = true;
        state.reset();
        assert!(state.tokens.is_none());
        assert!(state.sessions.is_none());
        assert!(state.audit.is_none());
        assert!(!state.denied);
        assert_eq!(state.form, TokenForm::new());
        assert_eq!(state.mfa, MfaState::new());
    }

    fn mfa_enrollment() -> api::MfaEnrollment {
        api::MfaEnrollment {
            secret: "JBSWY3DPEHPK3PXP".into(),
            otpauth_uri: "otpauth://totp/SQL%20Audit:jdoe?secret=JBSWY3DPEHPK3PXP&issuer=SQL%20Audit".into(),
            recovery_codes: (0..10).map(|index| format!("CODE-{index}")).collect(),
        }
    }

    #[test]
    fn mfa_is_available_only_for_directory_sessions_and_errors_are_localized() {
        assert!(mfa_available(auth::Method::Ldap));
        assert!(!mfa_available(auth::Method::AdminToken));
        let wrap = |code: u16, body: &str| {
            format!("El plano de control devolvió HTTP {code} para /api/auth/mfa: {body}")
        };
        assert_eq!(
            map_mfa_error(&wrap(403, "mfa requires a directory session")),
            "No disponible para este tipo de sesión: la MFA solo aplica a sesiones de directorio (LDAP)"
        );
        assert_eq!(
            map_mfa_error(&wrap(409, "mfa is already enrolled")),
            "La MFA ya está activada"
        );
        assert_eq!(
            map_mfa_error(&wrap(400, "invalid code")),
            "Código incorrecto"
        );
        assert_eq!(
            map_mfa_error(&wrap(400, "no pending enrollment")),
            "No hay una activación pendiente"
        );
        assert_eq!(
            map_mfa_error(&wrap(400, "mfa is not enrolled")),
            "La MFA no está activada"
        );
        assert_eq!(
            map_mfa_error(&wrap(401, "invalid username or password")),
            "Usuario o contraseña incorrectos"
        );
        assert_eq!(
            map_mfa_error(&wrap(
                429,
                "too many failed attempts; try again later; Retry-After: 90"
            )),
            "Demasiados intentos fallidos: espera 1 min 30 s antes de volver a intentarlo"
        );
        assert_eq!(
            map_mfa_error(&wrap(429, "too many failed attempts; try again later")),
            "Demasiados intentos fallidos: espera unos minutos antes de volver a intentarlo"
        );
        assert_eq!(
            map_mfa_error("boom"),
            "No se pudo completar la operación de MFA: boom"
        );
    }

    #[test]
    fn mfa_status_enroll_confirm_and_disable_transitions() {
        let mut state = SecurityState::new();
        assert_eq!(state.mfa.phase(), MfaPhase::Unknown);
        assert!(!state.mfa.input_visible());

        let g1 = state.mfa.start_status_load();
        let g2 = state.mfa.start_status_load();
        assert_ne!(g1, g2);
        state.mfa.finish_status_load(
            g1,
            Ok(api::MfaStatus {
                enrolled: false,
                pending: false,
            }),
        );
        assert_eq!(state.mfa.phase(), MfaPhase::Unknown, "stale load ignored");
        state.mfa.finish_status_load(
            g2,
            Ok(api::MfaStatus {
                enrolled: false,
                pending: false,
            }),
        );
        assert!(!state.mfa.loading);
        assert_eq!(state.mfa.phase(), MfaPhase::NotEnrolled);
        assert!(!state.mfa.input_visible());

        let e1 = state.mfa.start_enroll().expect("enroll starts");
        assert!(state.mfa.busy);
        assert_eq!(state.mfa.start_enroll(), None);
        assert!(!state.mfa.finish_enroll(e1 + 1, Ok(mfa_enrollment())));
        assert!(state.mfa.busy, "stale enroll ignored");
        assert!(state.mfa.finish_enroll(e1, Ok(mfa_enrollment())));
        assert!(!state.mfa.busy);
        assert_eq!(state.mfa.phase(), MfaPhase::Pending);
        assert!(state.mfa.input_visible());
        let reveal = state.mfa.reveal.as_ref().expect("reveal");
        assert_eq!(reveal.secret, "JBSWY3DPEHPK3PXP");
        assert!(reveal.otpauth_uri.starts_with("otpauth://totp/"));
        assert_eq!(reveal.recovery_codes.len(), 10);
        assert!(!reveal.secret_copied && !reveal.uri_copied && !reveal.codes_copied);
        assert_eq!(
            reveal.recovery_codes_text(),
            (0..10)
                .map(|index| format!("CODE-{index}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert_eq!(
            state.mfa.message,
            Some(SecurityMessage {
                ok: true,
                text: "MFA iniciada. Guarda el secreto y confirma con un código de tu aplicación."
                    .into(),
            })
        );
        state.mfa.mark_secret_copied();
        state.mfa.mark_uri_copied();
        state.mfa.mark_codes_copied();
        let reveal = state.mfa.reveal.as_ref().unwrap();
        assert!(reveal.secret_copied && reveal.uri_copied && reveal.codes_copied);

        assert_eq!(
            state.mfa.prepare_confirm(),
            Err("security.mfa_err_code_required")
        );
        state.mfa.code = "abc".into();
        assert_eq!(
            state.mfa.prepare_confirm(),
            Err("security.mfa_err_code_invalid")
        );
        state.mfa.code = " 123456 ".into();
        assert_eq!(
            state.mfa.prepare_confirm(),
            Err("Escribe la contraseña")
        );
        state.mfa.password = " p@ss ".into();
        let (confirm_gen, code, password) = state
            .mfa
            .prepare_confirm()
            .unwrap()
            .expect("confirm starts");
        assert_eq!(code, "123456");
        assert_eq!(password, " p@ss ");
        assert!(state.mfa.code.is_empty(), "code cleared after take");
        assert!(state.mfa.password.is_empty(), "password cleared after take");
        assert!(state.mfa.busy);
        assert_eq!(state.mfa.prepare_confirm(), Ok(None));
        assert!(state.mfa.finish_confirm(
            confirm_gen,
            Ok(api::MfaEnrolled { enrolled: true })
        ));
        assert_eq!(state.mfa.phase(), MfaPhase::Enrolled);
        assert!(state.mfa.reveal.is_none(), "codes shown only once");
        assert_eq!(
            state.mfa.message,
            Some(SecurityMessage {
                ok: true,
                text: "MFA activada".into(),
            })
        );
        assert!(state.mfa.input_visible());

        state.mfa.code = "000000".into();
        assert_eq!(
            state.mfa.prepare_disable(),
            Err("Escribe la contraseña")
        );
        state.mfa.password = " pw ".into();
        let (disable_gen, _, password) = state
            .mfa
            .prepare_disable()
            .unwrap()
            .expect("disable starts");
        assert_eq!(password, " pw ");
        assert!(state.mfa.password.is_empty(), "password cleared after take");
        assert!(state.mfa.finish_disable(
            disable_gen,
            Err("El plano devolvió HTTP 400 para /api/auth/mfa/disable: invalid code".into())
        ));
        assert_eq!(state.mfa.phase(), MfaPhase::Enrolled);
        assert_eq!(
            state.mfa.message,
            Some(SecurityMessage {
                ok: false,
                text: "Código incorrecto".into(),
            })
        );

        state.mfa.code = "AAAA-BBBB".into();
        state.mfa.password = " pw ".into();
        let (disable_gen, code, _) = state
            .mfa
            .prepare_disable()
            .unwrap()
            .expect("disable starts");
        assert_eq!(code, "AAAA-BBBB");
        assert!(state.mfa.finish_disable(
            disable_gen,
            Ok(api::MfaEnrolled { enrolled: false })
        ));
        assert_eq!(state.mfa.phase(), MfaPhase::NotEnrolled);
        assert!(state.mfa.reveal.is_none());
        assert!(state.mfa.code.is_empty());
        assert_eq!(
            state.mfa.message,
            Some(SecurityMessage {
                ok: true,
                text: "MFA desactivada".into(),
            })
        );

        let fail_gen = state.mfa.start_enroll().expect("enroll starts");
        assert!(state.mfa.finish_enroll(
            fail_gen,
            Err("El plano devolvió HTTP 409 para /api/auth/mfa/enroll: mfa is already enrolled"
                .into())
        ));
        assert_eq!(
            state.mfa.message,
            Some(SecurityMessage {
                ok: false,
                text: "La MFA ya está activada".into(),
            })
        );
        let unexpected = state.mfa.start_enroll().unwrap();
        assert!(state.mfa.finish_enroll(unexpected, Ok(mfa_enrollment())));
        let g = state.mfa.start_status_load();
        state.mfa.finish_status_load(
            g,
            Ok(api::MfaStatus {
                enrolled: false,
                pending: false,
            }),
        );
        assert!(state.mfa.reveal.is_none(), "reload outside pending drops reveal");
    }

    #[test]
    fn mfa_change_ends_the_session_and_has_a_localized_notice() {
        assert!(mfa_confirm_ends_session(&Ok(api::MfaEnrolled {
            enrolled: true
        })));
        assert!(!mfa_confirm_ends_session(&Ok(api::MfaEnrolled {
            enrolled: false
        })));
        assert!(!mfa_confirm_ends_session(&Err("boom".into())));
        assert!(mfa_disable_ends_session(&Ok(api::MfaEnrolled {
            enrolled: false
        })));
        assert!(!mfa_disable_ends_session(&Ok(api::MfaEnrolled {
            enrolled: true
        })));
        assert!(!mfa_disable_ends_session(&Err("boom".into())));
        assert_eq!(
            mfa_session_changed_notice(),
            "La sesión se cerró porque cambió la MFA. Vuelve a iniciar sesión."
        );
    }

    #[test]
    fn mfa_leave_clears_reveal_code_and_ignores_stale_callbacks() {
        let mut state = SecurityState::new();
        let enroll = state.mfa.start_enroll().unwrap();
        assert!(state.mfa.finish_enroll(enroll, Ok(mfa_enrollment())));
        assert!(state.mfa.reveal.is_some());
        state.mfa.code = "123456".into();
        state.mfa.password = "secreto".into();
        state.focus_field(Some(MFA_CODE_FIELD));
        assert_eq!(state.focused_field, Some(MFA_CODE_FIELD));
        state.focus_field(Some(MFA_PASSWORD_FIELD));
        assert_eq!(state.focused_field, Some(MFA_PASSWORD_FIELD));
        state.mfa.message = Some(SecurityMessage {
            ok: true,
            text: "old".into(),
        });
        state.edited(MFA_PASSWORD_FIELD);
        assert_eq!(state.mfa.message, None);
        let status_gen = state.mfa.start_status_load();
        state.leave();
        assert!(state.mfa.reveal.is_none());
        assert!(state.mfa.code.is_empty());
        assert!(state.mfa.password.is_empty());
        assert!(!state.mfa.loading);
        assert!(!state.mfa.busy);
        assert_eq!(state.mfa.message, None);
        assert_eq!(state.focused_field, None);
        state.mfa.finish_status_load(
            status_gen,
            Ok(api::MfaStatus {
                enrolled: true,
                pending: false,
            }),
        );
        assert_eq!(state.mfa.phase(), MfaPhase::Pending, "stale load ignored");
    }
}
