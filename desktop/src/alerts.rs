//! Recommended alarms (`GET /api/alarm-templates`) and the rule conditions.
//! Pure state and wording: no GPUI types, so it is unit tested. Behaviour and
//! Spanish wording follow the web console.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer};
use serde_json::{json, Map, Value};

use crate::i18n;
use crate::inputs::{MiniField, MiniForm};

/// Week days of a schedule, in the server's order, with their short label.
pub const DAYS: [(&str, &str); 7] = [
    ("mon", "lun"),
    ("tue", "mar"),
    ("wed", "mié"),
    ("thu", "jue"),
    ("fri", "vie"),
    ("sat", "sáb"),
    ("sun", "dom"),
];

pub fn no_channel_warning() -> &'static str {
    i18n::t("alerts.no_channel_warning")
}
pub fn newer_console() -> &'static str {
    i18n::t("alerts.newer_console")
}
pub fn fires_a_lot_warning() -> &'static str {
    i18n::t("alerts.fires_a_lot")
}
pub fn preview_incomplete() -> &'static str {
    i18n::t("alerts.preview_incomplete")
}

/// Server limits of the list inputs and of the conditions.
const MAX_LIST: usize = 20;
const MAX_AFTER_FAILURES_MINUTES: f64 = 1440.0;
const MAX_LEARNING_DAYS: i64 = 365;
const MAX_ROWS_OVER: i64 = 1_000_000_000;

pub fn day_label(day: &str) -> &str {
    match day {
        "mon" => i18n::t("alerts.day_mon"),
        "tue" => i18n::t("alerts.day_tue"),
        "wed" => i18n::t("alerts.day_wed"),
        "thu" => i18n::t("alerts.day_thu"),
        "fri" => i18n::t("alerts.day_fri"),
        "sat" => i18n::t("alerts.day_sat"),
        "sun" => i18n::t("alerts.day_sun"),
        other => other,
    }
}

/// Conditions a rule (or a template) has on top of its filter, kept as the
/// server sent them so they can be sent back unchanged.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct RuleConditions {
    #[serde(default)]
    pub after_failures: Option<Value>,
    #[serde(default)]
    pub outside_schedule: Option<Value>,
    #[serde(default)]
    pub first_seen: Option<Value>,
    #[serde(default)]
    pub rows_over: Option<Value>,
    #[serde(default)]
    pub classified: Option<Value>,
}

impl RuleConditions {
    fn entries(&self) -> [(&'static str, &Option<Value>); 5] {
        [
            ("after_failures", &self.after_failures),
            ("outside_schedule", &self.outside_schedule),
            ("first_seen", &self.first_seen),
            ("rows_over", &self.rows_over),
            ("classified", &self.classified),
        ]
    }

    /// Whether the rule or template has this condition set.
    pub fn contains(&self, name: &str) -> bool {
        self.entries()
            .into_iter()
            .any(|(key, value)| key == name && value.is_some())
    }

    /// One plain sentence per condition; `zone` names the schedule's clock.
    pub fn texts(&self, zone: &str) -> Vec<String> {
        self.entries()
            .into_iter()
            .filter_map(|(name, value)| Some((name, value.as_ref()?)))
            .map(|(name, value)| {
                condition_text(name, value, zone).unwrap_or_else(|| {
                    i18n::t_fmt(
                        "alerts.condition_fallback",
                        &[("name", name), ("value", &value.to_string())],
                    )
                })
            })
            .collect()
    }

    /// Adds the conditions that are set to a request body.
    pub fn merge_into(&self, body: &mut Value) {
        let Some(object) = body.as_object_mut() else {
            return;
        };
        for (name, value) in self.entries() {
            if let Some(value) = value {
                object.insert(name.to_string(), value.clone());
            }
        }
    }
}

/// `None` when the value does not have the expected shape.
fn condition_text(name: &str, value: &Value, zone: &str) -> Option<String> {
    Some(match name {
        "after_failures" => {
            let count = value.get("count")?.as_i64()?.to_string();
            let minutes = (value.get("window_seconds")?.as_f64()? / 60.0).to_string();
            i18n::t_fmt(
                "alerts.cond_after_failures",
                &[("count", &count), ("minutes", &minutes)],
            )
        }
        "outside_schedule" => {
            let days: Vec<&str> = value
                .get("days")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(day_label)
                .collect();
            let zone = if zone.is_empty() {
                String::new()
            } else {
                format!(" ({zone})")
            };
            i18n::t_fmt(
                "alerts.cond_outside_schedule",
                &[
                    ("days", &days.join(", ")),
                    ("from", value.get("from")?.as_str()?),
                    ("to", value.get("to")?.as_str()?),
                    ("zone", &zone),
                ],
            )
        }
        "first_seen" => {
            let days = value.get("learning_days")?.as_i64()?.to_string();
            i18n::t_fmt("alerts.cond_first_seen", &[("days", &days)])
        }
        "classified" => match value.as_bool()? {
            true => i18n::t("alerts.cond_classified").to_string(),
            false => i18n::t("alerts.cond_unclassified").to_string(),
        },
        _ => {
            let rows = value.as_i64()?.to_string();
            i18n::t_fmt("alerts.cond_rows_over", &[("rows", &rows)])
        }
    })
}

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Localized {
    #[serde(default)]
    pub es: String,
    #[serde(default)]
    pub en: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TemplateInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CoverageGap {
    #[serde(default)]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub missing_categories: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub missing_data: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AlarmTemplate {
    #[serde(default)]
    pub key: String,
    #[serde(default, deserialize_with = "null_default")]
    pub name: Localized,
    #[serde(default, deserialize_with = "null_default")]
    pub explanation: Localized,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub threshold: Option<i64>,
    #[serde(default)]
    pub window_seconds: Option<i64>,
    #[serde(default, deserialize_with = "null_default")]
    pub inputs: Vec<TemplateInput>,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub rule_id: Option<String>,
    #[serde(default)]
    pub rule_enabled: Option<bool>,
    #[serde(default, deserialize_with = "null_default")]
    pub coverage_gaps: Vec<CoverageGap>,
    #[serde(flatten)]
    pub conditions: RuleConditions,
}

const KNOWN_INPUTS: [&str; 10] = [
    "threshold",
    "window_seconds",
    "silence_minutes",
    "channel_ids",
    "accounts",
    "exclude_principals",
    "after_failures",
    "outside_schedule",
    "first_seen",
    "rows_over",
];

fn category_label(category: &str) -> &str {
    match category {
        "login" => i18n::t("alerts.category_login"),
        "ddl" => i18n::t("alerts.category_ddl"),
        "dml" => i18n::t("alerts.category_dml"),
        "permission" => i18n::t("alerts.category_permission"),
        "admin" => i18n::t("alerts.category_admin"),
        other => other,
    }
}

impl Localized {
    fn pick(&self) -> &str {
        if i18n::current() == i18n::Lang::En && !self.en.is_empty() {
            &self.en
        } else {
            &self.es
        }
    }
}

impl AlarmTemplate {
    pub fn title(&self) -> &str {
        let name = self.name.pick();
        if name.is_empty() {
            &self.key
        } else {
            name
        }
    }

    pub fn explanation(&self) -> &str {
        self.explanation.pick()
    }

    fn input(&self, name: &str) -> Option<&TemplateInput> {
        self.inputs.iter().find(|input| input.name == name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.input(name).is_some()
    }

    /// The server asks for a value this console has no field for.
    pub fn needs_newer_console(&self) -> bool {
        self.inputs
            .iter()
            .any(|input| !KNOWN_INPUTS.contains(&input.name.as_str()))
    }

    pub fn severity_label(&self) -> &str {
        match self.severity.as_str() {
            "critical" => i18n::t("alerts.severity_critical"),
            "high" => i18n::t("alerts.severity_high"),
            "medium" => i18n::t("alerts.severity_medium"),
            other => other,
        }
    }

    pub fn state_label(&self) -> Option<&'static str> {
        match (self.active, self.rule_enabled) {
            (false, _) => None,
            (true, Some(false)) => Some(i18n::t("alerts.state_active_but_disabled")),
            (true, _) => Some(i18n::t("alerts.state_active")),
        }
    }

    pub fn accounts_label(&self) -> &'static str {
        match self.key.as_str() {
            "restore" => i18n::t("alerts.accounts_restore"),
            "ssms" => i18n::t("alerts.accounts_ssms"),
            _ => i18n::t("alerts.accounts_default"),
        }
    }

    /// The coverage gaps in plain words; `name` resolves an instance id.
    pub fn coverage_texts(&self, name: impl Fn(&str) -> String) -> Vec<String> {
        let mut out = Vec::new();
        for gap in &self.coverage_gaps {
            let instance = name(&gap.instance_id);
            if !gap.missing_categories.is_empty() {
                let categories: Vec<&str> = gap
                    .missing_categories
                    .iter()
                    .map(|category| category_label(category))
                    .collect();
                out.push(i18n::t_fmt(
                    "alerts.gap_categories",
                    &[
                        ("instance", instance.as_str()),
                        ("categories", &categories.join(", ")),
                    ],
                ));
            }
            let message = gap.message.trim();
            if !message.is_empty() {
                out.push(i18n::t_fmt(
                    "alerts.gap_message",
                    &[("instance", instance.as_str()), ("message", message)],
                ));
            }
            for data in &gap.missing_data {
                out.push(if data == "row_counts" {
                    i18n::t_fmt("alerts.gap_row_counts", &[("instance", instance.as_str())])
                } else if data == "baseline" {
                    if message.is_empty() {
                        i18n::t_fmt("alerts.gap_no_baseline", &[("instance", instance.as_str())])
                    } else {
                        continue;
                    }
                } else {
                    i18n::t_fmt(
                        "alerts.gap_missing_data",
                        &[("instance", instance.as_str()), ("data", data.as_str())],
                    )
                });
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StateFilter {
    #[default]
    All,
    Inactive,
    Active,
}

impl StateFilter {
    pub const ALL: [StateFilter; 3] = [Self::All, Self::Inactive, Self::Active];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => i18n::t("alerts.filter_all"),
            Self::Inactive => i18n::t("alerts.filter_inactive"),
            Self::Active => i18n::t("alerts.filter_active"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Inactive,
            Self::Inactive => Self::Active,
            Self::Active => Self::All,
        }
    }

    fn admits(self, active: bool) -> bool {
        match self {
            Self::All => true,
            Self::Inactive => !active,
            Self::Active => active,
        }
    }
}

const GROUPS: [(&str, &[&str]); 4] = [
    (
        "alerts.group_login",
        &["brute", "spray", "sa", "bfok", "newhost", "ssms", "denied"],
    ),
    (
        "alerts.group_permissions",
        &["sysadmin", "login", "offhours", "ownership", "serverrole"],
    ),
    (
        "alerts.group_data",
        &[
            "drop",
            "ddl",
            "restore",
            "massread",
            "trustworthy",
            "classified",
        ],
    ),
    (
        "alerts.group_server",
        &["xp", "audit", "config", "linked", "clr", "baseline"],
    ),
];

/// Templates by topic, the most severe first; empty groups are left out.
pub fn group_templates(
    list: &[AlarmTemplate],
    filter: StateFilter,
) -> Vec<(&'static str, Vec<&AlarmTemplate>)> {
    let rank = |template: &&AlarmTemplate| match template.severity.as_str() {
        "critical" => 0,
        "high" => 1,
        "medium" => 2,
        _ => 3,
    };
    let group_of = |key: &str| {
        GROUPS
            .iter()
            .position(|(_, keys)| keys.contains(&key))
            .unwrap_or(GROUPS.len())
    };
    GROUPS
        .iter()
        .map(|(title, _)| *title)
        .chain(["alerts.group_other"])
        .enumerate()
        .filter_map(|(group, title)| {
            let mut items: Vec<&AlarmTemplate> = list
                .iter()
                .filter(|t| filter.admits(t.active) && group_of(&t.key) == group)
                .collect();
            items.sort_by_key(rank);
            (!items.is_empty()).then_some((i18n::t(title), items))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKey {
    Accounts,
    Threshold,
    Window,
    FailCount,
    FailWindow,
    LearningDays,
    RowsOver,
    Silence,
    From,
    To,
    Exclude,
}

impl FieldKey {
    /// The template input this field belongs to.
    pub fn input(self) -> &'static str {
        match self {
            Self::Accounts => "accounts",
            Self::Threshold => "threshold",
            Self::Window => "window_seconds",
            Self::FailCount | Self::FailWindow => "after_failures",
            Self::LearningDays => "first_seen",
            Self::RowsOver => "rows_over",
            Self::Silence => "silence_minutes",
            Self::From | Self::To => "outside_schedule",
            Self::Exclude => "exclude_principals",
        }
    }

    pub fn label(self, template: &AlarmTemplate) -> &'static str {
        match self {
            Self::Accounts => template.accounts_label(),
            Self::Threshold => i18n::t("alerts.field_threshold"),
            Self::Window => i18n::t("alerts.field_window"),
            Self::FailCount => i18n::t("alerts.field_fail_count"),
            Self::FailWindow => i18n::t("alerts.field_fail_window"),
            Self::LearningDays => i18n::t("alerts.field_learning_days"),
            Self::RowsOver => i18n::t("alerts.field_rows_over"),
            Self::Silence => i18n::t("alerts.field_silence"),
            Self::From => i18n::t("alerts.field_from"),
            Self::To => i18n::t("alerts.field_to"),
            Self::Exclude => i18n::t("alerts.field_exclude"),
        }
    }

    /// Field order of the panel.
    const ORDER: [FieldKey; 11] = [
        Self::Accounts,
        Self::Threshold,
        Self::Window,
        Self::FailCount,
        Self::FailWindow,
        Self::LearningDays,
        Self::RowsOver,
        Self::Silence,
        Self::From,
        Self::To,
        Self::Exclude,
    ];
}

/// What is typed and chosen in the activation panel of one template.
#[derive(Debug, Clone, Default)]
pub struct TemplateForm {
    /// Which value each field of `fields` holds, in the same order.
    pub keys: Vec<FieldKey>,
    pub fields: MiniForm,
    pub days: Vec<String>,
    pub channel_ids: Vec<String>,
    /// The template takes notification channels (`channel_ids` input).
    channel_input: bool,
}

fn minutes(seconds: Option<i64>) -> String {
    match seconds {
        Some(seconds) if seconds != 0 => format!("{}", seconds as f64 / 60.0),
        _ => String::new(),
    }
}

fn number(value: Option<i64>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// Comma or line separated values, trimmed and without repeats.
fn list_values(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in raw.split([',', '\n']).map(str::trim) {
        if !value.is_empty() && !out.iter().any(|known| known == value) {
            out.push(value.to_string());
        }
    }
    out
}

fn whole_in(raw: &str, min: i64, max: i64) -> Option<i64> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| (min..=max).contains(value))
}

fn positive_minutes(raw: &str) -> Option<f64> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn time_of_day(raw: &str) -> bool {
    let Some((hours, mins)) = raw.split_once(':') else {
        return false;
    };
    hours.len() == 2
        && mins.len() == 2
        && whole_in(hours, 0, 23).is_some()
        && whole_in(mins, 0, 59).is_some()
}

impl TemplateForm {
    pub fn from_template(template: &AlarmTemplate) -> Self {
        let conditions = &template.conditions;
        let part = |value: &Option<Value>, key: &str| value.as_ref()?.get(key).cloned();
        let text = |value: &Option<Value>, key: &str| {
            part(value, key)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        let int = |value: &Option<Value>, key: &str| part(value, key).and_then(|v| v.as_i64());
        let keys: Vec<FieldKey> = FieldKey::ORDER
            .into_iter()
            .filter(|key| template.has(key.input()))
            .collect();
        let fields = keys
            .iter()
            .map(|key| {
                let value = match key {
                    FieldKey::Accounts | FieldKey::Exclude => String::new(),
                    FieldKey::Threshold => number(template.threshold),
                    FieldKey::Window => minutes(template.window_seconds),
                    FieldKey::FailCount => number(int(&conditions.after_failures, "count")),
                    FieldKey::FailWindow => {
                        minutes(int(&conditions.after_failures, "window_seconds"))
                    }
                    FieldKey::LearningDays => number(int(&conditions.first_seen, "learning_days")),
                    FieldKey::RowsOver => {
                        number(conditions.rows_over.as_ref().and_then(Value::as_i64))
                    }
                    FieldKey::Silence => "0".to_string(),
                    FieldKey::From => text(&conditions.outside_schedule, "from"),
                    FieldKey::To => text(&conditions.outside_schedule, "to"),
                };
                MiniField::text(key.label(template), value)
            })
            .collect();
        let days = part(&conditions.outside_schedule, "days")
            .and_then(|days| serde_json::from_value(days).ok())
            .unwrap_or_default();
        Self {
            keys,
            fields: MiniForm::new(fields),
            days,
            channel_ids: Vec::new(),
            channel_input: template.has("channel_ids"),
        }
    }

    pub fn value(&self, key: FieldKey) -> &str {
        self.keys
            .iter()
            .position(|known| *known == key)
            .map_or("", |index| self.fields.value(index))
    }

    pub fn set(&mut self, key: FieldKey, value: &str) {
        if let Some(index) = self.keys.iter().position(|known| *known == key) {
            self.fields.fields[index].set_value(value);
        }
    }

    pub fn toggle_day(&mut self, day: usize) {
        let Some((day, _)) = DAYS.get(day) else {
            return;
        };
        match self.days.iter().position(|known| known == day) {
            Some(at) => {
                self.days.remove(at);
            }
            None => self.days.push((*day).to_string()),
        }
    }

    pub fn toggle_channel(&mut self, id: &str) {
        match self.channel_ids.iter().position(|known| known == id) {
            Some(at) => {
                self.channel_ids.remove(at);
            }
            None => self.channel_ids.push(id.to_string()),
        }
    }

    /// A condition left completely empty (no default) is not sent.
    fn blank(&self, input: &str) -> bool {
        let empty = |key| self.value(key).trim().is_empty();
        match input {
            "after_failures" => empty(FieldKey::FailCount) && empty(FieldKey::FailWindow),
            "outside_schedule" => {
                self.days.is_empty() && empty(FieldKey::From) && empty(FieldKey::To)
            }
            "first_seen" => empty(FieldKey::LearningDays),
            _ => empty(FieldKey::RowsOver),
        }
    }

    /// `input name -> message` for every wrong value.
    pub fn validate(&self, template: &AlarmTemplate) -> BTreeMap<&'static str, String> {
        let mut errors = BTreeMap::new();
        let mut fail = |name: &'static str, message: &str| {
            errors.insert(name, message.to_string());
        };
        for input in &template.inputs {
            let Some(name) = KNOWN_INPUTS.into_iter().find(|name| *name == input.name) else {
                continue;
            };
            let limits = |min, max| (input.min.unwrap_or(min), input.max.unwrap_or(max));
            match name {
                "threshold" => {
                    if whole_in(self.value(FieldKey::Threshold), 1, i64::MAX).is_none() {
                        fail(name, i18n::t("alerts.err_threshold"));
                    }
                }
                "window_seconds" => {
                    if positive_minutes(self.value(FieldKey::Window)).is_none() {
                        fail(name, i18n::t("alerts.err_window"));
                    }
                }
                "silence_minutes" => {
                    if whole_in(self.value(FieldKey::Silence), 0, i64::MAX).is_none() {
                        fail(name, i18n::t("alerts.err_silence"));
                    }
                }
                "accounts" | "exclude_principals" => {
                    let accounts = name == "accounts";
                    let key = if accounts {
                        FieldKey::Accounts
                    } else {
                        FieldKey::Exclude
                    };
                    let count = list_values(self.value(key)).len();
                    if accounts && count == 0 {
                        fail(name, i18n::t("alerts.err_accounts_empty"));
                    } else if count > MAX_LIST {
                        fail(name, i18n::t("alerts.err_list_max"));
                    }
                }
                "after_failures" => {
                    let valid = whole_in(self.value(FieldKey::FailCount), 1, i64::MAX).is_some()
                        && positive_minutes(self.value(FieldKey::FailWindow))
                            .is_some_and(|m| m <= MAX_AFTER_FAILURES_MINUTES);
                    if !self.blank(name) && !valid {
                        fail(name, i18n::t("alerts.err_after_failures"));
                    }
                }
                "outside_schedule" => {
                    let (from, to) = (self.value(FieldKey::From), self.value(FieldKey::To));
                    let valid = !self.days.is_empty()
                        && time_of_day(from)
                        && (time_of_day(to) || to == "24:00")
                        && from != to;
                    if !self.blank(name) && !valid {
                        fail(name, i18n::t("alerts.err_schedule"));
                    }
                }
                "first_seen" => {
                    let (min, max) = limits(1, MAX_LEARNING_DAYS);
                    let value = self.value(FieldKey::LearningDays);
                    if !self.blank(name) && whole_in(value, min, max).is_none() {
                        fail(name, i18n::t("alerts.err_learning"));
                    }
                }
                "rows_over" => {
                    let (min, max) = limits(1, MAX_ROWS_OVER);
                    let value = self.value(FieldKey::RowsOver);
                    if !self.blank(name) && whole_in(value, min, max).is_none() {
                        fail(name, i18n::t("alerts.err_rows_over"));
                    }
                }
                _ => {}
            }
        }
        errors
    }

    /// Body of preview and activate: only what the template's inputs list.
    /// Call it on a form that validates.
    pub fn body(&self, template: &AlarmTemplate) -> Value {
        let int = |key| self.value(key).trim().parse::<i64>().unwrap_or_default();
        let seconds =
            |key| (positive_minutes(self.value(key)).unwrap_or_default() * 60.0).round() as i64;
        let mut body = Map::new();
        let mut put = |name: &str, value: Value| {
            body.insert(name.to_string(), value);
        };
        for input in &template.inputs {
            match input.name.as_str() {
                "threshold" => put("threshold", json!(int(FieldKey::Threshold))),
                "window_seconds" => put("window_seconds", json!(seconds(FieldKey::Window))),
                "silence_minutes" => put("silence_minutes", json!(int(FieldKey::Silence))),
                "channel_ids" => put("channel_ids", json!(self.channel_ids)),
                "accounts" => put(
                    "accounts",
                    json!(list_values(self.value(FieldKey::Accounts))),
                ),
                "exclude_principals" => {
                    let values = list_values(self.value(FieldKey::Exclude));
                    if !values.is_empty() {
                        put("exclude_principals", json!(values));
                    }
                }
                "after_failures" if !self.blank("after_failures") => put(
                    "after_failures",
                    json!({
                        "count": int(FieldKey::FailCount),
                        "window_seconds": seconds(FieldKey::FailWindow),
                    }),
                ),
                "outside_schedule" if !self.blank("outside_schedule") => {
                    let days: Vec<&str> = DAYS
                        .iter()
                        .map(|(day, _)| *day)
                        .filter(|day| self.days.iter().any(|known| known == day))
                        .collect();
                    put(
                        "outside_schedule",
                        json!({
                            "days": days,
                            "from": self.value(FieldKey::From),
                            "to": self.value(FieldKey::To),
                        }),
                    );
                }
                "first_seen" if !self.blank("first_seen") => put(
                    "first_seen",
                    json!({"learning_days": int(FieldKey::LearningDays)}),
                ),
                "rows_over" if !self.blank("rows_over") => {
                    put("rows_over", json!(int(FieldKey::RowsOver)))
                }
                _ => {}
            }
        }
        Value::Object(body)
    }

    /// What the preview counts (channels and silence do not change it), or
    /// `None` while a value is missing or wrong.
    pub fn preview_body(&self, template: &AlarmTemplate) -> Option<Value> {
        let mut errors = self.validate(template);
        errors.remove("silence_minutes");
        if !errors.is_empty() {
            return None;
        }
        let mut body = self.body(template);
        let object = body.as_object_mut()?;
        object.remove("channel_ids");
        object.remove("silence_minutes");
        Some(body)
    }
}

/// A failed activation, explained.
pub struct ActivationError {
    /// Input the server rejected, to show the text next to it.
    pub field: Option<&'static str>,
    pub text: String,
    /// The catalog is out of date and has to be read again.
    pub reload: bool,
}

/// Reads the API client's error message (it carries the HTTP status and the
/// server's text).
pub fn activation_error(template: &AlarmTemplate, message: &str) -> ActivationError {
    let plain = |text: String, reload| ActivationError {
        field: None,
        text,
        reload,
    };
    if message.contains("HTTP 409 ") {
        return plain(i18n::t("alerts.err_already_active").to_string(), true);
    }
    if message.contains("HTTP 404 ") {
        return plain(i18n::t("alerts.err_gone").to_string(), true);
    }
    // The conditions come first: their messages also mention "window_seconds".
    let field = [
        "after_failures",
        "outside_schedule",
        "first_seen",
        "rows_over",
        "exclude_principals",
        "accounts",
        "channel_ids",
        "silence_minutes",
        "window_seconds",
        "threshold",
    ]
    .into_iter()
    .find(|name| message.contains(name))
    .filter(|name| message.contains("HTTP 400 ") && template.has(name));
    match field {
        Some(field) => ActivationError {
            field: Some(field),
            text: i18n::t_fmt("alerts.err_rejected", &[("message", message)]),
            reload: false,
        },
        None => plain(
            i18n::t_fmt("alerts.err_activate_failed", &[("message", message)]),
            false,
        ),
    }
}

/// The preview counts the matching events of the whole range and the groups
/// over the threshold in its last window.
pub fn fires_a_lot(matched: i64, breaching: i64, threshold: &str) -> bool {
    let threshold = threshold.trim().parse::<i64>().unwrap_or(1).max(1);
    breaching >= 3 || matched >= threshold.saturating_mul(10)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// Index into [`TemplateForm::fields`].
    Text(usize),
    /// Index into [`DAYS`].
    Day(usize),
    Channel(usize),
    CreateChannel,
    Range,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelAction {
    None,
    Moved,
    /// A day or channel changed.
    Changed,
    Submit,
    Close,
    CreateChannel,
    /// Step of the preview range.
    Range(isize),
}

/// Keyboard order of the panel's controls; the day boxes precede the hours.
pub fn focus_order(form: &TemplateForm, channels: usize) -> Vec<Focus> {
    let mut order = Vec::new();
    for (index, key) in form.keys.iter().enumerate() {
        if *key == FieldKey::From {
            order.extend((0..DAYS.len()).map(Focus::Day));
        }
        order.push(Focus::Text(index));
    }
    if form.channel_input {
        order.extend((0..channels).map(Focus::Channel));
        order.push(Focus::CreateChannel);
    }
    order.extend([Focus::Range, Focus::Submit, Focus::Cancel]);
    order
}

/// Keys of the open panel. Typing and caret keys of the focused text field are
/// handled before this; every other key stays in the panel.
pub fn panel_key(
    form: &mut TemplateForm,
    focus: &mut Focus,
    channels: &[String],
    key: &str,
    shift: bool,
) -> PanelAction {
    let step: isize = match key {
        "escape" => return PanelAction::Close,
        "enter" => {
            return match *focus {
                Focus::Cancel => PanelAction::Close,
                Focus::CreateChannel => PanelAction::CreateChannel,
                _ => PanelAction::Submit,
            }
        }
        "tab" if shift => -1,
        "tab" | "down" => 1,
        "up" => -1,
        "left" | "right" if *focus == Focus::Range => {
            return PanelAction::Range(if key == "left" { -1 } else { 1 })
        }
        "space" => {
            return match *focus {
                Focus::Day(day) => {
                    form.toggle_day(day);
                    PanelAction::Changed
                }
                Focus::Channel(at) => match channels.get(at) {
                    Some(id) => {
                        form.toggle_channel(id);
                        PanelAction::Changed
                    }
                    None => PanelAction::None,
                },
                Focus::Range => PanelAction::Range(1),
                Focus::Submit => PanelAction::Submit,
                Focus::Cancel => PanelAction::Close,
                Focus::CreateChannel => PanelAction::CreateChannel,
                Focus::Text(_) => PanelAction::None,
            }
        }
        _ => return PanelAction::None,
    };
    let order = focus_order(form, channels.len());
    let at = order.iter().position(|item| item == focus).unwrap_or(0) as isize;
    *focus = order[(at + step).rem_euclid(order.len() as isize) as usize];
    if let Focus::Text(index) = *focus {
        form.fields.set_active(index);
    }
    PanelAction::Moved
}

pub fn parse_templates(bytes: &[u8]) -> Result<Vec<AlarmTemplate>, String> {
    serde_json::from_slice(bytes).map_err(|err| {
        i18n::t_fmt(
            "alerts.err_parse_templates",
            &[("error", &err.to_string())],
        )
    })
}

#[cfg(test)]
mod tests;
