//! Noise / exclusion rules: API shapes, request builders and blocking calls.
//! Rules are applied only by the agents (within ~60 s) and are not
//! retroactive; the preview only measures stored events.

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use crate::api::{self, encode_query_value, DashRange, Event, TlsConfig};
use crate::format;
use crate::i18n;
use crate::inputs::{MiniField, MiniForm};

/// Longest pattern the control plane accepts (characters).
pub const MAX_PATTERN_LEN: usize = 256;
const TIMEOUT: Duration = Duration::from_secs(15);

/// Exclusion fields as `(api key, label)`, in suggestion display order.
pub const FIELDS: [(&str, &str); 7] = [
    ("principal", "Principal"),
    ("action", "Acción"),
    ("application", "Aplicación"),
    ("database", "Base de datos"),
    ("host_name", "Máquina"),
    ("client_host", "Dirección IP"),
    ("object", "Objeto"),
];

pub fn field_label(field: &str) -> &str {
    match field {
        "principal" => i18n::t("noise.field_principal"),
        "action" => i18n::t("noise.field_action"),
        "application" => i18n::t("noise.field_application"),
        "database" => i18n::t("noise.field_database"),
        "host_name" => i18n::t("noise.field_host_name"),
        "client_host" => i18n::t("noise.field_client_host"),
        "object" => i18n::t("noise.field_object"),
        other => other,
    }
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
    #[allow(dead_code)]
    pub fn max_count(&self, field: &str) -> i64 {
        self.rows(field)
            .iter()
            .map(|row| row.count)
            .max()
            .unwrap_or(0)
    }

    /// Sum of the counts of one field, used for percentages.
    pub fn total_count(&self, field: &str) -> i64 {
        self.rows(field).iter().map(|row| row.count).sum()
    }

    /// Values of one field matching the value filter (case-insensitive),
    /// keeping the ranked order.
    pub fn filtered_rows<'a>(&'a self, field: &str, filter: &str) -> Vec<&'a Suggestion> {
        let needle = filter.trim().to_lowercase();
        self.rows(field)
            .iter()
            .filter(|row| needle.is_empty() || row.value.to_lowercase().contains(&needle))
            .collect()
    }
}

/// Parses suggestions and ranks every field by count (descending, then value).
pub fn parse_suggestions(body: &[u8]) -> Result<Suggestions, String> {
    let mut parsed: Suggestions = serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "noise.err_parse_suggestions",
            &[("error", &err.to_string())],
        )
    })?;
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
    /// Empty when the rule has several conditions.
    #[serde(default)]
    pub field: String,
    #[serde(default)]
    pub pattern: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub conditions: Vec<Condition>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub note: String,
}

fn null_as_false<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}

impl ExclusionRule {
    pub fn scope_label(&self) -> String {
        match (self.scope.as_str(), &self.instance_id) {
            ("instance", Some(id)) => id.clone(),
            ("instance", None) => i18n::t("noise.scope_instance").to_string(),
            _ => i18n::t("noise.all_instances").to_string(),
        }
    }
}

pub fn parse_rules(body: &[u8]) -> Result<Vec<ExclusionRule>, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("noise.err_parse_rules", &[("error", &err.to_string())])
    })
}

/// KPI summary of enabled exclusion rules in scope (`GET /api/exclusions/overview`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ExclusionOverview {
    #[serde(default)]
    pub range: String,
    #[serde(default)]
    pub active_rules: i64,
    #[serde(default)]
    pub hidden_events: i64,
    #[serde(default)]
    pub affected_alarms: i64,
    #[serde(default)]
    pub partial: bool,
    #[serde(default)]
    pub covered_from: Option<String>,
}

pub fn parse_overview(body: &[u8]) -> Result<ExclusionOverview, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("noise.err_parse_overview", &[("error", &err.to_string())])
    })
}

pub fn overview_path(instance: Option<&str>, range: DashRange) -> String {
    let mut params = Vec::new();
    if let Some(id) = instance.map(str::trim).filter(|id| !id.is_empty()) {
        params.push(format!("instance_id={}", encode_query_value(id)));
    }
    params.push(format!("range={}", range.key()));
    format!("/api/exclusions/overview?{}", params.join("&"))
}

pub fn fetch_overview(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance: Option<&str>,
    range: DashRange,
) -> Result<ExclusionOverview, String> {
    parse_overview(&api::send_request(
        base,
        token,
        tls,
        "GET",
        &overview_path(instance, range),
        None,
        TIMEOUT,
    )?)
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
    /// What each condition matches on its own.
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub conditions: Vec<ConditionCount>,
    /// The newest events the rule would have hidden.
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub events: Vec<PreviewEvent>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub warnings: Vec<Warning>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub alarm_rules: Vec<AlarmLoss>,
    /// Only the events since `covered_from` were counted.
    #[serde(default, deserialize_with = "null_as_false")]
    pub partial: bool,
    #[serde(default)]
    pub covered_from: Option<String>,
}

impl Preview {
    /// `coincide con 12 de 3,402 en 24h`
    /// Names the range only when all of it was counted.
    pub fn line(&self) -> String {
        let over = match self.unchecked_before() {
            Some(from) => i18n::t_fmt("noise.line_since", &[("date", &from)]),
            None => i18n::t_fmt("noise.line_in_range", &[("range", &self.range)]),
        };
        i18n::t_fmt(
            "noise.line",
            &[
                ("matched", &format::format_count(self.matched)),
                ("total", &format::format_count(self.total)),
                ("over", &over),
            ],
        )
    }

    /// The date before which events were not checked, in the platform zone.
    fn unchecked_before(&self) -> Option<String> {
        let from = self.covered_from.as_deref().filter(|_| self.partial)?;
        Some(format::format_exact(from))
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
        i18n::t_fmt("noise.samples_line", &[("items", &items.join(", "))])
    }
}

pub fn parse_preview(body: &[u8]) -> Result<Preview, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("noise.err_parse_preview", &[("error", &err.to_string())])
    })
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
        return Err(i18n::t("noise.err_pattern_empty").to_string());
    }
    if pattern.chars().count() > MAX_PATTERN_LEN {
        return Err(i18n::t_fmt(
            "noise.err_pattern_long",
            &[("max", &MAX_PATTERN_LEN.to_string())],
        ));
    }
    if pattern.chars().any(char::is_control) {
        return Err(i18n::t("noise.err_pattern_control").to_string());
    }
    Ok(())
}

fn validate_field(field: &str) -> Result<(), String> {
    if FIELDS.iter().any(|(key, _)| *key == field) {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "noise.err_unknown_field",
            &[("field", &format!("{field:?}"))],
        ))
    }
}

/// One criterion of a rule; an event is excluded only when all of them match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub field: String,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ConditionCount {
    pub field: String,
    pub pattern: String,
    #[serde(default)]
    pub matched: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct PreviewEvent {
    #[serde(default)]
    pub occurred_at: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub principal: String,
    #[serde(default)]
    pub success: Option<bool>,
    #[serde(default)]
    pub database_name: Option<String>,
    #[serde(default)]
    pub object_name: Option<String>,
    #[serde(default)]
    pub client_host: Option<String>,
    #[serde(default)]
    pub application_name: Option<String>,
    #[serde(default)]
    pub host_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Warning {
    pub code: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub accounts: Vec<String>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AlarmLoss {
    pub name: String,
    #[serde(default)]
    pub events: i64,
}

/// The word a condition on `field` is read with.
pub fn condition_word(field: &str) -> &str {
    match field {
        "principal" => i18n::t("noise.word_principal"),
        "database" => i18n::t("noise.word_database"),
        "host_name" => i18n::t("noise.word_host_name"),
        "client_host" => i18n::t("noise.word_client_host"),
        "application" => i18n::t("noise.word_application"),
        "action" => i18n::t("noise.word_action"),
        "object" => i18n::t("noise.word_object"),
        other => other,
    }
}

/// Order the fields are offered in (rule form and "Excluir…" on an event).
const CONDITION_FIELDS: [&str; 7] = [
    "principal",
    "database",
    "host_name",
    "client_host",
    "application",
    "action",
    "object",
];

/// The value an exact pattern stands for; `None` when it has wildcards.
fn literal_value(pattern: &str) -> Option<String> {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(c) = rest.chars().next() {
        if let Some((token, value)) = [("[*]", '*'), ("[?]", '?'), ("[[]", '[')]
            .into_iter()
            .find(|(token, _)| rest.starts_with(token))
        {
            out.push(value);
            rest = &rest[token.len()..];
            continue;
        }
        if matches!(c, '*' | '?') {
            return None;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Some(out)
}

/// `Usuario es X`, or `Usuario coincide con svc_*` for a pattern.
pub fn condition_text(condition: &Condition) -> String {
    let word = condition_word(&condition.field);
    match literal_value(&condition.pattern) {
        Some(value) => i18n::t_fmt(
            "noise.condition_is",
            &[("word", word), ("value", &value)],
        ),
        None => i18n::t_fmt(
            "noise.condition_matches",
            &[("word", word), ("pattern", &condition.pattern)],
        ),
    }
}

/// The rule in plain words: `Usuario es X y Base es Y`.
pub fn read_back(conditions: &[Condition]) -> String {
    conditions
        .iter()
        .map(condition_text)
        .collect::<Vec<_>>()
        .join(i18n::t("noise.read_back_join"))
}

impl ExclusionRule {
    pub fn all_conditions(&self) -> Vec<Condition> {
        if !self.conditions.is_empty() {
            return self.conditions.clone();
        }
        vec![Condition {
            field: self.field.clone(),
            pattern: self.pattern.clone(),
        }]
    }

    /// Who created and last changed the rule, in the platform zone.
    pub fn history_line(&self) -> String {
        let entry = |verb: &str, who: &str, at: &str| {
            let who = if who.is_empty() {
                String::new()
            } else {
                i18n::t_fmt("noise.history_by", &[("who", who)])
            };
            i18n::t_fmt(
                "noise.history_entry",
                &[
                    ("verb", verb),
                    ("who", &who),
                    ("date", &format::format_exact(at)),
                ],
            )
        };
        let mut parts = Vec::new();
        if !self.created_at.is_empty() {
            parts.push(entry(
                i18n::t("noise.history_created"),
                &self.created_by,
                &self.created_at,
            ));
        }
        if !self.updated_at.is_empty() && self.updated_at != self.created_at {
            parts.push(entry(
                i18n::t("noise.history_updated"),
                &self.updated_by,
                &self.updated_at,
            ));
        }
        parts.join(" · ")
    }
}

impl Warning {
    pub fn text(&self) -> String {
        let count = format::format_count(self.count);
        match self.code.as_str() {
            "failed_logins" => i18n::t_fmt("noise.warn_failed_logins", &[("count", &count)]),
            "permission_changes" => {
                i18n::t_fmt("noise.warn_permission_changes", &[("count", &count)])
            }
            "audit_changes" => i18n::t_fmt("noise.warn_audit_changes", &[("count", &count)]),
            "admin_account" => i18n::t_fmt(
                "noise.warn_admin_account",
                &[
                    ("accounts", &self.accounts.join(", ")),
                    ("count", &count),
                ],
            ),
            "matches_any_value" => {
                let fields = self
                    .fields
                    .iter()
                    .map(|field| condition_word(field))
                    .collect::<Vec<_>>()
                    .join(", ");
                i18n::t_fmt(
                    "noise.warn_matches_any",
                    &[("fields", &fields), ("count", &count)],
                )
            }
            code => i18n::t_fmt(
                "noise.warn_fallback",
                &[("code", code), ("count", &count)],
            ),
        }
    }
}

impl PreviewEvent {
    pub fn line(&self) -> String {
        let mut parts = vec![
            format::format_exact(&self.occurred_at),
            self.principal.clone(),
            if self.success == Some(false) {
                i18n::t_fmt("noise.event_failed", &[("action", &self.action)])
            } else {
                self.action.clone()
            },
        ];
        for (label, value) in [
            (i18n::t("noise.event_label_database"), &self.database_name),
            (i18n::t("noise.event_label_object"), &self.object_name),
            (i18n::t("noise.event_label_ip"), &self.client_host),
            (i18n::t("noise.event_label_host"), &self.host_name),
            (i18n::t("noise.event_label_app"), &self.application_name),
        ] {
            if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
                parts.push(format!("{label} {value}"));
            }
        }
        parts.join(" · ")
    }
}

impl Preview {
    /// Says so when the counts do not reach back over the whole range.
    pub fn partial_line(&self) -> Option<String> {
        let from = self.unchecked_before()?;
        Some(i18n::t_fmt("noise.partial_line", &[("date", &from)]))
    }

    /// Everything that needs a second confirmation, in plain words.
    pub fn notices(&self) -> Vec<String> {
        self.warnings
            .iter()
            .map(Warning::text)
            .chain(self.alarm_rules.iter().map(|alarm| {
                i18n::t_fmt(
                    "noise.alarm_notice",
                    &[
                        ("name", &alarm.name),
                        ("events", &format::format_count(alarm.events)),
                    ],
                )
            }))
            .collect()
    }
}

/// The control plane's condition limit in plain words; other errors as is.
pub fn plain_error(message: String) -> String {
    let Some((_, detail)) = message.split_once("too many exclusion conditions") else {
        return message;
    };
    let numbers: Vec<&str> = detail
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect();
    match numbers[..] {
        [used, max, free, needs] => i18n::t_fmt(
            "noise.plain_error_room",
            &[
                ("used", used),
                ("max", max),
                ("free", free),
                ("needs", needs),
            ],
        ),
        _ => i18n::t("noise.plain_error_full").to_string(),
    }
}

/// The values an event offers to exclude it by; absent ones are left out.
pub fn event_values(event: &Event) -> Vec<(&'static str, String)> {
    let host_name = serde_json::from_str::<Value>(&event.raw)
        .ok()
        .and_then(|raw| raw.get("host_name")?.as_str().map(str::to_string));
    CONDITION_FIELDS
        .iter()
        .filter_map(|&field| {
            let value = match field {
                "principal" => Some(event.principal.clone()),
                "database" => event.database_name.clone(),
                "host_name" => host_name.clone(),
                "client_host" => event.client_host.clone(),
                "application" => event.application_name.clone(),
                "action" => Some(event.action.clone()),
                _ => event.object_name.clone(),
            };
            value.filter(|v| !v.is_empty()).map(|v| (field, v))
        })
        .collect()
}

/// Said when the preview failed.
pub fn unknown_effect() -> &'static str {
    i18n::t("noise.unknown_effect")
}
pub fn understand_unknown() -> &'static str {
    i18n::t("noise.understand_unknown")
}
pub fn understand_warnings() -> &'static str {
    i18n::t("noise.understand_warnings")
}

/// The box to tick, as a step apart from saving, for what `preview` shows.
/// One box covers warnings and unchecked events, and says both.
fn acknowledgement_for(preview: &PreviewState) -> Option<String> {
    let preview = match preview {
        PreviewState::Loading => return None,
        PreviewState::Failed(_) => return Some(understand_unknown().to_string()),
        PreviewState::Ready(preview) => preview,
    };
    let warned = !preview.notices().is_empty();
    match preview.unchecked_before() {
        Some(from) => {
            let key = if warned {
                "noise.ack_unchecked_with_warnings"
            } else {
                "noise.ack_unchecked"
            };
            Some(i18n::t_fmt(key, &[("date", &from)]))
        }
        None => warned.then(|| understand_warnings().to_string()),
    }
}

/// Nothing is written until the preview has answered and, if it has something
/// to accept, the box is ticked.
fn may_write(preview: &PreviewState, understood: bool) -> bool {
    !matches!(preview, PreviewState::Loading)
        && (understood || acknowledgement_for(preview).is_none())
}

/// What became of a previewed rule by the time of enabling it.
#[derive(Debug, PartialEq)]
pub enum Recheck {
    Same,
    Changed,
    Gone,
    AlreadyEnabled,
}

/// Compares the previewed rule with what is stored now.
pub fn recheck(previewed: &ExclusionRule, stored: Option<&ExclusionRule>) -> Recheck {
    match stored {
        None => Recheck::Gone,
        Some(stored) if stored.enabled => Recheck::AlreadyEnabled,
        Some(stored) if stored != previewed => Recheck::Changed,
        Some(_) => Recheck::Same,
    }
}

/// A write confirmed outside the rule form: both add exclusions.
pub enum PendingWrite {
    /// One-click exclusion of one value.
    Exclude {
        field: &'static str,
        value: String,
        instance: Option<String>,
    },
    /// Enabling a disabled rule again.
    Enable(Box<ExclusionRule>),
}

pub struct Pending {
    pub write: PendingWrite,
    pub preview: PreviewState,
    pub seq: u64,
    /// The box of [`Pending::acknowledgement`] is ticked.
    pub understood: bool,
    /// The rule to enable changed since it was previewed.
    pub changed: bool,
}

/// The request a confirmed [`Pending`] sends.
#[derive(Debug, PartialEq)]
pub enum Write {
    Create(Value),
    Enable(Box<ExclusionRule>),
}

impl Pending {
    /// The confirmation and the preview request that must go with it.
    pub fn new(write: PendingWrite, seq: u64, range: DashRange) -> Result<(Self, Value), String> {
        let pending = Self {
            write,
            preview: PreviewState::Loading,
            seq,
            understood: false,
            changed: false,
        };
        let body = preview_body(&pending.conditions(), pending.instance(), range)?;
        Ok((pending, body))
    }

    pub fn conditions(&self) -> Vec<Condition> {
        match &self.write {
            PendingWrite::Exclude { field, value, .. } => vec![Condition {
                field: field.to_string(),
                pattern: exact_pattern(value),
            }],
            PendingWrite::Enable(rule) => rule.all_conditions(),
        }
    }

    pub fn instance(&self) -> Option<&str> {
        match &self.write {
            PendingWrite::Exclude { instance, .. } => instance.as_deref(),
            PendingWrite::Enable(rule) => rule.instance_id.as_deref(),
        }
    }

    pub fn apply_preview(&mut self, seq: u64, state: PreviewState) {
        if self.seq == seq {
            self.preview = state;
            self.understood = false;
        }
    }

    /// Takes the answer about the rule to enable as it is stored now.
    pub fn apply_stored(&mut self, seq: u64, rule: ExclusionRule, state: PreviewState) {
        if self.seq == seq {
            self.write = PendingWrite::Enable(Box::new(rule));
            self.apply_preview(seq, state);
        }
    }

    pub fn acknowledgement(&self) -> Option<String> {
        acknowledgement_for(&self.preview)
    }

    pub fn toggle_understood(&mut self) {
        self.understood = !self.understood && self.acknowledgement().is_some();
    }

    pub fn ready(&self) -> bool {
        may_write(&self.preview, self.understood)
    }

    /// What to send now; `None` while it may not be sent.
    pub fn confirm(&mut self) -> Result<Option<Write>, String> {
        if !self.ready() {
            return Ok(None);
        }
        Ok(Some(match &self.write {
            PendingWrite::Exclude { .. } => {
                Write::Create(create_body(self.instance(), &self.conditions(), "")?)
            }
            PendingWrite::Enable(rule) => Write::Enable(rule.clone()),
        }))
    }
}

pub enum PreviewState {
    Loading,
    Ready(Preview),
    Failed(String),
}

struct DraftRow {
    /// `None` for a row that always applies; a value offered by an event is
    /// ticked or not.
    tick: Option<bool>,
    /// Pattern the row was opened with: kept byte for byte if untouched.
    original: String,
}

/// The rule being written. The form holds `[field, pattern]` for every
/// condition, then the scope and the note.
pub struct Draft {
    pub form: MiniForm,
    rows: Vec<DraftRow>,
    /// Id of the saved rule being edited.
    pub editing: Option<String>,
    /// Criteria of that rule as saved.
    saved: Vec<Condition>,
    pub preview: Option<PreviewState>,
    pub seq: u64,
    /// The box of [`Draft::acknowledgement`] is ticked.
    pub understood: bool,
    /// Window the preview looks at, when it is not the view's.
    pub range: Option<DashRange>,
    /// The incident it comes from names no instance.
    pub unscoped_incident: bool,
}

pub fn all_instances() -> &'static str {
    i18n::t("noise.all_instances")
}

fn condition_fields(field: &str, pattern: &str) -> [MiniField; 2] {
    let choices = CONDITION_FIELDS
        .iter()
        .map(|key| condition_word(key).to_string())
        .collect();
    [
        MiniField::choice(i18n::t("noise.form_field"), condition_word(field), choices),
        MiniField::text(i18n::t("noise.form_pattern"), pattern)
            .with_hint(i18n::t("noise.form_pattern_hint")),
    ]
}

impl Draft {
    fn build(
        rows: Vec<(&str, String, Option<bool>)>,
        scopes: Vec<String>,
        scope: &str,
        note: &str,
    ) -> Self {
        let mut fields = Vec::new();
        let mut meta = Vec::new();
        for (field, pattern, tick) in rows {
            fields.extend(condition_fields(field, &pattern));
            meta.push(DraftRow {
                tick,
                original: pattern,
            });
        }
        fields.push(MiniField::choice(i18n::t("noise.form_scope"), scope, scopes));
        fields.push(MiniField::text(i18n::t("noise.form_note"), note).with_hint(i18n::t("noise.form_note_hint")));
        Self {
            form: MiniForm::new(fields),
            rows: meta,
            editing: None,
            saved: Vec::new(),
            preview: None,
            seq: 0,
            understood: false,
            range: None,
            unscoped_incident: false,
        }
    }

    /// A new rule starting from `conditions` (one empty criterion when none).
    pub fn new(conditions: &[Condition], scopes: Vec<String>, scope: Option<&str>) -> Self {
        let mut rows: Vec<(&str, String, Option<bool>)> = conditions
            .iter()
            .map(|c| (c.field.as_str(), c.pattern.clone(), None))
            .collect();
        if rows.is_empty() {
            rows.push(("principal", String::new(), None));
        }
        let mut draft = Self::build(rows, scopes, scope.unwrap_or(all_instances()), "");
        draft.form.set_active(1);
        draft
    }

    /// The values of an event as a tick list, user and database preselected.
    pub fn from_event(
        values: &[(&'static str, String)],
        scopes: Vec<String>,
        scope: Option<&str>,
    ) -> Self {
        let choices: Vec<_> = values
            .iter()
            .map(|(field, value)| {
                let ticked = matches!(*field, "principal" | "database");
                (*field, value.clone(), ticked)
            })
            .collect();
        Self::from_choices(&choices, scopes, scope)
    }

    /// Known values as a tick list of `(field, value, ticked)`.
    pub fn from_choices(
        choices: &[(&'static str, String, bool)],
        scopes: Vec<String>,
        scope: Option<&str>,
    ) -> Self {
        let rows = choices
            .iter()
            .map(|(field, value, ticked)| (*field, exact_pattern(value), Some(*ticked)))
            .collect();
        let mut draft = Self::build(rows, scopes, scope.unwrap_or(all_instances()), "");
        // Each value belongs to its field: only the tick can change.
        for field in draft.form.fields.iter_mut().step_by(2).take(choices.len()) {
            field.choices = vec![field.value.clone()];
        }
        draft.form.set_active(1);
        draft
    }

    /// Editing a saved rule; its scope cannot change.
    pub fn edit(rule: &ExclusionRule) -> Self {
        let conditions = rule.all_conditions();
        let rows = conditions
            .iter()
            .map(|c| (c.field.as_str(), c.pattern.clone(), None))
            .collect();
        let scope = match (rule.scope.as_str(), &rule.instance_id) {
            ("instance", Some(id)) => id.clone(),
            _ => all_instances().to_string(),
        };
        let mut draft = Self::build(rows, vec![scope.clone()], &scope, &rule.note);
        draft.editing = Some(rule.id.clone());
        draft.saved = conditions;
        draft.form.set_active(1);
        draft
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn tick(&self, row: usize) -> Option<bool> {
        self.rows.get(row).and_then(|row| row.tick)
    }

    /// Two values of one field can never both match, so ticking one unticks
    /// the rest.
    pub fn toggle_tick(&mut self, row: usize) {
        let Some(on) = self.tick(row).map(|tick| !tick) else {
            return;
        };
        if on {
            let field = self.form.value(row * 2).to_string();
            for (index, other) in self.rows.iter_mut().enumerate() {
                if other.tick == Some(true) && self.form.value(index * 2) == field {
                    other.tick = Some(false);
                }
            }
        }
        self.rows[row].tick = Some(on);
        self.understood = false;
    }

    pub fn add_condition(&mut self) {
        let at = self.rows.len() * 2;
        self.form
            .fields
            .splice(at..at, condition_fields("principal", ""));
        self.rows.push(DraftRow {
            tick: None,
            original: String::new(),
        });
        self.form.set_active(at + 1);
        self.understood = false;
    }

    /// Removes one condition; the last one stays.
    pub fn remove_condition(&mut self, row: usize) {
        if self.rows.len() < 2 || row >= self.rows.len() {
            return;
        }
        self.rows.remove(row);
        self.form.fields.drain(row * 2..row * 2 + 2);
        self.form.set_active(row.min(self.rows.len() - 1) * 2 + 1);
        self.understood = false;
    }

    pub fn instance(&self) -> Option<String> {
        let value = self.form.value(self.rows.len() * 2);
        (value != all_instances()).then(|| value.to_string())
    }

    pub fn note(&self) -> &str {
        self.form.value(self.rows.len() * 2 + 1)
    }

    /// The criteria that will be saved.
    pub fn conditions(&self) -> Result<Vec<Condition>, String> {
        let mut out: Vec<Condition> = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if row.tick == Some(false) {
                continue;
            }
            let word = self.form.value(index * 2);
            let field = CONDITION_FIELDS
                .into_iter()
                .find(|key| condition_word(key) == word)
                .unwrap_or(word);
            let mut pattern = self.form.value(index * 2 + 1);
            if pattern != row.original {
                pattern = pattern.trim();
            }
            let condition = Condition {
                field: field.to_string(),
                pattern: pattern.to_string(),
            };
            validate_condition(&condition).map_err(|err| {
                i18n::t_fmt(
                    "noise.condition_error",
                    &[("index", &(index + 1).to_string()), ("error", &err)],
                )
            })?;
            if out.contains(&condition) {
                return Err(i18n::t_fmt(
                    "noise.condition_duplicate",
                    &[("index", &(index + 1).to_string())],
                ));
            }
            out.push(condition);
        }
        if out.is_empty() {
            return Err(i18n::t("noise.err_no_conditions").to_string());
        }
        Ok(out)
    }

    /// Starts preview number `seq` and returns its request, if the rule is
    /// complete enough to ask.
    pub fn request_preview(&mut self, seq: u64, range: DashRange) -> Option<Value> {
        self.seq = seq;
        self.understood = false;
        let range = self.range.unwrap_or(range);
        let body = self
            .conditions()
            .and_then(|c| preview_body(&c, self.instance().as_deref(), range))
            .ok();
        self.preview = body.is_some().then_some(PreviewState::Loading);
        body
    }

    /// Takes an answer only if it is the one still awaited.
    pub fn apply_preview(&mut self, seq: u64, state: PreviewState) {
        if self.seq == seq && self.preview.is_some() {
            self.preview = Some(state);
            self.understood = false;
        }
    }

    /// Editing only the note hides nothing more, so it needs no preview.
    fn only_note(&self) -> bool {
        self.editing.is_some() && self.conditions().is_ok_and(|c| c == self.saved)
    }

    /// The preview that stands between the rule and saving it.
    fn gate(&self) -> &PreviewState {
        self.preview.as_ref().unwrap_or(&PreviewState::Loading)
    }

    pub fn acknowledgement(&self) -> Option<String> {
        if self.only_note() {
            return None;
        }
        acknowledgement_for(self.gate())
    }

    pub fn toggle_understood(&mut self) {
        self.understood = !self.understood && self.acknowledgement().is_some();
    }

    /// Whether the preview is still to come.
    pub fn checking(&self) -> bool {
        !self.only_note() && matches!(self.gate(), PreviewState::Loading)
    }

    pub fn ready(&self) -> bool {
        self.only_note() || may_write(self.gate(), self.understood)
    }

    /// The body to send; `None` while it may not be saved.
    pub fn save(&self) -> Result<Option<Value>, String> {
        let conditions = self.conditions()?;
        if self.only_note() {
            return Ok(Some(json!({ "note": self.note().trim() })));
        }
        if !self.ready() {
            return Ok(None);
        }
        match self.editing {
            Some(_) => update_body(&conditions, self.note()).map(Some),
            None => create_body(self.instance().as_deref(), &conditions, self.note()).map(Some),
        }
    }
}

fn validate_condition(condition: &Condition) -> Result<(), String> {
    validate_field(&condition.field)?;
    validate_pattern(&condition.pattern)
}

fn validate_conditions(conditions: &[Condition]) -> Result<(), String> {
    if conditions.is_empty() {
        return Err(i18n::t("noise.err_conditions_empty").to_string());
    }
    conditions.iter().try_for_each(validate_condition)
}

/// Body of `POST /api/exclusions`. `instance` `None` means a global rule.
pub fn create_body(
    instance: Option<&str>,
    conditions: &[Condition],
    note: &str,
) -> Result<Value, String> {
    validate_conditions(conditions)?;
    let mut body = json!({ "conditions": conditions });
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

/// Body of `PATCH /api/exclusions/{id}` when the rule is edited.
pub fn update_body(conditions: &[Condition], note: &str) -> Result<Value, String> {
    validate_conditions(conditions)?;
    Ok(json!({ "conditions": conditions, "note": note.trim() }))
}

/// Body of `POST /api/exclusions/preview`.
pub fn preview_body(
    conditions: &[Condition],
    instance: Option<&str>,
    range: DashRange,
) -> Result<Value, String> {
    validate_conditions(conditions)?;
    let mut body = json!({ "conditions": conditions, "range": range.key() });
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

/// Percentage of a field's total count, formatted for the value rows.
pub fn percent(count: i64, total: i64) -> f64 {
    if total <= 0 || count <= 0 {
        0.0
    } else {
        (count as f64 / total as f64) * 100.0
    }
}

/// Compact count and percentage shown on one value row.
pub fn value_stats_label(count: i64, total: i64) -> String {
    i18n::t_fmt(
        "noise.value_stats",
        &[
            ("count", &format::format_count(count)),
            ("percent", &format!("{:.1}", percent(count, total))),
        ],
    )
}

/// Foot summary of the exclusions KPI block.
pub fn overview_summary(overview: &ExclusionOverview) -> String {
    let fallback_range = i18n::t("noise.overview_range_fallback");
    let range = if overview.range.is_empty() {
        fallback_range
    } else {
        overview.range.as_str()
    };
    let mut line = i18n::t_fmt(
        "noise.overview_summary",
        &[
            ("rules", &format::format_count(overview.active_rules)),
            ("events", &format::format_count(overview.hidden_events)),
            ("range", range),
            ("alarms", &format::format_count(overview.affected_alarms)),
        ],
    );
    if overview.partial {
        if let Some(from) = &overview.covered_from {
            line.push_str(&i18n::t_fmt(
                "noise.overview_partial_since",
                &[("date", &format::format_exact(from))],
            ));
        } else {
            line.push_str(i18n::t("noise.overview_partial"));
        }
    }
    line
}

/// Child index of flat suggestion row `flat` in the suggestions list, where
/// every field contributes one header child plus its rows (or one "empty"
/// child). `counts` holds the row count of each field in display order.
#[allow(dead_code)]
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

pub fn update_rule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    body: &Value,
) -> Result<(), String> {
    api::send_request(
        base,
        token,
        tls,
        "PATCH",
        &rule_path(id),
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
        assert_eq!(field_label("client_host"), "Dirección IP");
        assert_eq!(field_label("host_name"), "Máquina");
        assert_eq!(field_label("other"), "other");
        assert_eq!(FIELDS.len(), 7);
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
    fn rules_from_an_older_control_plane_ignore_server_side() {
        let rules = parse_rules(
            br#"[{"id":"1","scope":"global","field":"principal","pattern":"svc_*","enabled":true,"server_side":true},
            {"id":"2","scope":"global","field":"client_host","pattern":"10.*","enabled":true},
            {"id":"3","scope":"global","field":"action","pattern":"X","enabled":true,"server_side":null}]"#,
        )
        .unwrap();
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].field, "principal");
        assert_eq!(rules[2].pattern, "X");
    }
}

#[cfg(test)]
mod combined_tests {
    use super::*;

    fn cond(field: &str, pattern: &str) -> Condition {
        Condition {
            field: field.into(),
            pattern: pattern.into(),
        }
    }

    fn event(raw: &str) -> Event {
        Event {
            id: "e".into(),
            occurred_at: "2026-03-05T14:30:10Z".into(),
            received_at: String::new(),
            instance_id: "sql-01".into(),
            database_name: Some("Sales".into()),
            engine: "sqlserver".into(),
            category: "ddl".into(),
            action: "SELECT".into(),
            principal: "dom\\a*".into(),
            client_host: Some(String::new()),
            object_name: None,
            application_name: Some("SSMS".into()),
            statement: None,
            success: true,
            severity: "info".into(),
            session_id: String::new(),
            sequence_no: 0,
            raw: raw.into(),
            query_rows: None,
            query_ms: None,
            query_unlinked: false,
        }
    }

    fn scopes() -> Vec<String> {
        vec![all_instances().into(), "sql-01".into()]
    }

    fn ready(json: &str) -> PreviewState {
        PreviewState::Ready(parse_preview(json.as_bytes()).unwrap())
    }

    #[test]
    fn rule_reads_back_in_plain_words() {
        assert_eq!(
            read_back(&[
                cond("principal", "X"),
                cond("database", "Y"),
                cond("host_name", "Z")
            ]),
            "Usuario es X y Base es Y y Máquina es Z"
        );
        assert_eq!(
            read_back(&[cond("client_host", "10.*"), cond("object", "a[*]")]),
            "Dirección IP coincide con 10.* y Objeto es a*"
        );
    }

    #[test]
    fn event_offers_only_present_values_with_user_and_database_ticked() {
        let values = event_values(&event(r#"{"host_name":"WS01"}"#));
        let fields: Vec<&str> = values.iter().map(|(f, _)| *f).collect();
        assert_eq!(
            fields,
            [
                "principal",
                "database",
                "host_name",
                "application",
                "action"
            ]
        );
        let draft = Draft::from_event(&values, scopes(), Some("sql-01"));
        assert_eq!(
            (0..draft.len()).map(|i| draft.tick(i)).collect::<Vec<_>>(),
            [
                Some(true),
                Some(true),
                Some(false),
                Some(false),
                Some(false)
            ]
        );
        // Literal values are escaped.
        assert_eq!(
            draft.conditions().unwrap(),
            [cond("principal", "dom\\a[*]"), cond("database", "Sales")]
        );
        assert_eq!(draft.instance().as_deref(), Some("sql-01"));
        assert_eq!(draft.form.fields[0].choices, ["Usuario"]);
        assert!(!event_values(&event("x")).iter().any(|v| v.0 == "host_name"));
    }

    #[test]
    fn conditions_are_added_removed_and_validated() {
        let mut draft = Draft::new(&[], scopes(), None);
        assert_eq!(
            draft.conditions().unwrap_err(),
            "Criterio 1: El patrón no puede estar vacío"
        );
        assert!(draft.form.fields[1].editor().insert(" sa "));
        for _ in 0..20 {
            draft.add_condition();
        }
        assert_eq!(draft.len(), 21);
        assert!(draft.conditions().is_err());
        while draft.len() > 2 {
            draft.remove_condition(2);
        }
        assert!(draft.form.fields[3].editor().insert("sa"));
        assert_eq!(draft.conditions().unwrap_err(), "Criterio 2: está repetido");
        draft.remove_condition(1);
        draft.remove_condition(0);
        assert_eq!(draft.len(), 1);
        assert_eq!(draft.conditions().unwrap(), [cond("principal", "sa")]);
        assert_eq!(draft.instance(), None);
    }

    #[test]
    fn one_click_and_re_enable_wait_for_the_preview_and_its_box() {
        let write = PendingWrite::Exclude {
            field: "principal",
            value: "a*".into(),
            instance: Some("sql-01".into()),
        };
        let (mut pending, preview) = Pending::new(write, 1, DashRange::Last24h).unwrap();
        assert_eq!(
            preview,
            json!({"conditions":[{"field":"principal","pattern":"a[*]"}],"range":"24h","instance_id":"sql-01"})
        );
        for _ in 0..2 {
            pending.toggle_understood();
            assert_eq!(pending.confirm().unwrap(), None);
        }
        pending.apply_preview(1, PreviewState::Failed("x".into()));
        assert_eq!(pending.confirm().unwrap(), None);
        assert_eq!(pending.confirm().unwrap(), None);
        pending.toggle_understood();
        assert!(matches!(pending.confirm().unwrap(), Some(Write::Create(_))));
        pending.apply_preview(
            1,
            ready(r#"{"warnings":[{"code":"failed_logins","count":1}]}"#),
        );
        assert_eq!(pending.confirm().unwrap(), None);
    }

    fn rules(json: &str) -> ExclusionRule {
        parse_rules(json.as_bytes()).unwrap().remove(0)
    }

    #[test]
    fn enabling_a_rule_previews_and_rechecks_what_is_stored() {
        let listed = rules(r#"[{"id":"r1","conditions":[{"field":"principal","pattern":"sa"}]}]"#);
        let stored = rules(
            r#"[{"id":"r1","updated_at":"2026-03-06T10:00:00Z","conditions":[{"field":"principal","pattern":"*"}]}]"#,
        );
        let write = PendingWrite::Enable(Box::new(listed.clone()));
        let (mut pending, _) = Pending::new(write, 1, DashRange::Last24h).unwrap();
        assert_eq!(pending.confirm().unwrap(), None);
        pending.apply_stored(1, stored.clone(), ready("{}"));
        assert_eq!(pending.conditions(), [cond("principal", "*")]);
        assert_eq!(
            pending.confirm().unwrap(),
            Some(Write::Enable(Box::new(stored.clone())))
        );
        assert_eq!(recheck(&stored, Some(&stored)), Recheck::Same);
        assert_eq!(recheck(&listed, Some(&stored)), Recheck::Changed);
        assert_eq!(recheck(&stored, None), Recheck::Gone);
        let mut enabled = stored.clone();
        enabled.enabled = true;
        assert_eq!(recheck(&stored, Some(&enabled)), Recheck::AlreadyEnabled);
    }

    #[test]
    fn ticking_a_second_value_of_a_field_unticks_the_first() {
        let choices = [
            ("principal", "a".to_string(), true),
            ("database", "d".to_string(), true),
            ("principal", "b".to_string(), false),
        ];
        let mut draft = Draft::from_choices(&choices, scopes(), None);
        draft.toggle_tick(2);
        assert_eq!(
            draft.conditions().unwrap(),
            [cond("database", "d"), cond("principal", "b")]
        );
        draft.toggle_tick(2);
        assert_eq!(draft.conditions().unwrap(), [cond("database", "d")]);
    }

    #[test]
    fn keyboard_focus_skips_the_fields_that_cannot_be_edited() {
        fn tab(draft: &mut Draft, shift: bool) -> usize {
            draft.form.handle_key("tab", shift, false, false, || None);
            draft.form.active
        }
        // Editing: the scope (2) of a one-criterion rule is fixed.
        let rule = parse_rules(br#"[{"id":"r","field":"principal","pattern":"sa"}]"#)
            .unwrap()
            .remove(0);
        let mut draft = Draft::edit(&rule);
        assert_eq!(draft.form.active, 1);
        assert_eq!(tab(&mut draft, false), 3);
        assert_eq!(tab(&mut draft, true), 1);
        // From an event the field of every value is fixed too.
        let mut draft = Draft::from_event(&event_values(&event("{}")), scopes(), None);
        assert_eq!(draft.form.active, 1);
        assert_eq!(tab(&mut draft, false), 3);
        assert_eq!(tab(&mut draft, true), 1);
        let note = draft.len() * 2 + 1;
        assert_eq!(tab(&mut draft, true), note);
    }

    #[test]
    fn saved_rule_is_edited_with_every_condition_and_its_scope() {
        let rule = parse_rules(
            br#"[{"id":"r1","scope":"instance","instance_id":"sql-01","field":"","pattern":"",
            "conditions":[{"field":"principal","pattern":"a "},{"field":"database","pattern":"d"}],
            "enabled":true,"note":"n","created_at":"2026-03-05T14:30:10Z","created_by":"ana",
            "updated_at":"2026-03-06T10:00:00Z","updated_by":"bob"}]"#,
        )
        .unwrap()
        .remove(0);
        assert_eq!(
            rule.history_line(),
            "Creada por ana el 2026-03-05 14:30:10 UTC · modificada por bob el 2026-03-06 10:00:00 UTC"
        );
        let mut draft = Draft::edit(&rule);
        assert_eq!(draft.editing.as_deref(), Some("r1"));
        assert_eq!(draft.instance().as_deref(), Some("sql-01"));
        // Untouched criteria are not sent again and need no preview.
        assert_eq!(draft.save().unwrap(), Some(json!({"note":"n"})));
        draft.remove_condition(1);
        draft.request_preview(1, DashRange::Last24h).unwrap();
        draft.apply_preview(1, ready("{}"));
        assert_eq!(
            draft.save().unwrap(),
            Some(json!({"note":"n","conditions":[{"field":"principal","pattern":"a "}]}))
        );
    }

    #[test]
    fn nothing_is_saved_while_the_preview_is_pending() {
        let mut draft = Draft::new(&[cond("principal", "sa")], scopes(), None);
        let body = draft.request_preview(1, DashRange::Last7d).unwrap();
        assert_eq!(
            body,
            json!({"conditions":[{"field":"principal","pattern":"sa"}],"range":"7d"})
        );
        draft.request_preview(2, DashRange::Last7d).unwrap();
        draft.apply_preview(1, ready(r#"{"matched":9}"#));
        assert!(matches!(draft.preview, Some(PreviewState::Loading)));
        for _ in 0..2 {
            draft.toggle_understood();
            assert_eq!(draft.save().unwrap(), None);
        }
        assert!(draft.checking() && draft.acknowledgement().is_none());
        draft.apply_preview(2, ready("{}"));
        assert_eq!(
            draft.save().unwrap(),
            Some(json!({"scope":"global","conditions":[{"field":"principal","pattern":"sa"}]}))
        );
    }

    #[test]
    fn a_failed_preview_needs_its_box_ticked_apart_from_saving() {
        let mut draft = Draft::new(&[cond("principal", "sa")], scopes(), None);
        draft.request_preview(1, DashRange::Last24h).unwrap();
        draft.apply_preview(1, PreviewState::Failed("422".into()));
        // Pressing save again and again accepts nothing.
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(draft.acknowledgement().as_deref(), Some(understand_unknown()));
        draft.toggle_understood();
        assert!(draft.save().unwrap().is_some());
        // A new answer or a change of criteria or scope clears it.
        draft.apply_preview(1, PreviewState::Failed("again".into()));
        assert_eq!(draft.save().unwrap(), None);
        draft.toggle_understood();
        draft.request_preview(2, DashRange::Last24h).unwrap();
        draft.apply_preview(2, PreviewState::Failed("x".into()));
        assert_eq!(draft.save().unwrap(), None);
    }

    #[test]
    fn warnings_and_alarms_are_plain_words_and_need_their_box_ticked() {
        let json = r#"{"matched":3,"conditions":[{"field":"principal","pattern":"sa","matched":7}],
            "events":[{"occurred_at":"2026-03-05T14:30:10Z","principal":"sa","action":"LOGIN","database_name":null,"host_name":"WS01"}],
            "warnings":[{"code":"failed_logins","count":2},{"code":"admin_account","count":1,"accounts":["sa"]},
            {"code":"matches_any_value","count":3,"fields":["database"]}],
            "alarm_rules":[{"id":"1","name":"Fallos","events":2}]}"#;
        let preview = parse_preview(json.as_bytes()).unwrap();
        assert_eq!(preview.conditions[0].matched, 7);
        assert_eq!(
            preview.events[0].line(),
            "2026-03-05 14:30:10 UTC · sa · LOGIN · máquina WS01"
        );
        let notices = preview.notices();
        assert_eq!(notices[0], "Ocultaría 2 inicios de sesión fallidos.");
        assert_eq!(
            notices[1],
            "Ocultaría todo lo que hace la cuenta administradora sa (1 eventos de esa cuenta)."
        );
        assert_eq!(
            notices[2],
            "El criterio sobre Base coincide con cualquier valor (3 eventos)."
        );
        assert_eq!(notices[3], "La alarma «Fallos» perdería 2 eventos.");

        let mut draft = Draft::new(&[cond("principal", "sa")], scopes(), None);
        draft.request_preview(1, DashRange::Last24h).unwrap();
        draft.apply_preview(1, ready(json));
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(
            draft.acknowledgement().as_deref(),
            Some(understand_warnings())
        );
        draft.toggle_understood();
        assert!(draft.save().unwrap().is_some());
    }

    #[test]
    fn a_partial_count_names_no_range_and_needs_its_box_ticked() {
        const DATE: &str = "2026-03-05 14:30:10 UTC";
        let json = r#"{"matched":1,"total":4,"range":"30d","partial":true,"covered_from":"2026-03-05T14:30:10Z"}"#;
        let warned = r#"{"partial":true,"covered_from":"2026-03-05T14:30:10Z",
            "warnings":[{"code":"failed_logins","count":1}]}"#;
        let preview = parse_preview(json.as_bytes()).unwrap();
        assert_eq!(
            preview.line(),
            format!("coincide con 1 de 4 desde el {DATE}")
        );
        assert_eq!(
            preview.partial_line(),
            Some(format!(
                "Contado con los eventos desde {DATE}; puede haber más."
            ))
        );
        let full = parse_preview(br#"{"partial":false,"covered_from":null}"#).unwrap();
        assert_eq!(full.partial_line(), None);

        let unchecked = format!("no se revisaron los eventos anteriores al {DATE}");
        let mut draft = Draft::new(&[cond("principal", "sa")], scopes(), None);
        draft.request_preview(1, DashRange::Last30d).unwrap();
        draft.apply_preview(1, ready(json));
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(
            draft.acknowledgement().as_deref(),
            Some(format!("Entiendo que {unchecked}").as_str())
        );
        draft.toggle_understood();
        assert!(draft.save().unwrap().is_some());
        // One box covers both, saying both; a new answer clears it.
        draft.apply_preview(1, ready(warned));
        assert_eq!(draft.save().unwrap(), None);
        assert_eq!(
            draft.acknowledgement().as_deref(),
            Some(format!("He leído las advertencias y entiendo que {unchecked}").as_str())
        );

        // The one-click exclusion and re-enabling share the rule.
        let rule =
            parse_rules(br#"[{"id":"r1","conditions":[{"field":"principal","pattern":"sa"}]}]"#)
                .unwrap()
                .remove(0);
        for write in [
            PendingWrite::Exclude {
                field: "principal",
                value: "sa".into(),
                instance: None,
            },
            PendingWrite::Enable(Box::new(rule)),
        ] {
            let (mut pending, _) = Pending::new(write, 1, DashRange::Last30d).unwrap();
            pending.apply_preview(1, ready(json));
            assert_eq!(pending.confirm().unwrap(), None);
            pending.toggle_understood();
            assert!(pending.confirm().unwrap().is_some());
        }
    }

    #[test]
    fn condition_limit_is_said_in_plain_words() {
        let server = "invalid exclusion: too many exclusion conditions for one SQL Server query: 1990 of 2000 are already used by the enabled rules, 10 available, this rule needs 12";
        assert_eq!(
            plain_error(server.into()),
            "No hay sitio para esta regla: las reglas activas ya usan 1990 de 2000 criterios, quedan 10 y esta regla necesita 12."
        );
        assert_eq!(plain_error("otro".into()), "otro");
    }

    #[test]
    fn bodies_reject_invalid_conditions() {
        assert!(create_body(None, &[], "").is_err());
        assert_eq!(
            create_body(None, &[cond("nope", "x")], "").unwrap_err(),
            "Campo desconocido \"nope\""
        );
        assert!(update_body(&[cond("action", &"x".repeat(257))], "").is_err());
        assert_eq!(
            create_body(Some("sql-01"), &[cond("object", "x")], " n ").unwrap(),
            json!({"scope":"instance","instance_id":"sql-01","note":"n",
                "conditions":[{"field":"object","pattern":"x"}]})
        );
    }
}

#[cfg(test)]
mod v051_noise_tests {
    use super::*;

    #[test]
    fn overview_parses_kpis_and_path_names_scope_and_range() {
        let overview = parse_overview(br#"{"range":"7d","active_rules":3,"hidden_events":120,"affected_alarms":2,"partial":true,"covered_from":"2026-01-01T00:00:00Z"}"#).unwrap();
        assert_eq!(overview.range, "7d");
        assert_eq!(overview.active_rules, 3);
        assert_eq!(overview.hidden_events, 120);
        assert_eq!(overview.affected_alarms, 2);
        assert!(overview.partial);
        assert_eq!(
            overview.covered_from.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        let empty = parse_overview(b"{}").unwrap();
        assert_eq!(empty, ExclusionOverview::default());
        assert_eq!(
            overview_path(None, DashRange::Last24h),
            "/api/exclusions/overview?range=24h"
        );
        assert_eq!(
            overview_path(Some("sql 01"), DashRange::All),
            "/api/exclusions/overview?instance_id=sql%2001&range=all"
        );
    }

    #[test]
    fn value_stats_show_bar_percentage_and_zero_counts() {
        assert_eq!(value_stats_label(805, 940), "805 · 85.6 %");
        assert_eq!(value_stats_label(0, 0), "0 · 0.0 %");
        let suggestions = parse_suggestions(
            br#"{"range":"24h","fields":{"principal":[{"value":"sa","count":5},{"value":"CORP\\maria","count":3}]}}"#,
        )
        .unwrap();
        assert_eq!(suggestions.total_count("principal"), 8);
        assert_eq!(
            suggestions
                .filtered_rows("principal", "MARIA")
                .iter()
                .map(|row| row.value.as_str())
                .collect::<Vec<_>>(),
            ["CORP\\maria"]
        );
        assert_eq!(suggestions.filtered_rows("action", "").len(), 0);
    }
}
