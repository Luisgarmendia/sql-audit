//! Noise / exclusion rules: API shapes, request builders and blocking calls.
//! Rules are applied by the agents inside SQL Server (within ~60 s) and are
//! not retroactive; the preview only measures stored events.

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::api::{self, encode_query_value, DashRange, TlsConfig};
use crate::format;

/// Longest pattern the control plane accepts (characters).
pub const MAX_PATTERN_LEN: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(15);

/// Exclusion fields as `(api key, label)`, in suggestion display order.
pub const FIELDS: [(&str, &str); 6] = [
    ("principal", "Principal"),
    ("action", "Acción"),
    ("application", "Aplicación"),
    ("database", "Base de datos"),
    ("client_host", "Host cliente"),
    ("object", "Objeto"),
];

pub fn field_label(field: &str) -> &str {
    FIELDS
        .iter()
        .find(|(key, _)| *key == field)
        .map(|(_, label)| *label)
        .unwrap_or(field)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Suggestion {
    pub value: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub excluded: bool,
}

fn null_to_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Vec<T>>::deserialize(deserializer).map(|value| value.unwrap_or_default())
}

fn null_to_empty_fields<'de, D>(
    deserializer: D,
) -> Result<HashMap<String, Vec<Suggestion>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<HashMap<String, Option<Vec<Suggestion>>>>::deserialize(deserializer).map(|fields| {
        fields
            .unwrap_or_default()
            .into_iter()
            .map(|(field, rows)| (field, rows.unwrap_or_default()))
            .collect()
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Suggestions {
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    pub total: i64,
    #[serde(default, deserialize_with = "null_to_empty_fields")]
    pub fields: HashMap<String, Vec<Suggestion>>,
}

impl Suggestions {
    pub fn rows(&self, field: &str) -> &[Suggestion] {
        self.fields.get(field).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Highest count of one field, the scale of its bars.
    pub fn max_count(&self, field: &str) -> i64 {
        self.rows(field)
            .iter()
            .map(|row| row.count)
            .max()
            .unwrap_or(0)
    }
}

/// Parses suggestions and ranks every field by count (descending, then value).
pub fn parse_suggestions(body: &[u8]) -> Result<Suggestions, String> {
    let mut parsed: Suggestions = serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de sugerencias no válida: {err}"))?;
    for rows in parsed.fields.values_mut() {
        rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.value.cmp(&b.value)));
    }
    Ok(parsed)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExclusionRule {
    pub id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    pub field: String,
    pub pattern: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
    /// The control plane pushes this exclusion into the server audit WHERE.
    #[serde(default, deserialize_with = "null_as_false")]
    pub server_side: bool,
}

fn null_as_false<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}

pub const SERVER_SIDE_REMINDER: &str = "Las exclusiones marcadas «servidor» se aplican en el WHERE de la auditoría de SQL Server: regenera y ejecuta el script de auditoría de la instancia (Instancias → s) para que surtan efecto.";

/// Where an exclusion is applied: the SQL Server audit or the agent.
pub fn applied_label(rule: &ExclusionRule) -> &'static str {
    if rule.server_side {
        "servidor"
    } else {
        "agente"
    }
}

pub fn server_side_reminder(rules: &[ExclusionRule]) -> Option<&'static str> {
    rules
        .iter()
        .any(|rule| rule.server_side)
        .then_some(SERVER_SIDE_REMINDER)
}

impl ExclusionRule {
    pub fn scope_label(&self) -> String {
        match (self.scope.as_str(), &self.instance_id) {
            ("instance", Some(id)) => id.clone(),
            ("instance", None) => "instancia".to_string(),
            _ => "todas las instancias".to_string(),
        }
    }
}

pub fn parse_rules(body: &[u8]) -> Result<Vec<ExclusionRule>, String> {
    serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de reglas de exclusión no válida: {err}"))
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PreviewSample {
    pub value: String,
    #[serde(default)]
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Preview {
    #[serde(default)]
    pub matched: i64,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub range: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub samples: Vec<PreviewSample>,
}

impl Preview {
    /// `coincide con 12 de 3,402 en 24h`
    pub fn line(&self) -> String {
        format!(
            "coincide con {} de {} en {}",
            format::format_count(self.matched),
            format::format_count(self.total),
            self.range
        )
    }

    /// `p. ej. sa (12), app (3)` for the top samples, or empty.
    pub fn samples_line(&self, limit: usize) -> String {
        if self.samples.is_empty() {
            return String::new();
        }
        let items: Vec<String> = self
            .samples
            .iter()
            .take(limit)
            .map(|sample| format!("{} ({})", sample.value, format::format_count(sample.count)))
            .collect();
        format!("p. ej. {}", items.join(", "))
    }
}

pub fn parse_preview(body: &[u8]) -> Result<Preview, String> {
    serde_json::from_slice(body)
        .map_err(|err| format!("Respuesta de vista previa no válida: {err}"))
}

/// Pattern for a rule that matches exactly `value`.
///
/// The agent's glob treats `*` and `?` as wildcards and writes the literal
/// characters `*`, `?` and `[` as `[*]`, `[?]` and `[[]`; backslash is never
/// special. Everything else is kept as is.
pub fn exact_pattern(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '*' | '?' | '[') {
            out.push('[');
            out.push(c);
            out.push(']');
        } else {
            out.push(c);
        }
    }
    out
}

/// Validates a pattern the way the control plane does.
pub fn validate_pattern(pattern: &str) -> Result<(), String> {
    if pattern.trim().is_empty() {
        return Err("El patrón no puede estar vacío".to_string());
    }
    if pattern.chars().count() > MAX_PATTERN_LEN {
        return Err(format!(
            "El patrón no puede superar {MAX_PATTERN_LEN} caracteres"
        ));
    }
    if pattern.chars().any(char::is_control) {
        return Err("El patrón no puede contener caracteres de control".to_string());
    }
    Ok(())
}

fn validate_field(field: &str) -> Result<(), String> {
    if FIELDS.iter().any(|(key, _)| *key == field) {
        Ok(())
    } else {
        Err(format!("Campo desconocido {field:?}"))
    }
}

/// Body of `POST /api/exclusions`. `instance` `None` means a global rule.
pub fn create_body(
    instance: Option<&str>,
    field: &str,
    pattern: &str,
    note: &str,
) -> Result<Value, String> {
    validate_field(field)?;
    validate_pattern(pattern)?;
    let mut body = json!({ "field": field, "pattern": pattern });
    match instance.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => {
            body["scope"] = json!("instance");
            body["instance_id"] = json!(id);
        }
        None => body["scope"] = json!("global"),
    }
    let note = note.trim();
    if !note.is_empty() {
        body["note"] = json!(note);
    }
    Ok(body)
}

/// Body of `POST /api/exclusions/preview`.
pub fn preview_body(
    field: &str,
    pattern: &str,
    instance: Option<&str>,
    range: DashRange,
) -> Result<Value, String> {
    validate_field(field)?;
    validate_pattern(pattern)?;
    let mut body = json!({ "field": field, "pattern": pattern, "range": range.key() });
    if let Some(id) = instance.map(str::trim).filter(|id| !id.is_empty()) {
        body["instance_id"] = json!(id);
    }
    Ok(body)
}

/// Width fraction (0..=1) of a ranked bar; a non-zero count is always visible.
pub fn bar_fraction(count: i64, max: i64) -> f32 {
    if count <= 0 || max <= 0 {
        return 0.0;
    }
    (count as f32 / max as f32).clamp(0.02, 1.0)
}

/// Child index of flat suggestion row `flat` in the suggestions list, where
/// every field contributes one header child plus its rows (or one "empty"
/// child). `counts` holds the row count of each field in display order.
pub fn suggestion_child_index(counts: &[usize], flat: usize) -> usize {
    let mut remaining = flat;
    let mut child = 0;
    for count in counts {
        child += 1;
        if remaining < *count {
            return child + remaining;
        }
        remaining -= count;
        child += (*count).max(1);
    }
    child
}

pub fn rules_path(instance: Option<&str>) -> String {
    match instance {
        Some(id) => format!("/api/exclusions?instance={}", encode_query_value(id)),
        None => "/api/exclusions".to_string(),
    }
}

pub fn suggestions_path(instance: Option<&str>, range: DashRange) -> String {
    match instance {
        Some(id) => format!(
            "/api/exclusions/suggestions?instance={}&range={}",
            encode_query_value(id),
            range.key()
        ),
        None => format!("/api/exclusions/suggestions?range={}", range.key()),
    }
}

pub fn rule_path(id: &str) -> String {
    format!("/api/exclusions/{}", encode_query_value(id))
}

pub fn fetch_suggestions(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance: Option<&str>,
    range: DashRange,
) -> Result<Suggestions, String> {
    let path = suggestions_path(instance, range);
    parse_suggestions(&api::send_request(
        base, token, tls, "GET", &path, None, TIMEOUT,
    )?)
}

pub fn fetch_rules(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance: Option<&str>,
) -> Result<Vec<ExclusionRule>, String> {
    let path = rules_path(instance);
    parse_rules(&api::send_request(
        base, token, tls, "GET", &path, None, TIMEOUT,
    )?)
}

pub fn fetch_preview(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<Preview, String> {
    parse_preview(&api::send_request(
        base,
        token,
        tls,
        "POST",
        "/api/exclusions/preview",
        Some(body),
        TIMEOUT,
    )?)
}

pub fn create_rule(base: &str, token: &str, tls: &TlsConfig, body: &Value) -> Result<(), String> {
    api::send_request(
        base,
        token,
        tls,
        "POST",
        "/api/exclusions",
        Some(body),
        TIMEOUT,
    )
    .map(|_| ())
}

pub fn set_enabled(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    enabled: bool,
) -> Result<(), String> {
    api::send_request(
        base,
        token,
        tls,
        "PATCH",
        &rule_path(id),
        Some(&json!({ "enabled": enabled })),
        TIMEOUT,
    )
    .map(|_| ())
}

pub fn delete_rule(base: &str, token: &str, tls: &TlsConfig, id: &str) -> Result<(), String> {
    api::send_request(base, token, tls, "DELETE", &rule_path(id), None, TIMEOUT).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_parse_and_rank_by_count() {
        let body = br#"{"range":"24h","total":100,"fields":{
            "principal":[{"value":"b","count":5,"excluded":false},{"value":"sa","count":40,"excluded":true},{"value":"a","count":5}],
            "action":[]}}"#;
        let s = parse_suggestions(body).unwrap();
        assert_eq!(s.range, "24h");
        assert_eq!(s.total, 100);
        let values: Vec<&str> = s
            .rows("principal")
            .iter()
            .map(|r| r.value.as_str())
            .collect();
        assert_eq!(values, ["sa", "a", "b"]);
        assert!(s.rows("principal")[0].excluded);
        assert!(!s.rows("principal")[1].excluded);
        assert_eq!(s.max_count("principal"), 40);
        assert!(s.rows("action").is_empty());
        assert!(s.rows("missing").is_empty());
        assert_eq!(s.max_count("missing"), 0);
    }

    #[test]
    fn suggestions_accept_null_fields_and_null_arrays() {
        let body = br#"{"range":"24h","total":0,"fields":{"principal":null,"action":[]}}"#;
        let s = parse_suggestions(body).unwrap();
        assert!(s.rows("principal").is_empty());
        assert!(s.rows("action").is_empty());

        let body = br#"{"range":"24h","total":0,"fields":null}"#;
        let s = parse_suggestions(body).unwrap();
        assert!(s.rows("principal").is_empty());
        assert_eq!(s.max_count("principal"), 0);
    }

    #[test]
    fn suggestions_reject_garbage() {
        let err = parse_suggestions(b"not json").unwrap_err();
        assert!(err.starts_with("Respuesta de sugerencias no válida"));
    }

    #[test]
    fn rules_parse_with_global_and_instance_scope() {
        let body = br#"[
            {"id":"r1","scope":"global","instance_id":null,"field":"principal","pattern":"svc_*","enabled":true,"note":"noise","created_at":"x","updated_at":"y"},
            {"id":"r2","scope":"instance","instance_id":"sql-01","field":"action","pattern":"BATCH_COMPLETED","enabled":false,"note":""}]"#;
        let rules = parse_rules(body).unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].scope_label(), "todas las instancias");
        assert!(rules[0].enabled);
        assert_eq!(rules[0].note, "noise");
        assert_eq!(rules[1].scope_label(), "sql-01");
        assert!(!rules[1].enabled);
        assert_eq!(parse_rules(b"[]").unwrap(), Vec::new());
        assert!(parse_rules(b"{}").is_err());
    }

    #[test]
    fn preview_parses_and_formats() {
        let body = br#"{"matched":1234,"total":50000,"range":"7d","samples":[{"value":"sa","count":1000},{"value":"app","count":234}]}"#;
        let p = parse_preview(body).unwrap();
        assert_eq!(p.matched, 1234);
        assert_eq!(p.line(), "coincide con 1,234 de 50,000 en 7d");
        assert_eq!(p.samples_line(1), "p. ej. sa (1,000)");
        assert_eq!(p.samples_line(5), "p. ej. sa (1,000), app (234)");
        let empty =
            parse_preview(br#"{"matched":0,"total":0,"range":"24h","samples":[]}"#).unwrap();
        assert_eq!(empty.line(), "coincide con 0 de 0 en 24h");
        assert_eq!(empty.samples_line(3), "");
        assert!(parse_preview(b"\"x\"").is_err());
    }

    #[test]
    fn preview_accepts_null_samples() {
        let p = parse_preview(br#"{"matched":1,"total":2,"range":"24h","samples":null}"#).unwrap();
        assert!(p.samples.is_empty());
        assert_eq!(p.samples_line(3), "");
    }

    #[test]
    fn exact_pattern_escapes_glob_characters_and_keeps_plain_values() {
        assert_eq!(exact_pattern("sa"), "sa");
        assert_eq!(exact_pattern("CONTOSO\\jdoe"), "CONTOSO\\jdoe");
        assert_eq!(exact_pattern("100%_x]"), "100%_x]");
        assert_eq!(exact_pattern(""), "");
        assert_eq!(exact_pattern("svc_*"), "svc_[*]");
        assert_eq!(exact_pattern("who?"), "who[?]");
        assert_eq!(exact_pattern("[x"), "[[]x");
        assert_eq!(exact_pattern("a[*]b"), "a[[][*]]b");
        assert_eq!(exact_pattern("*?["), "[*][?][[]");
    }

    #[test]
    fn create_body_global_instance_and_note() {
        let global = create_body(None, "principal", "sa", "  ").unwrap();
        assert_eq!(
            global,
            json!({"scope":"global","field":"principal","pattern":"sa"})
        );
        let inst = create_body(Some("sql-01"), "client_host", "10.*", " noisy ").unwrap();
        assert_eq!(
            inst,
            json!({"scope":"instance","instance_id":"sql-01","field":"client_host","pattern":"10.*","note":"noisy"})
        );
        assert_eq!(
            create_body(Some("  "), "object", "x", "").unwrap()["scope"],
            "global"
        );
    }

    #[test]
    fn create_body_validates_field_and_pattern() {
        assert_eq!(
            create_body(None, "nope", "x", "").unwrap_err(),
            "Campo desconocido \"nope\""
        );
        assert_eq!(
            create_body(None, "action", "  ", "").unwrap_err(),
            "El patrón no puede estar vacío"
        );
        assert_eq!(
            create_body(None, "action", "a\nb", "").unwrap_err(),
            "El patrón no puede contener caracteres de control"
        );
        assert_eq!(
            create_body(None, "action", &"x".repeat(257), "").unwrap_err(),
            "El patrón no puede superar 256 caracteres"
        );
        assert!(create_body(None, "action", &"x".repeat(256), "").is_ok());
    }

    #[test]
    fn preview_body_carries_range_and_instance() {
        let body = preview_body("database", "tempdb", Some("sql-01"), DashRange::Last7d).unwrap();
        assert_eq!(
            body,
            json!({"field":"database","pattern":"tempdb","range":"7d","instance_id":"sql-01"})
        );
        let all = preview_body("database", "tempdb", None, DashRange::Last24h).unwrap();
        assert_eq!(
            all,
            json!({"field":"database","pattern":"tempdb","range":"24h"})
        );
        assert!(preview_body("database", "", None, DashRange::Last24h).is_err());
    }

    #[test]
    fn paths_encode_instances() {
        assert_eq!(rules_path(None), "/api/exclusions");
        assert_eq!(rules_path(Some("a b")), "/api/exclusions?instance=a%20b");
        assert_eq!(
            suggestions_path(None, DashRange::Last30d),
            "/api/exclusions/suggestions?range=30d"
        );
        assert_eq!(
            suggestions_path(Some("sql/01"), DashRange::Last24h),
            "/api/exclusions/suggestions?instance=sql%2F01&range=24h"
        );
        assert_eq!(rule_path("id 1"), "/api/exclusions/id%201");
    }

    #[test]
    fn field_labels_cover_every_suggestion_field() {
        assert_eq!(field_label("client_host"), "Host cliente");
        assert_eq!(field_label("other"), "other");
        assert_eq!(FIELDS.len(), 6);
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn bar_fraction_scales_and_keeps_small_counts_visible() {
        assert_eq!(bar_fraction(50, 100), 0.5);
        assert_eq!(bar_fraction(100, 100), 1.0);
        assert_eq!(bar_fraction(1, 100000), 0.02);
        assert_eq!(bar_fraction(0, 10), 0.0);
        assert_eq!(bar_fraction(5, 0), 0.0);
    }

    #[test]
    fn suggestion_child_index_counts_headers_and_empty_fields() {
        // field A: 2 rows, field B: empty (one placeholder child), field C: 1 row
        let counts = [2, 0, 1];
        assert_eq!(suggestion_child_index(&counts, 0), 1);
        assert_eq!(suggestion_child_index(&counts, 1), 2);
        // header A(0) a0(1) a1(2) header B(3) empty(4) header C(5) c0(6)
        assert_eq!(suggestion_child_index(&counts, 2), 6);
    }

    #[test]
    fn server_side_rules_are_marked_and_remind_to_regenerate_the_script() {
        let rules = parse_rules(
            br#"[{"id":"1","scope":"global","field":"principal","pattern":"svc_*","enabled":true,"server_side":true},
            {"id":"2","scope":"global","field":"client_host","pattern":"10.*","enabled":true},
            {"id":"3","scope":"global","field":"action","pattern":"X","enabled":true,"server_side":null}]"#,
        )
        .unwrap();
        assert!(rules[0].server_side);
        assert!(!rules[1].server_side);
        assert!(!rules[2].server_side);
        assert_eq!(applied_label(&rules[0]), "servidor");
        assert_eq!(applied_label(&rules[1]), "agente");
        assert_eq!(server_side_reminder(&rules), Some(SERVER_SIDE_REMINDER));
        assert_eq!(server_side_reminder(&rules[1..]), None);
        assert_eq!(server_side_reminder(&[]), None);
        assert!(SERVER_SIDE_REMINDER.contains("script"));
    }
}
