//! Agent certificate registry and revocation: API shapes, request builders,
//! validation, Spanish formatting and the pure state behind the revocation
//! form. No GPUI types live here, so every rule is unit tested.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{self, TlsConfig};
use crate::format;
use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub const MAX_REASON_CHARS: usize = 200;
/// Field position inside [`RevokeForm::form`].
pub const REASON_FIELD: usize = 0;
pub fn warning() -> &'static str {
    i18n::t("certificates.warning")
}
pub fn reason_required() -> &'static str {
    i18n::t("certificates.reason_required")
}
pub fn reason_too_long() -> &'static str {
    i18n::t("certificates.reason_too_long")
}
pub fn instance_not_found() -> &'static str {
    i18n::t("certificates.instance_not_found")
}
pub fn invalid_date() -> &'static str {
    i18n::t("certificates.invalid_date")
}

const SERVER_REASON_REQUIRED: &str = "reason is required";
const SERVER_REASON_TOO_LONG: &str = "reason must be at most 200 characters";
const TIMEOUT: Duration = Duration::from_secs(10);
const SHORT_SERIAL_CHARS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct CertificateEntry {
    pub serial: String,
    pub kind: String,
    pub identity: String,
    pub not_before: String,
    pub not_after: String,
    pub issued_at: String,
    pub revoked_at: Option<String>,
    pub revoked_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(default)]
pub struct CertificatesResponse {
    pub instance_id: String,
    pub revoked: bool,
    pub revoked_at: Option<String>,
    pub revoked_reason: Option<String>,
    pub certificates: Vec<CertificateEntry>,
}

pub fn show_panel(admin: bool, unauthorized: bool, token: bool) -> bool {
    admin && !unauthorized && token
}
pub fn allowed(req: (u64, u64), cur: (u64, bool), open: Option<u64>) -> bool {
    cur.1 && req.0 == cur.0 && open == Some(req.1)
}
/// What the view must do after a key press on the revocation form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormAction {
    Ignored,
    Changed,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevokeForm {
    pub instance_id: String,
    pub form: MiniForm,
    pub error: Option<String>,
    pub busy: bool,
}

impl RevokeForm {
    pub fn new(instance_id: impl Into<String>) -> Self {
        Self {
            instance_id: instance_id.into(),
            form: MiniForm::new(vec![MiniField::text(
                i18n::t("certificates.reason_label"),
                "",
            )]),
            error: None,
            busy: false,
        }
    }

    pub fn reason(&self) -> &str {
        self.form.value(REASON_FIELD)
    }

    /// Typing in the text field drops the last error.
    pub fn edited(&mut self) {
        self.error = None;
    }

    pub fn body(&self) -> Result<Value, String> {
        revoke_body(self.reason())
    }

    /// Enter confirms, Esc cancels, Tab/arrows move. Nothing is accepted while
    /// a request is in flight.
    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> FormAction {
        if self.busy {
            return FormAction::Ignored;
        }
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored => FormAction::Ignored,
            KeyOutcome::Cancel => FormAction::Cancel,
            KeyOutcome::Moved => FormAction::Changed,
            KeyOutcome::Edited => {
                self.error = None;
                FormAction::Changed
            }
            KeyOutcome::Submit => match validate_reason(self.reason()) {
                Ok(_) => {
                    self.error = None;
                    FormAction::Submit
                }
                Err(message) => {
                    self.error = Some(message);
                    FormAction::Changed
                }
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateView {
    pub serial_short: String,
    pub serial_full: String,
    pub kind: String,
    pub issued_at: String,
    pub not_after: String,
    pub expiry: String,
    pub expired: bool,
    pub revoked: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    Certificates,
    Revoke,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionView {
    Instances,
    Agents,
    Other,
}

pub const KEY_CERTIFICATES: &str = "c";
pub const KEY_REVOKE: &str = "v";

pub fn certificates_path(instance_id: &str) -> String {
    format!(
        "/api/instances/{}/certificates",
        api::encode_query_value(instance_id)
    )
}

pub fn revoke_path(instance_id: &str) -> String {
    format!(
        "/api/instances/{}/revoke",
        api::encode_query_value(instance_id)
    )
}

/// Validates and trims the revocation reason: required and 1–200 characters.
pub fn validate_reason(reason: &str) -> Result<&str, String> {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return Err(reason_required().to_string());
    }
    if trimmed.chars().count() > MAX_REASON_CHARS {
        return Err(reason_too_long().to_string());
    }
    Ok(trimmed)
}

/// Builds the `POST /api/instances/{id}/revoke` body.
pub fn revoke_body(reason: &str) -> Result<Value, String> {
    let reason = validate_reason(reason)?;
    Ok(json!({ "reason": reason }))
}

/// Server-effective reason length as `N/200`.
pub fn reason_counter(reason: &str) -> String {
    format!("{}/{}", reason.trim().chars().count(), MAX_REASON_CHARS)
}

/// Maps the control plane's 400/404 answers to Spanish; anything else stays.
pub fn map_error(message: &str) -> String {
    if message.contains("HTTP 400") && message.contains(SERVER_REASON_REQUIRED) {
        return reason_required().to_string();
    }
    if message.contains("HTTP 400") && message.contains(SERVER_REASON_TOO_LONG) {
        return reason_too_long().to_string();
    }
    if message.contains("HTTP 404") {
        return instance_not_found().to_string();
    }
    message.to_string()
}

pub fn parse_certificates(body: &[u8]) -> Result<CertificatesResponse, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "certificates.invalid_response",
            &[("err", &err.to_string())],
        )
    })
}

fn send(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<Vec<u8>, String> {
    api::send_request(base, token, tls, method, path, body, TIMEOUT)
        .map_err(|message| map_error(&message))
}

pub fn fetch_certificates(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<CertificatesResponse, String> {
    let path = certificates_path(instance_id);
    parse_certificates(&send(base, token, tls, "GET", &path, None)?)
}

pub fn revoke_instance(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    body: &Value,
) -> Result<CertificatesResponse, String> {
    let path = revoke_path(instance_id);
    parse_certificates(&send(base, token, tls, "POST", &path, Some(body))?)
}

pub fn short_serial(serial: &str) -> String {
    let trimmed = serial.trim();
    if trimmed.is_empty() {
        return "—".to_string();
    }
    if trimmed.chars().count() <= SHORT_SERIAL_CHARS {
        return trimmed.to_string();
    }
    let short: String = trimmed.chars().take(SHORT_SERIAL_CHARS).collect();
    format!("{short}…")
}

pub fn kind_label(kind: &str) -> String {
    match kind.trim() {
        "client" => i18n::t("certificates.kind_client").to_string(),
        "server" => i18n::t("certificates.kind_server").to_string(),
        "" => "—".to_string(),
        other => other.to_string(),
    }
}

/// "vence en N días" or "vencido" for the certificate's `not_after`.
pub fn expiry_label(not_after: &str, now: DateTime<Utc>) -> String {
    let Some(target) = format::parse_time(not_after) else {
        return invalid_date().to_string();
    };
    let seconds = target.signed_duration_since(now).num_seconds();
    if seconds <= 0 {
        return i18n::t("certificates.expired").to_string();
    }
    let days = (seconds + 86_399) / 86_400;
    if days == 1 {
        i18n::t("certificates.expires_one_day").to_string()
    } else {
        i18n::t_fmt("certificates.expires_days", &[("days", &days.to_string())])
    }
}

/// Red "revocado" badge text for the instance/agent rows, with `revoked_at`.
pub fn revoked_badge(
    revoked: bool,
    revoked_at: Option<&str>,
    now: DateTime<Utc>,
) -> Option<String> {
    if !revoked {
        return None;
    }
    Some(
        match revoked_at.map(str::trim).filter(|at| !at.is_empty()) {
            Some(at) => i18n::t_fmt(
                "certificates.revoked_with_time",
                &[("time", &format::format_relative(at, now))],
            ),
            None => i18n::t("certificates.revoked").to_string(),
        },
    )
}

/// Instance-level line of the certificates panel.
pub fn instance_status_line(response: &CertificatesResponse) -> String {
    if !response.revoked {
        return i18n::t("certificates.instance_not_revoked").to_string();
    }
    let mut line = i18n::t("certificates.instance_revoked").to_string();
    if let Some(at) = response
        .revoked_at
        .as_deref()
        .map(str::trim)
        .filter(|at| !at.is_empty())
    {
        line.push_str(&format!(" · {}", format::format_exact(at)));
    }
    if let Some(reason) = response
        .revoked_reason
        .as_deref()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
    {
        line.push_str(&i18n::t_fmt("certificates.reason_suffix", &[("reason", reason)]));
    }
    line
}

pub fn certificate_view(entry: &CertificateEntry, now: DateTime<Utc>) -> CertificateView {
    let expiry = expiry_label(&entry.not_after, now);
    let revoked = entry
        .revoked_at
        .as_deref()
        .map(str::trim)
        .filter(|at| !at.is_empty())
        .map(|at| {
            let line = i18n::t_fmt(
                "certificates.revoked_with_time",
                &[("time", &format::format_exact(at))],
            );
            match entry
                .revoked_reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
            {
                Some(reason) => {
                    format!("{line}{}", i18n::t_fmt("certificates.reason_suffix", &[("reason", reason)]))
                }
                None => line,
            }
        });
    CertificateView {
        serial_short: short_serial(&entry.serial),
        serial_full: entry.serial.trim().to_string(),
        kind: kind_label(&entry.kind),
        issued_at: format::format_exact(&entry.issued_at),
        not_after: format::format_exact(&entry.not_after),
        expired: expiry == i18n::t("certificates.expired"),
        expiry,
        revoked,
    }
}

/// Row action key: `c` certificates, `v` revoke, only in the Instances and
/// Agents views and without modifiers.
pub fn row_action_key(
    view: ActionView,
    key: &str,
    shift: bool,
    primary: bool,
    alt: bool,
) -> Option<RowAction> {
    if !matches!(view, ActionView::Instances | ActionView::Agents) || shift || primary || alt {
        return None;
    }
    match key {
        KEY_CERTIFICATES => Some(RowAction::Certificates),
        KEY_REVOKE => Some(RowAction::Revoke),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap()
    }

    fn type_text(form: &mut RevokeForm, text: &str) {
        let active = form.form.active;
        if form.form.fields[active].editor().insert(text) {
            form.edited();
        }
    }

    fn press(form: &mut RevokeForm, key: &str) -> FormAction {
        form.handle_key(key, false, false, false, || None)
    }

    #[test]
    fn body_trims_and_keeps_unicode() {
        assert_eq!(
            revoke_body("  equipo robado ñ  ").unwrap(),
            json!({ "reason": "equipo robado ñ" })
        );
        let mut form = RevokeForm::new("sql-01");
        type_text(&mut form, "  robo  ");
        assert_eq!(form.body().unwrap(), json!({ "reason": "robo" }));
    }

    #[test]
    fn reason_validation_counts_characters_not_bytes() {
        assert_eq!(validate_reason("   "), Err(reason_required().to_string()));
        assert_eq!(validate_reason(""), Err(reason_required().to_string()));
        assert_eq!(validate_reason(" x "), Ok("x"));
        let max = "é".repeat(MAX_REASON_CHARS);
        assert_eq!(validate_reason(&max), Ok(max.as_str()));
        assert_eq!(revoke_body(&max).unwrap()["reason"], max);
        let too_long = "é".repeat(MAX_REASON_CHARS + 1);
        assert_eq!(validate_reason(&too_long), Err(reason_too_long().to_string()));
        assert_eq!(revoke_body(&too_long), Err(reason_too_long().to_string()));
    }

    #[test]
    fn reason_counter_is_server_effective_length() {
        assert_eq!(reason_counter(""), "0/200");
        assert_eq!(reason_counter("  hola  "), "4/200");
        assert_eq!(reason_counter(&"ñ".repeat(200)), "200/200");
        assert_eq!(reason_counter(&"ñ".repeat(201)), "201/200");
    }

    #[test]
    fn enter_validates_and_escape_cancels() {
        let mut form = RevokeForm::new("sql-01");
        assert_eq!(press(&mut form, "enter"), FormAction::Changed);
        assert_eq!(form.error.as_deref(), Some(reason_required()));
        assert!(!form.busy);
        type_text(&mut form, "laptop robado");
        assert_eq!(form.error, None);
        assert_eq!(press(&mut form, "tab"), FormAction::Changed);
        assert_eq!(press(&mut form, "enter"), FormAction::Submit);
        assert_eq!(press(&mut form, "escape"), FormAction::Cancel);
        form.busy = true;
        assert_eq!(press(&mut form, "enter"), FormAction::Ignored);
        assert_eq!(press(&mut form, "escape"), FormAction::Ignored);
    }

    #[test]
    fn overlong_reason_is_rejected_before_submit() {
        let mut form = RevokeForm::new("sql-01");
        let text = "x".repeat(MAX_REASON_CHARS + 1);
        type_text(&mut form, &text);
        assert_eq!(reason_counter(form.reason()), "201/200");
        assert_eq!(press(&mut form, "enter"), FormAction::Changed);
        assert_eq!(form.error.as_deref(), Some(reason_too_long()));
    }

    #[test]
    fn server_400_and_404_errors_are_mapped_and_others_stay_raw() {
        let wrap = |code: u16, path: &str, body: &str| {
            format!("El plano de control devolvió HTTP {code} para {path}: {body}")
        };
        assert_eq!(
            map_error(&wrap(
                400,
                "/api/instances/sql-01/revoke",
                "reason is required"
            )),
            reason_required()
        );
        assert_eq!(
            map_error(&wrap(
                400,
                "/api/instances/sql-01/revoke",
                "reason must be at most 200 characters"
            )),
            reason_too_long()
        );
        assert_eq!(
            map_error(&wrap(
                404,
                "/api/instances/sql-01/certificates",
                "instance not found"
            )),
            instance_not_found()
        );
        let other = wrap(500, "/api/instances/sql-01/revoke", "boom");
        assert_eq!(map_error(&other), other);
    }

    #[test]
    fn paths_encode_the_instance_id() {
        assert_eq!(
            certificates_path("sql-prod-01"),
            "/api/instances/sql-prod-01/certificates"
        );
        assert_eq!(
            revoke_path("sql-prod-01"),
            "/api/instances/sql-prod-01/revoke"
        );
        assert_eq!(revoke_path("a b/c"), "/api/instances/a%20b%2Fc/revoke");
    }

    #[test]
    fn expiry_is_days_until_not_after_or_expired() {
        assert_eq!(
            expiry_label("2027-03-17T12:00:00Z", now()),
            "vence en 90 días"
        );
        assert_eq!(
            expiry_label("2026-12-18T12:00:00Z", now()),
            "vence en 1 día"
        );
        assert_eq!(
            expiry_label("2026-12-17T12:00:01Z", now()),
            "vence en 1 día"
        );
        assert_eq!(expiry_label("2026-12-17T12:00:00Z", now()), "vencido");
        assert_eq!(expiry_label("2026-12-16T23:59:59Z", now()), "vencido");
        assert_eq!(expiry_label("nope", now()), invalid_date());
    }

    #[test]
    fn badge_and_panel_lines_show_revocation_time_and_reason() {
        let at = "2026-12-17T10:00:00Z";
        assert_eq!(
            revoked_badge(true, Some(at), now()).as_deref(),
            Some("revocado · hace 2 h")
        );
        assert_eq!(
            revoked_badge(true, Some("nope"), now()).as_deref(),
            Some("revocado · nope")
        );
        assert_eq!(
            revoked_badge(true, None, now()).as_deref(),
            Some("revocado")
        );
        assert_eq!(revoked_badge(false, Some(at), now()), None);

        let active = CertificatesResponse {
            instance_id: "sql-01".to_string(),
            ..CertificatesResponse::default()
        };
        assert_eq!(instance_status_line(&active), "Instancia no revocada");

        let revoked = CertificatesResponse {
            instance_id: "sql-01".to_string(),
            revoked: true,
            revoked_at: Some(at.to_string()),
            revoked_reason: Some("robo".to_string()),
            ..CertificatesResponse::default()
        };
        assert_eq!(
            instance_status_line(&revoked),
            "Instancia revocada · 2026-12-17 10:00:00 UTC · motivo: robo"
        );
    }

    #[test]
    fn certificate_view_formats_serial_kind_dates_expiry_and_revocation() {
        let entry = CertificateEntry {
            serial: "0123456789abcdef0123456789abcdef".to_string(),
            kind: "client".to_string(),
            identity: "sql-01".to_string(),
            not_before: "2026-12-17T11:00:00Z".to_string(),
            not_after: "2027-03-17T12:00:00Z".to_string(),
            issued_at: "2026-12-17T11:30:00Z".to_string(),
            revoked_at: Some("2026-12-17T11:45:00Z".to_string()),
            revoked_reason: Some("clave filtrada".to_string()),
        };
        let view = certificate_view(&entry, now());
        assert_eq!(view.serial_short, "0123456789ab…");
        assert_eq!(view.serial_full, entry.serial);
        assert_eq!(view.kind, "cliente");
        assert_eq!(view.issued_at, "2026-12-17 11:30:00 UTC");
        assert_eq!(view.not_after, "2027-03-17 12:00:00 UTC");
        assert_eq!(view.expiry, "vence en 90 días");
        assert!(!view.expired);
        assert_eq!(
            view.revoked.as_deref(),
            Some("revocado · 2026-12-17 11:45:00 UTC · motivo: clave filtrada")
        );

        let short = certificate_view(
            &CertificateEntry {
                kind: "server".to_string(),
                serial: "abcd".to_string(),
                not_after: "2026-12-01T00:00:00Z".to_string(),
                ..CertificateEntry::default()
            },
            now(),
        );
        assert_eq!(short.serial_short, "abcd");
        assert_eq!(short.kind, "servidor");
        assert_eq!(short.expiry, "vencido");
        assert!(short.expired);
        assert_eq!(short.revoked, None);
    }

    #[test]
    fn certificates_response_parses_server_json() {
        let body = br#"{
            "instance_id":"sql-01","revoked":true,"revoked_at":"2026-12-17T10:00:00Z",
            "revoked_reason":"laptop stolen","certificates":[
                {"serial":"abc123","kind":"client","identity":"sql-01",
                 "not_before":"2026-12-16T10:00:00Z","not_after":"2027-12-16T10:00:00Z",
                 "issued_at":"2026-12-16T10:00:00Z",
                 "revoked_at":"2026-12-17T10:00:00Z","revoked_reason":"laptop stolen"},
                {"serial":"def456","kind":"client","identity":"sql-01",
                 "not_before":"2026-12-17T11:00:00Z","not_after":"2027-12-17T11:00:00Z",
                 "issued_at":"2026-12-17T11:00:00Z","revoked_at":null,"revoked_reason":null}
            ]
        }"#;
        let parsed = parse_certificates(body).unwrap();
        assert_eq!(parsed.instance_id, "sql-01");
        assert!(parsed.revoked);
        assert_eq!(parsed.revoked_reason.as_deref(), Some("laptop stolen"));
        assert_eq!(parsed.certificates.len(), 2);
        assert_eq!(parsed.certificates[0].kind, "client");
        assert_eq!(parsed.certificates[1].revoked_at, None);
    }

    #[test]
    fn certificate_gate_enforces_session_visibility_and_panel_request() {
        assert!(!allowed((0, 1), (1, true), Some(1)));
        assert!(!show_panel(false, false, true) && !show_panel(true, true, true));
        assert!(!allowed((0, 1), (0, true), Some(2)) && !allowed((0, 1), (0, true), None));
        assert!(allowed((0, 1), (0, true), Some(1)) && show_panel(true, false, true));
    }
    #[test]
    fn row_action_keys_are_gated_to_both_views_without_modifiers() {
        for view in [ActionView::Instances, ActionView::Agents] {
            assert_eq!(
                row_action_key(view, KEY_CERTIFICATES, false, false, false),
                Some(RowAction::Certificates)
            );
            assert_eq!(
                row_action_key(view, KEY_REVOKE, false, false, false),
                Some(RowAction::Revoke)
            );
            assert_eq!(
                row_action_key(view, KEY_CERTIFICATES, true, false, false),
                None
            );
            assert_eq!(row_action_key(view, KEY_REVOKE, false, true, false), None);
            assert_eq!(row_action_key(view, KEY_REVOKE, false, false, true), None);
            assert_eq!(row_action_key(view, "n", false, false, false), None);
        }
        assert_eq!(
            row_action_key(ActionView::Other, KEY_CERTIFICATES, false, false, false),
            None
        );
        assert_eq!(
            row_action_key(ActionView::Other, KEY_REVOKE, false, false, false),
            None
        );
    }
}
