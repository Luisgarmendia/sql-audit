//! Cold archive and search-index state for Ajustes: response parsing, text and
//! severity of the index status, the archived-day list, verification results
//! and the consult session that backs the archived mode of the audit log.
//! Pure (no GPUI), unit tested; the API calls are at the end.

use std::time::Duration;

use chrono::NaiveDate;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::api::{self, TlsConfig};
use crate::format;
use crate::i18n;

/// Page size of the archived-day list.
pub const DAYS_PAGE: usize = 50;
/// Longest consult range the API accepts, in days (inclusive).
pub const MAX_CONSULT_DAYS: i64 = 31;
pub const PUBLIC_KEY_PATH: &str = "/api/settings/archive/public-key";
pub const PUBLIC_KEY_FILENAME: &str = concat!("sqlaudit-archive-public-key", ".pem");
const SETTINGS_PATH: &str = "/api/settings/archive";
const TIMEOUT: Duration = Duration::from_secs(10);
/// Verifying or loading days hashes whole files: give the call more time.
const SLOW_TIMEOUT: Duration = Duration::from_secs(120);

/// How a status is coloured by the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Bad,
    Muted,
}

fn null_string<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn null_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

// ---- search index and storage ------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStatus {
    pub text: String,
    pub level: Level,
}

/// "Índice de búsqueda" row of Almacenamiento from `search_index_state`/`_percent`.
pub fn index_status(state: &str, percent: i64) -> IndexStatus {
    let (text, level) = match state {
        "building" => (
            i18n::t_fmt(
                "archive_model.index_building",
                &[("percent", &percent.clamp(0, 100).to_string())],
            ),
            Level::Warn,
        ),
        "ready" => (i18n::t("archive_model.index_ready").to_string(), Level::Ok),
        "unavailable" => (
            i18n::t("archive_model.index_unavailable").to_string(),
            Level::Muted,
        ),
        "" => (i18n::t("archive_model.index_no_data").to_string(), Level::Muted),
        other => (other.to_string(), Level::Muted),
    };
    IndexStatus { text, level }
}

/// Late rows waiting for a supplemental segment; `None` when there are none.
pub fn late_rows_text(rows: i64) -> Option<String> {
    match rows {
        i64::MIN..=0 => None,
        1 => Some(i18n::t("archive_model.late_rows_one").to_string()),
        n => Some(i18n::t_fmt(
            "archive_model.late_rows_many",
            &[("count", &format::format_count(n))],
        )),
    }
}

// ---- settings ----------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ArchiveSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, deserialize_with = "null_string")]
    pub destination: String,
    /// Set only when the signing key cannot be opened.
    #[serde(default)]
    pub key_error: Option<String>,
}

impl ArchiveSettings {
    pub fn key_status(&self) -> (String, Level) {
        match self.key_error.as_deref().filter(|error| !error.is_empty()) {
            Some(error) => (
                i18n::t_fmt("archive_model.key_unavailable", &[("error", error)]),
                Level::Bad,
            ),
            None => (
                i18n::t("archive_model.key_available").to_string(),
                Level::Ok,
            ),
        }
    }
}

/// Body of `PUT /api/settings/archive`; enabling needs a destination (the
/// control plane then probes it and answers with its own error text).
pub fn settings_body(enabled: bool, destination: &str) -> Result<Value, String> {
    let destination = destination.trim();
    if enabled && destination.is_empty() {
        return Err(i18n::t("archive_model.destination_required").to_string());
    }
    Ok(json!({ "enabled": enabled, "destination": destination }))
}

// ---- archived days -----------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ArchiveItem {
    #[serde(default, deserialize_with = "null_string")]
    pub day: String,
    #[serde(default)]
    pub segment: i64,
    #[serde(default)]
    pub rows: i64,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default, deserialize_with = "null_string")]
    pub status: String,
    #[serde(default, deserialize_with = "null_string")]
    pub reason: String,
    #[serde(default, deserialize_with = "null_string")]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ArchiveDays {
    #[serde(default, deserialize_with = "null_vec")]
    pub items: Vec<ArchiveItem>,
    #[serde(default)]
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayRow {
    pub day: String,
    pub title: String,
    pub rows: String,
    pub size: String,
    pub status: String,
    pub level: Level,
    pub location: String,
}

fn unit_label(segment: i64) -> String {
    if segment > 0 {
        i18n::t_fmt(
            "archive_model.unit_late_segment",
            &[("segment", &segment.to_string())],
        )
    } else {
        i18n::t("archive_model.unit_full_day").to_string()
    }
}

fn rows_text(rows: i64) -> String {
    if rows == 1 {
        i18n::t("archive_model.rows_one").to_string()
    } else {
        i18n::t_fmt(
            "archive_model.rows_many",
            &[("count", &format::format_count(rows))],
        )
    }
}

/// One row of the archived-day list.
pub fn day_row(item: &ArchiveItem) -> DayRow {
    let title = if item.segment > 0 {
        format!("{} · {}", item.day, unit_label(item.segment))
    } else {
        item.day.clone()
    };
    let (status, level) = match item.status.as_str() {
        "verified" => (i18n::t("archive_model.status_verified").to_string(), Level::Ok),
        "archived" => (
            i18n::t("archive_model.status_archived").to_string(),
            Level::Warn,
        ),
        "failed" if item.reason.is_empty() => {
            (i18n::t("archive_model.status_failed").to_string(), Level::Bad)
        }
        "failed" => (
            i18n::t_fmt(
                "archive_model.status_failed_reason",
                &[("reason", &item.reason)],
            ),
            Level::Bad,
        ),
        other => (other.to_string(), Level::Muted),
    };
    DayRow {
        day: item.day.clone(),
        title,
        rows: rows_text(item.rows),
        size: format::format_size(item.bytes),
        status,
        level,
        location: item.path.clone(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct VerifyFile {
    #[serde(flatten)]
    pub item: ArchiveItem,
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_string")]
    pub error: String,
    /// "not exported": the unit never produced files, nothing was verified.
    #[serde(default, deserialize_with = "null_string")]
    pub skipped: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct VerifyResult {
    #[serde(default, deserialize_with = "null_string")]
    pub day: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_vec")]
    pub files: Vec<VerifyFile>,
}

impl VerifyResult {
    fn failed(&self) -> usize {
        self.files
            .iter()
            .filter(|file| !file.ok && file.skipped.is_empty())
            .count()
    }
}

/// A skipped unit (never exported) is not a failure and is not counted.
pub fn verify_summary(result: &VerifyResult) -> String {
    let total = result.files.iter().filter(|f| f.skipped.is_empty()).count();
    let failed = result.failed();
    if failed == 0 && (result.ok || result.files.iter().any(|f| !f.skipped.is_empty())) {
        let noun = if total == 1 {
            i18n::t("archive_model.verify_file_one")
        } else {
            i18n::t("archive_model.verify_file_many")
        };
        i18n::t_fmt(
            "archive_model.verify_ok",
            &[
                ("day", &result.day),
                ("total", &total.to_string()),
                ("noun", noun),
            ],
        )
    } else if failed == 0 {
        i18n::t_fmt("archive_model.verify_failed", &[("day", &result.day)])
    } else {
        i18n::t_fmt(
            "archive_model.verify_partial",
            &[
                ("day", &result.day),
                ("failed", &failed.to_string()),
                ("total", &total.to_string()),
            ],
        )
    }
}

/// Per-file result lines of a verification.
pub fn verify_file_lines(result: &VerifyResult) -> Vec<(String, Level)> {
    result
        .files
        .iter()
        .map(|file| {
            let unit = unit_label(file.item.segment);
            if !file.skipped.is_empty() {
                (
                    i18n::t_fmt("archive_model.file_skipped", &[("unit", &unit)]),
                    Level::Muted,
                )
            } else if file.ok {
                (
                    i18n::t_fmt(
                        "archive_model.file_ok",
                        &[
                            ("unit", &unit),
                            ("rows", &rows_text(file.item.rows)),
                        ],
                    ),
                    Level::Ok,
                )
            } else {
                let error = if file.error.is_empty() {
                    i18n::t("archive_model.verify_failed_short")
                } else {
                    file.error.as_str()
                };
                (format!("✗ {unit} · {error}"), Level::Bad)
            }
        })
        .collect()
}

// ---- consult -----------------------------------------------------------------

/// Validates the "Desde"/"Hasta" days of a consult: both set, `AAAA-MM-DD`,
/// ordered and at most [`MAX_CONSULT_DAYS`] days inclusive.
pub fn validate_range(from: &str, to: &str) -> Result<(String, String), String> {
    let (from, to) = (from.trim(), to.trim());
    if from.is_empty() || to.is_empty() {
        return Err(i18n::t("archive_model.range_missing_days").to_string());
    }
    let parse = |value: &str| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok();
    let (Some(first), Some(last)) = (parse(from), parse(to)) else {
        return Err(i18n::t("archive_model.range_bad_format").to_string());
    };
    if first > last {
        return Err(i18n::t("archive_model.range_order").to_string());
    }
    if (last - first).num_days() + 1 > MAX_CONSULT_DAYS {
        return Err(i18n::t_fmt(
            "archive_model.range_max_days",
            &[("max", &MAX_CONSULT_DAYS.to_string())],
        ));
    }
    Ok((first.to_string(), last.to_string()))
}

pub fn consult_body(from: &str, to: &str) -> Value {
    json!({ "from_day": from, "to_day": to })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ConsultSession {
    #[serde(default, deserialize_with = "null_string")]
    pub session: String,
    #[serde(default, deserialize_with = "null_string")]
    pub from_day: String,
    #[serde(default, deserialize_with = "null_string")]
    pub to_day: String,
    #[serde(default)]
    pub rows: i64,
}

impl ConsultSession {
    /// Banner of the audit log in archived mode.
    pub fn banner(&self) -> String {
        let events = if self.rows == 1 {
            i18n::t("archive_model.event_one")
        } else {
            i18n::t("archive_model.event_many")
        };
        i18n::t_fmt(
            "archive_model.banner",
            &[
                ("from", &self.from_day),
                ("to", &self.to_day),
                ("rows", &format::format_count(self.rows)),
                ("events", events),
            ],
        )
    }
}

/// The consult session being created or open, and the last error.
#[derive(Debug, Clone, Default)]
pub struct ConsultState {
    pub creating: bool,
    pub error: Option<String>,
    session: Option<ConsultSession>,
}

impl ConsultState {
    /// Starts creating a session; refused while one is being created or open.
    pub fn begin(&mut self) -> bool {
        if self.creating || self.session.is_some() {
            return false;
        }
        self.creating = true;
        self.error = None;
        true
    }

    pub fn finish(&mut self, result: Result<ConsultSession, String>) {
        self.creating = false;
        match result {
            Ok(session) => self.session = Some(session),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn session(&self) -> Option<&ConsultSession> {
        self.session.as_ref()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session
            .as_ref()
            .map(|session| session.session.as_str())
    }

    /// Leaves archived mode; returns the session id to delete on the server.
    pub fn clear(&mut self) -> Option<String> {
        self.session.take().map(|session| session.session)
    }
}

/// The control plane dropped the session (idle timeout or restart).
pub fn is_session_gone(message: &str) -> bool {
    message.contains("archive consult session not found")
}

// ---- API calls ---------------------------------------------------------------

pub fn days_path(limit: usize, offset: usize) -> String {
    format!("/api/archive/days?limit={limit}&offset={offset}")
}

pub fn verify_path(day: &str) -> String {
    format!("/api/archive/days/{}/verify", api::encode_query_value(day))
}

pub fn delete_path(session: &str) -> String {
    format!("/api/archive/consult/{}", api::encode_query_value(session))
}

fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8], what: &str) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|err| {
        i18n::t_fmt(
            "archive_model.parse_error",
            &[("what", what), ("error", &err.to_string())],
        )
    })
}

pub fn fetch_settings(base: &str, token: &str, tls: &TlsConfig) -> Result<ArchiveSettings, String> {
    let bytes = api::send_request(base, token, tls, "GET", SETTINGS_PATH, None, TIMEOUT)?;
    parse(&bytes, i18n::t("archive_model.what_archive"))
}

pub fn update_settings(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<ArchiveSettings, String> {
    // The probe writes, reads and deletes a file on the destination.
    api::send_request(
        base,
        token,
        tls,
        "PUT",
        SETTINGS_PATH,
        Some(body),
        SLOW_TIMEOUT,
    )?;
    fetch_settings(base, token, tls)
}

pub fn fetch_public_key(base: &str, token: &str, tls: &TlsConfig) -> Result<Vec<u8>, String> {
    api::send_request(base, token, tls, "GET", PUBLIC_KEY_PATH, None, TIMEOUT)
}

pub fn fetch_days(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    offset: usize,
) -> Result<ArchiveDays, String> {
    let path = days_path(DAYS_PAGE, offset);
    let bytes = api::send_request(base, token, tls, "GET", &path, None, TIMEOUT)?;
    parse(&bytes, i18n::t("archive_model.what_days"))
}

pub fn verify_day(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    day: &str,
) -> Result<VerifyResult, String> {
    let bytes = api::send_request(
        base,
        token,
        tls,
        "POST",
        &verify_path(day),
        None,
        SLOW_TIMEOUT,
    )?;
    parse(&bytes, i18n::t("archive_model.what_verify"))
}

pub fn create_consult(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    from: &str,
    to: &str,
) -> Result<ConsultSession, String> {
    let body = consult_body(from, to);
    let bytes = api::send_request(
        base,
        token,
        tls,
        "POST",
        "/api/archive/consult",
        Some(&body),
        SLOW_TIMEOUT,
    )?;
    parse(&bytes, i18n::t("archive_model.what_consult"))
}

pub fn delete_consult(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    session: &str,
) -> Result<(), String> {
    api::send_request(
        base,
        token,
        tls,
        "DELETE",
        &delete_path(session),
        None,
        TIMEOUT,
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skipped_units_are_not_failures_and_are_not_counted() {
        let result: VerifyResult = serde_json::from_str(
            r#"{"day":"2026-01-05","ok":true,"files":[
            {"day":"2026-01-05","segment":0,"rows":3,"bytes":1,"status":"verified","reason":"","path":"p","ok":true,"error":""},
            {"day":"2026-01-05","segment":1,"rows":0,"bytes":0,"status":"failed","reason":"export","path":"","ok":false,"error":"","skipped":"not exported"}]}"#,
        )
        .unwrap();
        assert_eq!(
            verify_summary(&result),
            "2026-01-05: verificación correcta (1 archivo)"
        );
        let lines = verify_file_lines(&result);
        assert_eq!(
            lines[1],
            (
                "– segmento tardío 1 · no exportado, nada que verificar".to_string(),
                Level::Muted
            )
        );
    }

    #[test]
    fn index_status_text_and_level_follow_the_state() {
        assert_eq!(
            index_status("building", 37),
            IndexStatus {
                text: "construyendo 37%".into(),
                level: Level::Warn
            }
        );
        assert_eq!(
            index_status("ready", 100),
            IndexStatus {
                text: "listo".into(),
                level: Level::Ok
            }
        );
        assert_eq!(
            index_status("unavailable", 0),
            IndexStatus {
                text: "no disponible (búsqueda por subcadena)".into(),
                level: Level::Muted
            }
        );
        // An older control plane sends no state; out-of-range percent is clamped.
        assert_eq!(index_status("", 0).text, "sin datos");
        assert_eq!(index_status("building", 250).text, "construyendo 100%");
        assert_eq!(index_status("building", -3).text, "construyendo 0%");
        assert_eq!(index_status("weird", 0).text, "weird");
    }

    #[test]
    fn late_rows_are_only_mentioned_when_there_are_some() {
        assert_eq!(late_rows_text(0), None);
        assert_eq!(
            late_rows_text(1).as_deref(),
            Some("1 evento de días ya archivados pendiente de segmento tardío")
        );
        assert_eq!(
            late_rows_text(1234).as_deref(),
            Some("1,234 eventos de días ya archivados pendientes de segmento tardío")
        );
    }

    #[test]
    fn settings_parse_with_and_without_key_error_and_body_validates() {
        let ok: ArchiveSettings =
            serde_json::from_str(r#"{"enabled":true,"destination":"\\\\srv\\share"}"#).unwrap();
        assert!(ok.enabled);
        assert_eq!(ok.destination, "\\\\srv\\share");
        assert_eq!(ok.key_error, None);
        assert_eq!(
            ok.key_status(),
            ("Clave de firma: disponible".to_string(), Level::Ok)
        );
        let bad: ArchiveSettings = serde_json::from_str(
            r#"{"enabled":false,"destination":"","key_error":"wrong master key"}"#,
        )
        .unwrap();
        assert_eq!(
            bad.key_status(),
            (
                "Clave de firma no disponible: wrong master key".to_string(),
                Level::Bad
            )
        );

        assert_eq!(
            settings_body(true, "  D:\\archivo  ").unwrap(),
            json!({"enabled": true, "destination": "D:\\archivo"})
        );
        assert_eq!(
            settings_body(false, "").unwrap(),
            json!({"enabled": false, "destination": ""})
        );
        assert_eq!(
            settings_body(true, "   ").unwrap_err(),
            "Indica la carpeta de destino para activar el archivado"
        );
    }

    #[test]
    fn days_list_maps_each_file_to_a_row() {
        let days: ArchiveDays = serde_json::from_str(
            r#"{"items":[
            {"day":"2026-01-03","segment":1,"rows":4,"bytes":2048,"status":"archived","reason":"","verified_at":null,"path":"D:/a/2026-01-03.late-1.jsonl.gz"},
            {"day":"2026-01-03","segment":0,"rows":1500,"bytes":5242880,"status":"verified","reason":"","verified_at":"2026-01-10T00:00:00Z","path":"D:/a/2026-01-03.jsonl.gz"},
            {"day":"2026-01-02","segment":0,"rows":9,"bytes":10,"status":"failed","reason":"sha256 mismatch","verified_at":null,"path":"D:/a/2026-01-02.jsonl.gz"}],
            "total":3,"limit":50,"offset":0}"#,
        )
        .unwrap();
        assert_eq!(days.total, 3);
        let rows: Vec<DayRow> = days.items.iter().map(day_row).collect();
        assert_eq!(rows[0].title, "2026-01-03 · segmento tardío 1");
        assert_eq!(rows[0].status, "archivado (sin verificar)");
        assert_eq!(rows[0].level, Level::Warn);
        assert_eq!(rows[1].title, "2026-01-03");
        assert_eq!(rows[1].rows, "1,500 filas");
        assert_eq!(rows[1].size, "5.0 MB");
        assert_eq!(rows[1].status, "verificado");
        assert_eq!(rows[1].level, Level::Ok);
        assert_eq!(rows[1].location, "D:/a/2026-01-03.jsonl.gz");
        assert_eq!(rows[2].status, "fallido: sha256 mismatch");
        assert_eq!(rows[2].level, Level::Bad);
        // A failed unit without a reason still says it failed.
        let mut item = days.items[2].clone();
        item.reason.clear();
        assert_eq!(day_row(&item).status, "fallido");
        assert_eq!(day_row(&days.items[0]).rows, "4 filas");
    }

    #[test]
    fn verify_result_lists_files_and_summarises() {
        let result: VerifyResult = serde_json::from_str(
            r#"{"day":"2026-01-03","ok":false,"files":[
            {"day":"2026-01-03","segment":0,"rows":10,"bytes":1,"status":"verified","reason":"","verified_at":"2026-01-10T00:00:00Z","path":"p0","ok":true,"error":""},
            {"day":"2026-01-03","segment":1,"rows":2,"bytes":1,"status":"failed","reason":"x","verified_at":null,"path":"p1","ok":false,"error":"signature invalid"}]}"#,
        )
        .unwrap();
        assert_eq!(
            verify_summary(&result),
            "2026-01-03: 1 de 2 archivos fallaron la verificación"
        );
        let lines = verify_file_lines(&result);
        assert_eq!(
            lines[0],
            (
                "✓ día completo · 10 filas · verificado".to_string(),
                Level::Ok
            )
        );
        assert_eq!(
            lines[1],
            (
                "✗ segmento tardío 1 · signature invalid".to_string(),
                Level::Bad
            )
        );
        let ok: VerifyResult = serde_json::from_str(
            r#"{"day":"2026-01-04","ok":true,"files":[{"day":"2026-01-04","segment":0,"rows":1,"bytes":1,"status":"verified","reason":"","verified_at":null,"path":"p","ok":true,"error":""}]}"#,
        )
        .unwrap();
        assert_eq!(
            verify_summary(&ok),
            "2026-01-04: verificación correcta (1 archivo)"
        );
    }

    #[test]
    fn consult_range_requires_valid_ordered_days_up_to_31() {
        assert_eq!(
            validate_range(" 2026-01-01 ", "2026-01-31").unwrap(),
            ("2026-01-01".to_string(), "2026-01-31".to_string())
        );
        assert!(validate_range("2026-01-05", "2026-01-05").is_ok());
        assert_eq!(
            validate_range("2026-01-01", "2026-02-01").unwrap_err(),
            "El rango no puede superar 31 días"
        );
        assert_eq!(
            validate_range("2026-01-09", "2026-01-01").unwrap_err(),
            "«Desde» no puede ser posterior a «Hasta»"
        );
        assert_eq!(
            validate_range("", "2026-01-01").unwrap_err(),
            "Indica los días «Desde» y «Hasta» (AAAA-MM-DD)"
        );
        assert_eq!(
            validate_range("2026-13-01", "2026-13-02").unwrap_err(),
            "Los días deben tener el formato AAAA-MM-DD"
        );
        assert_eq!(
            consult_body("2026-01-01", "2026-01-02"),
            json!({"from_day":"2026-01-01","to_day":"2026-01-02"})
        );
    }

    #[test]
    fn consult_session_state_tracks_create_failure_and_clear() {
        let created: ConsultSession = serde_json::from_str(
            r#"{"session":"s1","archived":true,"from_day":"2026-01-01","to_day":"2026-01-02","rows":12,
            "units":[{"day":"2026-01-01","segment":0,"rows":12}],"expires_at":"2026-01-02T00:30:00Z","idle_timeout_seconds":1800}"#,
        )
        .unwrap();
        assert_eq!(
            created.banner(),
            "DATOS ARCHIVADOS (solo lectura) · 2026-01-01 → 2026-01-02 · 12 eventos"
        );
        let mut state = ConsultState::default();
        assert_eq!(state.session_id(), None);
        assert!(state.begin());
        assert!(!state.begin(), "a second create while busy is refused");
        state.finish(Err("HTTP 404 no archived days".into()));
        assert!(!state.creating);
        assert_eq!(state.error.as_deref(), Some("HTTP 404 no archived days"));
        assert_eq!(state.session_id(), None);
        assert!(state.begin());
        assert_eq!(state.error, None);
        state.finish(Ok(created));
        assert_eq!(state.session_id(), Some("s1"));
        // A new create while a session is open is refused (close it first).
        assert!(!state.begin());
        let taken = state.clear();
        assert_eq!(taken.as_deref(), Some("s1"));
        assert_eq!(state.session_id(), None);
        assert_eq!(state.clear(), None);
    }

    #[test]
    fn expired_session_errors_are_recognised() {
        assert!(is_session_gone(
            "El plano de control devolvió HTTP 404 para /api/archive/consult/s/events: archive consult session not found or expired"
        ));
        assert!(!is_session_gone(
            "HTTP 400 limit must be a positive integer"
        ));
    }

    #[test]
    fn request_paths_are_encoded() {
        assert_eq!(days_path(50, 100), "/api/archive/days?limit=50&offset=100");
        assert_eq!(
            verify_path("2026-01-03"),
            "/api/archive/days/2026-01-03/verify"
        );
        assert_eq!(delete_path("a b"), "/api/archive/consult/a%20b");
        assert_eq!(PUBLIC_KEY_PATH, "/api/settings/archive/public-key");
        assert!(PUBLIC_KEY_FILENAME.starts_with("sqlaudit-archive-public-key."));
    }
}
