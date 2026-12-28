//! GPUI view for the SQL Audit control plane desktop console.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Utc};
use gpui::{
    anchored, deferred, div, point, prelude::*, px, rgb, AnchoredPositionMode, AnyElement,
    ClipboardItem, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Keystroke, MouseButton,
    Render, ScrollHandle, SharedString, Stateful, Window,
};
use serde_json::Value;

use crate::alerts;
use crate::api::{
    self, Agent, AlarmPreview, AlarmPreviewGroup, AlarmRule, DashRange, Dashboard, DashboardAttention,
    DashboardAttentionItem, DashboardDelta, DashboardRecentIncident, DashboardTarget, DeltaTrend,
    Event, Filters, Incident, IncidentStatus, Instance, PreviewRange, RangePreset, Snapshot,
};
use crate::auth;
use crate::backup;
use crate::certificates;
use crate::dropdown;
use crate::event_stream;
use crate::format;
use crate::i18n;
use crate::ldap;
use crate::logging;
use crate::reactive;
use crate::relaunch_after_update;
use crate::save_dialog;
use crate::smtp;
use crate::text_edit::EditState;
use crate::text_input::{FieldId, FieldLayout};
use crate::theme::{self, theme};
use crate::titlebar;

mod archive_model;
mod archive_view;
mod auth_view;
mod backup_model;
mod backup_view;
mod certificates_view;
mod channels_model;
mod desktop_log_view;
mod channels_view;
mod evidence_model;
mod health_detail;
mod health_view;
mod incident_view;
mod instance_help;
mod integrity_view;
mod ldap_view;
mod logs_view;
mod maintenance_model;
mod maintenance_view;
mod noise_view;
mod notes_view;
mod palette_model;
mod palette_view;
mod portal_tls_model;
mod portal_tls_view;
mod reactive_view;
mod recommended_view;
mod remote_view;
mod report_schedules_model;
mod report_schedules_view;
mod reports_view;
mod scripts_view;
mod security_model;
mod security_view;
mod server_settings;
mod settings_nav;
pub mod sidebar;
mod smtp_view;
mod tables_view;
mod text_fields;
mod timeline_view;
mod zone_view;

#[cfg(target_os = "windows")]
const MONO: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO: &str = "DejaVu Sans Mono";

const FORM_CATEGORY_KEYS: [&str; 5] = ["login", "permission", "ddl", "dml", "admin"];

// Reserved `FieldId::Backup` indexes for the Settings › Servidor inputs; the
// shared text field enum has no dedicated variant yet.
pub(super) const SERVER_URL_FIELD_INDEX: usize = 1001;
pub(super) const SERVER_CA_FIELD_INDEX: usize = 1002;
pub(super) const PORTAL_TLS_CERT_FIELD_INDEX: usize = 1003;
pub(super) const PORTAL_TLS_KEY_FIELD_INDEX: usize = 1004;

fn table_text(lang: i18n::Lang, key: &'static str) -> &'static str {
    let table = match lang {
        i18n::Lang::Es => i18n::tables::app::ES,
        i18n::Lang::En => i18n::tables::app::EN,
    };
    table
        .iter()
        .find(|(entry_key, _)| *entry_key == key)
        .map(|(_, value)| *value)
        .unwrap_or(key)
}

fn categories_for(lang: i18n::Lang) -> &'static [(&'static str, &'static str); 5] {
    static ES_CATEGORIES: OnceLock<[(&'static str, &'static str); 5]> = OnceLock::new();
    static EN_CATEGORIES: OnceLock<[(&'static str, &'static str); 5]> = OnceLock::new();
    let slot = match lang {
        i18n::Lang::Es => &ES_CATEGORIES,
        i18n::Lang::En => &EN_CATEGORIES,
    };
    slot.get_or_init(|| [
        ("login", table_text(lang, "app.category.login_label")),
        ("ddl", "DDL"),
        ("dml", "DML"),
        ("permission", table_text(lang, "app.category.permission")),
        ("admin", table_text(lang, "app.category.admin")),
    ])
}

/// Category entries for the audit-log counters, tabs and legend.
struct Categories;

const CATEGORIES: Categories = Categories;

impl Categories {
    fn iter(&self) -> std::slice::Iter<'static, (&'static str, &'static str)> {
        categories_for(i18n::current()).iter()
    }
}

impl IntoIterator for Categories {
    type Item = (&'static str, &'static str);
    type IntoIter = std::iter::Copied<std::slice::Iter<'static, (&'static str, &'static str)>>;

    fn into_iter(self) -> Self::IntoIter {
        categories_for(i18n::current()).iter().copied()
    }
}

fn category_entries() -> [(&'static str, &'static str); 5] {
    [
        ("login", i18n::t("app.category.login_label")),
        ("ddl", "DDL"),
        ("dml", "DML"),
        ("permission", i18n::t("app.category.permission")),
        ("admin", i18n::t("app.category.admin")),
    ]
}

/// Category toggles of the instance form, in display order.
fn form_category_entries() -> [(&'static str, &'static str); 5] {
    [
        ("login", i18n::t("app.category.login_form")),
        ("permission", i18n::t("app.category.permission")),
        ("ddl", "DDL"),
        ("dml", "DML"),
        ("admin", i18n::t("app.category.admin")),
    ]
}
const CATEGORY_FIELD: usize = 9;
const CATEGORY_OPTION_COUNT: usize = FORM_CATEGORY_KEYS.len();

const W_BAR: f32 = 2.0;
const W_GUTTER: f32 = 16.0;
// Longest relative label is 11 chars ("hace 59 min", "justo ahora", "30 sep 2026").
const W_TIME: f32 = 88.0;
const W_CAT: f32 = 84.0;
const W_ACTION: f32 = 104.0;
const W_OUTCOME: f32 = 132.0;
const W_HOST: f32 = 92.0;
/// Minimum width of a flexible text column; the fixed columns shrink first.
const FLEX_MIN_W: f32 = 80.0;
const W_REVOKED: f32 = 168.0;
const CHART_H: f32 = 150.0;
const NOTICE_SECONDS: u64 = 3;

/// Direct children of the audit scroll container before the first event row.
/// The table header lives outside the scrollable, so rows start at child 0.
const AUDIT_SCROLL_HEADER_CHILDREN: usize = 0;

/// Advanced audit-log toggle: shows hidden batch/RPC rows for troubleshooting.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Dashboard,
    Audit,
    Instances,
    Databases,
    Agents,
    Alarms,
    Noise,
    Settings,
    /// Agent logs. Appended so the existing selection/scroll slots keep their
    /// index; the sidebar still shows it right under Agentes.
    Logs,
    /// Management reports (S8). Appended for the same reason.
    Reports,
    /// Cross-instance timeline of an account or client IP (0.1.51).
    Timeline,
    /// Integrity seals, verification and on-demand sealing.
    Integridad,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlarmPane {
    Incidents,
    Rules,
    Recommended,
    Maintenance,
}

/// Keyboard-focusable lists of the Panel. Each keeps its own selected row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum DashboardPane {
    Attention,
    #[default]
    Databases,
    Objects,
    Applications,
    Incidents,
    Health,
}

impl DashboardPane {
    const ALL: [DashboardPane; 6] = [
        DashboardPane::Attention,
        DashboardPane::Databases,
        DashboardPane::Objects,
        DashboardPane::Applications,
        DashboardPane::Incidents,
        DashboardPane::Health,
    ];

    fn index(self) -> usize {
        match self {
            DashboardPane::Attention => 0,
            DashboardPane::Databases => 1,
            DashboardPane::Objects => 2,
            DashboardPane::Applications => 3,
            DashboardPane::Incidents => 4,
            DashboardPane::Health => 5,
        }
    }

    fn next(self) -> DashboardPane {
        match self {
            DashboardPane::Attention => DashboardPane::Databases,
            DashboardPane::Databases => DashboardPane::Objects,
            DashboardPane::Objects => DashboardPane::Applications,
            DashboardPane::Applications => DashboardPane::Incidents,
            DashboardPane::Incidents => DashboardPane::Health,
            DashboardPane::Health => DashboardPane::Attention,
        }
    }

    fn label(self) -> &'static str {
        match self {
            DashboardPane::Attention => i18n::t("app.pane.attention"),
            DashboardPane::Databases => i18n::t("app.pane.by_database"),
            DashboardPane::Objects => i18n::t("app.pane.top_objects"),
            DashboardPane::Applications => i18n::t("app.pane.top_applications"),
            DashboardPane::Incidents => i18n::t("app.pane.incidents"),
            DashboardPane::Health => i18n::t("app.pane.health"),
        }
    }
}

/// Next pane with Tab; the attention pane only joins the cycle when it has
/// actionable rows, so a hidden or all-clear band is never a dead focus stop.
fn next_attention_aware_pane(current: DashboardPane, has_attention_rows: bool) -> DashboardPane {
    let next = current.next();
    if next == DashboardPane::Attention && !has_attention_rows {
        next.next()
    } else {
        next
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DashboardKey {
    Next,
    Previous,
    NextPane,
    Activate,
}

/// Keys the Panel consumes for list navigation. Everything else keeps its
/// global meaning (`t` range, `r` refresh, `1`-`8` views, ...).
fn dashboard_key_action(key: &str) -> Option<DashboardKey> {
    match key {
        "j" | "down" => Some(DashboardKey::Next),
        "k" | "up" => Some(DashboardKey::Previous),
        "tab" => Some(DashboardKey::NextPane),
        "enter" | "space" => Some(DashboardKey::Activate),
        _ => None,
    }
}

/// What Enter (or a click) does on a Panel row. Applications have no exact
/// audit-log filter, so their rows stay navigable but inert.
#[derive(Clone)]
enum DashboardRowAction {
    Drill(DashboardTarget),
    Incident {
        rule_id: String,
        rule_name: String,
    },
    /// Open Agentes filtered by one instance.
    Agents {
        instance_id: String,
    },
    /// Open the view behind an actionable attention row.
    Attention(AttentionAction),
    None,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Window,
    Instance,
    DashInstance,
    NoiseInstance,
    Database,
    Outcome,
    IncidentRule,
    IncidentStatus,
    FormChoice(usize),
    NoiseFormChoice(usize),
    ScriptFormChoice(usize),
    SmtpTls,
    LogInstance,
    LogLevel,
    LogLimit,
    ReportInstance,
    TimelineInstance,
    IntegrityInstance,
    MaintenanceInstance,
    ReportScheduleKind,
    ReportScheduleInstance,
    ReportSchedulePreset,
    ReportScheduleRange,
    ReportScheduleCadence,
    ReportScheduleWeekday,
    ReportScheduleFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PickerValue {
    Window(RangePreset),
    Instance(Option<String>),
    DashInstance(Option<String>),
    NoiseInstance(Option<String>),
    Database(Option<String>),
    Outcome(Option<bool>),
    IncidentRule(Option<String>),
    IncidentStatus(IncidentStatus),
    FormChoice(String),
    NoiseFormChoice(String),
    ScriptFormChoice(String),
    SmtpTls(String),
    LogInstance(Option<String>),
    LogLevel(logs_view::LogLevelFilter),
    LogLimit(usize),
    ReportInstance(Option<String>),
    TimelineInstance(Option<String>),
    IntegrityInstance(Option<String>),
    MaintenanceInstance(Option<String>),
    ReportScheduleKind(String),
    ReportScheduleInstance(Option<String>),
    ReportSchedulePreset(String),
    ReportScheduleRange(String),
    ReportScheduleCadence(String),
    ReportScheduleWeekday(String),
    ReportScheduleFormat(String),
}

#[derive(Clone, Debug)]
struct PickerOption {
    value: PickerValue,
    label: String,
}

/// `(primary, alt)` of a key press with AltGr (Ctrl+Alt) text filtered out, so
/// every text input accepts characters such as `@` and `\`.
pub(crate) fn key_modifiers(keystroke: &Keystroke) -> (bool, bool) {
    let modifiers = &keystroke.modifiers;
    crate::inputs::typing_modifiers(
        &keystroke.key,
        keystroke.key_char.as_deref(),
        modifiers.control,
        modifiers.platform,
        modifiers.alt,
    )
}

fn picker_id(picker: Picker) -> String {
    match picker {
        Picker::Window => "window".to_string(),
        Picker::Instance => "instance".to_string(),
        Picker::DashInstance => "dash-instance".to_string(),
        Picker::NoiseInstance => "noise-instance".to_string(),
        Picker::Database => "database".to_string(),
        Picker::Outcome => "outcome".to_string(),
        Picker::IncidentRule => "incident-rule".to_string(),
        Picker::IncidentStatus => "incident-status".to_string(),
        Picker::FormChoice(index) => format!("form-choice-{index}"),
        Picker::NoiseFormChoice(index) => format!("noise-form-choice-{index}"),
        Picker::ScriptFormChoice(index) => format!("script-form-choice-{index}"),
        Picker::SmtpTls => "smtp-tls".to_string(),
        Picker::LogInstance => "log-instance".to_string(),
        Picker::LogLevel => "log-level".to_string(),
        Picker::LogLimit => "log-limit".to_string(),
        Picker::ReportInstance => "report-instance".to_string(),
        Picker::TimelineInstance => "timeline-instance".to_string(),
        Picker::IntegrityInstance => "integrity-instance".to_string(),
        Picker::MaintenanceInstance => "maintenance-instance".to_string(),
        Picker::ReportScheduleKind => "report-schedule-kind".to_string(),
        Picker::ReportScheduleInstance => "report-schedule-instance".to_string(),
        Picker::ReportSchedulePreset => "report-schedule-preset".to_string(),
        Picker::ReportScheduleRange => "report-schedule-range".to_string(),
        Picker::ReportScheduleCadence => "report-schedule-cadence".to_string(),
        Picker::ReportScheduleWeekday => "report-schedule-weekday".to_string(),
        Picker::ReportScheduleFormat => "report-schedule-format".to_string(),
    }
}

fn range_picker_options() -> Vec<PickerOption> {
    RangePreset::ALL
        .iter()
        .map(|range| PickerOption {
            value: PickerValue::Window(*range),
            label: range.label().to_string(),
        })
        .collect()
}

fn outcome_picker_options() -> Vec<PickerOption> {
    vec![
        PickerOption {
            value: PickerValue::Outcome(None),
            label: i18n::t("app.picker.any_outcome").to_string(),
        },
        PickerOption {
            value: PickerValue::Outcome(Some(true)),
            label: i18n::t("app.picker.success").to_string(),
        },
        PickerOption {
            value: PickerValue::Outcome(Some(false)),
            label: i18n::t("app.picker.failed").to_string(),
        },
    ]
}

fn instance_picker_options(
    current: Option<&String>,
    instances: &[Instance],
    wrap: fn(Option<String>) -> PickerValue,
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption {
        value: wrap(None),
        label: i18n::t("app.picker.all_instances").to_string(),
    }];
    for instance in instances {
        let label = if instance.name.is_empty() || instance.name == instance.id {
            instance.id.clone()
        } else {
            format!("{} ({})", instance.name, instance.id)
        };
        options.push(PickerOption {
            value: wrap(Some(instance.id.clone())),
            label,
        });
    }
    if let Some(current) = current {
        let value = wrap(Some(current.clone()));
        if !options.iter().any(|option| option.value == value) {
            options.push(PickerOption {
                value,
                label: current.clone(),
            });
        }
    }
    options
}

fn database_picker_options(current: Option<&String>, names: &[String]) -> Vec<PickerOption> {
    let mut options = vec![PickerOption {
        value: PickerValue::Database(None),
        label: i18n::t("app.picker.all_databases").to_string(),
    }];
    for name in names {
        options.push(PickerOption {
            value: PickerValue::Database(Some(name.clone())),
            label: name.clone(),
        });
    }
    if let Some(current) = current {
        let value = PickerValue::Database(Some(current.clone()));
        if !options.iter().any(|option| option.value == value) {
            options.push(PickerOption {
                value,
                label: current.clone(),
            });
        }
    }
    options
}

fn incident_rule_picker_options(
    current: Option<&(String, String)>,
    rules: &[AlarmRule],
) -> Vec<PickerOption> {
    let mut options = vec![PickerOption {
        value: PickerValue::IncidentRule(None),
        label: i18n::t("app.picker.all_rules").to_string(),
    }];
    for rule in rules {
        let label = if rule.name.is_empty() {
            rule.id.clone()
        } else {
            rule.name.clone()
        };
        options.push(PickerOption {
            value: PickerValue::IncidentRule(Some(rule.id.clone())),
            label,
        });
    }
    if let Some((id, name)) = current {
        let value = PickerValue::IncidentRule(Some(id.clone()));
        if !options.iter().any(|option| option.value == value) {
            options.push(PickerOption {
                value,
                label: name.clone(),
            });
        }
    }
    options
}

fn incident_status_picker_options() -> Vec<PickerOption> {
    IncidentStatus::ALL
        .iter()
        .map(|status| PickerOption {
            value: PickerValue::IncidentStatus(*status),
            label: status.label().to_string(),
        })
        .collect()
}

const RULE_FILTER_OP_START: usize = 1;
const RULE_FILTER_VALUE_START: usize = RULE_FILTER_OP_START + api::RULE_FILTER_KEYS.len();
const RULE_SUCCESS_FIELD: usize = RULE_FILTER_VALUE_START + api::RULE_FILTER_KEYS.len();
const RULE_GROUP_BY_START: usize = RULE_SUCCESS_FIELD + 1;
const RULE_THRESHOLD_FIELD: usize = RULE_GROUP_BY_START + api::GROUP_BY_FIELDS.len();
const RULE_WINDOW_FIELD: usize = RULE_THRESHOLD_FIELD + 1;
const RULE_CHANNEL_FIELD: usize = RULE_WINDOW_FIELD + 1;
const RULE_SILENCE_FIELD: usize = RULE_CHANNEL_FIELD + 1;
const RULE_ENABLED_FIELD: usize = RULE_SILENCE_FIELD + 1;
const RULE_CONDITION_START: usize = RULE_ENABLED_FIELD + 1;
const RULE_AFTER_COUNT_FIELD: usize = RULE_CONDITION_START;
const RULE_AFTER_MINUTES_FIELD: usize = RULE_CONDITION_START + 1;
const RULE_SCHEDULE_DAYS_FIELD: usize = RULE_CONDITION_START + 2;
const RULE_SCHEDULE_FROM_FIELD: usize = RULE_CONDITION_START + 3;
const RULE_SCHEDULE_TO_FIELD: usize = RULE_CONDITION_START + 4;
const RULE_FIRST_SEEN_DAYS_FIELD: usize = RULE_CONDITION_START + 5;
const RULE_ROWS_OVER_FIELD: usize = RULE_CONDITION_START + 6;
const RULE_CLASSIFIED_FIELD: usize = RULE_CONDITION_START + 7;
const RULE_FILTER_EXTRA_START: usize = RULE_CONDITION_START + 8;
fn classified_options() -> [&'static str; 3] {
    [
        i18n::t("app.choice.no_condition"),
        i18n::t("app.choice.yes"),
        i18n::t("app.choice.no"),
    ]
}

fn success_label(success: Option<bool>) -> &'static str {
    match success {
        Some(true) => i18n::t("app.choice.correct"),
        Some(false) => i18n::t("app.choice.failed"),
        None => i18n::t("app.choice.any"),
    }
}

fn success_from_label(label: &str) -> Option<bool> {
    if label == i18n::t("app.choice.correct")
        || label == table_text(i18n::Lang::Es, "app.choice.correct")
    {
        Some(true)
    } else if label == i18n::t("app.choice.failed")
        || label == table_text(i18n::Lang::Es, "app.choice.failed")
    {
        Some(false)
    } else {
        None
    }
}

#[derive(Clone)]
enum FieldKind {
    Text {
        secret: bool,
        placeholder: Option<&'static str>,
    },
    Choice {
        options: Vec<String>,
    },
    Toggle,
    /// Five category toggles stored as a comma list in `value`; unknown
    /// values loaded from the API are kept in the list.
    Categories,
    /// Multi-select of notification channels; the selection lives in
    /// `TextForm::channel_ids`.
    Channels,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldType {
    Text,
    Choice,
    Toggle,
    Categories,
    Channels,
    Static,
}

#[derive(Clone)]
struct FormField {
    label: String,
    value: String,
    kind: FieldKind,
    edit: EditState,
}

impl FormField {
    fn field_type(&self) -> FieldType {
        match self.kind {
            FieldKind::Text { .. } => FieldType::Text,
            FieldKind::Choice { .. } => FieldType::Choice,
            FieldKind::Toggle => FieldType::Toggle,
            FieldKind::Categories => FieldType::Categories,
            FieldKind::Channels => FieldType::Channels,
            FieldKind::Static => FieldType::Static,
        }
    }
}

/// Category selection of the instance form. Values keep their stored order
/// (a comma list) so an unchanged selection round-trips; unknown values stay
/// in the list instead of being dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct CategorySelection {
    values: Vec<String>,
}

impl CategorySelection {
    fn parse(csv: &str) -> Self {
        let mut values: Vec<String> = Vec::new();
        for part in csv.split(',') {
            let raw = part.trim();
            if raw.is_empty() {
                continue;
            }
            let value = FORM_CATEGORY_KEYS
                .iter()
                .find(|key| key.eq_ignore_ascii_case(raw))
                .map(|key| (*key).to_string())
                .unwrap_or_else(|| raw.to_string());
            if !values
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&value))
            {
                values.push(value);
            }
        }
        Self { values }
    }

    fn is_on(&self, category: &str) -> bool {
        self.values
            .iter()
            .any(|value| value.eq_ignore_ascii_case(category))
    }

    fn toggle(&mut self, category: &str) {
        if let Some(position) = self
            .values
            .iter()
            .position(|value| value.eq_ignore_ascii_case(category))
        {
            self.values.remove(position);
        } else {
            self.values.push(category.to_string());
        }
    }

    fn remove(&mut self, category: &str) {
        self.values
            .retain(|value| !value.eq_ignore_ascii_case(category));
    }

    /// No category selected means every category is collected.
    fn is_all(&self) -> bool {
        self.values.is_empty()
    }

    fn unknown(&self) -> Vec<&str> {
        self.values
            .iter()
            .filter(|value| {
                !FORM_CATEGORY_KEYS
                    .iter()
                    .any(|key| key.eq_ignore_ascii_case(value))
            })
            .map(String::as_str)
            .collect()
    }

    fn to_csv(&self) -> String {
        self.values.join(",")
    }
}

fn text_field(label: impl Into<String>, value: impl Into<String>) -> FormField {
    FormField {
        label: label.into(),
        value: value.into(),
        kind: FieldKind::Text {
            secret: false,
            placeholder: None,
        },
        edit: EditState::default(),
    }
}

fn secret_field(label: impl Into<String>, placeholder: Option<&'static str>) -> FormField {
    FormField {
        label: label.into(),
        value: String::new(),
        kind: FieldKind::Text {
            secret: true,
            placeholder,
        },
        edit: EditState::default(),
    }
}

fn choice_field(label: impl Into<String>, value: &str, options: &[&str]) -> FormField {
    FormField {
        label: label.into(),
        value: value.to_string(),
        kind: FieldKind::Choice {
            options: options.iter().map(|option| option.to_string()).collect(),
        },
        edit: EditState::default(),
    }
}

fn categories_field(value: impl Into<String>) -> FormField {
    FormField {
        label: i18n::t("app.form.categories").to_string(),
        value: value.into(),
        kind: FieldKind::Categories,
        edit: EditState::default(),
    }
}

fn channels_field() -> FormField {
    FormField {
        label: i18n::t("app.form.channels").to_string(),
        value: String::new(),
        kind: FieldKind::Channels,
        edit: EditState::default(),
    }
}

fn toggle_field(label: impl Into<String>, on: bool) -> FormField {
    FormField {
        label: label.into(),
        value: if on { "1" } else { "" }.to_string(),
        kind: FieldKind::Toggle,
        edit: EditState::default(),
    }
}

fn static_field(label: impl Into<String>, value: impl Into<String>) -> FormField {
    FormField {
        label: label.into(),
        value: value.into(),
        kind: FieldKind::Static,
        edit: EditState::default(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormMode {
    AddServer,
    EditServer,
    NewRule,
}

struct TextForm {
    mode: FormMode,
    fields: Vec<FormField>,
    active: usize,
    /// Toggle of the categories field that has keyboard focus (Tab/Espacio).
    category_focus: usize,
    error: Option<String>,
    submitting: bool,
    editing_id: Option<String>,
    /// Filter keys loaded from an existing rule that the form does not edit;
    /// they are merged back when the draft is built.
    filter_base: api::RuleFilterForm,
    /// Conditions of the edited rule beyond the filter, as loaded from the
    /// server; the form fields edit them and clearing one sends `null`.
    conditions: alerts::RuleConditions,
    /// Filter key of every extra condition field pair, in field order.
    filter_extra_keys: Vec<usize>,
    /// Exact window in seconds of the edited rule and the minutes shown when
    /// it was loaded; the exact value is kept while the field is unchanged.
    rule_window: Option<(String, i64)>,
    /// Notification channels selected for the rule, the choices offered and
    /// the one with keyboard focus.
    channel_ids: Vec<String>,
    channel_options: Vec<channels_model::ChannelOption>,
    channel_focus: usize,
    /// Channels the rule had when loaded (their names stay shown).
    rule_channels: Vec<api::ChannelRef>,
}

impl TextForm {
    fn add_server() -> Self {
        Self {
            mode: FormMode::AddServer,
            fields: vec![
                text_field(i18n::t("app.form.name"), ""),
                text_field(i18n::t("app.form.id_optional"), ""),
                text_field("Host *", ""),
                text_field(i18n::t("app.form.port"), ""),
                text_field(i18n::t("app.form.environment"), ""),
                choice_field(
                    i18n::t("app.form.sql_auth"),
                    "windows",
                    &["windows", "sql"],
                ),
                text_field(i18n::t("app.form.sql_user"), ""),
                secret_field(i18n::t("app.form.sql_password"), None),
                text_field(i18n::t("app.form.audit_path"), ""),
                categories_field(""),
            ],
            active: 0,
            category_focus: 0,
            error: None,
            submitting: false,
            editing_id: None,
            filter_base: api::RuleFilterForm::default(),
            filter_extra_keys: Vec::new(),
            conditions: alerts::RuleConditions::default(),
            rule_window: None,
            channel_ids: Vec::new(),
            channel_options: Vec::new(),
            channel_focus: 0,
            rule_channels: Vec::new(),
        }
    }

    fn edit_server(instance: &Instance) -> Self {
        let auth = match instance.sql_auth.as_str() {
            "sql" => "sql",
            "windows" => "windows",
            _ if instance.sql_username.is_empty() => "windows",
            _ => "sql",
        };
        Self {
            mode: FormMode::EditServer,
            fields: vec![
                text_field(i18n::t("app.form.name"), instance.name.clone()),
                static_field("ID", instance.id.clone()),
                text_field("Host *", instance.host.clone()),
                text_field(
                    i18n::t("app.form.port"),
                    if instance.port > 0 {
                        instance.port.to_string()
                    } else {
                        String::new()
                    },
                ),
                text_field(i18n::t("app.form.environment"), instance.environment.clone()),
                choice_field(i18n::t("app.form.sql_auth"), auth, &["windows", "sql"]),
                text_field(i18n::t("app.form.sql_user"), instance.sql_username.clone()),
                secret_field(
                    i18n::t("app.form.sql_password"),
                    Some(i18n::t("app.form.sql_password_keep")),
                ),
                text_field(i18n::t("app.form.audit_path"), instance.audit_path.clone()),
                categories_field(instance.categories.join(",")),
            ],
            active: 0,
            category_focus: 0,
            error: None,
            submitting: false,
            editing_id: Some(instance.id.clone()),
            filter_base: api::RuleFilterForm::default(),
            filter_extra_keys: Vec::new(),
            conditions: alerts::RuleConditions::default(),
            rule_window: None,
            channel_ids: Vec::new(),
            channel_options: Vec::new(),
            channel_focus: 0,
            rule_channels: Vec::new(),
        }
    }

    fn new_rule() -> Self {
        Self::new_rule_with_filter(&api::RuleFilter::default())
    }

    /// Rule form prefilled from an existing filter. Text keys the filter uses
    /// load into their operator/value fields; any other key is preserved.
    fn new_rule_with_filter(filter: &api::RuleFilter) -> Self {
        let filter_base = api::RuleFilterForm::from_filter(filter);
        let operator_labels: Vec<&str> = api::FilterOperator::ALL
            .iter()
            .map(|operator| operator.label())
            .collect();
        let mut fields = vec![text_field(i18n::t("app.form.name"), "")];
        for (index, key) in api::RULE_FILTER_KEYS.iter().enumerate() {
            let label = api::filter_key_label(key);
            fields.push(choice_field(
                i18n::t_fmt("app.form.filter_label", &[("label", label)]),
                filter_base.key(index).operator.label(),
                &operator_labels,
            ));
        }
        for (index, key) in api::RULE_FILTER_KEYS.iter().enumerate() {
            let label = api::filter_key_label(key);
            fields.push(text_field(
                i18n::t_fmt("app.form.filter_value", &[("label", label)]),
                filter_base.key(index).value.clone(),
            ));
        }
        let result_options = [
            i18n::t("app.choice.any"),
            i18n::t("app.choice.correct"),
            i18n::t("app.choice.failed"),
        ];
        fields.push(choice_field(
            i18n::t("app.form.result"),
            success_label(filter_base.success()),
            &result_options,
        ));
        fields.extend([
            toggle_field(i18n::t("app.form.group_principal"), false),
            toggle_field(i18n::t("app.form.group_object"), false),
            toggle_field(i18n::t("app.form.group_instance"), false),
            toggle_field(i18n::t("app.form.group_database"), false),
            toggle_field(i18n::t("app.form.group_client_host"), false),
            toggle_field(i18n::t("app.form.group_action"), false),
            text_field(i18n::t("app.form.threshold"), "5"),
            text_field(i18n::t("app.form.window"), "10"),
            channels_field(),
            text_field(i18n::t("app.form.silence"), "0"),
            toggle_field(i18n::t("app.form.enabled"), true),
            text_field(i18n::t("app.form.cond_fail_count"), ""),
            text_field(i18n::t("app.form.cond_fail_minutes"), ""),
            text_field(i18n::t("app.form.cond_schedule_days"), ""),
            text_field(i18n::t("app.form.cond_schedule_from"), ""),
            text_field(i18n::t("app.form.cond_schedule_to"), ""),
            text_field(i18n::t("app.form.cond_first_seen"), ""),
            text_field(i18n::t("app.form.cond_rows_over"), ""),
            choice_field(
                i18n::t("app.form.cond_classified"),
                i18n::t("app.choice.no_condition"),
                &classified_options(),
            ),
        ]);
        let mut filter_extra_keys = Vec::new();
        for key in 0..api::RULE_FILTER_KEYS.len() {
            for condition in filter_base.extra(key) {
                let position = filter_extra_keys.len();
                filter_extra_keys.push(key);
                let label = api::filter_key_label(api::RULE_FILTER_KEYS[key]);
                let position_label = (position + 2).to_string();
                fields.push(choice_field(
                    i18n::t_fmt(
                        "app.form.filter_condition",
                        &[("label", label), ("position", &position_label)],
                    ),
                    condition.operator.label(),
                    &operator_labels,
                ));
                fields.push(text_field(
                    i18n::t_fmt(
                        "app.form.filter_value_condition",
                        &[("label", label), ("position", &position_label)],
                    ),
                    condition.value.clone(),
                ));
            }
        }
        Self {
            mode: FormMode::NewRule,
            fields,
            active: 0,
            category_focus: 0,
            error: None,
            submitting: false,
            editing_id: None,
            filter_base,
            filter_extra_keys,
            conditions: alerts::RuleConditions::default(),
            rule_window: None,
            channel_ids: Vec::new(),
            channel_options: Vec::new(),
            channel_focus: 0,
            rule_channels: Vec::new(),
        }
    }

    /// Rule form prefilled from an existing rule for editing (the same form as
    /// create, with its id set and the enabled toggle shown).
    fn edit_rule(rule: &api::AlarmRule) -> Self {
        let mut form = Self::new_rule_with_filter(&rule.filter);
        form.editing_id = Some(rule.id.clone());
        form.conditions = rule.conditions.clone();
        form.fields[0].value = rule.name.clone();
        for (offset, field) in api::GROUP_BY_FIELDS.iter().enumerate() {
            form.fields[RULE_GROUP_BY_START + offset].value =
                if rule.group_by.iter().any(|group| group == field) {
                    "1"
                } else {
                    ""
                }
                .to_string();
        }
        form.fields[RULE_THRESHOLD_FIELD].value = rule.threshold.to_string();
        let minutes = (rule.window_seconds / 60).max(1).to_string();
        form.fields[RULE_WINDOW_FIELD].value = minutes.clone();
        form.rule_window = Some((minutes, rule.window_seconds));
        form.channel_ids = rule
            .channels
            .iter()
            .map(|channel| channel.id.clone())
            .collect();
        form.channel_options = channels_model::channel_options(&[], &rule.channels);
        form.rule_channels = rule.channels.clone();
        form.fields[RULE_SILENCE_FIELD].value = rule.silence_minutes.to_string();
        form.fields[RULE_ENABLED_FIELD].value = if rule.enabled { "1" } else { "" }.to_string();
        form.load_condition_fields();
        form
    }

    /// Loads the editable condition fields from the rule's conditions.
    fn load_condition_fields(&mut self) {
        let conditions = self.conditions.clone();
        let count = conditions
            .after_failures
            .as_ref()
            .and_then(|value| value.get("count"))
            .and_then(Value::as_i64);
        let fail_seconds = conditions
            .after_failures
            .as_ref()
            .and_then(|value| value.get("window_seconds"))
            .and_then(Value::as_f64);
        self.fields[RULE_AFTER_COUNT_FIELD].value =
            count.map(|value| value.to_string()).unwrap_or_default();
        self.fields[RULE_AFTER_MINUTES_FIELD].value = fail_seconds
            .map(|seconds| format_minutes(seconds / 60.0))
            .unwrap_or_default();
        if let Some(schedule) = &conditions.outside_schedule {
            self.fields[RULE_SCHEDULE_DAYS_FIELD].value = schedule
                .get("days")
                .and_then(Value::as_array)
                .map(|days| {
                    days.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            self.fields[RULE_SCHEDULE_FROM_FIELD].value = schedule
                .get("from")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            self.fields[RULE_SCHEDULE_TO_FIELD].value = schedule
                .get("to")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        self.fields[RULE_FIRST_SEEN_DAYS_FIELD].value = conditions
            .first_seen
            .as_ref()
            .and_then(|value| value.get("learning_days"))
            .and_then(Value::as_i64)
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.fields[RULE_ROWS_OVER_FIELD].value = conditions
            .rows_over
            .as_ref()
            .and_then(Value::as_i64)
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.fields[RULE_CLASSIFIED_FIELD].value =
            match conditions.classified.as_ref().and_then(Value::as_bool) {
                Some(true) => i18n::t("app.choice.yes").to_string(),
                Some(false) => i18n::t("app.choice.no").to_string(),
                None => i18n::t("app.choice.no_condition").to_string(),
            };
    }

    /// Every editable condition, with `None` when left unset.
    fn condition_choices(&self) -> Result<Vec<(&'static str, Option<Value>)>, String> {
        let value = |index: usize| self.fields[index].value.trim();
        let mut out = Vec::new();

        let fail_count = value(RULE_AFTER_COUNT_FIELD);
        let fail_minutes = value(RULE_AFTER_MINUTES_FIELD);
        let after = if fail_count.is_empty() && fail_minutes.is_empty() {
            None
        } else {
            let count = fail_count
                .parse::<i64>()
                .ok()
                .filter(|count| *count >= 1)
                .ok_or_else(|| i18n::t("app.error.fail_count").to_string())?;
            let minutes = fail_minutes
                .parse::<f64>()
                .ok()
                .filter(|minutes| minutes.is_finite() && *minutes > 0.0 && *minutes <= 1440.0)
                .ok_or_else(|| i18n::t("app.error.fail_minutes").to_string())?;
            let seconds = (minutes * 60.0).round() as i64;
            if !(1..=86_400).contains(&seconds) {
                return Err(i18n::t("app.error.fail_minutes").to_string());
            }
            Some(serde_json::json!({"count": count, "window_seconds": seconds}))
        };
        out.push(("after_failures", after));

        let days_raw = value(RULE_SCHEDULE_DAYS_FIELD);
        let from = value(RULE_SCHEDULE_FROM_FIELD);
        let to = value(RULE_SCHEDULE_TO_FIELD);
        let schedule = if days_raw.is_empty() && from.is_empty() && to.is_empty() {
            None
        } else {
            let days = normalized_schedule_days(days_raw)?;
            if !valid_schedule_time(from, false) || !valid_schedule_time(to, true) {
                return Err(i18n::t("app.error.schedule_time").to_string());
            }
            if from == to {
                return Err(i18n::t("app.error.schedule_range").to_string());
            }
            Some(serde_json::json!({"days": days, "from": from, "to": to}))
        };
        out.push(("outside_schedule", schedule));

        let learning = value(RULE_FIRST_SEEN_DAYS_FIELD);
        let first_seen = if learning.is_empty() {
            None
        } else {
            let days = learning
                .parse::<i64>()
                .ok()
                .filter(|days| (1..=365).contains(days))
                .ok_or_else(|| i18n::t("app.error.learning_days").to_string())?;
            Some(serde_json::json!({"learning_days": days}))
        };
        out.push(("first_seen", first_seen));

        let rows = value(RULE_ROWS_OVER_FIELD);
        let rows_over = if rows.is_empty() {
            None
        } else {
            let rows = rows
                .parse::<i64>()
                .ok()
                .filter(|rows| (1..=1_000_000_000).contains(rows))
                .ok_or_else(|| i18n::t("app.error.rows_over").to_string())?;
            Some(serde_json::json!(rows))
        };
        out.push(("rows_over", rows_over));

        let classified_raw = value(RULE_CLASSIFIED_FIELD);
        let no_condition = i18n::t("app.choice.no_condition");
        let yes = i18n::t("app.choice.yes");
        let no = i18n::t("app.choice.no");
        let classified = if classified_raw.is_empty()
            || classified_raw == no_condition
            || classified_raw == table_text(i18n::Lang::Es, "app.choice.no_condition")
        {
            None
        } else if classified_raw == yes
            || classified_raw == table_text(i18n::Lang::Es, "app.choice.yes")
            || classified_raw == "si"
        {
            Some(serde_json::json!(true))
        } else if classified_raw == no
            || classified_raw == table_text(i18n::Lang::Es, "app.choice.no")
        {
            Some(serde_json::json!(false))
        } else {
            return Err(i18n::t_fmt("app.error.classified", &[("other", classified_raw)]));
        };
        out.push(("classified", classified));
        Ok(out)
    }

    /// Conditions to include in preview and create bodies: only the chosen.
    fn chosen_conditions(&self) -> Result<Vec<(&'static str, Value)>, String> {
        Ok(self
            .condition_choices()?
            .into_iter()
            .filter_map(|(key, value)| Some((key, value?)))
            .collect())
    }

    /// Adds conditions to a PUT: clearing a condition the rule had sends
    /// `null`; unset conditions it never had stay omitted.
    fn merge_condition_update(&self, body: &mut Value) -> Result<(), String> {
        let Some(object) = body.as_object_mut() else {
            return Ok(());
        };
        for (key, value) in self.condition_choices()? {
            match value {
                Some(value) => {
                    object.insert(key.to_string(), value);
                }
                None if self.conditions.contains(key) => {
                    object.insert(key.to_string(), Value::Null);
                }
                None => {}
            }
        }
        Ok(())
    }

    fn rule_create_body(&self) -> Result<Value, String> {
        let mut body = api::rule_body(&rule_draft_from_form(self))?;
        let conditions = self.chosen_conditions()?;
        if let Some(object) = body.as_object_mut() {
            for (key, value) in conditions {
                object.insert(key.to_string(), value);
            }
        }
        Ok(body)
    }

    /// Preview request of the form, with the conditions it describes.
    fn preview_body(&self, range: PreviewRange) -> Result<Value, String> {
        let mut body = api::preview_body(&rule_draft_from_form(self), range)?;
        if let Some(object) = body.as_object_mut() {
            for (key, value) in self.chosen_conditions()? {
                object.insert(key.to_string(), value);
            }
        }
        Ok(body)
    }

    fn rule_enabled(&self) -> bool {
        self.fields[RULE_ENABLED_FIELD].value == "1"
    }

    /// PUT body of the edited rule. The exact window seconds loaded from the
    /// rule are kept while its minutes field was not touched.
    fn rule_update_body(&self) -> Result<Value, String> {
        let mut body = api::rule_update_body(&rule_draft_from_form(self), self.rule_enabled())?;
        if let Some((shown, seconds)) = &self.rule_window {
            if *shown == self.fields[RULE_WINDOW_FIELD].value {
                body["window_seconds"] = Value::from(*seconds);
            }
        }
        self.merge_condition_update(&mut body)?;
        Ok(body)
    }

    fn is_visible(&self, index: usize) -> bool {
        match self.mode {
            FormMode::NewRule if self.is_filter_value_field(index) => self
                .field_filter_operator(index)
                .is_some_and(api::FilterOperator::needs_value),
            FormMode::NewRule if index == RULE_ENABLED_FIELD => self.editing_id.is_some(),
            _ => true,
        }
    }

    fn is_filter_value_field(&self, index: usize) -> bool {
        if (RULE_FILTER_VALUE_START..RULE_FILTER_VALUE_START + api::RULE_FILTER_KEYS.len())
            .contains(&index)
        {
            return true;
        }
        self.extra_offset(index)
            .is_some_and(|offset| offset % 2 == 1)
    }

    /// Offset of a field inside the extra-condition block.
    fn extra_offset(&self, index: usize) -> Option<usize> {
        index.checked_sub(RULE_FILTER_EXTRA_START)
    }

    /// Filter key edited by a field, including extra conditions.
    fn filter_key_of_field(&self, index: usize) -> Option<usize> {
        if let Some(key) = index.checked_sub(RULE_FILTER_OP_START) {
            if key < api::RULE_FILTER_KEYS.len() {
                return Some(key);
            }
        }
        if let Some(key) = index.checked_sub(RULE_FILTER_VALUE_START) {
            if key < api::RULE_FILTER_KEYS.len() {
                return Some(key);
            }
        }
        let offset = self.extra_offset(index)?;
        self.filter_extra_keys.get(offset / 2).copied()
    }

    /// Extra condition position of a field, when it belongs to one.
    fn extra_position_of_field(&self, index: usize) -> Option<usize> {
        let offset = self.extra_offset(index)?;
        (offset / 2 < self.filter_extra_keys.len()).then_some(offset / 2)
    }

    /// Operator of the filter value field at `index`, when `index` is one.
    fn field_filter_operator(&self, index: usize) -> Option<api::FilterOperator> {
        if let Some(offset) = index.checked_sub(RULE_FILTER_VALUE_START) {
            if offset < api::RULE_FILTER_KEYS.len() {
                let label = &self.fields[RULE_FILTER_OP_START + offset].value;
                return Some(api::FilterOperator::from_label(label).unwrap_or_default());
            }
        }
        let offset = self.extra_offset(index)?;
        if offset % 2 == 1 {
            let label = &self.fields[index - 1].value;
            return Some(api::FilterOperator::from_label(label).unwrap_or_default());
        }
        None
    }

    /// Field indices in display order: extra conditions follow their key.
    fn field_order(&self) -> Vec<usize> {
        if self.mode != FormMode::NewRule || self.filter_extra_keys.is_empty() {
            return (0..self.fields.len()).collect();
        }
        let mut order = Vec::with_capacity(self.fields.len());
        let base_end = RULE_FILTER_VALUE_START + api::RULE_FILTER_KEYS.len();
        for index in 0..base_end {
            order.push(index);
            if index >= RULE_FILTER_VALUE_START {
                let key = index - RULE_FILTER_VALUE_START;
                for (position, extra_key) in self.filter_extra_keys.iter().enumerate() {
                    if *extra_key == key {
                        order.push(RULE_FILTER_EXTRA_START + position * 2);
                        order.push(RULE_FILTER_EXTRA_START + position * 2 + 1);
                    }
                }
            }
        }
        let extra_end = RULE_FILTER_EXTRA_START + self.filter_extra_keys.len() * 2;
        for index in base_end..self.fields.len() {
            if (RULE_FILTER_EXTRA_START..extra_end).contains(&index) {
                continue;
            }
            order.push(index);
        }
        order
    }

    /// Child index of a field inside the scrollable form rows.
    fn visible_position(&self, index: usize) -> usize {
        let order = self.field_order();
        let Some(position) = order.iter().position(|entry| *entry == index) else {
            return 0;
        };
        order[..position]
            .iter()
            .filter(|entry| self.is_visible(**entry))
            .count()
    }

    fn text_placeholder(&self, index: usize) -> Option<&'static str> {
        if self.mode == FormMode::NewRule {
            if let Some(operator) = self.field_filter_operator(index) {
                return Some(match operator {
                    operator if operator.uses_list() => i18n::t("app.form.placeholder_list"),
                    operator if operator.is_negated() => {
                        i18n::t("app.form.placeholder_negated")
                    }
                    _ => i18n::t("app.form.placeholder_value"),
                });
            }
        }
        match &self.fields[index].kind {
            FieldKind::Text { placeholder, .. } => *placeholder,
            _ => None,
        }
    }

    fn is_navigable(&self, index: usize) -> bool {
        self.is_visible(index)
            && self
                .fields
                .get(index)
                .is_some_and(|field| field.field_type() != FieldType::Static)
    }

    fn field_type(&self, index: usize) -> FieldType {
        self.fields[index].field_type()
    }

    /// Types printable `text` into the active choice or toggle (type to select,
    /// Space). Returns whether the form changed. Text fields are edited by the
    /// shared text input instead.
    fn type_text(&mut self, text: &str) -> bool {
        if text.chars().any(char::is_control) {
            return false;
        }
        let index = self.active;
        let mut changed = false;
        for ch in text.chars() {
            match self.field_type(index) {
                FieldType::Choice if ch == ' ' => {
                    self.cycle_choice(index, 1);
                    changed = true;
                }
                FieldType::Choice => {
                    self.select_choice_by_char(index, ch);
                    changed = true;
                }
                FieldType::Toggle => {
                    if ch == ' ' {
                        self.toggle(index);
                        changed = true;
                    }
                }
                FieldType::Categories => {
                    if ch == ' ' {
                        self.toggle_category(self.category_focus);
                        changed = true;
                    }
                }
                FieldType::Channels => {
                    if ch == ' ' {
                        self.toggle_channel(self.channel_focus);
                        changed = true;
                    }
                }
                FieldType::Text | FieldType::Static => {}
            }
        }
        if changed {
            self.error = None;
        }
        changed
    }

    fn move_active(&mut self, delta: isize) {
        let order = self.field_order();
        let count = order.len();
        if count == 0 {
            return;
        }
        // Tab walks the five category toggles before leaving their field.
        let categories_active = self.mode != FormMode::NewRule
            && self.active == CATEGORY_FIELD
            && self.is_navigable(CATEGORY_FIELD);
        if categories_active {
            if delta > 0 && self.category_focus + 1 < CATEGORY_OPTION_COUNT {
                self.category_focus += 1;
                return;
            }
            if delta < 0 && self.category_focus > 0 {
                self.category_focus -= 1;
                return;
            }
        }
        let position = order
            .iter()
            .position(|index| *index == self.active)
            .unwrap_or(0);
        for step in 1..=count {
            let next = if delta < 0 {
                (position + count - step) % count
            } else {
                (position + step) % count
            };
            let index = order[next];
            if self.is_navigable(index) {
                self.active = index;
                if self.mode != FormMode::NewRule && index == CATEGORY_FIELD {
                    self.category_focus = if delta < 0 {
                        CATEGORY_OPTION_COUNT - 1
                    } else {
                        0
                    };
                }
                return;
            }
        }
    }

    fn ensure_active_navigable(&mut self) {
        if !self.is_navigable(self.active) {
            if let Some(index) = self
                .field_order()
                .into_iter()
                .find(|index| self.is_navigable(*index))
            {
                self.active = index;
            }
        }
    }

    /// Adds an AND condition to a filter key, up to the contract limit.
    fn add_filter_condition(&mut self, key: usize) -> bool {
        if self.mode != FormMode::NewRule || key >= api::RULE_FILTER_KEYS.len() {
            return false;
        }
        let extras = self
            .filter_extra_keys
            .iter()
            .filter(|extra| **extra == key)
            .count();
        if extras + 1 >= api::FILTER_CONDITIONS_LIMIT {
            return false;
        }
        let mut used = Vec::new();
        let first = api::FilterOperator::from_label(&self.fields[RULE_FILTER_OP_START + key].value)
            .unwrap_or_default();
        if first == api::FilterOperator::None {
            self.fields[RULE_FILTER_OP_START + key].value =
                api::FilterOperator::Contains.label().to_string();
            used.push(api::FilterOperator::Contains);
        } else {
            used.push(first);
        }
        for (position, extra_key) in self.filter_extra_keys.iter().enumerate() {
            if *extra_key == key {
                if let Some(operator) = api::FilterOperator::from_label(
                    &self.fields[RULE_FILTER_EXTRA_START + position * 2].value,
                ) {
                    used.push(operator);
                }
            }
        }
        let operator = api::FilterOperator::ALL
            .iter()
            .copied()
            .find(|operator| *operator != api::FilterOperator::None && !used.contains(operator))
            .unwrap_or(api::FilterOperator::Contains);
        let position = self.filter_extra_keys.len();
        self.filter_extra_keys.push(key);
        let label = api::filter_key_label(api::RULE_FILTER_KEYS[key]);
        let labels = api::FilterOperator::ALL.map(api::FilterOperator::label);
        let position_label = (position + 2).to_string();
        self.fields.push(choice_field(
            i18n::t_fmt(
                "app.form.filter_condition",
                &[("label", label), ("position", &position_label)],
            ),
            operator.label(),
            &labels,
        ));
        self.fields.push(text_field(
            i18n::t_fmt(
                "app.form.filter_value_condition",
                &[("label", label), ("position", &position_label)],
            ),
            "",
        ));
        self.active = RULE_FILTER_EXTRA_START + position * 2;
        self.error = None;
        true
    }

    /// Renumbers the extra-condition labels after a removal.
    fn relabel_filter_conditions(&mut self) {
        for (position, key) in self.filter_extra_keys.iter().enumerate() {
            let label = api::filter_key_label(api::RULE_FILTER_KEYS[*key]);
            let position_label = (position + 2).to_string();
            self.fields[RULE_FILTER_EXTRA_START + position * 2].label = i18n::t_fmt(
                "app.form.filter_condition",
                &[("label", label), ("position", &position_label)],
            );
            self.fields[RULE_FILTER_EXTRA_START + position * 2 + 1].label = i18n::t_fmt(
                "app.form.filter_value_condition",
                &[("label", label), ("position", &position_label)],
            );
        }
    }

    /// Removes an extra condition; the first condition of a key always stays.
    fn remove_filter_condition(&mut self, position: usize) -> bool {
        if position >= self.filter_extra_keys.len() {
            return false;
        }
        let key = self.filter_extra_keys.remove(position);
        let start = RULE_FILTER_EXTRA_START + position * 2;
        self.fields.drain(start..start + 2);
        if self.active >= start + 2 {
            self.active -= 2;
        } else if self.active >= start {
            self.active = RULE_FILTER_VALUE_START + key;
        }
        self.relabel_filter_conditions();
        self.ensure_active_navigable();
        self.error = None;
        true
    }

    fn toggle(&mut self, index: usize) {
        let on = self.fields[index].value == "1";
        self.fields[index].value = if on { "" } else { "1" }.to_string();
        self.error = None;
    }

    /// Refreshes the channels offered (list loaded or reloaded), keeping the
    /// ones the rule already has.
    fn set_channel_options(
        &mut self,
        loaded: &[channels_model::Channel],
        existing: &[api::ChannelRef],
    ) {
        let mut known: Vec<api::ChannelRef> = existing.to_vec();
        for id in &self.channel_ids {
            if !loaded.iter().any(|channel| &channel.id == id)
                && !known.iter().any(|channel| &channel.id == id)
            {
                known.push(api::ChannelRef {
                    id: id.clone(),
                    name: id.clone(),
                    kind: String::new(),
                });
            }
        }
        self.channel_options = channels_model::channel_options(loaded, &known);
        self.channel_focus = self
            .channel_focus
            .min(self.channel_options.len().saturating_sub(1));
    }

    fn rule_channels(&self) -> Vec<api::ChannelRef> {
        self.rule_channels.clone()
    }

    fn toggle_channel(&mut self, option: usize) {
        let Some(id) = self.channel_options.get(option).map(|o| o.id.clone()) else {
            return;
        };
        channels_model::toggle_id(&mut self.channel_ids, &id);
        self.error = None;
    }

    fn move_channel_focus(&mut self, delta: isize) {
        let len = self.channel_options.len() as isize;
        if len > 0 {
            self.channel_focus = (self.channel_focus as isize + delta).clamp(0, len - 1) as usize;
        }
    }

    fn category_selection(&self) -> CategorySelection {
        CategorySelection::parse(&self.fields[CATEGORY_FIELD].value)
    }

    fn toggle_category(&mut self, option: usize) {
        let Some(category) = FORM_CATEGORY_KEYS.get(option) else {
            return;
        };
        let mut selection = self.category_selection();
        selection.toggle(category);
        self.fields[CATEGORY_FIELD].value = selection.to_csv();
        self.error = None;
    }

    fn remove_category(&mut self, category: &str) {
        let mut selection = self.category_selection();
        selection.remove(category);
        self.fields[CATEGORY_FIELD].value = selection.to_csv();
        self.error = None;
    }

    fn cycle_choice(&mut self, index: usize, delta: isize) {
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } if !options.is_empty() => {
                let current = options
                    .iter()
                    .position(|option| option == &self.fields[index].value)
                    .unwrap_or(0) as isize;
                let len = options.len() as isize;
                let next_index = ((current + delta) % len + len) % len;
                Some(options[next_index as usize].clone())
            }
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }

    fn select_choice_by_char(&mut self, index: usize, ch: char) {
        let lower = ch.to_ascii_lowercase();
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } => {
                let matching: Vec<&String> = options
                    .iter()
                    .filter(|option| option.to_ascii_lowercase().starts_with(lower))
                    .collect();
                if matching.is_empty() {
                    None
                } else {
                    let next = match matching
                        .iter()
                        .position(|option| **option == self.fields[index].value)
                    {
                        Some(position) => matching[(position + 1) % matching.len()],
                        None => matching[0],
                    };
                    Some(next.clone())
                }
            }
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }

    fn select_pasted_choice(&mut self, index: usize, text: &str) {
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } => options
                .iter()
                .find(|option| option.eq_ignore_ascii_case(text))
                .cloned(),
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }
}

struct Notice {
    text: String,
    color: u32,
}

#[derive(Default)]
struct PreviewState {
    range: PreviewRange,
    /// Form preview: last valid request body (also marks whether the
    /// definition is previewable). Saved preview: unused.
    body: Option<Value>,
    preview: Option<AlarmPreview>,
    loading: bool,
    error: Option<String>,
    generation: u64,
}

struct SavedPreviewState {
    rule_id: String,
    rule_name: String,
    state: PreviewState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewKind {
    Form,
    Saved,
    /// Activation panel of a recommended alarm.
    Template,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrepareKind {
    Installer,
    Bundle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PendingPrepare {
    instance_id: String,
    kind: PrepareKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreparePromptKey {
    Windows,
    Linux,
    Bundle,
    Cancel,
    Ignore,
}

fn prepare_prompt_key(kind: PrepareKind, key: &str) -> PreparePromptKey {
    match (kind, key) {
        (_, "w") => PreparePromptKey::Windows,
        (_, "l") => PreparePromptKey::Linux,
        (PrepareKind::Installer, "b") => PreparePromptKey::Bundle,
        (_, "escape") => PreparePromptKey::Cancel,
        _ => PreparePromptKey::Ignore,
    }
}

fn agent_artifact_filename(kind: PrepareKind, instance_id: &str, os: &str) -> String {
    match kind {
        PrepareKind::Installer => api::installer_filename(instance_id, os),
        PrepareKind::Bundle => api::bundle_filename(instance_id, os),
    }
}

enum PendingSave {
    Agent {
        instance_id: String,
        os: &'static str,
        kind: PrepareKind,
    },
    PlatformInstaller {
        bytes: Vec<u8>,
    },
    Script {
        text: String,
    },
    Backup,
    ArchiveKey,
    IncidentEvents {
        incident_id: String,
    },
    ReportExport {
        path: String,
    },
    Evidence {
        bytes: Vec<u8>,
        generation: u64,
    },
    IncidentEvidence {
        bytes: Vec<u8>,
    },
    ReportScheduleDownload {
        bytes: Vec<u8>,
    },
    IntegritySeals {
        bytes: Vec<u8>,
        seq: u64,
    },
}

impl View {
    pub const ALL: [View; 12] = [
        View::Dashboard,
        View::Audit,
        View::Instances,
        View::Databases,
        View::Agents,
        View::Logs,
        View::Alarms,
        View::Noise,
        View::Settings,
        View::Reports,
        View::Timeline,
        View::Integridad,
    ];

    pub fn index(self) -> usize {
        match self {
            View::Dashboard => 0,
            View::Audit => 1,
            View::Instances => 2,
            View::Databases => 3,
            View::Agents => 4,
            View::Alarms => 5,
            // Slot 6 belongs to the alarm rules table.
            View::Noise => 7,
            View::Settings => 8,
            View::Logs => 9,
            View::Reports => 10,
            View::Timeline => 11,
            View::Integridad => 12,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Dashboard => i18n::t("app.view.dashboard"),
            View::Audit => i18n::t("app.view.audit"),
            View::Instances => i18n::t("app.view.instances"),
            View::Databases => i18n::t("app.view.databases"),
            View::Agents => i18n::t("app.view.agents"),
            View::Alarms => i18n::t("app.view.alarms"),
            View::Noise => i18n::t("app.view.noise"),
            View::Settings => i18n::t("app.view.settings"),
            View::Logs => i18n::t("app.view.logs"),
            View::Reports => i18n::t("app.view.reports"),
            View::Timeline => i18n::t("app.view.timeline"),
            View::Integridad => i18n::t("app.view.integrity"),
        }
    }

    /// Number key of this view: its 1-based position in `View::ALL`. Only
    /// single digits exist as keys, so a view past the ninth has none.
    pub fn shortcut(self) -> String {
        let Some(position) = View::ALL.iter().position(|view| *view == self) else {
            return String::new();
        };
        if position < 9 {
            (position + 1).to_string()
        } else {
            String::new()
        }
    }

    /// The view whose number key is `key`, using the `View::ALL` order.
    pub fn from_shortcut(key: &str) -> Option<View> {
        if key.len() != 1 {
            return None;
        }
        let number: usize = key.parse().ok()?;
        View::ALL.get(number.checked_sub(1)?).copied()
    }
}

/// State of the "Actualizar" action in the update block. The button exists
/// exactly while the host offers an update; confirming restarts the host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum UpdateApplyState {
    #[default]
    Idle,
    Confirming {
        target: String,
    },
    Applying {
        target: String,
    },
    Applied {
        target: String,
    },
    Failed {
        target: String,
        message: String,
    },
}

impl UpdateApplyState {
    /// Button label for the current offer, or None when there is nothing to
    /// click (no offer, or an apply already in flight or accepted).
    fn button_label(&self, offered: Option<&str>) -> Option<&'static str> {
        offered?;
        match self {
            UpdateApplyState::Idle | UpdateApplyState::Failed { .. } => {
                Some(i18n::t("app.update.button_update"))
            }
            UpdateApplyState::Confirming { .. } => Some(i18n::t("app.update.button_confirm")),
            UpdateApplyState::Applying { .. } | UpdateApplyState::Applied { .. } => None,
        }
    }

    /// One click: asks for confirmation first, then reports that the apply
    /// must be sent.
    fn click(&mut self, offered: Option<&str>) -> bool {
        let Some(target) = offered else {
            return false;
        };
        match self {
            UpdateApplyState::Idle | UpdateApplyState::Failed { .. } => {
                *self = UpdateApplyState::Confirming {
                    target: target.to_string(),
                };
                false
            }
            UpdateApplyState::Confirming { .. } => {
                *self = UpdateApplyState::Applying {
                    target: target.to_string(),
                };
                true
            }
            UpdateApplyState::Applying { .. } | UpdateApplyState::Applied { .. } => false,
        }
    }

    fn cancel(&mut self) {
        if matches!(self, UpdateApplyState::Confirming { .. }) {
            *self = UpdateApplyState::Idle;
        }
    }

    fn accepted(&mut self, target: &str) {
        let UpdateApplyState::Applying { target: pending } = self else {
            return;
        };
        let target = if target.trim().is_empty() {
            pending.clone()
        } else {
            target.trim().to_string()
        };
        *self = UpdateApplyState::Applied { target };
    }

    fn failed(&mut self, message: String) {
        let target = match self {
            UpdateApplyState::Applying { target } => target.clone(),
            _ => return,
        };
        *self = UpdateApplyState::Failed { target, message };
    }

    /// Line under the version: the confirmation warning, the target while
    /// applying, or the short error. The bool marks an error line.
    fn status_line(&self) -> Option<(String, bool)> {
        match self {
            UpdateApplyState::Idle => None,
            UpdateApplyState::Confirming { target } => Some((
                i18n::t_fmt(
                    "app.update.confirm_host",
                    &[("version", &api::version_label(target))],
                ),
                false,
            )),
            UpdateApplyState::Applying { target } => Some((
                i18n::t_fmt(
                    "app.update.applying",
                    &[("version", &api::version_label(target))],
                ),
                false,
            )),
            UpdateApplyState::Applied { target } => Some((
                i18n::t_fmt(
                    "app.update.started",
                    &[("version", &api::version_label(target))],
                ),
                false,
            )),
            UpdateApplyState::Failed { target, message } => Some((
                i18n::t_fmt(
                    "app.update.failed_prefix",
                    &[
                        ("version", &api::version_label(target)),
                        ("message", message.as_str()),
                    ],
                ),
                true,
            )),
        }
    }
}

/// State of the "Descargar instalador" action of the update block. The bytes
/// are fetched before the save dialog so its suggested name can come from
/// `Content-Disposition`; cancelling the dialog writes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum InstallerSaveState {
    #[default]
    Idle,
    Downloading,
    Choosing,
    Saving,
    Failed {
        message: String,
    },
}

impl InstallerSaveState {
    /// Button label: only an admin with an offered update sees the action,
    /// and never while a download, dialog or save is in flight.
    fn button_label(&self, can_mutate: bool, offered: Option<&str>) -> Option<&'static str> {
        if !can_mutate {
            return None;
        }
        offered?;
        match self {
            InstallerSaveState::Idle | InstallerSaveState::Failed { .. } => {
                Some(i18n::t("app.update.download_installer"))
            }
            InstallerSaveState::Downloading => Some(i18n::t("app.update.downloading")),
            InstallerSaveState::Choosing | InstallerSaveState::Saving => None,
        }
    }

    /// Starts a download unless one is already in flight.
    fn begin(&mut self) -> bool {
        match self {
            InstallerSaveState::Idle | InstallerSaveState::Failed { .. } => {
                *self = InstallerSaveState::Downloading;
                true
            }
            _ => false,
        }
    }

    /// The server answered; the save dialog opens next.
    fn downloaded(&mut self) {
        if matches!(self, InstallerSaveState::Downloading) {
            *self = InstallerSaveState::Choosing;
        }
    }

    /// The user picked a path; the bytes are being written.
    fn chosen(&mut self) {
        if matches!(self, InstallerSaveState::Choosing) {
            *self = InstallerSaveState::Saving;
        }
    }

    /// The dialog was cancelled: nothing is written.
    fn cancelled(&mut self) {
        if matches!(self, InstallerSaveState::Choosing) {
            *self = InstallerSaveState::Idle;
        }
    }

    fn saved(&mut self) {
        if matches!(self, InstallerSaveState::Saving) {
            *self = InstallerSaveState::Idle;
        }
    }

    fn failed(&mut self, message: String) {
        if matches!(
            self,
            InstallerSaveState::Downloading
                | InstallerSaveState::Choosing
                | InstallerSaveState::Saving
        ) {
            *self = InstallerSaveState::Failed { message };
        }
    }

    /// Line under the version while the action runs, or its short error. The
    /// bool marks an error line.
    fn status_line(&self) -> Option<(String, bool)> {
        match self {
            InstallerSaveState::Idle => None,
            InstallerSaveState::Downloading => {
                Some((i18n::t("app.update.installer_downloading").to_string(), false))
            }
            InstallerSaveState::Choosing => Some((
                i18n::t("app.update.installer_choosing").to_string(),
                false,
            )),
            InstallerSaveState::Saving => {
                Some((i18n::t("app.update.installer_saving").to_string(), false))
            }
            InstallerSaveState::Failed { message } => Some((message.clone(), true)),
        }
    }
}

/// State of the "Actualizar agente" action of one agent row. The button exists
/// exactly for an agent with an update available and no target set; confirming
/// restarts the agent. The pending target itself comes from the agents API
/// (`update_target`), so it survives a refresh and a console restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum AgentUpdateState {
    #[default]
    Idle,
    Confirming,
    Sending,
    Failed {
        message: String,
    },
}

impl AgentUpdateState {
    fn button_label(&self, agent: &api::Agent) -> Option<&'static str> {
        if !agent.update_available || agent.pending_target().is_some() {
            return None;
        }
        match self {
            AgentUpdateState::Idle | AgentUpdateState::Failed { .. } => {
                Some(i18n::t("app.update.agent_button"))
            }
            AgentUpdateState::Confirming => Some(i18n::t("app.update.button_confirm")),
            AgentUpdateState::Sending => None,
        }
    }

    /// One click: asks for confirmation first, then reports that the request
    /// must be sent.
    fn click(&mut self, agent: &api::Agent) -> bool {
        if self.button_label(agent).is_none() {
            return false;
        }
        match self {
            AgentUpdateState::Idle | AgentUpdateState::Failed { .. } => {
                *self = AgentUpdateState::Confirming;
                false
            }
            AgentUpdateState::Confirming => {
                *self = AgentUpdateState::Sending;
                true
            }
            AgentUpdateState::Sending => false,
        }
    }

    fn cancel(&mut self) {
        if matches!(self, AgentUpdateState::Confirming) {
            *self = AgentUpdateState::Idle;
        }
    }

    fn failed(&mut self, message: String) {
        if matches!(self, AgentUpdateState::Sending) {
            *self = AgentUpdateState::Failed { message };
        }
    }

    /// Text of the agent's update cell: the confirmation warning, the short
    /// error, or the pending target while one is set. The bool marks an error.
    fn status_line(&self, agent: &api::Agent) -> Option<(String, bool)> {
        match self {
            AgentUpdateState::Confirming => {
                Some((i18n::t("app.update.agent_confirm").to_string(), false))
            }
            AgentUpdateState::Sending => Some((i18n::t("app.update.sending").to_string(), false)),
            AgentUpdateState::Failed { message } => Some((message.clone(), true)),
            AgentUpdateState::Idle => agent.pending_target().map(|target| {
                (
                    i18n::t_fmt(
                        "app.update.agent_pending",
                        &[("version", &api::version_label(target))],
                    ),
                    false,
                )
            }),
        }
    }
}

/// `GET /api/events/{id}` answer for the event whose detail is open, plus
/// which group children have their SQL expanded.
#[derive(Default)]
struct EventDetailState {
    id: String,
    detail: Option<api::EventDetail>,
    error: Option<String>,
    expanded_group_children: HashSet<String>,
    sql_scrolls: RefCell<HashMap<String, ScrollHandle>>,
}

impl EventDetailState {
    /// Persistent scroll handle for one SQL block of the open detail, so each
    /// bounded SQL field scrolls independently and a fresh detail starts at
    /// the top.
    fn sql_scroll(&self, key: String) -> ScrollHandle {
        self.sql_scrolls
            .borrow_mut()
            .entry(key)
            .or_insert_with(ScrollHandle::new)
            .clone()
    }
}

pub struct ControlPlane {
    api_base: String,
    api_source: api::ApiBaseSource,
    server: server_settings::ServerSettingsState,
    portal_tls: portal_tls_model::PortalTlsState,
    token: Option<String>,
    tls: api::TlsConfig,
    startup_error: Option<String>,
    unauthorized: bool,
    view: View,
    filters: Filters,
    event_offset: usize,
    snapshot: Option<Snapshot>,
    loading: bool,
    error: Option<String>,
    last_updated: Option<SystemTime>,
    account_menu_open: bool,
    sidebar_collapsed: bool,
    /// Last `GET /api/update` answer, its in-flight state and fetch error.
    update_status: Option<api::UpdateStatus>,
    update_loading: bool,
    update_error: Option<String>,
    update_generation: u64,
    update_apply: UpdateApplyState,
    /// Open "Ver novedades" panel.
    notes_panel: Option<notes_view::NotesPanel>,
    /// Command palette overlay and its list scroll position.
    palette: palette_model::PaletteState,
    palette_scroll: ScrollHandle,
    /// Whether the 15-second auto-refresh timer reloads data.
    auto_refresh: bool,
    installer_save: InstallerSaveState,
    agent_updates: HashMap<String, AgentUpdateState>,
    selected: [usize; 13],
    expanded_event: Option<String>,
    /// Expanded parent groups of the audit table, keyed by `group_id`/id.
    expanded_groups: HashSet<String>,
    event_detail: Option<EventDetailState>,
    detail_scroll: ScrollHandle,
    search_focused: bool,
    search_draft: String,
    search_edit: EditState,
    label_focused: bool,
    label_draft: String,
    label_edit: EditState,
    /// "Buscar en sentencia" box of the audit log (`statement_q`).
    statement_focused: bool,
    statement_draft: String,
    statement_edit: EditState,
    archive: archive_view::ArchiveState,
    /// Layout of the focused text field, and the field a mouse drag selects in.
    field_layout: Option<(FieldId, Rc<FieldLayout>)>,
    field_drag: Option<FieldId>,
    dropdown: dropdown::Dropdown<Picker>,
    focus_handle: FocusHandle,
    scroll: [ScrollHandle; 13],
    fetch_generation: u64,
    dashboard: Option<Dashboard>,
    dashboard_range: DashRange,
    dashboard_instance: Option<String>,
    dashboard_loading: bool,
    dashboard_error: Option<String>,
    dashboard_generation: u64,
    hover_bucket: Option<usize>,
    dashboard_pane: DashboardPane,
    dashboard_selected: [usize; 6],
    alarm_pane: AlarmPane,
    recommended: recommended_view::RecommendedState,
    timeline: timeline_view::TimelineState,
    /// Agentes view: instance filter (from the Panel health card) and the
    /// agent whose health detail is open.
    agents_filter: Option<String>,
    expanded_agent: Option<String>,
    /// Agents detail: list only followed tables without specification coverage.
    coverage_uncovered_only: bool,
    notice: Option<Notice>,
    notice_generation: u64,
    /// Reactive SSE stream handle, event receiver and live/reconnecting state.
    stream: Option<event_stream::StreamHandle>,
    stream_rx: Option<std::sync::mpsc::Receiver<event_stream::StreamEvent>>,
    stream_base: Option<String>,
    reactive: reactive::ReactiveState,
    last_auto_poll: Instant,
    pending_prepare: Option<PendingPrepare>,
    confirm_delete: Option<String>,
    form: Option<TextForm>,
    form_scroll: ScrollHandle,
    form_preview: PreviewState,
    saved_preview: Option<SavedPreviewState>,
    saved_preview_serial: u64,
    alarm_incidents: Option<Vec<Incident>>,
    alarm_incidents_loading: bool,
    alarm_incidents_error: Option<String>,
    alarm_incidents_generation: u64,
    incident_rule_filter: Option<(String, String)>,
    incident_status: IncidentStatus,
    incident_panel: Option<incident_view::IncidentPanel>,
    incident_generation: u64,
    instance_detail_generation: u64,
    noise: noise_view::NoiseState,
    logs: logs_view::LogsState,
    reports: reports_view::ReportsState,
    evidence: evidence_model::EvidenceState,
    integrity: integrity_view::IntegrityState,
    tables: tables_view::TablesState,
    scripts: Option<scripts_view::ScriptsState>,
    revoke_form: Option<certificates::RevokeForm>,
    certificate_panel: Option<certificates_view::CertificatesPanel>,
    remote_panel: Option<remote_view::RemotePanel>,
    /// Whether the control plane has remote actions; unknown until asked.
    remote_supported: Option<bool>,
    remote_seq: u64,
    certificate_request: u64,
    save_dialog_open: bool,
    last_save_folder: Option<std::path::PathBuf>,
    storage: Option<api::StorageInfo>,
    storage_loading: bool,
    storage_error: Option<String>,
    storage_generation: u64,
    settings_nav: settings_nav::SettingsNavState,
    settings_pane_scroll: ScrollHandle,
    settings_rail_scroll: ScrollHandle,
    desktop_log: logging::LogViewerState,
    desktop_log_scroll: ScrollHandle,
    desktop_log_text: SharedString,
    retention_draft: String,
    retention_edit: EditState,
    retention_focused: bool,
    smtp: smtp::SmtpForm,
    channels: channels_model::ChannelsState,
    maintenance: maintenance_model::MaintenanceState,
    maintenance_scroll: ScrollHandle,
    ldap: ldap::LdapForm,
    backup_form: Option<backup::BackupForm>,
    backup_schedule: backup_model::BackupState,
    security: security_model::SecurityState,
    zone: zone_view::ZoneState,
    /// Who the token belongs to; `None` until `/api/auth/me` answers.
    session: Option<auth::Session>,
    login: auth::LoginForm,
    me_generation: u64,
}

impl ControlPlane {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        api_base: String,
        api_source: api::ApiBaseSource,
        ca_cert: Option<String>,
        token: Option<String>,
        tls: api::TlsConfig,
        startup_error: Option<String>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let server = server_settings::ServerSettingsState::load(&api_base, ca_cert.as_deref());
        let mut app = Self {
            api_base,
            api_source,
            server,
            portal_tls: portal_tls_model::PortalTlsState::new(),
            token,
            tls,
            startup_error: startup_error.clone(),
            unauthorized: false,
            view: View::Dashboard,
            filters: Filters::default(),
            event_offset: 0,
            snapshot: None,
            loading: false,
            error: startup_error,
            last_updated: None,
            account_menu_open: false,
            sidebar_collapsed: sidebar::collapsed_path()
                .is_some_and(|path| sidebar::load_collapsed(&path)),
            update_status: None,
            update_loading: false,
            update_error: None,
            update_generation: 0,
            update_apply: UpdateApplyState::default(),
            notes_panel: None,
            palette: palette_model::PaletteState::default(),
            palette_scroll: ScrollHandle::new(),
            auto_refresh: true,
            installer_save: InstallerSaveState::default(),
            agent_updates: HashMap::new(),
            selected: [0; 13],
            expanded_event: None,
            expanded_groups: HashSet::new(),
            event_detail: None,
            detail_scroll: ScrollHandle::new(),
            search_focused: false,
            search_draft: String::new(),
            search_edit: EditState::default(),
            label_focused: false,
            label_draft: String::new(),
            label_edit: EditState::default(),
            statement_focused: false,
            statement_draft: String::new(),
            statement_edit: EditState::default(),
            archive: archive_view::ArchiveState::new(),
            field_layout: None,
            field_drag: None,
            dropdown: dropdown::Dropdown::new(),
            focus_handle,
            scroll: std::array::from_fn(|_| ScrollHandle::new()),
            fetch_generation: 0,
            dashboard: None,
            dashboard_range: DashRange::default(),
            dashboard_instance: None,
            dashboard_loading: false,
            dashboard_error: None,
            dashboard_generation: 0,
            hover_bucket: None,
            dashboard_pane: DashboardPane::default(),
            dashboard_selected: [0; 6],
            alarm_pane: AlarmPane::Incidents,
            recommended: Default::default(),
            timeline: timeline_view::TimelineState::new(),
            agents_filter: None,
            expanded_agent: None,
            coverage_uncovered_only: false,
            notice: None,
            notice_generation: 0,
            stream: None,
            stream_rx: None,
            stream_base: None,
            reactive: reactive::ReactiveState::new(),
            last_auto_poll: Instant::now(),
            pending_prepare: None,
            confirm_delete: None,
            form: None,
            form_scroll: ScrollHandle::new(),
            form_preview: PreviewState::default(),
            saved_preview: None,
            saved_preview_serial: 0,
            alarm_incidents: None,
            alarm_incidents_loading: false,
            alarm_incidents_error: None,
            alarm_incidents_generation: 0,
            incident_rule_filter: None,
            incident_status: IncidentStatus::default(),
            incident_panel: None,
            incident_generation: 0,
            instance_detail_generation: 0,
            noise: noise_view::NoiseState::new(),
            logs: logs_view::LogsState::new(),
            reports: reports_view::ReportsState::new(),
            evidence: evidence_model::EvidenceState::default(),
            integrity: integrity_view::IntegrityState::new(),
            tables: tables_view::TablesState::new(),
            scripts: None,
            revoke_form: None,
            certificate_panel: None,
            remote_panel: None,
            remote_supported: None,
            remote_seq: 0,
            certificate_request: 0,
            save_dialog_open: false,
            last_save_folder: None,
            storage: None,
            storage_loading: false,
            storage_error: None,
            storage_generation: 0,
            settings_nav: settings_nav::SettingsNavState::default(),
            settings_pane_scroll: ScrollHandle::new(),
            settings_rail_scroll: ScrollHandle::new(),
            desktop_log: logging::LogViewerState::new(),
            desktop_log_scroll: ScrollHandle::new(),
            desktop_log_text: SharedString::from(String::new()),
            retention_draft: String::new(),
            retention_edit: EditState::default(),
            retention_focused: false,
            smtp: smtp::SmtpForm::default(),
            channels: channels_model::ChannelsState::default(),
            maintenance: maintenance_model::MaintenanceState::default(),
            maintenance_scroll: ScrollHandle::new(),
            ldap: ldap::LdapForm::default(),
            backup_form: None,
            backup_schedule: backup_model::BackupState::new(),
            security: security_model::SecurityState::new(),
            zone: zone_view::ZoneState::default(),
            session: None,
            login: auth::LoginForm::default(),
            me_generation: 0,
        };
        app.spawn_timers(cx);
        app.refresh(cx);
        if app.token.is_some() {
            app.refresh_update(cx);
        }
        app.ensure_stream(cx);
        app
    }

    fn spawn_timers(&mut self, cx: &mut Context<Self>) {
        // Tick the "Updated Xs ago" freshness label once per second and
        // drive the slow fallback poll (60s live, 15s disconnected).
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |this, cx| {
                    this.expire_session_if_due();
                    this.poll_tick(cx);
                    cx.notify()
                })
                .is_err()
            {
                break;
            }
        })
        .detach();

        // Drain SSE events, due debounced refreshes and expired toasts.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if this
                .update(cx, |this, cx| {
                    this.pump_reactive(cx);
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    /// Fetches the dashboard in the background; the Dashboard and Integridad
    /// views need it, so other views never call this.
    fn refresh_dashboard(&mut self, cx: &mut Context<Self>) {
        self.dashboard_generation = self.dashboard_generation.wrapping_add(1);
        let generation = self.dashboard_generation;
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.dashboard_loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let range = self.dashboard_range;
        let instance = self.dashboard_instance.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_dashboard(&api_base, &token, range, instance.as_deref(), &tls)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.dashboard_generation != generation {
                    return;
                }
                this.dashboard_loading = false;
                match result {
                    Ok(dashboard) => {
                        this.dashboard = Some(dashboard);
                        this.dashboard_error = None;
                        this.hover_bucket = None;
                        this.dashboard_clamp();
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => this.dashboard_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fetches storage settings and retention for the Settings view.
    fn refresh_storage(&mut self, cx: &mut Context<Self>) {
        self.storage_generation = self.storage_generation.wrapping_add(1);
        let generation = self.storage_generation;
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.storage_loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_storage(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.storage_generation != generation {
                    return;
                }
                this.storage_loading = false;
                match result {
                    Ok(storage) => {
                        if !this.retention_focused {
                            this.set_retention_draft(storage.retention_days.to_string());
                        }
                        this.storage = Some(storage);
                        this.storage_error = None;
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => this.storage_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the host for a fresh check (`POST /api/update/check`, which falls
    /// back to the cached `GET /api/update` for a viewer). It runs at startup,
    /// after login and on "Buscar actualización" (never from the
    /// periodic/manual data refresh); the host throttles repeated checks.
    fn refresh_update(&mut self, cx: &mut Context<Self>) {
        self.update_generation = self.update_generation.wrapping_add(1);
        let generation = self.update_generation;
        if self.startup_error.is_some() {
            logging::warn(i18n::t("app.log.update_check_skipped_start"));
            return;
        }
        let Some(token) = self.token.clone() else {
            logging::warn(i18n::t("app.log.update_check_skipped_session"));
            return;
        };
        self.update_loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::check_update_status(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.update_generation != generation {
                    return;
                }
                this.update_loading = false;
                match result {
                    Ok(status) => {
                        let available = status.update_available.to_string();
                        logging::info(i18n::t_fmt(
                            "app.log.update_check_info",
                            &[
                                ("current", non_empty(&status.current_version)),
                                ("latest", non_empty(&status.latest_version)),
                                ("available", available.as_str()),
                                ("checked", non_empty(&status.checked_at)),
                                ("error", non_empty(&status.error)),
                            ],
                        ));
                        this.update_status = Some(status);
                        this.update_error = None;
                    }
                    Err(api::FetchError::Unauthorized) => {
                        logging::error(i18n::t("app.log.update_check_unauthorized"));
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(message)) => {
                        logging::error(i18n::t_fmt(
                            "app.log.update_check_error",
                            &[("message", &message)],
                        ));
                        this.update_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One click on "Actualizar": the first asks for confirmation (the host
    /// restarts), the second sends `POST /api/update/apply`.
    fn update_apply_click(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let offered = self
            .update_status
            .as_ref()
            .and_then(api::UpdateStatus::offered_latest)
            .map(str::to_string);
        if self.update_apply.click(offered.as_deref()) {
            if let Some(target) = offered {
                self.send_update_apply(target, cx);
            }
        }
        cx.notify();
    }

    fn send_update_apply(&mut self, target: String, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            self.update_apply
                .failed(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        logging::info(i18n::t_fmt(
            "app.log.apply_requested",
            &[("target", &target)],
        ));
        trigger_relaunch_before_apply(&self.update_apply, Some(token.as_str()));
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::apply_update(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(accepted) => {
                        let accepted = if accepted.target_version.trim().is_empty() {
                            target.as_str()
                        } else {
                            accepted.target_version.as_str()
                        };
                        logging::info(i18n::t_fmt(
                            "app.log.apply_accepted",
                            &[("accepted", accepted)],
                        ));
                        this.update_apply.accepted(accepted);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        logging::error(i18n::t("app.log.apply_unauthorized"));
                        this.update_apply = UpdateApplyState::Idle;
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        logging::error(i18n::t_fmt(
                            "app.log.apply_error",
                            &[("message", &message)],
                        ));
                        this.update_apply.failed(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One click on "Descargar instalador": fetches the installer (its name
    /// comes from `Content-Disposition`) and then opens the save dialog.
    fn download_platform_installer(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.save_dialog_open {
            return;
        }
        let Some(latest) = self
            .update_status
            .as_ref()
            .and_then(api::UpdateStatus::offered_latest)
            .map(str::to_string)
        else {
            return;
        };
        if !self.installer_save.begin() {
            return;
        }
        logging::info(i18n::t_fmt(
            "app.log.installer_download_start",
            &[("latest", &latest)],
        ));
        let Some(token) = self.token.clone() else {
            self.installer_save
                .failed(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_platform_installer(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(download) => {
                        // A logout (or another reset) while downloading drops the bytes.
                        if !matches!(this.installer_save, InstallerSaveState::Downloading) {
                            logging::warn(i18n::t("app.log.installer_download_discarded"));
                            return;
                        }
                        let filename = api::platform_installer_filename(
                            download.disposition.as_deref(),
                            &latest,
                        );
                        let bytes = download.bytes.len().to_string();
                        logging::info(i18n::t_fmt(
                            "app.log.installer_download_info",
                            &[("bytes", bytes.as_str()), ("filename", &filename)],
                        ));
                        if this.save_dialog_open {
                            this.installer_save.failed(
                                i18n::t("app.save_dialog.already_open").to_string(),
                            );
                        } else {
                            this.installer_save.downloaded();
                            this.open_save_chooser(
                                filename,
                                PendingSave::PlatformInstaller {
                                    bytes: download.bytes,
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        logging::error(i18n::t("app.log.installer_download_unauthorized"));
                        this.installer_save.failed(message);
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        logging::error(i18n::t_fmt(
                            "app.log.installer_download_error",
                            &[("message", &message)],
                        ));
                        this.installer_save.failed(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the already-downloaded platform installer to the chosen path.
    fn start_platform_installer_save(
        &mut self,
        bytes: Vec<u8>,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let path_text = path.display().to_string();
        logging::info(i18n::t_fmt(
            "app.log.installer_save_start",
            &[("path", &path_text)],
        ));
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_to_path(&path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        let path_text = path.display().to_string();
                        logging::info(i18n::t_fmt(
                            "app.log.installer_saved",
                            &[("path", &path_text)],
                        ));
                        this.installer_save.saved();
                        this.set_notice(
                            i18n::t_fmt("app.installer.saved", &[("path", &path_text)]),
                            theme().success,
                            cx,
                        );
                    }
                    Err(message) => {
                        logging::error(i18n::t_fmt(
                            "app.log.installer_save_error",
                            &[("message", &message)],
                        ));
                        this.installer_save.failed(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One click on "Actualizar agente": the first asks for confirmation (the
    /// agent restarts), the second sends `POST /api/agents/{id}/update`.
    fn agent_update_click(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(agent) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.agents.iter().find(|agent| agent.id == agent_id))
            .cloned()
        else {
            return;
        };
        let state = self.agent_updates.entry(agent_id.clone()).or_default();
        if state.click(&agent) {
            self.send_agent_update(agent_id, cx);
        }
        cx.notify();
    }

    fn agent_update_cancel(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        if let Some(state) = self.agent_updates.get_mut(agent_id) {
            state.cancel();
        }
        cx.notify();
    }

    fn send_agent_update(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            if let Some(state) = self.agent_updates.get_mut(&agent_id) {
                state.failed(api::unauthorized_message().to_string());
            }
            cx.notify();
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let id = agent_id.clone();
            let result = executor
                .spawn(async move { api::update_agent(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.agent_updates.remove(&agent_id);
                        this.refresh(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.agent_updates.remove(&agent_id);
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        if let Some(state) = this.agent_updates.get_mut(&agent_id) {
                            state.failed(message);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_detail_scroll(&self) {
        self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
    }

    fn set_expanded_event(&mut self, next: Option<String>) -> bool {
        let changed = apply_expanded_event(&mut self.expanded_event, &self.detail_scroll, next);
        if self.expanded_event.is_none() {
            self.event_detail = None;
        }
        changed
    }

    /// Fetches `GET /api/events/{id}` for the detail that is now open; a
    /// slower answer for another event is ignored by id.
    fn open_event_detail(&mut self, id: String, cx: &mut Context<Self>) {
        if self
            .event_detail
            .as_ref()
            .is_some_and(|state| state.id == id)
        {
            return;
        }
        self.event_detail = Some(EventDetailState {
            id: id.clone(),
            ..EventDetailState::default()
        });
        let Some(token) = self.token.clone() else {
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let fetch_id = id.clone();
            let result = executor
                .spawn(async move { api::fetch_event_detail(&api_base, &token, &tls, &fetch_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if matches!(&result, Err(message) if message == api::unauthorized_message()) {
                    this.on_unauthorized();
                    cx.notify();
                    return;
                }
                if let Some(state) = this.event_detail.as_mut().filter(|state| state.id == id) {
                    match result {
                        Ok(detail) => state.detail = Some(detail),
                        Err(message) => state.error = Some(message),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_group_child_sql(&mut self, child_id: String, cx: &mut Context<Self>) {
        if let Some(state) = self.event_detail.as_mut() {
            if !state.expanded_group_children.remove(&child_id) {
                state.expanded_group_children.insert(child_id);
            }
            cx.notify();
        }
    }

    fn toggle_group_expanded(&mut self, key: String, cx: &mut Context<Self>) {
        toggle_group_expansion(&mut self.expanded_groups, &key);
        cx.notify();
    }

    fn toggle_selected_group_expanded(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.snapshot.as_ref().and_then(|snapshot| {
            let item = snapshot.events.items.get(self.selected_index())?;
            group_has_expand_control(item, self.filters.grouped).then(|| audit_group_key(item).to_string())
        }) else {
            return;
        };
        self.toggle_group_expanded(key, cx);
    }

    fn collapse_selected_group_expanded(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.snapshot.as_ref().and_then(|snapshot| {
            let item = snapshot.events.items.get(self.selected_index())?;
            group_is_expanded(&self.expanded_groups, item).then(|| audit_group_key(item).to_string())
        }) else {
            return;
        };
        self.expanded_groups.remove(&key);
        cx.notify();
    }

    fn click_child_event(&mut self, child_id: String, parent_index: usize, cx: &mut Context<Self>) {
        if self.view != View::Audit {
            return;
        }
        self.selected[View::Audit.index()] = parent_index;
        let next = toggled_event_expansion(self.expanded_event.as_deref(), &child_id);
        self.set_expanded_event(next);
        if let Some(id) = self.expanded_event.clone() {
            self.open_event_detail(id, cx);
        }
        cx.notify();
    }

    fn toggle_flat_view(&mut self, cx: &mut Context<Self>) {
        self.filters.grouped = !self.filters.grouped;
        self.dropdown.close();
        self.filters_changed(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.needs_login() {
            self.backup_schedule.reset();
            self.security.reset();
        }
        if self.view == View::Dashboard {
            self.refresh_dashboard(cx);
        }
        if self.view == View::Databases {
            self.refresh_databases_view(cx);
        }
        self.load_remote(cx);
        if self.view == View::Alarms {
            self.refresh_alarm_incidents(cx);
            self.load_incident_panel(cx);
            self.refresh_templates(cx);
            self.refresh_maintenance(cx);
        }
        if self.view == View::Noise {
            self.refresh_noise(cx);
        }
        if self.view == View::Settings {
            self.refresh_storage(cx);
            self.refresh_smtp(cx);
            self.refresh_archive(cx);
            self.refresh_ldap(cx);
            self.refresh_notifications(cx);
            self.refresh_backup_settings(cx);
            self.refresh_security(cx);
            self.refresh_portal_tls(cx);
        }
        if self.view == View::Logs {
            self.fetch_logs(logs_view::LogsFetch::Latest, cx);
        }
        if self.view == View::Reports {
            self.refresh_reports(cx);
        }
        if self.view == View::Integridad {
            self.refresh_integrity(cx);
        }
        if self.view == View::Timeline && self.timeline.has_scope() {
            self.refresh_timeline(cx);
        }
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        if let Some(error) = &self.startup_error {
            self.loading = false;
            self.unauthorized = false;
            self.error = Some(error.clone());
            cx.notify();
            return;
        }
        self.error = None;
        let Some(token) = self.token.clone() else {
            self.loading = false;
            self.unauthorized = true;
            cx.notify();
            return;
        };
        self.loading = true;
        self.unauthorized = false;
        cx.notify();
        if self.session.is_none() {
            self.refresh_me(cx);
        }
        self.refresh_zone(cx);

        let api_base = self.api_base.clone();
        let filters = self.fetch_filters();
        let offset = self.event_offset;
        let fetch_offset = offset;
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_snapshot(&api_base, &token, &filters, fetch_offset, &tls)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.fetch_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(snapshot) => {
                        let clamped = api::clamp_event_offset(offset, snapshot.events.total);
                        this.event_offset = clamped;
                        this.last_updated = Some(SystemTime::now());
                        this.snapshot = Some(snapshot);
                        this.error = None;
                        this.clamp_selections();
                        if this.view == View::Agents {
                            this.probe_remote(cx);
                        }
                        let expanded_missing = match (&this.expanded_event, this.snapshot.as_ref())
                        {
                            (Some(id), Some(snapshot)) => {
                                !audit_page_contains_event(&snapshot.events, id)
                            }
                            _ => false,
                        };
                        if expanded_missing {
                            this.set_expanded_event(None);
                        }
                        if clamped != offset {
                            reset_audit_page_position(
                                &mut this.selected[View::Audit.index()],
                                &mut this.expanded_event,
                                &mut this.expanded_groups,
                                &this.detail_scroll,
                                &this.scroll[View::Audit.index()],
                            );
                            this.refresh_events_page(cx);
                        }
                    }
                    Err(api::FetchError::Unauthorized) => {
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(message)) => {
                        if this.archive_session_lost(&message, cx) {
                            return;
                        }
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Fetches only the current events page, leaving the rest of the
    /// snapshot (overview, instances, databases, agents, alarms) untouched.
    fn refresh_events_page(&mut self, cx: &mut Context<Self>) {
        self.fetch_events_page(false, cx);
    }

    fn fetch_events_page(&mut self, clamp_retry: bool, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.unauthorized = true;
            cx.notify();
            return;
        };
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        let api_base = self.api_base.clone();
        let filters = self.fetch_filters();
        let offset = self.event_offset;
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_audit_events(&api_base, &token, &filters, offset, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.fetch_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(events) => {
                        let clamped = api::clamp_event_offset(offset, events.total);
                        if let Some(snapshot) = this.snapshot.as_mut() {
                            snapshot.events = events;
                        }
                        this.error = None;
                        if clamped != offset {
                            this.event_offset = clamped;
                            reset_audit_page_position(
                                &mut this.selected[View::Audit.index()],
                                &mut this.expanded_event,
                                &mut this.expanded_groups,
                                &this.detail_scroll,
                                &this.scroll[View::Audit.index()],
                            );
                            if !clamp_retry {
                                this.fetch_events_page(true, cx);
                            }
                        } else {
                            this.clamp_selections();
                            let expanded_missing =
                                match (&this.expanded_event, this.snapshot.as_ref()) {
                                    (Some(id), Some(snapshot)) => {
                                        !audit_page_contains_event(&snapshot.events, id)
                                    }
                                    _ => false,
                                };
                            if expanded_missing {
                                this.set_expanded_event(None);
                            }
                        }
                    }
                    Err(api::FetchError::Unauthorized) => {
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(message)) => {
                        if this.archive_session_lost(&message, cx) {
                            return;
                        }
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn navigate_event_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = match &self.snapshot {
            Some(snapshot) => snapshot.events.total,
            None => return,
        };
        let next = if delta < 0 {
            api::prev_event_offset(self.event_offset)
        } else {
            api::next_event_offset(self.event_offset, total)
        };
        let Some(next) = next else {
            return;
        };
        self.event_offset = next;
        reset_audit_page_position(
            &mut self.selected[View::Audit.index()],
            &mut self.expanded_event,
            &mut self.expanded_groups,
            &self.detail_scroll,
            &self.scroll[View::Audit.index()],
        );
        self.scroll[View::Audit.index()].scroll_to_item(AUDIT_SCROLL_HEADER_CHILDREN);
        self.refresh_events_page(cx);
        cx.notify();
    }

    fn clamp_selections(&mut self) {
        let incident_count = self.incident_count();
        let integrity_count = self.integrity.seals.as_ref().map_or(0, Vec::len);
        let counts = match &self.snapshot {
            Some(snapshot) => [
                0,
                snapshot.events.items.len(),
                snapshot.instances.len(),
                snapshot.databases.len(),
                health_view::filter_agents(&snapshot.agents, self.agents_filter.as_deref()).len(),
                incident_count,
                snapshot.alarms.rules.len(),
                0,
                0,
                self.logs.items().len(),
                self.reports.row_count(),
                0,
                integrity_count,
            ],
            None => [0; 13],
        };
        for (slot, count) in self.selected.iter_mut().zip(counts) {
            *slot = (*slot).min(count.saturating_sub(1));
        }
    }

    fn incidents_for_display(&self) -> &[Incident] {
        if let Some(incidents) = &self.alarm_incidents {
            return incidents;
        }
        if self.incident_rule_filter.is_none() && self.incident_status == IncidentStatus::Active {
            return self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.alarms.incidents.as_slice())
                .unwrap_or(&[]);
        }
        &[]
    }

    fn incident_count(&self) -> usize {
        self.incidents_for_display().len()
    }

    fn current_len(&self) -> usize {
        if self.view == View::Timeline {
            return self
                .timeline
                .result
                .as_ref()
                .map_or(0, |page| page.items.len());
        }
        if self.view == View::Logs {
            return self.logs.items().len();
        }
        if self.view == View::Integridad {
            return self.integrity.seals.as_ref().map_or(0, Vec::len);
        }
        let Some(snapshot) = &self.snapshot else {
            return 0;
        };
        match self.view {
            View::Dashboard | View::Noise | View::Settings | View::Logs => 0,
            View::Reports => self.reports.row_count(),
            View::Integridad => self.integrity.seals.as_ref().map_or(0, Vec::len),
            View::Audit => snapshot.events.items.len(),
            View::Timeline => self
                .timeline
                .result
                .as_ref()
                .map_or(0, |page| page.items.len()),
            View::Instances => snapshot.instances.len(),
            View::Databases => self.tables.visible_row_count(&snapshot.databases),
            View::Agents => {
                health_view::filter_agents(&snapshot.agents, self.agents_filter.as_deref()).len()
            }
            View::Alarms => match self.alarm_pane {
                AlarmPane::Incidents => self.incident_count(),
                AlarmPane::Rules => snapshot.alarms.rules.len(),
                // The pane keeps its own selection.
                AlarmPane::Recommended | AlarmPane::Maintenance => 0,
            },
        }
    }

    /// Selection/scroll slot of the focused table (Alarms has two tables).
    fn slot(&self) -> usize {
        if self.view == View::Alarms && self.alarm_pane == AlarmPane::Rules {
            6
        } else {
            self.view.index()
        }
    }

    fn selected_index(&self) -> usize {
        if self.view == View::Databases {
            let event_databases = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.databases.as_slice())
                .unwrap_or(&[]);
            return self.tables.selected_visible_index(event_databases);
        }
        if self.view == View::Timeline {
            return self.timeline.selected;
        }
        let len = self.current_len();
        if len == 0 {
            0
        } else {
            self.selected[self.slot()].min(len - 1)
        }
    }

    fn selected_incident(&self) -> Option<&Incident> {
        let incidents = self.incidents_for_display();
        incidents.get(self.selected[View::Alarms.index()].min(incidents.len().saturating_sub(1)))
    }

    fn selected_rule(&self) -> Option<&AlarmRule> {
        let rules = &self.snapshot.as_ref()?.alarms.rules;
        rules.get(self.selected[6].min(rules.len().saturating_sub(1)))
    }

    fn event_child_index(&self, row_index: usize) -> usize {
        let offset = self
            .snapshot
            .as_ref()
            .map(|snapshot| {
                audit_row_offset(
                    &snapshot.events,
                    &self.expanded_groups,
                    self.expanded_event.as_deref(),
                    row_index,
                )
            })
            .unwrap_or(row_index);
        AUDIT_SCROLL_HEADER_CHILDREN + offset
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.current_len();
        if len == 0 {
            return;
        }
        let view_index = self.slot();
        let current = self.selected[view_index].min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next == current {
            return;
        }
        self.selected[view_index] = next;
        let child = if self.view == View::Audit {
            self.reset_detail_scroll();
            self.event_child_index(next)
        } else {
            next
        };
        self.scroll[view_index].scroll_to_item(child);
        if self.view == View::Alarms && self.alarm_pane == AlarmPane::Incidents {
            self.follow_incident_selection(cx);
        }
        cx.notify();
    }

    fn select_row(&mut self, view: View, index: usize, cx: &mut Context<Self>) {
        if self.view != view || index >= self.current_len() {
            return;
        }
        let view_index = view.index();
        if self.selected[view_index] == index {
            return;
        }
        self.selected[view_index] = index;
        let child = if view == View::Audit {
            self.reset_detail_scroll();
            self.event_child_index(index)
        } else {
            index
        };
        self.scroll[view_index].scroll_to_item(child);
        cx.notify();
    }

    /// Left click on a table row: selects it and performs the row's primary
    /// action (toggle details in Audit, drill down in Instances/Databases).
    fn click_row(&mut self, view: View, index: usize, cx: &mut Context<Self>) {
        match view {
            View::Audit | View::Instances | View::Databases => {
                if self.view != view || index >= self.current_len() {
                    return;
                }
                self.selected[view.index()] = index;
                self.activate_selection(cx);
            }
            View::Dashboard
            | View::Agents
            | View::Alarms
            | View::Noise
            | View::Settings
            | View::Logs
            | View::Reports
            | View::Integridad => self.select_row(view, index, cx),
            View::Timeline => {
                self.timeline.selected = index;
                self.activate_timeline_row(index, cx);
            }
        }
    }

    fn activate_selection(&mut self, cx: &mut Context<Self>) {
        match self.view {
            View::Audit => {
                let Some(id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .events
                        .items
                        .get(self.selected_index())
                        .map(|event| event.id.clone())
                }) else {
                    return;
                };
                let next = toggled_event_expansion(self.expanded_event.as_deref(), &id);
                self.set_expanded_event(next);
                if let Some(id) = self.expanded_event.clone() {
                    self.open_event_detail(id, cx);
                }
                if self.expanded_event.is_some() {
                    let row = self
                        .snapshot
                        .as_ref()
                        .map(|snapshot| {
                            audit_row_offset(
                                &snapshot.events,
                                &self.expanded_groups,
                                self.expanded_event.as_deref(),
                                self.selected_index(),
                            )
                        })
                        .unwrap_or(self.selected_index())
                        + 1;
                    self.scroll[View::Audit.index()]
                        .scroll_to_item(AUDIT_SCROLL_HEADER_CHILDREN + row);
                }
                cx.notify();
            }
            View::Instances => {
                let Some(instance_id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .instances
                        .get(self.selected_index())
                        .map(|instance| instance.id.clone())
                }) else {
                    return;
                };
                let mut filters = Filters::cleared();
                filters.instance = Some(instance_id);
                self.open_audit(filters, None, cx);
            }
            View::Databases => {
                let Some((instance_id, database_name)) =
                    self.snapshot.as_ref().and_then(|snapshot| {
                        snapshot
                            .databases
                            .get(self.selected_index())
                            .map(|database| {
                                (database.instance_id.clone(), database.database_name.clone())
                            })
                    })
                else {
                    return;
                };
                let mut filters = Filters::cleared();
                filters.instance = Some(instance_id);
                filters.database = Some(database_name);
                self.open_audit(filters, None, cx);
            }
            View::Alarms if self.alarm_pane == AlarmPane::Incidents => {
                self.toggle_incident_detail(cx)
            }
            View::Agents => {
                let visible = self.visible_agents();
                let Some(id) = visible
                    .get(self.selected_index().min(visible.len().saturating_sub(1)))
                    .map(|agent| agent.id.clone())
                else {
                    return;
                };
                self.toggle_agent_detail(id, cx);
            }
            View::Reports => self.activate_report_row(cx),
            View::Timeline => self.activate_timeline_selection(cx),
            View::Dashboard
            | View::Alarms
            | View::Noise
            | View::Settings
            | View::Logs
            | View::Integridad => {}
        }
    }

    /// Switches to the Audit log with `filters` applied, optionally expanding
    /// one event once the refreshed list contains it.
    fn open_audit(&mut self, filters: Filters, expand: Option<String>, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.tables.blur_search();
        self.set_search_draft(filters.q.clone());
        self.set_statement_draft(filters.statement_q.clone());
        self.set_label_draft(filters.label.clone().unwrap_or_default());
        self.filters = filters;
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        self.dropdown.close();
        self.set_expanded_event(None);
        self.view = View::Audit;
        self.filters_changed(cx);
        self.set_expanded_event(expand);
        if let Some(id) = self.expanded_event.clone() {
            self.open_event_detail(id, cx);
        }
    }

    fn dashboard_click(&mut self, target: DashboardTarget, cx: &mut Context<Self>) {
        let Some(dashboard) = &self.dashboard else {
            return;
        };
        let filters = api::dashboard_filters(
            &target,
            &dashboard.range,
            self.dashboard_instance.as_deref(),
        );
        let expand = match &target {
            DashboardTarget::Change(event) => Some(event.id.clone()),
            _ => None,
        };
        self.open_audit(filters, expand, cx);
    }

    fn dashboard_row_count(&self, pane: DashboardPane) -> usize {
        let Some(dashboard) = &self.dashboard else {
            return 0;
        };
        match pane {
            DashboardPane::Attention => attention_actionable(dashboard).len(),
            DashboardPane::Databases => dashboard.by_database.len(),
            DashboardPane::Objects => dashboard.top_objects.len(),
            DashboardPane::Applications => dashboard.top_applications.len(),
            DashboardPane::Incidents => dashboard_incident_rows(dashboard).len(),
            DashboardPane::Health => self.dashboard_health_rows().len(),
        }
    }

    fn dashboard_clamp(&mut self) {
        for pane in DashboardPane::ALL {
            let len = self.dashboard_row_count(pane);
            let slot = &mut self.dashboard_selected[pane.index()];
            *slot = (*slot).min(len.saturating_sub(1));
        }
        if self.dashboard_pane == DashboardPane::Attention
            && self.dashboard_row_count(DashboardPane::Attention) == 0
        {
            self.dashboard_pane = DashboardPane::default();
        }
    }

    fn dashboard_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.dashboard_row_count(self.dashboard_pane);
        if len == 0 {
            return;
        }
        let slot = self.dashboard_pane.index();
        let current = self.dashboard_selected[slot].min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next != current {
            self.dashboard_selected[slot] = next;
            cx.notify();
        }
    }

    fn dashboard_next_pane(&mut self, cx: &mut Context<Self>) {
        let has_attention_rows = self.dashboard_row_count(DashboardPane::Attention) > 0;
        self.dashboard_pane = next_attention_aware_pane(self.dashboard_pane, has_attention_rows);
        cx.notify();
    }

    fn dashboard_key(&mut self, action: DashboardKey, cx: &mut Context<Self>) {
        match action {
            DashboardKey::Next => self.dashboard_move(1, cx),
            DashboardKey::Previous => self.dashboard_move(-1, cx),
            DashboardKey::NextPane => self.dashboard_next_pane(cx),
            DashboardKey::Activate => self.dashboard_activate(cx),
        }
    }

    fn dashboard_activate(&mut self, cx: &mut Context<Self>) {
        let action =
            {
                let Some(dashboard) = &self.dashboard else {
                    return;
                };
                let index = self.dashboard_selected[self.dashboard_pane.index()];
                match self.dashboard_pane {
                    DashboardPane::Attention => attention_activation(dashboard, index),
                    DashboardPane::Databases => dashboard.by_database.get(index).map(|row| {
                        DashboardRowAction::Drill(DashboardTarget::Database {
                            instance_id: row.instance_id.clone(),
                            database_name: row.database_name.clone(),
                        })
                    }),
                    DashboardPane::Objects => dashboard.top_objects.get(index).map(|row| {
                        DashboardRowAction::Drill(DashboardTarget::Object(row.object_name.clone()))
                    }),
                    DashboardPane::Applications => None,
                    DashboardPane::Health => self.dashboard_health_rows().get(index).map(|row| {
                        DashboardRowAction::Agents {
                            instance_id: row.instance_id.clone(),
                        }
                    }),
                    DashboardPane::Incidents => {
                        let rows = dashboard_incident_rows(dashboard);
                        rows.get(index)
                            .map(|incident| DashboardRowAction::Incident {
                                rule_id: incident.rule_id.clone(),
                                rule_name: incident.rule_name.clone(),
                            })
                    }
                }
            };
        if let Some(action) = action {
            self.dashboard_row_action(action, cx);
        }
    }

    fn dashboard_row_action(&mut self, action: DashboardRowAction, cx: &mut Context<Self>) {
        match action {
            DashboardRowAction::Drill(target) => self.dashboard_click(target, cx),
            DashboardRowAction::Incident { rule_id, rule_name } => {
                self.open_alarm_for_rule(rule_id, rule_name, cx)
            }
            DashboardRowAction::Agents { instance_id } => {
                self.open_agents_for_instance(instance_id, cx)
            }
            DashboardRowAction::Attention(action) => self.open_attention_action(action, cx),
            DashboardRowAction::None => {}
        }
    }

    /// Health rows the Panel card lists (none while everything is ok).
    fn dashboard_health_rows(&self) -> Vec<health_view::HealthRow> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        let rows = health_view::health_rows(&snapshot.agents, self.dashboard_instance.as_deref());
        health_view::visible_rows(&rows).to_vec()
    }

    /// Opens Agentes showing only the agents of one instance.
    fn open_agents_for_instance(&mut self, instance_id: String, cx: &mut Context<Self>) {
        self.set_view(View::Agents, cx);
        self.agents_filter = Some(instance_id);
        self.expanded_agent = None;
        self.selected[View::Agents.index()] = 0;
        cx.notify();
    }

    /// Opens the existing view behind an actionable attention item.
    fn open_attention_action(&mut self, action: AttentionAction, cx: &mut Context<Self>) {
        match action {
            AttentionAction::Agents { instance_id } => match instance_id {
                Some(instance_id) => self.open_agents_for_instance(instance_id, cx),
                None => {
                    self.agents_filter = None;
                    self.expanded_agent = None;
                    self.set_view(View::Agents, cx);
                    self.selected[View::Agents.index()] = 0;
                    cx.notify();
                }
            },
            AttentionAction::Settings => self.set_view(View::Settings, cx),
            AttentionAction::Integrity { instance_id } => self.open_integrity(instance_id, cx),
        }
    }

    /// Enter on an agent row: shows or hides its audit health detail.
    fn toggle_agent_detail(&mut self, agent_id: String, cx: &mut Context<Self>) {
        self.expanded_agent = if self.expanded_agent.as_deref() == Some(agent_id.as_str()) {
            None
        } else {
            Some(agent_id)
        };
        cx.notify();
    }

    /// Left click on an agent row: selects it and opens its detail; a click on
    /// the already-selected row whose detail is open closes it.
    fn click_agent_row(&mut self, index: usize, agent_id: String, cx: &mut Context<Self>) {
        if self.view != View::Agents {
            return;
        }
        let was_selected = self.selected_index() == index;
        self.select_row(View::Agents, index, cx);
        self.expanded_agent =
            clicked_agent_expansion(was_selected, self.expanded_agent.as_deref(), &agent_id);
        cx.notify();
    }

    fn visible_agents(&self) -> Vec<&Agent> {
        match &self.snapshot {
            Some(snapshot) => {
                health_view::filter_agents(&snapshot.agents, self.agents_filter.as_deref())
            }
            None => Vec::new(),
        }
    }

    fn health_counts(&self) -> health_view::HealthCounts {
        self.snapshot
            .as_ref()
            .map(|snapshot| health_view::attention_counts(&snapshot.agents))
            .unwrap_or_default()
    }

    /// Opens Alarmas focused on one rule: selects its row and filters its
    /// incidents, reusing the existing incident-filter navigation.
    fn open_alarm_for_rule(&mut self, rule_id: String, rule_name: String, cx: &mut Context<Self>) {
        self.set_view(View::Alarms, cx);
        if rule_id.trim().is_empty() {
            return;
        }
        if let Some(index) = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .alarms
                .rules
                .iter()
                .position(|rule| rule.id == rule_id)
        }) {
            self.selected[6] = index;
            self.scroll[6].scroll_to_item(index);
        }
        self.alarm_pane = AlarmPane::Incidents;
        self.set_incident_rule_filter(Some((rule_id, rule_name)), cx);
    }

    fn copy_text(&mut self, label: &str, text: String, cx: &mut Context<Self>) {
        match copy_feedback(label, &text) {
            CopyFeedback::Empty(message) => {
                self.transient_notice(message, theme().warn, cx);
            }
            CopyFeedback::Copied(message) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.transient_notice(message, theme().success, cx);
            }
        }
    }

    fn copy_expanded_json(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.snapshot.as_ref().and_then(|snapshot| {
            let id = self.expanded_event.as_ref()?;
            let event = find_audit_event(&snapshot.events, id)?;
            Some(raw_json_text(event))
        }) else {
            return;
        };
        self.copy_text(i18n::t("app.copy.raw_json_label"), text, cx);
    }

    /// Applies one of the event's values as an Audit log filter and refreshes.
    fn filter_by(&mut self, kind: EventFilter, value: String, cx: &mut Context<Self>) {
        apply_event_filter(&mut self.filters, kind, &value);
        self.set_search_draft(self.filters.q.clone());
        self.dropdown.close();
        self.filters_changed(cx);
        self.transient_notice(
            i18n::t_fmt(
                "app.filter.filtering",
                &[("field", kind.label()), ("value", &value)],
            ),
            theme().accent,
            cx,
        );
    }

    fn select_alarm_row(&mut self, pane: AlarmPane, index: usize, cx: &mut Context<Self>) {
        self.alarm_pane = pane;
        if index >= self.current_len() {
            return;
        }
        let slot = self.slot();
        self.selected[slot] = index;
        self.scroll[slot].scroll_to_item(index);
        cx.notify();
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if !self.reactive.toasts.is_empty() {
            self.reactive.dismiss_all_toasts();
            cx.notify();
            return;
        }
        if self.evidence.is_open() {
            self.close_evidence(cx);
            return;
        }
        if std::mem::take(&mut self.account_menu_open) {
            cx.notify();
            return;
        }
        if self.notice.take().is_some() | self.confirm_delete.take().is_some() {
            cx.notify();
            return;
        }
        if self.maintenance.confirm_delete.take().is_some() {
            cx.notify();
            return;
        }
        if self.view == View::Alarms
            && self.alarm_pane == AlarmPane::Maintenance
            && self.maintenance.form.is_some()
        {
            self.dropdown.close();
            self.maintenance.close_form();
            cx.notify();
            return;
        }
        if self.maintenance.action_error.take().is_some() | self.maintenance.notice.take().is_some() {
            cx.notify();
            return;
        }
        if self.view == View::Agents
            && (self.expanded_agent.take().is_some() | self.agents_filter.take().is_some())
        {
            cx.notify();
            return;
        }
        if self.incident_panel_open() {
            self.close_incident_detail(cx);
            return;
        }
        if self.incident_rule_filter.is_some() {
            self.clear_incident_rule_filter(cx);
            return;
        }
        if self.saved_preview.is_some() {
            self.close_saved_preview(cx);
            return;
        }
        if self.view == View::Audit && self.expanded_event.is_some() {
            self.set_expanded_event(None);
            cx.notify();
            return;
        }
        if !self.filters.is_empty() {
            self.filters = Filters::cleared();
            self.set_search_draft(String::new());
            self.set_label_draft(String::new());
            self.label_focused = false;
            self.statement_focused = false;
            self.dropdown.close();
            self.selected = [0; 13];
            self.filters_changed(cx);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            let previous = self.view;
            self.view = view;
            self.incident_panel = None;
            self.set_expanded_event(None);
            self.reset_detail_scroll();
            self.form = None;
            self.reset_form_preview();
            self.close_saved_preview_state();
            self.search_focused = false;
            self.label_focused = false;
            self.statement_focused = false;
            self.dropdown.close();
            self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
            self.pending_prepare = None;
            self.confirm_delete = None;
            self.notice = None;
            self.scripts = None;
            self.revoke_form = None;
            self.certificate_panel = None;
            self.remote_panel = None;
            self.evidence.close();
            self.retention_focused = false;
            self.server.blur();
            self.portal_tls.close();
            self.backup_form = None;
            if previous == View::Agents {
                self.agents_filter = None;
                self.expanded_agent = None;
            }
            if previous == View::Reports && view != View::Reports {
                // Drop an in-flight report answer and the field focus.
                self.reports.generation = self.reports.generation.wrapping_add(1);
                self.reports.focused = None;
                self.reports.schedules.leave();
            }
            self.zone.close();
            self.backup_schedule.leave();
            self.security.leave();
            if view == View::Settings {
                self.refresh_zone_options(cx);
            }
            if view != View::Settings {
                self.desktop_log.blur();
            }
            self.smtp.close();
            self.ldap.close();
            self.archive.blur();
            self.channels.close_form();
            self.channels.confirm_delete = None;
            if view != View::Alarms {
                self.maintenance.leave();
                self.maintenance_scroll = ScrollHandle::new();
            }
            self.channels.message = None;
            self.noise.reset_transient();
            if previous == View::Databases || view == View::Databases {
                self.tables.reset_view();
            }
            if view == View::Dashboard {
                self.refresh_dashboard(cx);
            }
            if view == View::Alarms {
                self.refresh_alarm_incidents(cx);
                self.refresh_templates(cx);
                self.refresh_maintenance(cx);
            }
            if view == View::Noise {
                self.refresh_noise(cx);
            }
            if view == View::Settings {
                self.refresh_storage(cx);
                self.refresh_smtp(cx);
                self.refresh_archive(cx);
                self.refresh_ldap(cx);
                self.refresh_notifications(cx);
                self.refresh_backup_settings(cx);
                self.refresh_security(cx);
                self.refresh_portal_tls(cx);
                if self.desktop_log_visible() {
                    self.refresh_desktop_log(false, cx);
                }
            }
            if view == View::Agents {
                self.probe_remote(cx);
            }
            if view == View::Databases {
                self.refresh_databases_view(cx);
            }
            if view == View::Logs {
                self.open_logs(cx);
            } else if previous == View::Logs {
                self.logs.search_focused = false;
                self.cancel_logs_auto_refresh();
            }
            if view == View::Reports {
                self.refresh_reports(cx);
                self.refresh_report_schedules(cx);
                self.refresh_report_schedule_channels(cx);
            }
            if view == View::Integridad {
                self.refresh_integrity(cx);
            }
            if view == View::Timeline && self.timeline.has_scope() {
                self.refresh_timeline(cx);
            }
            if view != View::Settings {
                self.settings_nav.close_shortcuts();
                self.settings_nav.blur_rail();
            }
            cx.notify();
        }
    }

    fn set_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        if self.filters.category == category {
            return;
        }
        self.filters.category = category;
        self.dropdown.close();
        self.filters_changed(cx);
    }

    fn filters_changed(&mut self, cx: &mut Context<Self>) {
        reset_audit_for_filter_change(
            &mut self.event_offset,
            &mut self.selected[View::Audit.index()],
            &mut self.expanded_event,
            &mut self.expanded_groups,
            &self.detail_scroll,
            &self.scroll[View::Audit.index()],
        );
        self.refresh(cx);
    }

    fn picker_options(&self, picker: Picker) -> Vec<PickerOption> {
        match picker {
            Picker::Window => range_picker_options(),
            Picker::Instance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(
                    self.filters.instance.as_ref(),
                    instances,
                    PickerValue::Instance,
                )
            }
            Picker::DashInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(
                    self.dashboard_instance.as_ref(),
                    instances,
                    PickerValue::DashInstance,
                )
            }
            Picker::NoiseInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(self.noise.scope(), instances, PickerValue::NoiseInstance)
            }
            Picker::Database => {
                let names = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| {
                        api::database_names_for(
                            &snapshot.databases,
                            self.filters.instance.as_deref(),
                        )
                    })
                    .unwrap_or_default();
                database_picker_options(self.filters.database.as_ref(), &names)
            }
            Picker::Outcome => outcome_picker_options(),
            Picker::IncidentRule => {
                let rules = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.alarms.rules.as_slice())
                    .unwrap_or(&[]);
                incident_rule_picker_options(self.incident_rule_filter.as_ref(), rules)
            }
            Picker::IncidentStatus => incident_status_picker_options(),
            Picker::FormChoice(index) => self.form_choice_options(index),
            Picker::NoiseFormChoice(index) => self.noise_form_choice_options(index),
            Picker::ScriptFormChoice(index) => self.script_form_choice_options(index),
            Picker::SmtpTls => smtp_view::tls_picker_options(),
            Picker::LogInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(
                    self.logs.filter.instance.as_ref(),
                    instances,
                    PickerValue::LogInstance,
                )
            }
            Picker::LogLevel => logs_view::level_picker_options(),
            Picker::LogLimit => logs_view::limit_picker_options(),
            Picker::ReportInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(
                    self.reports.instance.as_ref(),
                    instances,
                    PickerValue::ReportInstance,
                )
            }
            Picker::TimelineInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                instance_picker_options(
                    self.timeline.instance.as_ref(),
                    instances,
                    PickerValue::TimelineInstance,
                )
            }
            Picker::IntegrityInstance => integrity_view::integrity_instance_options(
                self.integrity.instance.as_ref(),
                self.snapshot.as_ref(),
            ),
            Picker::MaintenanceInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                let current = self
                    .maintenance
                    .form
                    .as_ref()
                    .and_then(|form| form.instance_id.clone());
                maintenance_model::instance_choices(current.as_deref(), instances)
                    .into_iter()
                    .map(|(value, label)| PickerOption {
                        value: PickerValue::MaintenanceInstance(value),
                        label,
                    })
                    .collect()
            }
            Picker::ReportScheduleKind => report_schedules_model::KINDS
                .iter()
                .map(|kind| PickerOption {
                    value: PickerValue::ReportScheduleKind((*kind).to_string()),
                    label: report_schedules_model::kind_label(kind),
                })
                .collect(),
            Picker::ReportScheduleInstance => {
                let instances = self
                    .snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.instances.as_slice())
                    .unwrap_or(&[]);
                let current = self
                    .reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.instance_id.as_str())
                    .unwrap_or("");
                report_schedules_model::instance_choices(current, instances)
                    .into_iter()
                    .map(|(value, label)| PickerOption {
                        value: PickerValue::ReportScheduleInstance(value),
                        label,
                    })
                    .collect()
            }
            Picker::ReportSchedulePreset => {
                let current = self
                    .reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.preset.clone())
                    .unwrap_or_default();
                let mut options = vec![PickerOption {
                    value: PickerValue::ReportSchedulePreset(String::new()),
                    label: i18n::t("report_schedules.fPresetDefault").to_string(),
                }];
                for preset in report_schedules_model::PRESETS {
                    options.push(PickerOption {
                        value: PickerValue::ReportSchedulePreset(preset.key().to_string()),
                        label: preset.label().to_string(),
                    });
                }
                if !current.trim().is_empty()
                    && !report_schedules_model::PRESETS
                        .iter()
                        .any(|preset| preset.key() == current.trim())
                {
                    options.push(PickerOption {
                        value: PickerValue::ReportSchedulePreset(current.clone()),
                        label: current,
                    });
                }
                options
            }
            Picker::ReportScheduleRange => report_schedules_model::RANGES
                .iter()
                .map(|range| PickerOption {
                    value: PickerValue::ReportScheduleRange((*range).to_string()),
                    label: report_schedules_model::range_label(range),
                })
                .collect(),
            Picker::ReportScheduleCadence => report_schedules_model::CADENCES
                .iter()
                .map(|cadence| PickerOption {
                    value: PickerValue::ReportScheduleCadence((*cadence).to_string()),
                    label: report_schedules_model::cadence_label(cadence),
                })
                .collect(),
            Picker::ReportScheduleWeekday => report_schedules_model::WEEKDAYS
                .iter()
                .map(|day| PickerOption {
                    value: PickerValue::ReportScheduleWeekday(day.to_string()),
                    label: report_schedules_model::weekday_label(*day),
                })
                .collect(),
            Picker::ReportScheduleFormat => report_schedules_model::FORMATS
                .iter()
                .map(|format| PickerOption {
                    value: PickerValue::ReportScheduleFormat((*format).to_string()),
                    label: report_schedules_model::format_label(format),
                })
                .collect(),
        }
    }

    fn form_choice_options(&self, index: usize) -> Vec<PickerOption> {
        let Some(field) = self.form.as_ref().and_then(|form| form.fields.get(index)) else {
            return Vec::new();
        };
        match &field.kind {
            FieldKind::Choice { options } => options
                .iter()
                .map(|option| PickerOption {
                    value: PickerValue::FormChoice(option.clone()),
                    label: option.clone(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn noise_form_choice_options(&self, index: usize) -> Vec<PickerOption> {
        let Some(field) = self
            .noise
            .form
            .as_ref()
            .and_then(|form| form.draft.form.fields.get(index))
        else {
            return Vec::new();
        };
        if !field.is_choice() {
            return Vec::new();
        }
        field
            .choices
            .iter()
            .map(|choice| PickerOption {
                value: PickerValue::NoiseFormChoice(choice.clone()),
                label: choice.clone(),
            })
            .collect()
    }

    fn script_form_choice_options(&self, index: usize) -> Vec<PickerOption> {
        let Some(field) = self
            .scripts
            .as_ref()
            .and_then(|state| state.form.fields.get(index))
        else {
            return Vec::new();
        };
        if !field.is_choice() {
            return Vec::new();
        }
        field
            .choices
            .iter()
            .map(|choice| PickerOption {
                value: PickerValue::ScriptFormChoice(choice.clone()),
                label: choice.clone(),
            })
            .collect()
    }

    fn picker_current_value(&self, picker: Picker) -> PickerValue {
        match picker {
            Picker::Window => PickerValue::Window(self.filters.range),
            Picker::Instance => PickerValue::Instance(self.filters.instance.clone()),
            Picker::DashInstance => PickerValue::DashInstance(self.dashboard_instance.clone()),
            Picker::NoiseInstance => PickerValue::NoiseInstance(self.noise.scope().cloned()),
            Picker::Database => PickerValue::Database(self.filters.database.clone()),
            Picker::Outcome => PickerValue::Outcome(self.filters.success),
            Picker::IncidentRule => PickerValue::IncidentRule(
                self.incident_rule_filter.as_ref().map(|(id, _)| id.clone()),
            ),
            Picker::IncidentStatus => PickerValue::IncidentStatus(self.incident_status),
            Picker::FormChoice(index) => PickerValue::FormChoice(
                self.form
                    .as_ref()
                    .and_then(|form| form.fields.get(index))
                    .map(|field| field.value.clone())
                    .unwrap_or_default(),
            ),
            Picker::NoiseFormChoice(index) => PickerValue::NoiseFormChoice(
                self.noise
                    .form
                    .as_ref()
                    .and_then(|form| form.draft.form.fields.get(index))
                    .map(|field| field.value.clone())
                    .unwrap_or_default(),
            ),
            Picker::ScriptFormChoice(index) => PickerValue::ScriptFormChoice(
                self.scripts
                    .as_ref()
                    .and_then(|state| state.form.fields.get(index))
                    .map(|field| field.value.clone())
                    .unwrap_or_default(),
            ),
            Picker::SmtpTls => PickerValue::SmtpTls(self.smtp.tls().to_string()),
            Picker::LogInstance => PickerValue::LogInstance(self.logs.filter.instance.clone()),
            Picker::LogLevel => PickerValue::LogLevel(self.logs.filter.level),
            Picker::LogLimit => PickerValue::LogLimit(self.logs.filter.limit),
            Picker::ReportInstance => PickerValue::ReportInstance(self.reports.instance.clone()),
            Picker::TimelineInstance => {
                PickerValue::TimelineInstance(self.timeline.instance.clone())
            }
            Picker::IntegrityInstance => {
                PickerValue::IntegrityInstance(self.integrity.instance.clone())
            }
            Picker::MaintenanceInstance => PickerValue::MaintenanceInstance(
                self.maintenance
                    .form
                    .as_ref()
                    .and_then(|form| form.instance_id.clone()),
            ),
            Picker::ReportScheduleKind => PickerValue::ReportScheduleKind(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.kind.clone())
                    .unwrap_or_default(),
            ),
            Picker::ReportScheduleInstance => PickerValue::ReportScheduleInstance(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.instance_id.trim())
                    .filter(|id| !id.is_empty())
                    .map(str::to_string),
            ),
            Picker::ReportSchedulePreset => PickerValue::ReportSchedulePreset(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.preset.clone())
                    .unwrap_or_default(),
            ),
            Picker::ReportScheduleRange => PickerValue::ReportScheduleRange(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.range.clone())
                    .unwrap_or_default(),
            ),
            Picker::ReportScheduleCadence => PickerValue::ReportScheduleCadence(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.cadence.clone())
                    .unwrap_or_default(),
            ),
            Picker::ReportScheduleWeekday => PickerValue::ReportScheduleWeekday(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.weekday.clone())
                    .unwrap_or_default(),
            ),
            Picker::ReportScheduleFormat => PickerValue::ReportScheduleFormat(
                self.reports
                    .schedules
                    .form
                    .as_ref()
                    .map(|form| form.format.clone())
                    .unwrap_or_default(),
            ),
        }
    }

    fn toggle_picker(&mut self, picker: Picker, cx: &mut Context<Self>) {
        if picker == Picker::MaintenanceInstance {
            let Some(form) = self
                .maintenance
                .form
                .as_mut()
                .filter(|form| !form.saving)
            else {
                return;
            };
            form.active = maintenance_model::FormField::Instance;
            self.maintenance.focused = true;
        }
        if matches!(
            picker,
            Picker::ReportScheduleKind
                | Picker::ReportScheduleInstance
                | Picker::ReportSchedulePreset
                | Picker::ReportScheduleRange
                | Picker::ReportScheduleCadence
                | Picker::ReportScheduleWeekday
                | Picker::ReportScheduleFormat
        ) {
            self.reports.schedules.set_focused_field(None);
        }
        let options = self.picker_options(picker);
        let current = self.picker_current_value(picker);
        let values: Vec<PickerValue> = options.iter().map(|option| option.value.clone()).collect();
        let current = dropdown::current_index(&values, &current);
        self.dropdown.toggle(picker, current);
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        cx.notify();
    }

    fn apply_picker_value(&mut self, picker: Picker, value: PickerValue, cx: &mut Context<Self>) {
        self.dropdown.close();
        match (picker, value) {
            (Picker::Window, PickerValue::Window(range)) => {
                if self.filters.range == range && self.filters.window.is_none() {
                    cx.notify();
                    return;
                }
                self.filters.range = range;
                self.filters.window = None;
            }
            (Picker::DashInstance, PickerValue::DashInstance(instance)) => {
                if self.dashboard_instance != instance {
                    self.dashboard_instance = instance;
                    self.refresh_dashboard(cx);
                }
                cx.notify();
                return;
            }
            (Picker::NoiseInstance, PickerValue::NoiseInstance(instance)) => {
                self.set_noise_scope(instance, cx);
                return;
            }
            (Picker::Instance, PickerValue::Instance(instance)) => {
                if self.filters.instance == instance {
                    cx.notify();
                    return;
                }
                self.filters.instance = instance;
                self.filters.database = None;
            }
            (Picker::Database, PickerValue::Database(database)) => {
                if self.filters.database == database {
                    cx.notify();
                    return;
                }
                self.filters.database = database;
            }
            (Picker::Outcome, PickerValue::Outcome(success)) => {
                if self.filters.success == success {
                    cx.notify();
                    return;
                }
                self.filters.success = success;
            }
            (Picker::IncidentRule, PickerValue::IncidentRule(rule_id)) => {
                let next = rule_id.map(|id| {
                    let name = self
                        .snapshot
                        .as_ref()
                        .and_then(|snapshot| {
                            snapshot
                                .alarms
                                .rules
                                .iter()
                                .find(|rule| rule.id == id)
                                .map(|rule| rule.name.clone())
                        })
                        .or_else(|| {
                            self.incident_rule_filter
                                .as_ref()
                                .filter(|(current, _)| current == &id)
                                .map(|(_, name)| name.clone())
                        })
                        .unwrap_or_else(|| id.clone());
                    (id, name)
                });
                if self.incident_rule_filter == next {
                    cx.notify();
                    return;
                }
                self.set_incident_rule_filter(next, cx);
                return;
            }
            (Picker::IncidentStatus, PickerValue::IncidentStatus(status)) => {
                self.set_incident_status(status, cx);
                return;
            }
            (Picker::FormChoice(index), PickerValue::FormChoice(value)) => {
                let updated = (|| {
                    let form = self.form.as_mut().filter(|form| !form.submitting)?;
                    let field = form.fields.get_mut(index)?;
                    match &field.kind {
                        FieldKind::Choice { options }
                            if options.iter().any(|option| option == &value) => {}
                        _ => return None,
                    }
                    field.value = value;
                    form.error = None;
                    Some(())
                })()
                .is_some();
                if updated {
                    self.schedule_rule_form_preview(cx);
                }
                cx.notify();
                return;
            }
            (Picker::NoiseFormChoice(index), PickerValue::NoiseFormChoice(value)) => {
                let updated = self
                    .noise
                    .form
                    .as_mut()
                    .filter(|form| !form.submitting)
                    .is_some_and(|rule_form| {
                        let Some(field) = rule_form.draft.form.fields.get_mut(index) else {
                            return false;
                        };
                        if !field.is_choice()
                            || !field.choices.iter().any(|choice| choice == &value)
                        {
                            return false;
                        }
                        field.value = value;
                        rule_form.error = None;
                        true
                    });
                if updated {
                    self.after_noise_form_input(crate::inputs::KeyOutcome::Edited, cx);
                } else {
                    cx.notify();
                }
                return;
            }
            (Picker::SmtpTls, PickerValue::SmtpTls(value)) => {
                self.smtp_choose_tls(&value, cx);
                return;
            }
            (Picker::ScriptFormChoice(index), PickerValue::ScriptFormChoice(value)) => {
                let _updated = self.scripts.as_mut().is_some_and(|state| {
                    let valid = state.form.fields.get(index).is_some_and(|field| {
                        field.is_choice() && field.choices.iter().any(|choice| choice == &value)
                    });
                    if !valid {
                        return false;
                    }
                    state.form.fields[index].value = value;
                    state.output = None;
                    state.in_options = true;
                    true
                });
                cx.notify();
                return;
            }
            (Picker::LogInstance, PickerValue::LogInstance(instance)) => {
                if self.logs.filter.instance == instance {
                    cx.notify();
                    return;
                }
                self.logs.filter.instance = instance;
                self.logs_filter_changed(cx);
                return;
            }
            (Picker::LogLevel, PickerValue::LogLevel(level)) => {
                if self.logs.filter.level == level {
                    cx.notify();
                    return;
                }
                self.logs.filter.level = level;
                self.logs_filter_changed(cx);
                return;
            }
            (Picker::LogLimit, PickerValue::LogLimit(limit)) => {
                if self.logs.filter.limit == limit || !logs_view::LIMIT_OPTIONS.contains(&limit) {
                    cx.notify();
                    return;
                }
                self.logs.filter.limit = limit;
                self.logs_filter_changed(cx);
                return;
            }
            (Picker::ReportInstance, PickerValue::ReportInstance(instance)) => {
                self.set_report_instance(instance, cx);
                return;
            }
            (Picker::TimelineInstance, PickerValue::TimelineInstance(instance)) => {
                self.set_timeline_instance(instance, cx);
                return;
            }
            (Picker::IntegrityInstance, PickerValue::IntegrityInstance(instance)) => {
                self.set_integrity_instance(instance, cx);
                return;
            }
            (Picker::MaintenanceInstance, PickerValue::MaintenanceInstance(instance)) => {
                self.set_maintenance_instance(instance, cx);
                return;
            }
            (Picker::ReportScheduleKind, PickerValue::ReportScheduleKind(value)) => {
                self.edit_report_schedule_form(|form| form.kind = value, cx);
                return;
            }
            (Picker::ReportScheduleInstance, PickerValue::ReportScheduleInstance(value)) => {
                self.edit_report_schedule_form(
                    |form| form.instance_id = value.unwrap_or_default(),
                    cx,
                );
                return;
            }
            (Picker::ReportSchedulePreset, PickerValue::ReportSchedulePreset(value)) => {
                self.edit_report_schedule_form(|form| form.preset = value, cx);
                return;
            }
            (Picker::ReportScheduleRange, PickerValue::ReportScheduleRange(value)) => {
                self.edit_report_schedule_form(|form| form.range = value, cx);
                return;
            }
            (Picker::ReportScheduleCadence, PickerValue::ReportScheduleCadence(value)) => {
                self.edit_report_schedule_form(
                    |form| {
                        form.cadence = value;
                        if form.cadence == "weekly"
                            && report_schedules_model::parse_weekday(&form.weekday).is_none()
                        {
                            form.weekday = "0".to_string();
                        }
                    },
                    cx,
                );
                return;
            }
            (Picker::ReportScheduleWeekday, PickerValue::ReportScheduleWeekday(value)) => {
                self.edit_report_schedule_form(|form| form.weekday = value, cx);
                return;
            }
            (Picker::ReportScheduleFormat, PickerValue::ReportScheduleFormat(value)) => {
                self.edit_report_schedule_form(|form| form.format = value, cx);
                return;
            }
            _ => {
                cx.notify();
                return;
            }
        }
        self.filters_changed(cx);
    }

    fn on_dropdown_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pressed = event.keystroke.key.as_str();
        if event.is_held && !matches!(pressed, "up" | "down" | "j" | "k") {
            return;
        }
        let Some(picker) = self.dropdown.open_key() else {
            return;
        };
        let len = self.picker_options(picker).len();
        match self.dropdown.handle_key(pressed, len) {
            dropdown::KeyOutcome::Moved => cx.notify(),
            dropdown::KeyOutcome::Selected(picker, index) => {
                let value = self
                    .picker_options(picker)
                    .get(index)
                    .map(|option| option.value.clone());
                match value {
                    Some(value) => self.apply_picker_value(picker, value, cx),
                    None => cx.notify(),
                }
            }
            dropdown::KeyOutcome::Cancelled(_) => cx.notify(),
            dropdown::KeyOutcome::Ignored => {}
        }
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters = Filters::cleared();
        self.set_search_draft(String::new());
        self.set_statement_draft(String::new());
        self.set_label_draft(String::new());
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        self.dropdown.close();
        self.confirm_delete = None;
        self.filters_changed(cx);
    }

    fn focus_search(&mut self, cx: &mut Context<Self>) {
        self.retention_focused = false;
        if self.view != View::Audit {
            self.view = View::Audit;
            self.set_expanded_event(None);
            self.reset_detail_scroll();
            self.form = None;
            self.reset_form_preview();
            self.close_saved_preview_state();
            self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
            self.pending_prepare = None;
            self.confirm_delete = None;
            self.notice = None;
            self.scripts = None;
            self.noise.reset_transient();
        }
        self.search_focused = true;
        self.label_focused = false;
        self.statement_focused = false;
        self.dropdown.close();
        cx.notify();
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_draft.trim().to_string();
        if self.filters.q == q {
            cx.notify();
            return;
        }
        self.filters.q = q;
        self.filters_changed(cx);
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.search_focused = false;
                cx.notify();
            }
            "enter" if !event.is_held => self.submit_search(cx),
            _ => {}
        }
    }

    fn submit_label(&mut self, cx: &mut Context<Self>) {
        let label = label_filter_value(&self.label_draft);
        if self.filters.label == label {
            cx.notify();
            return;
        }
        self.filters.label = label;
        self.filters_changed(cx);
    }

    fn on_label_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let filled = !self.label_draft.trim().is_empty();
        match label_key_action(event.keystroke.key.as_str(), event.is_held, filled) {
            LabelKeyAction::Submit => self.submit_label(cx),
            LabelKeyAction::ClearAndReload => {
                self.set_label_draft(String::new());
                self.filters.label = None;
                self.filters_changed(cx);
            }
            LabelKeyAction::LeaveField => {
                self.label_focused = false;
                self.statement_focused = false;
                cx.notify();
            }
            LabelKeyAction::Ignored => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Keystroke { key, .. } = &event.keystroke;
        let (primary, alt) = key_modifiers(&event.keystroke);
        let pressed = key.as_str();
        if self.dropdown.is_open() {
            self.on_dropdown_key(event, cx);
            return;
        }
        if self.settings_nav.shortcuts_open() {
            if settings_nav::shortcuts_close_key(pressed) && !event.is_held {
                self.close_settings_shortcuts(cx);
            }
            return;
        }
        if pressed == "f2" && !event.is_held {
            if self.view == View::Settings {
                self.route_settings_shortcut("f2", cx);
            }
            self.toggle_theme(cx);
            return;
        }
        if primary && pressed.eq_ignore_ascii_case("q") {
            cx.quit();
            return;
        }
        // The notes panel takes every other key: nothing behind it reacts.
        if self.notes_panel.is_some() {
            self.notes_key(event, cx);
            return;
        }
        // The command palette takes every key while open; Ctrl/Cmd+K opens it
        // from the console (never from the login screen).
        if self.palette.is_open() {
            self.palette_key(event, cx);
            return;
        }
        if !self.needs_login()
            && self.startup_error.is_none()
            && palette_model::palette_shortcut(pressed, event.is_held, primary, alt)
        {
            self.open_palette(cx);
            return;
        }
        if sidebar::is_toggle_key(pressed, primary, alt) && !event.is_held {
            self.toggle_sidebar(cx);
            return;
        }
        self.blur_backup_if_other_focused();
        if self.text_field_key(event, cx) {
            return;
        }
        if self.desktop_log_key_event(event, cx) {
            return;
        }
        if self.needs_login() {
            self.login_key(event, cx);
            return;
        }
        if self.evidence.is_open() && self.evidence.focused {
            self.evidence_key(event, cx);
            return;
        }
        if self.view == View::Logs && self.logs_key(event, cx) {
            return;
        }
        if self.view == View::Reports && self.reports_key(event, cx) {
            return;
        }
        if self.view == View::Integridad && self.integrity_key(event, cx) {
            return;
        }
        if self.view == View::Timeline {
            self.timeline_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.backup_form.is_some() {
            self.backup_key(event, cx);
            return;
        }
        if self.revoke_form.is_some() {
            self.revoke_key(event, cx);
            return;
        }
        if self.certificate_panel.is_some() {
            self.certificates_key(event, cx);
            return;
        }
        if self.remote_open() {
            self.remote_key(event, cx);
            return;
        }
        if self.form.is_some() {
            self.on_form_key(event, cx);
            return;
        }
        if self.activation_panel().is_some() {
            self.activation_key(event, cx);
            return;
        }
        if self.view == View::Databases {
            if self.tables.follow_form.is_some() {
                self.follow_form_key(event, cx);
                return;
            }
            if self.tables.procedure_form_focused() {
                self.procedure_form_key(event, cx);
                return;
            }
            if self.tables.search_is_focused() {
                self.tables_search_key(event, cx);
                return;
            }
        }
        if self.statement_focused {
            self.on_statement_key(event, cx);
            return;
        }
        if self.label_focused {
            self.on_label_key(event, cx);
            return;
        }
        if self.search_focused {
            self.on_search_key(event, cx);
            return;
        }
        if self.view == View::Alarms
            && self
                .incident_panel
                .as_ref()
                .is_some_and(|panel| panel.note_focused)
        {
            self.incident_note_key(event, cx);
            return;
        }
        if self.view == View::Alarms
            && self.alarm_pane == AlarmPane::Maintenance
            && self.maintenance.focused
            && self.maintenance.form.is_some()
        {
            self.maintenance_key(event, cx);
            return;
        }
        if self.view == View::Noise && self.noise.form.is_some() {
            self.noise_form_key(event, cx);
            return;
        }
        if self.view == View::Instances && self.scripts_open() {
            self.scripts_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.channels.focused && !self.unauthorized {
            self.channel_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.smtp.focused && !self.unauthorized {
            self.smtp_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.ldap.focused && !self.unauthorized {
            self.ldap_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.archive.focused && !self.unauthorized {
            self.archive_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.zone.focused {
            self.zone_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.retention_focused {
            self.on_retention_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.server.focused.is_some() {
            self.server_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.portal_tls.focused.is_some() {
            self.portal_tls_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.backup_schedule_focused() {
            self.backup_schedule_key(event, cx);
            return;
        }
        if self.view == View::Settings && self.security_focused() {
            self.security_key(event, cx);
            return;
        }
        if self.view == View::Settings
            && !primary
            && !alt
            && self.settings_nav_key(event, cx)
        {
            return;
        }
        if primary || alt {
            return;
        }
        if event.is_held && !matches!(pressed, "j" | "k" | "up" | "down") {
            return;
        }
        if let Some(pending) = self.pending_prepare.take() {
            match prepare_prompt_key(pending.kind, pressed) {
                PreparePromptKey::Windows => {
                    return self.prepare_agent(pending.instance_id, "windows", pending.kind, cx)
                }
                PreparePromptKey::Linux => {
                    return self.prepare_agent(pending.instance_id, "linux", pending.kind, cx)
                }
                PreparePromptKey::Bundle => {
                    return self.ask_prepare_bundle_for(pending.instance_id, cx)
                }
                PreparePromptKey::Cancel => {
                    self.notice = None;
                    cx.notify();
                    return;
                }
                PreparePromptKey::Ignore => {
                    self.notice = None;
                    cx.notify();
                }
            }
        }
        if self.confirm_delete.is_some() {
            if pressed == "enter" && !event.is_held {
                self.delete_rule(cx);
                return;
            }
            if pressed != "d" {
                self.confirm_delete = None;
                self.notice = None;
                cx.notify();
            }
        }
        let action_view = match self.view {
            View::Instances => certificates::ActionView::Instances,
            View::Agents => certificates::ActionView::Agents,
            _ => certificates::ActionView::Other,
        };
        if let Some(action) = certificates::row_action_key(
            action_view,
            pressed,
            event.keystroke.modifiers.shift,
            primary,
            alt,
        ) {
            match action {
                certificates::RowAction::Certificates => self.open_certificates(cx),
                certificates::RowAction::Revoke => self.open_revoke_form(cx),
            }
            return;
        }
        if self.view == View::Noise && self.noise_key(event, cx) {
            return;
        }
        if self.view == View::Databases && self.tables_key(pressed, cx) {
            return;
        }
        if self.view == View::Audit {
            let key_char = event.keystroke.key_char.as_deref();
            if matches!(pressed, "right" | "space") {
                self.toggle_selected_group_expanded(cx);
                return;
            }
            if pressed == "left" {
                self.collapse_selected_group_expanded(cx);
                return;
            }
            if matches!(pressed, "pageup" | "page_up" | "<") || key_char == Some("<") {
                self.navigate_event_page(-1, cx);
                return;
            }
            if matches!(pressed, "pagedown" | "page_down" | ">") || key_char == Some(">") {
                self.navigate_event_page(1, cx);
                return;
            }
        }
        if self.view == View::Dashboard {
            if let Some(action) = dashboard_key_action(pressed) {
                self.dashboard_key(action, cx);
                return;
            }
        }
        let in_alarms = self.view == View::Alarms;
        let alarms = in_alarms && self.alarm_pane != AlarmPane::Maintenance;
        if in_alarms
            && self.alarm_pane == AlarmPane::Recommended
            && self.recommended_list_key(pressed, cx)
        {
            return;
        }
        match pressed {
            "/" => self.focus_search(cx),
            "tab" if in_alarms => {
                let next = match self.alarm_pane {
                    AlarmPane::Incidents => AlarmPane::Rules,
                    AlarmPane::Rules if !self.recommended.unsupported => AlarmPane::Recommended,
                    AlarmPane::Rules | AlarmPane::Recommended => AlarmPane::Maintenance,
                    AlarmPane::Maintenance => AlarmPane::Incidents,
                };
                self.select_alarm_pane(next, cx);
            }
            "a" if alarms => self.incident_action("ack", cx),
            "x" if alarms => self.incident_action("resolve", cx),
            "e" if alarms => self.toggle_rule(cx),
            "m" if alarms && self.incident_panel_open() => self.edit_incident_rule(cx),
            "o" if alarms && self.incident_panel_open() => self.open_incident_in_audit(cx),
            "c" if alarms && self.incident_panel_open() => self.export_incident_events(cx),
            "m" if alarms && self.alarm_pane == AlarmPane::Rules => self.edit_rule(cx),
            "d" if alarms => self.delete_rule(cx),
            "n" if alarms => self.open_rule_form(cx),
            "t" if alarms => self.create_template_rule(cx),
            "v" if alarms && self.alarm_pane == AlarmPane::Rules => self.open_rule_events(cx),
            "i" if alarms && self.alarm_pane == AlarmPane::Rules => self.open_rule_incidents(cx),
            "p" if alarms && self.alarm_pane == AlarmPane::Rules => self.toggle_rule_preview(cx),
            "s" if alarms => self.cycle_incident_status(cx),
            "c" if self.view == View::Audit => self.copy_expanded_json(cx),
            "x" if self.view == View::Audit => self.exclude_expanded_event(cx),
            "t" if self.view == View::Dashboard => {
                self.dashboard_range = self.dashboard_range.next();
                self.refresh_dashboard(cx);
            }
            "n" if self.view == View::Instances => self.open_add_server_form(cx),
            "e" if self.view == View::Instances => self.edit_selected_instance(cx),
            "p" if self.view == View::Instances => self.ask_prepare_os(cx),
            "s" if self.view == View::Instances => self.open_scripts(cx),
            "e" if self.view == View::Settings => {
                self.route_settings_shortcut("e", cx);
                if !self.deny_viewer(cx) {
                    self.retention_focused = true;
                    self.archive.blur();
                    cx.notify();
                }
            }
            "c" if self.view == View::Settings => {
                self.route_settings_shortcut("c", cx);
                self.focus_smtp(cx);
            }
            "l" if self.view == View::Settings => {
                self.route_settings_shortcut("l", cx);
                self.focus_ldap(cx);
            }
            "z" if self.view == View::Settings => {
                self.route_settings_shortcut("z", cx);
                self.focus_zone(cx);
            }
            "s" if self.view == View::Settings => {
                self.route_settings_shortcut("s", cx);
                self.submit_retention(cx);
            }
            "b" if self.view == View::Settings => {
                self.route_settings_shortcut("b", cx);
                self.open_backup_form(cx);
            }
            "g" if self.view == View::Settings => {
                self.route_settings_shortcut("g", cx);
                self.open_desktop_logs(logging::LogAction::OpenFolder, cx)
            }
            "o" if self.view == View::Settings => {
                self.route_settings_shortcut("o", cx);
                self.open_desktop_logs(logging::LogAction::OpenFile, cx)
            }
            "u" if self.view == View::Agents => self.update_selected_agent(cx),
            "a" if self.view == View::Agents => self.open_remote_selected(None, cx),
            "i" if self.view == View::Agents => {
                self.open_remote_selected(Some(remote_view::RemoteAction::Restart), cx)
            }
            "l" if self.view == View::Agents => {
                self.open_remote_selected(Some(remote_view::RemoteAction::ReadInventory), cx)
            }
            "l" if self.view == View::Audit => self.open_timeline(cx),
            "v" if self.view == View::Audit => self.open_evidence(cx),
            "j" | "down" => self.move_selection(1, cx),
            "k" | "up" => self.move_selection(-1, cx),
            "enter" => self.activate_selection(cx),
            "escape" => self.escape(cx),
            "r" => self.refresh(cx),
            "q" => cx.quit(),
            other => {
                if let Some(view) = View::from_shortcut(other) {
                    self.set_view(view, cx);
                }
            }
        }
    }

    fn open_add_server_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.form = Some(TextForm::add_server());
        self.form_scroll = ScrollHandle::new();
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if let Some(path) = sidebar::collapsed_path() {
            let _ = sidebar::save_collapsed(&path, self.sidebar_collapsed);
        }
        cx.notify();
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        theme::toggle();
        cx.notify();
    }

    fn set_language(&mut self, lang: i18n::Lang, cx: &mut Context<Self>) {
        i18n::set(lang);
        cx.notify();
    }

    fn set_notice(&mut self, text: impl Into<String>, color: u32, cx: &mut Context<Self>) {
        self.notice_generation = self.notice_generation.wrapping_add(1);
        self.notice = Some(Notice {
            text: text.into(),
            color,
        });
        cx.notify();
    }

    /// A notice that clears itself unless something replaced it meanwhile.
    fn transient_notice(&mut self, text: impl Into<String>, color: u32, cx: &mut Context<Self>) {
        self.set_notice(text, color, cx);
        let generation = self.notice_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(NOTICE_SECONDS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.notice_generation == generation {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Runs a mutating API job off the UI thread, reports its outcome in the
    /// notice line and refreshes the snapshot afterwards.
    fn run_action(
        &mut self,
        pending: String,
        job: impl FnOnce(&str, &str, &api::TlsConfig) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        self.set_notice(pending, theme().accent, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { job(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(message) => this.set_notice(message, theme().success, cx),
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => this.set_notice(message, theme().danger, cx),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn incident_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Incidents {
            return;
        }
        let Some(id) = self.selected_incident().map(|incident| incident.id.clone()) else {
            return;
        };
        let done = if action == "ack" {
            i18n::t("app.incident.acked")
        } else {
            i18n::t("app.incident.resolved")
        };
        self.run_action(
            i18n::t_fmt("app.incident.updating", &[("id", &id)]),
            move |base, token, tls| {
                api::incident_action(base, token, tls, &id, action).map(|_| done.to_string())
            },
            cx,
        );
    }

    fn toggle_rule(&mut self, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Rules {
            return;
        }
        let Some((id, name, enabled)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone(), !rule.enabled))
        else {
            return;
        };
        let state = if enabled {
            i18n::t("app.rule.state_enabled")
        } else {
            i18n::t("app.rule.state_disabled")
        };
        self.run_action(
            i18n::t_fmt("app.rule.updating", &[("name", &name)]),
            move |base, token, tls| {
                api::set_rule_enabled(base, token, tls, &id, enabled).map(|_| {
                    i18n::t_fmt(
                        "app.rule.state_changed",
                        &[("name", &name), ("state", state)],
                    )
                })
            },
            cx,
        );
    }

    fn delete_rule(&mut self, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Rules || self.deny_viewer(cx) {
            return;
        }
        let Some((id, name)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone()))
        else {
            return;
        };
        if self.confirm_delete.as_deref() != Some(id.as_str()) {
            self.confirm_delete = Some(id);
            self.set_notice(
                i18n::t_fmt("app.rule.delete_confirm", &[("name", &name)]),
                theme().warn,
                cx,
            );
            return;
        }
        self.confirm_delete = None;
        if self
            .incident_rule_filter
            .as_ref()
            .is_some_and(|(rule_id, _)| rule_id == &id)
        {
            self.incident_rule_filter = None;
            self.alarm_incidents = None;
            self.alarm_incidents_error = None;
        }
        if self
            .saved_preview
            .as_ref()
            .is_some_and(|saved| saved.rule_id == id)
        {
            self.close_saved_preview_state();
        }
        self.run_action(
            i18n::t_fmt("app.rule.deleting", &[("name", &name)]),
            move |base, token, tls| {
                api::delete_rule(base, token, tls, &id)
                    .map(|_| i18n::t_fmt("app.rule.deleted", &[("name", &name)]))
            },
            cx,
        );
    }

    fn create_template_rule(&mut self, cx: &mut Context<Self>) {
        self.run_action(
            i18n::t("app.rule.template_creating").to_string(),
            |base, token, tls| {
                api::create_rule(base, token, tls, &api::template_rule_body())
                    .map(|_| i18n::t("app.rule.template_created").to_string())
            },
            cx,
        );
    }

    fn reset_form_preview(&mut self) {
        let generation = self.form_preview.generation.wrapping_add(1);
        self.form_preview = PreviewState {
            generation,
            ..PreviewState::default()
        };
    }

    /// Keeps the active form field inside the scrollable rows.
    fn scroll_form_to_active(&mut self) {
        if let Some(form) = &self.form {
            let position = form.visible_position(form.active);
            self.form_scroll.scroll_to_item(position);
        }
    }

    fn form_preview_definition(&self) -> Option<Value> {
        let form = self
            .form
            .as_ref()
            .filter(|form| form.mode == FormMode::NewRule)?;
        form.preview_body(self.form_preview.range).ok()
    }

    fn schedule_rule_form_preview(&mut self, cx: &mut Context<Self>) {
        let body = self.form_preview_definition();
        if self.form_preview.body == body {
            return;
        }
        self.form_preview.body = body.clone();
        self.form_preview.error = None;
        let Some(body) = body else {
            self.form_preview.generation = self.form_preview.generation.wrapping_add(1);
            self.form_preview.preview = None;
            self.form_preview.loading = false;
            cx.notify();
            return;
        };
        self.start_form_preview(body, Some(Duration::from_millis(400)), cx);
    }

    fn start_form_preview(&mut self, body: Value, delay: Option<Duration>, cx: &mut Context<Self>) {
        self.form_preview.generation = self.form_preview.generation.wrapping_add(1);
        let generation = self.form_preview.generation;
        self.form_preview.loading = true;
        self.form_preview.error = None;
        let Some(token) = self.token.clone() else {
            self.form_preview.loading = false;
            self.form_preview.preview = None;
            self.form_preview.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Some(delay) = delay {
                cx.background_executor().timer(delay).await;
            }
            let still_current = this.update(cx, |this, _| {
                this.form_preview.generation == generation && this.form_preview.loading
            });
            if !matches!(still_current, Ok(true)) {
                return;
            }
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_rule_preview(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.form_preview.generation != generation {
                    return;
                }
                this.form_preview.loading = false;
                match result {
                    Ok(preview) => {
                        this.form_preview.preview = Some(preview);
                        this.form_preview.error = None;
                    }
                    Err(message) => {
                        this.form_preview.preview = None;
                        this.form_preview.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_form_preview(&mut self, cx: &mut Context<Self>) {
        let Some(body) = self.form_preview_definition() else {
            return;
        };
        self.form_preview.body = Some(body.clone());
        self.start_form_preview(body, None, cx);
    }

    fn set_form_preview_range(&mut self, range: PreviewRange, cx: &mut Context<Self>) {
        if self.form_preview.range == range {
            return;
        }
        self.form_preview.range = range;
        self.form_preview.preview = None;
        self.form_preview.error = None;
        let body = self.form_preview_definition();
        if self.form_preview.body == body {
            cx.notify();
        } else {
            self.schedule_rule_form_preview(cx);
        }
    }

    fn cycle_form_preview_range(&mut self, cx: &mut Context<Self>) {
        let next = self.form_preview.range.next();
        self.set_form_preview_range(next, cx);
    }

    fn close_saved_preview_state(&mut self) {
        self.saved_preview = None;
        self.saved_preview_serial = self.saved_preview_serial.wrapping_add(1);
    }

    fn close_saved_preview(&mut self, cx: &mut Context<Self>) {
        self.close_saved_preview_state();
        cx.notify();
    }

    fn open_saved_preview_for(
        &mut self,
        rule_id: String,
        rule_name: String,
        cx: &mut Context<Self>,
    ) {
        if self
            .saved_preview
            .as_ref()
            .is_some_and(|saved| saved.rule_id == rule_id)
        {
            self.close_saved_preview(cx);
            return;
        }
        self.saved_preview_serial = self.saved_preview_serial.wrapping_add(1);
        let generation = self.saved_preview_serial;
        self.saved_preview = Some(SavedPreviewState {
            rule_id,
            rule_name,
            state: PreviewState {
                generation,
                ..PreviewState::default()
            },
        });
        self.load_saved_preview(cx);
    }

    fn toggle_rule_preview(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone()))
        else {
            return;
        };
        self.alarm_pane = AlarmPane::Rules;
        self.open_saved_preview_for(id, name, cx);
    }

    fn load_saved_preview(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = self.saved_preview.as_ref() else {
            return;
        };
        let rule_id = saved.rule_id.clone();
        let range = saved.state.range;
        self.saved_preview_serial = self.saved_preview_serial.wrapping_add(1);
        let generation = self.saved_preview_serial;
        if let Some(saved) = self.saved_preview.as_mut() {
            saved.state.generation = generation;
            saved.state.loading = true;
            saved.state.error = None;
        }
        let Some(token) = self.token.clone() else {
            if let Some(saved) = self.saved_preview.as_mut() {
                saved.state.loading = false;
                saved.state.error = Some(api::unauthorized_message().to_string());
            }
            cx.notify();
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let fetch_id = rule_id.clone();
            let result = executor
                .spawn(async move {
                    api::fetch_saved_rule_preview(&api_base, &token, &tls, &fetch_id, range)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(saved) = this.saved_preview.as_mut() else {
                    return;
                };
                if saved.rule_id != rule_id || saved.state.generation != generation {
                    return;
                }
                saved.state.loading = false;
                match result {
                    Ok(preview) => {
                        saved.state.preview = Some(preview);
                        saved.state.error = None;
                    }
                    Err(message) => {
                        saved.state.preview = None;
                        saved.state.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_saved_preview(&mut self, cx: &mut Context<Self>) {
        self.load_saved_preview(cx);
    }

    fn set_saved_preview_range(&mut self, range: PreviewRange, cx: &mut Context<Self>) {
        let Some(saved) = self.saved_preview.as_mut() else {
            return;
        };
        if saved.state.range == range {
            return;
        }
        saved.state.range = range;
        saved.state.preview = None;
        saved.state.error = None;
        self.load_saved_preview(cx);
    }

    fn open_rule_events(&mut self, cx: &mut Context<Self>) {
        let Some(filters) = self
            .selected_rule()
            .map(|rule| api::filters_for_rule_filter(&rule.filter))
        else {
            return;
        };
        self.open_audit(filters, None, cx);
    }

    fn open_rule_incidents(&mut self, cx: &mut Context<Self>) {
        let Some((id, name)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone()))
        else {
            return;
        };
        self.alarm_pane = AlarmPane::Incidents;
        self.scroll[View::Alarms.index()].scroll_to_item(0);
        self.set_incident_rule_filter(Some((id, name)), cx);
    }

    fn set_incident_rule_filter(
        &mut self,
        filter: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.incident_rule_filter = filter;
        self.selected[View::Alarms.index()] = 0;
        self.alarm_incidents = None;
        self.alarm_incidents_error = None;
        if self.view == View::Alarms {
            self.refresh_alarm_incidents(cx);
        } else {
            cx.notify();
        }
    }

    fn clear_incident_rule_filter(&mut self, cx: &mut Context<Self>) {
        if self.incident_rule_filter.is_none() {
            return;
        }
        self.set_incident_rule_filter(None, cx);
    }

    fn set_incident_status(&mut self, status: IncidentStatus, cx: &mut Context<Self>) {
        if self.incident_status == status {
            cx.notify();
            return;
        }
        self.incident_status = status;
        self.selected[View::Alarms.index()] = 0;
        self.alarm_incidents = None;
        self.alarm_incidents_error = None;
        if self.view == View::Alarms {
            self.refresh_alarm_incidents(cx);
        } else {
            cx.notify();
        }
    }

    fn cycle_incident_status(&mut self, cx: &mut Context<Self>) {
        let next = self.incident_status.next();
        self.set_incident_status(next, cx);
    }

    fn clamp_incident_selection(&mut self) {
        let count = self.incident_count();
        let slot = View::Alarms.index();
        self.selected[slot] = self.selected[slot].min(count.saturating_sub(1));
    }

    fn refresh_alarm_incidents(&mut self, cx: &mut Context<Self>) {
        self.alarm_incidents_generation = self.alarm_incidents_generation.wrapping_add(1);
        let generation = self.alarm_incidents_generation;
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.alarm_incidents_loading = true;
        self.alarm_incidents_error = None;
        let rule_id = self.incident_rule_filter.as_ref().map(|(id, _)| id.clone());
        let status = self.incident_status;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_incidents(&api_base, &token, &tls, rule_id.as_deref(), status)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.alarm_incidents_generation != generation {
                    return;
                }
                this.alarm_incidents_loading = false;
                match result {
                    Ok(rows) => {
                        this.alarm_incidents = Some(rows);
                        this.alarm_incidents_error = None;
                        this.clamp_incident_selection();
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        this.alarm_incidents = None;
                        this.alarm_incidents_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_rule_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.form = Some(TextForm::new_rule());
        self.prepare_rule_channels(cx);
        self.form_scroll = ScrollHandle::new();
        self.reset_form_preview();
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    fn edit_rule(&mut self, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Rules || self.deny_viewer(cx) {
            return;
        }
        let Some(rule) = self.selected_rule().cloned() else {
            return;
        };
        self.form = Some(TextForm::edit_rule(&rule));
        self.prepare_rule_channels(cx);
        self.form_scroll = ScrollHandle::new();
        self.reset_form_preview();
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    /// Offers the notification channels in the rule form just opened.
    pub(super) fn prepare_rule_channels(&mut self, cx: &mut Context<Self>) {
        let loaded: Vec<channels_model::Channel> = self.channels.channels().to_vec();
        if let Some(form) = self.form.as_mut() {
            let existing = form.rule_channels();
            form.set_channel_options(&loaded, &existing);
        }
        self.refresh_channels(cx);
    }

    fn edit_selected_instance(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(instance) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.instances.get(self.selected_index()))
            .cloned()
        else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.form = Some(TextForm::edit_server(&instance));
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        let id = instance.id.clone();
        self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
        let generation = self.instance_detail_generation;
        self.set_notice(
            i18n::t_fmt("app.instance.loading", &[("id", &id)]),
            theme().accent,
            cx,
        );
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_instance_detail(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.instance_detail_generation != generation {
                    return;
                }
                if this.view != View::Instances || this.form.is_some() {
                    return;
                }
                match result {
                    Ok(detail) => {
                        this.form = Some(TextForm::edit_server(&detail));
                        this.notice = None;
                        cx.notify();
                    }
                    Err(message) => {
                        this.form = Some(TextForm::edit_server(&instance));
                        this.set_notice(
                            i18n::t_fmt("app.instance.load_error", &[("message", &message)]),
                            theme().danger,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn ask_prepare_os(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .instances
                .get(self.selected_index())
                .map(|instance| instance.id.clone())
        }) else {
            return;
        };
        self.ask_prepare_os_for(id, cx);
    }

    fn ask_prepare_os_for(&mut self, instance_id: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.set_notice(
            i18n::t_fmt(
                "app.prepare.prompt",
                &[("instance_id", &instance_id)],
            ),
            theme().accent,
            cx,
        );
        self.pending_prepare = Some(PendingPrepare {
            instance_id,
            kind: PrepareKind::Installer,
        });
    }

    fn ask_prepare_bundle_for(&mut self, instance_id: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.set_notice(
            i18n::t_fmt(
                "app.prepare.bundle_prompt",
                &[("instance_id", &instance_id)],
            ),
            theme().accent,
            cx,
        );
        self.pending_prepare = Some(PendingPrepare {
            instance_id,
            kind: PrepareKind::Bundle,
        });
    }

    fn update_selected_agent(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible_agents();
        let Some((agent_id, instance_id, update_available)) = visible
            .get(self.selected[View::Agents.index()].min(visible.len().saturating_sub(1)))
            .map(|agent| {
                (
                    agent.id.clone(),
                    agent.instance_id.clone(),
                    agent.update_available,
                )
            })
        else {
            return;
        };
        if !update_available {
            self.transient_notice(
                i18n::t_fmt("app.agent.up_to_date_notice", &[("agent_id", &agent_id)]),
                theme().muted,
                cx,
            );
            return;
        }
        self.ask_prepare_os_for(instance_id, cx);
    }

    fn prepare_agent(
        &mut self,
        instance_id: String,
        os: &'static str,
        kind: PrepareKind,
        cx: &mut Context<Self>,
    ) {
        self.pending_prepare = None;
        if self.deny_viewer(cx) {
            return;
        }
        let filename = agent_artifact_filename(kind, &instance_id, os);
        self.open_save_chooser(
            filename,
            PendingSave::Agent {
                instance_id,
                os,
                kind,
            },
            cx,
        );
    }

    /// Opens the native Save-As dialog (folder + file name) and, once the user
    /// picks a path, runs the pending save. Cancel writes nothing.
    fn open_save_chooser(
        &mut self,
        filename: String,
        pending: PendingSave,
        cx: &mut Context<Self>,
    ) {
        if self.save_dialog_open {
            return;
        }
        self.save_dialog_open = true;
        self.pending_prepare = None;
        self.search_focused = false;
        self.tables.blur_search();
        self.retention_focused = false;
        self.smtp.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.dropdown.close();
        self.notice = None;
        let folder = save_dialog::current_initial_folder(self.last_save_folder.as_deref());
        let receiver = cx.prompt_for_new_path(&folder, Some(&filename));
        let expected = save_dialog::expected_extension(&filename).map(str::to_string);
        cx.spawn(async move |this, cx| {
            let picked = receiver.await;
            let _ = this.update(cx, |this, cx| {
                this.save_dialog_open = false;
                match picked {
                    Ok(Ok(Some(path))) => {
                        let path = save_dialog::ensure_extension(path, expected.as_deref());
                        this.last_save_folder = save_dialog::folder_of(&path);
                        if matches!(pending, PendingSave::PlatformInstaller { .. }) {
                            this.installer_save.chosen();
                        }
                        this.finish_save(pending, path, cx);
                    }
                    Ok(Ok(None)) | Err(_) => {
                        if matches!(pending, PendingSave::Backup) {
                            this.backup_form = None;
                        }
                        if matches!(pending, PendingSave::PlatformInstaller { .. }) {
                            this.installer_save.cancelled();
                        }
                        if let PendingSave::Evidence { generation, .. } = &pending {
                            this.evidence.cancel_download(*generation);
                        }
                        // Cancelling the seals export writes nothing and leaves
                        // the Integrity view without a notice or error.
                        if matches!(pending, PendingSave::IntegritySeals { .. }) {
                            this.integrity.export_busy = false;
                        }
                    }
                    Ok(Err(err)) => {
                        if matches!(pending, PendingSave::Backup) {
                            this.backup_form = None;
                        }
                        if matches!(pending, PendingSave::PlatformInstaller { .. }) {
                            this.installer_save.failed(i18n::t_fmt(
                                "app.save_dialog.open_error",
                                &[("error", &err.to_string())],
                            ));
                        }
                        let open_error = i18n::t_fmt(
                            "app.save_dialog.open_error",
                            &[("error", &err.to_string())],
                        );
                        match &pending {
                            PendingSave::Evidence { generation, .. } => {
                                this.evidence.fail_download(*generation, &open_error);
                            }
                            PendingSave::IncidentEvidence { .. } => {
                                this.set_notice(
                                    format!(
                                        "{}: {open_error}",
                                        i18n::t("evidence.incident_failed")
                                    ),
                                    theme().danger,
                                    cx,
                                );
                            }
                            PendingSave::ReportScheduleDownload { .. } => {
                                this.reports.schedules.action_error = Some(format!(
                                    "{}: {open_error}",
                                    i18n::t("report_schedules.downloadFailed")
                                ));
                            }
                            PendingSave::IntegritySeals { .. } => {
                                this.integrity.apply_export_error(&open_error);
                            }
                            _ => this.set_notice(open_error, theme().danger, cx),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_save(
        &mut self,
        pending: PendingSave,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        match pending {
            PendingSave::Script { text } => match api::save_to_path(&path, text.as_bytes()) {
                Ok(path) => self.set_notice(
                    i18n::t_fmt(
                        "app.script.saved",
                        &[("path", &path.display().to_string())],
                    ),
                    theme().success,
                    cx,
                ),
                Err(message) => self.set_notice(message, theme().danger, cx),
            },
            PendingSave::Agent {
                instance_id,
                os,
                kind,
            } => {
                self.start_agent_download(instance_id, os, kind, path, cx);
            }
            PendingSave::Backup => self.start_backup_download(path, cx),
            PendingSave::ArchiveKey => self.start_archive_key_save(path, cx),
            PendingSave::IncidentEvents { incident_id } => {
                self.start_incident_export(incident_id, path, cx);
            }
            PendingSave::PlatformInstaller { bytes } => {
                self.start_platform_installer_save(bytes, path, cx);
            }
            PendingSave::ReportExport { path: report_path } => {
                self.start_report_export(report_path, path, cx);
            }
            PendingSave::Evidence { bytes, generation } => {
                self.start_evidence_save(bytes, generation, path, cx);
            }
            PendingSave::IncidentEvidence { bytes } => {
                self.start_incident_evidence_save(bytes, path, cx);
            }
            PendingSave::ReportScheduleDownload { bytes } => {
                self.start_report_schedule_save(bytes, path, cx);
            }
            PendingSave::IntegritySeals { bytes, seq } => {
                self.start_integrity_seals_save(bytes, seq, path, cx);
            }
        }
    }

    fn start_evidence_save(
        &mut self,
        bytes: Vec<u8>,
        generation: u64,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_to_path(&path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(saved) => {
                        let file = evidence_model::saved_filename(&saved);
                        this.evidence.finish_download(generation, &file);
                    }
                    Err(message) => this.evidence.fail_download(generation, &message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_agent_download(
        &mut self,
        instance_id: String,
        os: &'static str,
        kind: PrepareKind,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        let pending_key = match kind {
            PrepareKind::Installer => "app.installer.downloading_os",
            PrepareKind::Bundle => "app.bundle.downloading_os",
        };
        self.set_notice(
            i18n::t_fmt(pending_key, &[("os", os), ("instance_id", &instance_id)]),
            theme().accent,
            cx,
        );
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let bytes = match kind {
                        PrepareKind::Installer => {
                            api::fetch_agent_installer(&api_base, &token, &tls, &instance_id, os)?
                        }
                        PrepareKind::Bundle => {
                            api::fetch_agent_bundle(&api_base, &token, &tls, &instance_id, os)?
                                .bytes
                        }
                    };
                    api::save_to_path(&path, &bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => {
                        let saved_key = match kind {
                            PrepareKind::Installer => "app.installer.saved",
                            PrepareKind::Bundle => "app.bundle.saved",
                        };
                        this.set_notice(
                            i18n::t_fmt(saved_key, &[("path", &path.display().to_string())]),
                            theme().success,
                            cx,
                        );
                    }
                    Err(message) => this.set_notice(message, theme().danger, cx),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn on_retention_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.retention_focused = false;
                if let Some(storage) = &self.storage {
                    self.set_retention_draft(storage.retention_days.to_string());
                }
                cx.notify();
            }
            "enter" if !event.is_held => self.submit_retention(cx),
            _ => {}
        }
    }

    fn open_desktop_logs(&mut self, action: logging::LogAction, cx: &mut Context<Self>) {
        match logging::open(action) {
            Ok(()) => self.set_notice(
                i18n::t_fmt(
                    "app.log.opening",
                    &[("action", &action.label().to_lowercase())],
                ),
                theme().success,
                cx,
            ),
            Err(error) => self.set_notice(
                i18n::t_fmt("app.log.open_error", &[("error", &error)]),
                theme().danger,
                cx,
            ),
        }
    }

    fn submit_retention(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let days = match api::parse_retention_days(&self.retention_draft) {
            Ok(days) => days,
            Err(message) => {
                self.set_notice(message, theme().danger, cx);
                return;
            }
        };
        self.retention_focused = false;
        self.set_retention_draft(days.to_string());
        self.run_action(
            i18n::t("app.retention.saving").to_string(),
            move |base, token, tls| {
                api::update_storage_retention(base, token, tls, days).map(|saved| {
                    if saved == 0 {
                        i18n::t("app.retention.saved_forever").to_string()
                    } else {
                        i18n::t_fmt(
                            "app.retention.saved_days",
                            &[("saved", &saved.to_string())],
                        )
                    }
                })
            },
            cx,
        );
    }

    fn open_backup_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.retention_focused = false;
        self.smtp.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.search_focused = false;
        self.dropdown.close();
        self.notice = None;
        self.backup_form = Some(backup::BackupForm::new());
        cx.notify();
    }

    fn backup_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = key_modifiers(&event.keystroke);
        let Some(form) = self.backup_form.as_mut() else {
            return;
        };
        let action = form.handle_key(key, modifiers.shift, primary, alt, || {
            cx.read_from_clipboard().and_then(|item| item.text())
        });
        match action {
            backup::KeyAction::Ignored => {}
            backup::KeyAction::Changed => cx.notify(),
            backup::KeyAction::Cancel => {
                self.backup_form = None;
                cx.notify();
            }
            backup::KeyAction::Ready => {
                let filename = api::backup_filename(Utc::now());
                self.open_save_chooser(filename, PendingSave::Backup, cx);
            }
        }
    }

    fn start_backup_download(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(mut passphrase) = self
            .backup_form
            .take()
            .map(|mut form| form.take_passphrase())
        else {
            return;
        };
        let Some(token) = self.token.clone() else {
            backup::wipe(&mut passphrase);
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        self.set_notice(i18n::t("app.backup.downloading"), theme().accent, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let result = api::fetch_backup(&api_base, &token, &tls, &passphrase);
                    backup::wipe(&mut passphrase);
                    let download = result?;
                    api::save_to_path(&path, &download.bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(path) => {
                    this.set_notice(
                        i18n::t_fmt(
                            "app.backup.saved",
                            &[("path", &path.display().to_string())],
                        ),
                        theme().success,
                        cx,
                    );
                }
                Err(message) => this.set_notice(message, theme().danger, cx),
            });
        })
        .detach();
    }

    fn render_backup_form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let state = self.backup_form.as_ref().filter(|state| !state.locked)?;
        let mut field = |index: usize| {
            let active = state.form.active == index;
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(90.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(state.form.fields[index].label.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("backup-field-{index}")))
                        .flex()
                        .items_center()
                        .h(px(30.0))
                        .w(px(320.0))
                        .px(px(8.0))
                        .border_1()
                        .border_color(rgb(if active {
                            theme().sel_bar
                        } else {
                            theme().line2
                        }))
                        .rounded_sm()
                        .bg(rgb(if active {
                            theme().selection
                        } else {
                            theme().bg2
                        }))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(rgb(theme().text))
                        .child(self.text_field(FieldId::Backup(index), "", cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            if let Some(form) = this.backup_form.as_mut() {
                                form.form.set_active(index);
                            }
                            cx.notify();
                        })),
                )
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(8.0))
            .child(field(backup::PASSPHRASE))
            .child(field(backup::CONFIRM))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(backup::warning()),
            );
        if let Some(error) = &state.error {
            panel = panel.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        Some(
            panel.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.backup.key_hint")),
            ),
        )
    }

    fn on_form_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke {
            modifiers,
            key,
            key_char,
            ..
        } = &event.keystroke;
        let pressed = key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if pressed == "enter" && primary && !event.is_held {
            let key = self
                .form
                .as_ref()
                .and_then(|form| form.filter_key_of_field(form.active));
            if let Some(key) = key {
                let added = self
                    .form
                    .as_mut()
                    .is_some_and(|form| form.add_filter_condition(key));
                if added {
                    self.schedule_rule_form_preview(cx);
                    cx.notify();
                }
                return;
            }
        }
        match pressed {
            "escape" => {
                if self.form.as_ref().is_some_and(|form| !form.submitting) {
                    self.form = None;
                    self.reset_form_preview();
                    cx.notify();
                }
                return;
            }
            "enter" if !event.is_held => {
                self.submit_form(cx);
                return;
            }
            _ => {}
        }
        let new_rule_form = self
            .form
            .as_ref()
            .is_some_and(|form| form.mode == FormMode::NewRule && !form.submitting);
        if new_rule_form && pressed.eq_ignore_ascii_case("t") && (primary || alt) {
            self.cycle_form_preview_range(cx);
            return;
        }
        let non_text_t = new_rule_form
            && !primary
            && !alt
            && !modifiers.shift
            && pressed == "t"
            && self
                .form
                .as_ref()
                .is_some_and(|form| form.field_type(form.active) != FieldType::Text);
        if non_text_t {
            self.cycle_form_preview_range(cx);
            return;
        }
        let Some(form) = self.form.as_mut().filter(|form| !form.submitting) else {
            return;
        };
        let index = form.active;
        if primary && pressed.eq_ignore_ascii_case("v") {
            let mut pasted = false;
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let line = text.lines().next().unwrap_or("").trim_end().to_string();
                // Text fields paste through the shared text input.
                if form.field_type(index) == FieldType::Choice {
                    form.select_pasted_choice(index, line.trim());
                    form.error = None;
                    pasted = true;
                }
            }
            if pasted {
                self.schedule_rule_form_preview(cx);
                cx.notify();
            }
            return;
        }
        if primary || alt {
            return;
        }
        match pressed {
            "tab" if modifiers.shift => form.move_active(-1),
            "tab" | "down" => form.move_active(1),
            "up" => form.move_active(-1),
            "right" if form.field_type(index) == FieldType::Channels => form.move_channel_focus(1),
            "left" if form.field_type(index) == FieldType::Channels => form.move_channel_focus(-1),
            "right" => form.cycle_choice(index, 1),
            "left" => form.cycle_choice(index, -1),
            // Text fields get their characters from the shared text input.
            "space" => match form.field_type(index) {
                FieldType::Choice => form.cycle_choice(index, 1),
                FieldType::Toggle => form.toggle(index),
                FieldType::Categories => {
                    let focus = form.category_focus;
                    form.toggle_category(focus);
                }
                FieldType::Channels => {
                    let focus = form.channel_focus;
                    form.toggle_channel(focus);
                }
                FieldType::Text | FieldType::Static => return,
            },
            _ => match key_char.as_deref() {
                Some(text) if form.field_type(index) != FieldType::Text && form.type_text(text) => {
                }
                _ => return,
            },
        }
        if matches!(pressed, "tab" | "up" | "down") {
            self.scroll_form_to_active();
        }
        self.schedule_rule_form_preview(cx);
        cx.notify();
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.submitting) else {
            return;
        };
        let mode = form.mode;
        let body = match mode {
            FormMode::AddServer | FormMode::EditServer => {
                let fields: [String; api::FORM_FIELD_COUNT] = std::array::from_fn(|index| {
                    form.fields
                        .get(index)
                        .map(|field| field.value.clone())
                        .unwrap_or_default()
                });
                let result = if mode == FormMode::EditServer {
                    api::instance_update_body(&fields)
                } else {
                    api::instance_body(&fields)
                };
                match result {
                    Ok(body) => body,
                    Err(message) => {
                        form.error = Some(message);
                        cx.notify();
                        return;
                    }
                }
            }
            FormMode::NewRule => {
                let result = if form.editing_id.is_some() {
                    form.rule_update_body()
                } else {
                    form.rule_create_body()
                };
                match result {
                    Ok(body) => body,
                    Err(message) => {
                        form.error = Some(message);
                        cx.notify();
                        return;
                    }
                }
            }
        };
        let Some(token) = self.token.clone() else {
            form.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        form.submitting = true;
        form.error = None;
        let name = form.fields[0].value.trim().to_string();
        let editing_id = form.editing_id.clone();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    match mode {
                        FormMode::AddServer => api::create_instance(&api_base, &token, &tls, &body)
                            .map(|_| {
                                i18n::t_fmt("app.form.server_added", &[("name", &name)])
                            }),
                        FormMode::EditServer => {
                            let id = editing_id.unwrap_or_default();
                            api::update_instance(&api_base, &token, &tls, &id, &body)
                                .map(|_| {
                                    i18n::t_fmt("app.form.server_updated", &[("name", &name)])
                                })
                        }
                        FormMode::NewRule => match editing_id {
                            Some(id) => api::update_rule(&api_base, &token, &tls, &id, &body)
                                .map(|_| {
                                    i18n::t_fmt("app.form.rule_updated", &[("name", &name)])
                                }),
                            None => api::create_rule(&api_base, &token, &tls, &body)
                                .map(|_| {
                                    i18n::t_fmt("app.form.rule_created", &[("name", &name)])
                                }),
                        },
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match apply_rule_save_result(&mut this.form, result) {
                    Some(message) => {
                        this.reset_form_preview();
                        this.set_notice(message, theme().success, cx);
                        this.refresh(cx);
                    }
                    None => cx.notify(),
                }
            });
        })
        .detach();
    }

    fn filters_summary(&self) -> String {
        filters_summary_text(&self.filters)
    }

    fn scope_summary(&self) -> String {
        match (&self.filters.instance, &self.filters.database) {
            (Some(instance), Some(database)) => i18n::t_fmt(
                "app.scope.instance_database",
                &[("instance", instance), ("database", database)],
            ),
            (Some(instance), None) => i18n::t_fmt(
                "app.scope.instance_all_databases",
                &[("instance", instance)],
            ),
            (None, _) => i18n::t("app.scope.all_instances_all_databases").to_string(),
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let collapsed = self.sidebar_collapsed;
        let mut nav: Vec<AnyElement> = Vec::new();
        let open_badge = self.snapshot.as_ref().and_then(|snapshot| {
            sidebar::badge_text(sidebar::open_incident_count(&snapshot.alarms.incidents))
        });
        let health_counts = self.health_counts();
        let health_badge = sidebar::health_badge(&health_counts);
        for view in View::ALL {
            let badge: Option<(String, u32)> = match view {
                View::Alarms => open_badge.clone().map(|count| (count, theme().danger)),
                View::Agents => health_badge.clone().map(|(count, critical)| {
                    (
                        count,
                        if critical {
                            theme().danger
                        } else {
                            theme().warn
                        },
                    )
                }),
                _ => None,
            };
            let active = self.view == view;
            let color = if active { theme().accent } else { theme().text };
            let mut item = div()
                .id(SharedString::from(format!("nav-{}", view.index())))
                .flex()
                .items_center()
                .h(px(34.0))
                .border_l_2()
                .border_color(if active {
                    rgb(theme().sel_bar)
                } else {
                    rgb(theme().bg2)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.set_view(view, cx);
                }))
                .child(sidebar::icon(sidebar::view_icon(view), 16.0, color));
            if collapsed {
                item = item.relative().justify_center().tooltip(sidebar::tooltip(
                    match (&badge, view) {
                        (Some((count, _)), View::Alarms) => {
                            let tip = sidebar::nav_tip(view);
                            let count = count.to_string();
                            i18n::t_fmt(
                                "app.sidebar.open_tip",
                                &[("tip", &tip), ("count", &count)],
                            )
                        }
                        (Some(_), View::Agents) => {
                            sidebar::health_tip(sidebar::nav_tip(view), &health_counts)
                        }
                        _ => sidebar::nav_tip(view),
                    },
                ));
                if let Some((count, color)) = badge {
                    item = item.child(sidebar::badge_colored(count, true, color));
                }
            } else {
                item = item
                    .justify_between()
                    .px(px(12.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(if active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if active {
                                rgb(theme().text)
                            } else {
                                rgb(theme().muted)
                            })
                            .child(view.label()),
                    )
                    .children(
                        badge.map(|(count, color)| sidebar::badge_colored(count, false, color)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(view.shortcut()),
                    );
            }
            if active {
                item = item.bg(rgb(theme().selection));
            } else {
                item = item.hover(|style| style.bg(rgb(theme().hover)));
            }
            nav.push(item.into_any_element());
        }

        let toggle = div()
            .id("sidebar-toggle")
            .flex()
            .items_center()
            .h(px(34.0))
            .px(px(14.0))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme().hover)))
            .tooltip(sidebar::tooltip(
                if collapsed {
                    i18n::t("app.sidebar.show_panel")
                } else {
                    i18n::t("app.sidebar.hide_panel")
                }
                .to_string(),
            ))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
            .child(sidebar::icon(
                if collapsed {
                    sidebar::EXPAND_ICON
                } else {
                    sidebar::COLLAPSE_ICON
                },
                16.0,
                theme().muted,
            ));

        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(sidebar::sidebar_width(collapsed)))
            .h_full()
            .bg(rgb(theme().bg2))
            .border_r_1()
            .border_color(rgb(theme().line))
            .child(toggle)
            .child(
                div()
                    .id("sidebar-nav")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .py(px(8.0))
                    .children(nav),
            )
            .child(self.render_sidebar_footer(cx))
    }

    /// Update block of the Settings control-plane section: the control plane version always,
    /// the offered release (never on error), the checked_at of the last check
    /// and a "Check now" action. The host verifies the release signature; the
    /// console only renders what `GET /api/update` reports.
    fn render_update_status(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let status = self.update_status.as_ref();
        let current = status
            .map(|status| status.current_version.as_str())
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                self.snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.overview.version.as_deref())
            });
        let version_line = api::control_plane_version_line(current);
        // The version number opens its own notes, when the server has them.
        let has_notes = status
            .and_then(api::UpdateStatus::installed_notes)
            .is_some();
        let version = if has_notes {
            div().flex().child(
                div()
                    .id("settings-version-notes")
                    .cursor_pointer()
                    .underline()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().accent))
                    .child(i18n::t_fmt(
                        "app.version.see_notes",
                        &[("version_line", &version_line)],
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.open_notes(false, cx))),
            )
        } else {
            footer_line(version_line, theme().muted)
        };
        let mut block = div().flex().flex_col().gap(px(2.0)).child(version);
        let failure = self
            .update_error
            .as_deref()
            .or_else(|| status.and_then(api::UpdateStatus::failure));
        if let Some(error) = failure {
            block = block.child(footer_line(
                i18n::t_fmt("app.update.error", &[("error", error)]),
                update_failure_color(error),
            ));
        } else if let Some(latest) = status.and_then(api::UpdateStatus::offered_latest) {
            block = block.child(footer_line(
                i18n::t_fmt(
                    "app.update.available",
                    &[("version", &api::version_label(latest))],
                ),
                theme().warn,
            ));
            if let Some((line, is_error)) = self.update_apply.status_line() {
                block = block.child(footer_line(
                    line,
                    if is_error {
                        theme().danger
                    } else {
                        theme().accent
                    },
                ));
            }
            if let Some((line, is_error)) = self.installer_save.status_line() {
                block = block.child(footer_line(
                    line,
                    if is_error {
                        theme().danger
                    } else {
                        theme().accent
                    },
                ));
            }
            let mut actions = div().flex().flex_wrap().items_center().gap(px(4.0));
            if status.and_then(api::UpdateStatus::pending_notes).is_some() {
                actions = actions.child(
                    action_button("update-notes", i18n::t("app.notes.view"), theme().accent)
                        .on_click(cx.listener(|this, _, _, cx| this.open_notes(true, cx))),
                );
            }
            if let Some(label) = self.update_apply.button_label(Some(latest)) {
                actions = actions.child(
                    gated_button(self.can_mutate(), "update-apply", label, theme().text)
                        .on_click(cx.listener(|this, _, _, cx| this.update_apply_click(cx))),
                );
            }
            if let Some(label) = self
                .installer_save
                .button_label(self.can_mutate(), Some(latest))
            {
                actions = actions.child(
                    action_button("update-installer", label, theme().text).on_click(
                        cx.listener(|this, _, _, cx| this.download_platform_installer(cx)),
                    ),
                );
            }
            if matches!(self.update_apply, UpdateApplyState::Confirming { .. }) {
                actions = actions.child(
                    action_button("update-apply-cancel", i18n::t("app.common.cancel"), theme().muted).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.update_apply.cancel();
                            cx.notify();
                        }),
                    ),
                );
            }
            block = block.child(actions);
        }
        if let Some(line) = status.and_then(api::UpdateStatus::failed_apply_line) {
            block = block.child(footer_line(line, theme().danger));
        }
        let checked = match status {
            Some(status) => status.checked_label(now),
            None if self.update_loading => i18n::t("app.update.checking_short").to_string(),
            None => i18n::t("app.update.unchecked").to_string(),
        };
        block.child(footer_line(checked, theme().faint)).child(
            action_button(
                "update-check",
                if self.update_loading {
                    i18n::t("app.update.checking")
                } else {
                    i18n::t("app.update.check")
                },
                if self.update_loading {
                    theme().faint
                } else {
                    theme().text
                },
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.update_loading {
                    this.refresh_update(cx);
                }
            })),
        )
    }

    /// Sidebar footer: the compact account row (and its menu) plus, while an
    /// update is offered, a notice that opens Settings.
    fn render_sidebar_footer(&self, cx: &mut Context<Self>) -> Div {
        let notice = self
            .update_status
            .as_ref()
            .and_then(api::UpdateStatus::sidebar_notice)
            .map(|label| {
                let notice = div()
                    .id("update-notice")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Settings, cx)));
                if self.sidebar_collapsed {
                    notice
                        .flex()
                        .justify_center()
                        .tooltip(sidebar::tooltip(label))
                        .child(sidebar::icon(sidebar::UPDATE_ICON, 18.0, theme().accent))
                } else {
                    notice
                        .text_size(px(10.5))
                        .text_color(rgb(theme().accent))
                        .child(label)
                }
            });
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(4.0))
            .px(px(if self.sidebar_collapsed { 6.0 } else { 12.0 }))
            .py(px(8.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .children(self.render_user_menu(cx))
            .children(notice)
            // The collapsed rail has no room: its icon leads to Settings.
            .children(
                self.update_status
                    .as_ref()
                    .and_then(api::UpdateStatus::pending_notes)
                    .filter(|_| !self.sidebar_collapsed)
                    .map(|_| {
                        action_button("sidebar-notes", i18n::t("app.notes.view"), theme().accent)
                            .on_click(cx.listener(|this, _, _, cx| this.open_notes(true, cx)))
                    }),
            )
    }

    fn render_main(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let mut container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px(px(16.0))
            .pt(px(10.0))
            .pb(px(4.0));
        let form_for_view = self.form.as_ref().filter(|form| match form.mode {
            FormMode::AddServer | FormMode::EditServer => self.view == View::Instances,
            FormMode::NewRule => self.view == View::Alarms,
        });
        let admin = self.active_admin();
        if let Some(form) = self.revoke_form.as_ref() {
            container = container.child(self.render_revoke_form(form, cx));
        } else if let Some(panel) = self.certificate_panel.as_ref().filter(|_| admin) {
            container = container.child(self.render_certificates_panel(panel, now, cx));
        } else if self.remote_open() && !self.unauthorized {
            container = container.child(self.render_remote_panel(cx));
        } else if let Some(form) = form_for_view {
            container = container.child(self.render_form(form, &self.form_preview, now, cx));
        } else if self.unauthorized {
            container = container.child(render_unauthorized_state(
                self.token.is_none(),
                &self.api_base,
            ));
        } else if self.view == View::Instances && self.scripts_open() {
            container = container.child(self.render_scripts(cx));
        } else if self.view == View::Dashboard {
            container = container.child(self.render_dashboard(now, cx));
        } else if self.view == View::Noise {
            container = container.child(self.render_noise(now, cx));
        } else if self.view == View::Timeline {
            container = container.child(self.render_timeline(now, cx));
        } else if self.view == View::Settings {
            container = container.child(self.render_settings(now, cx));
        } else if self.view == View::Logs {
            container = container.child(self.render_logs(now, cx));
        } else if self.view == View::Reports {
            container = container.child(self.render_reports(now, cx));
        } else if self.view == View::Integridad {
            container = container.child(self.render_integrity(now, cx));
        } else if let Some(error) = &self.error {
            container = container.child(render_error_state(error));
        } else if let Some(snapshot) = &self.snapshot {
            container = container.child(match self.view {
                View::Dashboard => self.render_dashboard(now, cx),
                View::Audit => self.render_audit(snapshot, now, cx),
                View::Instances => self.render_instances(snapshot, now, cx),
                View::Databases => self.render_databases(snapshot, now, cx),
                View::Agents => self.render_agents(snapshot, now, cx),
                View::Alarms => self.render_alarms(snapshot, now, cx),
                View::Noise => self.render_noise(now, cx),
                View::Settings => self.render_settings(now, cx),
                View::Logs => self.render_logs(now, cx),
                View::Reports => self.render_reports(now, cx),
                View::Timeline => self.render_timeline(now, cx),
                View::Integridad => self.render_integrity(now, cx),
            });
        } else {
            container = container.child(render_loading_state(&self.api_base));
        }
        container
    }

    fn render_tab(
        &self,
        category_key: &'static str,
        label: &'static str,
        count: i64,
        active: bool,
        category: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let category_owned: Option<String> = category.map(str::to_string);
        let label = label.to_string();
        // Archived mode has no per-category counts (they come from live data).
        let archived = self.archive.consult.session().is_some();
        let count_text = if archived {
            String::new()
        } else {
            format::format_count(count)
        };
        let enabled = archived || tab_enabled(count, active);
        if !enabled {
            // Muted, no hover and no click: same idea as a disabled pager button.
            return div()
                .id(SharedString::from(format!("tab-{category_key}")))
                .flex()
                .items_center()
                .gap(px(5.0))
                .h(px(26.0))
                .px(px(8.0))
                .cursor_default()
                .text_color(rgb(theme().faint))
                .child(div().text_size(px(11.0)).child(label))
                .child(div().text_size(px(10.0)).child(count_text))
                .into_any_element();
        }
        let mut tab = div()
            .id(SharedString::from(format!("tab-{category_key}")))
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded_sm()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = if active { None } else { category_owned.clone() };
                this.set_category(next, cx);
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(theme().text)
                    } else {
                        rgb(theme().muted)
                    })
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(if active {
                        rgb(theme().accent)
                    } else {
                        rgb(theme().faint)
                    })
                    .child(count_text),
            );
        if active {
            tab = tab
                .bg(rgb(theme().selection))
                .border_b_1()
                .border_color(rgb(theme().sel_bar));
        } else {
            tab = tab.hover(|style| style.bg(rgb(theme().hover)));
        }
        tab.into_any_element()
    }

    fn render_search_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let field = self.text_field(FieldId::Search, i18n::t("app.audit.search_placeholder"), cx);
        input_box("audit-search", "/", self.search_focused, field)
            .w(px(280.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.search_focused = true;
                this.label_focused = false;
                this.statement_focused = false;
                this.dropdown.close();
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_statement_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let field = self.text_field(
            FieldId::StatementSearch,
            i18n::t("app.audit.statement_placeholder"),
            cx,
        );
        input_box(
            "audit-statement",
            i18n::t("app.audit.statement_label"),
            self.statement_focused,
            field,
        )
        .w(px(250.0))
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.search_focused = false;
            this.label_focused = false;
            this.statement_focused = true;
            this.dropdown.close();
            cx.notify();
        }))
        .into_any_element()
    }

    fn submit_statement(&mut self, cx: &mut Context<Self>) {
        let text = self.statement_draft.trim().to_string();
        if self.filters.statement_q == text {
            cx.notify();
            return;
        }
        self.filters.statement_q = text;
        self.filters_changed(cx);
    }

    fn on_statement_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.statement_focused = false;
                cx.notify();
            }
            "enter" if !event.is_held => self.submit_statement(cx),
            _ => {}
        }
    }

    fn render_label_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let field = self.text_field(FieldId::AuditLabel, i18n::t("app.audit.label_placeholder"), cx);
        input_box(
            "audit-label",
            i18n::t("app.audit.label_label"),
            self.label_focused,
            field,
        )
            .w(px(230.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.search_focused = false;
                this.statement_focused = false;
                this.label_focused = true;
                this.dropdown.close();
                cx.notify();
            }))
            .into_any_element()
    }

    fn toggle_include_batches(&mut self, cx: &mut Context<Self>) {
        self.filters.include_batches = !self.filters.include_batches;
        self.dropdown.close();
        self.filters_changed(cx);
    }

    fn render_include_batches_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = self.filters.include_batches;
        let button = action_button(
            "filter-include-batches",
            i18n::t("app.include_batches_label"),
            if active {
                theme().accent
            } else {
                theme().muted
            },
        )
        .tooltip(sidebar::tooltip(
            i18n::t("app.audit.include_batches_tip").to_string(),
        ))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_include_batches(cx)));
        if active {
            button
                .bg(rgb(theme().selection))
                .border_color(rgb(theme().sel_bar))
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }

    fn render_flat_view_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let flat = !self.filters.grouped;
        let button = action_button(
            "filter-flat-view",
            i18n::t("app.audit.flat_view"),
            if flat {
                theme().accent
            } else {
                theme().muted
            },
        )
        .tooltip(sidebar::tooltip(
            i18n::t("app.audit.flat_view_tip").to_string(),
        ))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_flat_view(cx)));
        if flat {
            button
                .bg(rgb(theme().selection))
                .border_color(rgb(theme().sel_bar))
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }

    fn render_filter_control(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        picker: Picker,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.dropdown.is_open_for(picker);
        let parts = dropdown::control_parts(label, &value);
        let border = if open || active {
            theme().sel_bar
        } else {
            theme().line2
        };
        let value_color = if active || open {
            theme().text
        } else {
            theme().muted
        };
        let chevron_color = if open {
            theme().accent
        } else if active {
            theme().sel_bar
        } else {
            theme().faint
        };
        let control = div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(28.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(border))
            .rounded_sm()
            .bg(rgb(if open { theme().selection } else { theme().bg2 }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_picker(picker, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(parts.label.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(176.0))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(rgb(value_color))
                    .child(parts.value.to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .text_color(rgb(chevron_color))
                    .child(parts.chevron),
            )
            .hover(|style| {
                style
                    .bg(rgb(theme().hover))
                    .border_color(rgb(theme().sel_bar))
            });
        let mut wrapper = div().relative().flex().child(control);
        if open {
            let options = self.picker_options(picker);
            let current = self.picker_current_value(picker);
            let panel = self.render_dropdown_panel(picker, options, &current, cx);
            wrapper = wrapper.child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(0.0), px(28.0)))
                    .snap_to_window_with_margin(px(4.0))
                    .child(panel),
            ));
        }
        wrapper.into_any_element()
    }

    fn render_dropdown_panel(
        &self,
        picker: Picker,
        options: Vec<PickerOption>,
        current: &PickerValue,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key = picker_id(picker);
        let highlight = self.dropdown.highlight();
        let mut items: Vec<AnyElement> = Vec::new();
        for (index, option) in options.into_iter().enumerate() {
            let selected = &option.value == current;
            let value = option.value;
            let label = option.label;
            let item = div()
                .id(SharedString::from(format!("{key}-option-{index}")))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded_sm()
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(rgb(if selected {
                    theme().text
                } else {
                    theme().muted
                }))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_picker_value(picker, value.clone(), cx);
                }));
            let item = if selected {
                item.child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().accent))
                        .child("✓"),
                )
            } else {
                item.child(div().flex_none().w(px(10.0)).h(px(10.0)))
            };
            let item = if index == highlight {
                item.bg(rgb(theme().selection))
                    .border_l_2()
                    .border_color(rgb(theme().sel_bar))
            } else if selected {
                item.bg(rgb(theme().bg3))
                    .hover(|style| style.bg(rgb(theme().hover)))
            } else {
                item.hover(|style| style.bg(rgb(theme().hover)))
            };
            items.push(item.into_any_element());
        }
        div()
            .id(SharedString::from(format!("dropdown-{key}")))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .w(px(280.0))
            .max_h(px(280.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .border_1()
            .border_color(rgb(theme().sel_bar))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .occlude()
            .children(items)
    }

    fn render_pane_tab(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        pane: AlarmPane,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(10.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg3
            }))
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if active { theme().text } else { theme().muted }))
            .child(label.into())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_alarm_pane(pane, cx);
            }))
            .hover(|style| {
                style
                    .bg(rgb(theme().selection))
                    .border_color(rgb(theme().sel_bar))
            });
        tab.into_any_element()
    }

    /// Opens (or focuses) the signed-evidence dialog of the Audit view.
    pub(super) fn open_evidence(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Audit {
            return;
        }
        self.dropdown.close();
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        if self.evidence.is_open() {
            self.evidence.focus();
        } else {
            self.evidence.open(&self.filters, Utc::now());
        }
        cx.notify();
    }

    pub(super) fn close_evidence(&mut self, cx: &mut Context<Self>) {
        if self.evidence.is_open() {
            self.evidence.close();
            cx.notify();
        }
    }

    fn evidence_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.evidence.set_active(index);
        self.dropdown.close();
        cx.notify();
    }

    fn evidence_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if event.is_held && !matches!(key, "up" | "down" | "tab") {
            return;
        }
        if primary || alt {
            return;
        }
        match key {
            "escape" => self.close_evidence(cx),
            "tab" => {
                self.evidence.move_field(event.keystroke.modifiers.shift);
                cx.notify();
            }
            "up" | "down" => {
                self.evidence.move_field(key == "up");
                cx.notify();
            }
            "enter" if !event.is_held => self.submit_evidence(cx),
            _ => {}
        }
    }

    fn submit_evidence(&mut self, cx: &mut Context<Self>) {
        if !self.evidence.is_open() || self.evidence.is_busy() {
            return;
        }
        let (from, to) = match evidence_model::range_from_inputs(
            &self.evidence.from_local,
            &self.evidence.to_local,
        ) {
            Ok(range) => range,
            Err(key) => {
                self.evidence.error = Some(i18n::t(key).to_string());
                cx.notify();
                return;
            }
        };
        if self.save_dialog_open {
            return;
        }
        let Some(generation) = self.evidence.begin_download() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.evidence
                .fail_download(generation, api::unauthorized_message());
            cx.notify();
            return;
        };
        let path = api::evidence_range_path(&self.filters, &from, &to);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_evidence(&api_base, &token, &tls, &path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(download) => {
                        if !this.evidence.is_current(generation) {
                            return;
                        }
                        if this.save_dialog_open {
                            this.evidence.fail_download(
                                generation,
                                i18n::t("app.save_dialog.already_open"),
                            );
                        } else {
                            this.open_save_chooser(
                                download.filename,
                                PendingSave::Evidence {
                                    bytes: download.bytes,
                                    generation,
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.evidence.close();
                        this.on_unauthorized();
                    }
                    Err(message) => this.evidence.fail_download(generation, &message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_evidence_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.evidence;
        let busy = state.is_busy();
        let zone = format::zone_label();
        let context = filters_summary_text(&self.filters);
        let mut panel = div()
            .id("evidence-panel")
            .flex()
            .flex_col()
            .gap(px(5.0))
            .p(px(10.0))
            .mb(px(6.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line2))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme().accent))
                            .child(i18n::t("evidence.title")),
                    )
                    .child(
                        action_button("evidence-close", i18n::t("evidence.close"), theme().muted)
                            .on_click(cx.listener(|this, _, _, cx| this.close_evidence(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(i18n::t("evidence.desc")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(i18n::t("evidence.filtersNote")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "evidence.filtersContext",
                        &[("filters", &context)],
                    )),
            );
        if let Some(error) = &state.error {
            panel = panel.child(
                div()
                    .p(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme().danger))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        if let Some(notice) = &state.notice {
            panel = panel.child(
                div()
                    .p(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme().success))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().success))
                    .whitespace_normal()
                    .child(notice.clone()),
            );
        }
        let from_active = state.focused && state.active == evidence_model::FROM_FIELD;
        let to_active = state.focused && state.active == evidence_model::TO_FIELD;
        panel
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(12.0))
                    .child(self.evidence_text_input(
                        evidence_model::FROM_FIELD,
                        i18n::t("evidence.from"),
                        from_active,
                        cx,
                    ))
                    .child(self.evidence_text_input(
                        evidence_model::TO_FIELD,
                        i18n::t("evidence.to"),
                        to_active,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t_fmt("evidence.zoneNote", &[("zone", &zone)])),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        gated_button(
                            !busy,
                            "evidence-download",
                            if busy {
                                i18n::t("evidence.downloading")
                            } else {
                                i18n::t("evidence.download")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.submit_evidence(cx))),
                    )
                    .child(
                        action_button("evidence-cancel", i18n::t("evidence.cancel"), theme().muted)
                            .on_click(cx.listener(|this, _, _, cx| this.close_evidence(cx))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("evidence.key_hints")),
                    ),
            )
    }

    fn evidence_text_input(
        &self,
        index: usize,
        label: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(label.to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("evidence-field-{index}")))
                    .flex()
                    .items_center()
                    .h(px(28.0))
                    .w(px(210.0))
                    .px(px(8.0))
                    .border_1()
                    .border_color(rgb(if active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .rounded_sm()
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg3
                    }))
                    .cursor_text()
                    .text_size(px(12.0))
                    .text_color(rgb(theme().text))
                    .child(self.text_field(
                        FieldId::Evidence(index),
                        i18n::t("evidence.datetimePlaceholder"),
                        cx,
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.evidence_click_field(index, cx);
                    })),
            )
    }

    fn render_audit(&self, snapshot: &Snapshot, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let overview = &snapshot.overview;
        let events = &snapshot.events;
        let selected = self.selected_index();
        let expanded = self.expanded_event.as_deref();

        let prev_enabled = api::prev_event_offset(self.event_offset).is_some();
        let next_enabled = api::next_event_offset(self.event_offset, events.total).is_some();
        let pagination = if let Some(info) =
            format::format_event_page(self.event_offset, api::EVENT_PAGE_LIMIT, events.total)
        {
            let prev = pager_button("events-prev-page", i18n::t("app.pager.prev"), prev_enabled);
            let prev = if prev_enabled {
                prev.on_click(cx.listener(|this, _, _, cx| this.navigate_event_page(-1, cx)))
            } else {
                prev
            };
            let next = pager_button("events-next-page", i18n::t("app.pager.next"), next_enabled);
            let next = if next_enabled {
                next.on_click(cx.listener(|this, _, _, cx| this.navigate_event_page(1, cx)))
            } else {
                next
            };
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(info),
                )
                .child(prev)
                .child(next)
        } else {
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(format::format_showing(events.items.len(), events.total))
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme().text))
                            .child(i18n::t("app.audit.title")),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().muted))
                            .truncate()
                            .child(format!(
                                "{} · {}",
                                self.scope_summary(),
                                match &self.filters.window {
                                    Some((from, to)) => format!(
                                        "{} → {}",
                                        format::format_exact(from),
                                        format::format_exact(to)
                                    ),
                                    None => self.filters.range.label().to_string(),
                                }
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        action_button(
                            "audit-evidence",
                            i18n::t("evidence.action_shortcut"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.open_evidence(cx);
                        })),
                    )
                    .child(
                        action_button("audit-timeline", i18n::t("app.audit.timeline"), theme().text)
                            .on_click(cx.listener(|this, _, _, cx| this.open_timeline(cx))),
                    )
                    .child(pagination),
            );

        let mut category_counts = div().flex().items_center().gap(px(8.0));
        for (category_key, category_label) in category_entries() {
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            category_counts = category_counts.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(category_color(category_key)))
                            .child(category_label),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme().faint))
                            .child(format::format_count(count)),
                    ),
            );
        }
        let last_event = overview
            .last_event_at
            .as_deref()
            .map(|value| format::format_relative(value, now))
            .unwrap_or_else(|| "—".to_string());
        let overview_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .pb(px(6.0))
            .text_size(px(11.0))
            .child(div().text_color(rgb(theme().text)).child(i18n::t_fmt(
                "app.audit.events_count",
                &[("count", &format::format_count(overview.event_count))],
            )))
            .child(div().text_color(rgb(theme().faint)).child("·"))
            .child(category_counts)
            .child(div().text_color(rgb(theme().faint)).child("·"))
            .child(
                div()
                    .text_color(rgb(if overview.agents_online > 0 {
                        theme().success
                    } else {
                        theme().muted
                    }))
                    .child(i18n::t_fmt(
                        "app.audit.agents_online",
                        &[("count", &overview.agents_online.to_string())],
                    )),
            )
            .child(div().text_color(rgb(theme().faint)).child("·"))
            .child(
                div()
                    .text_color(rgb(theme().muted))
                    .child(i18n::t_fmt(
                        "app.audit.last_event",
                        &[("last_event", &last_event)],
                    )),
            );

        let instance_label = match &self.filters.instance {
            Some(instance) => instance.clone(),
            None => i18n::t("app.picker.all").to_string(),
        };
        let database_label = match &self.filters.database {
            Some(database) => database.clone(),
            None => i18n::t("app.picker.all").to_string(),
        };
        let outcome_label = match self.filters.success {
            Some(true) => i18n::t("app.picker.success"),
            Some(false) => i18n::t("app.picker.failed"),
            None => i18n::t("app.picker.any"),
        };
        let filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .child(self.render_search_box(cx))
            .child(self.render_filter_control(
                "filter-window",
                i18n::t("app.audit.filter_window"),
                if self.filters.window.is_some() {
                    i18n::t("app.audit.custom").to_string()
                } else {
                    self.filters.range.label().to_string()
                },
                Picker::Window,
                self.filters.range != RangePreset::All || self.filters.window.is_some(),
                cx,
            ))
            .child(self.render_filter_control(
                "filter-instance",
                i18n::t("app.audit.filter_instance"),
                instance_label,
                Picker::Instance,
                self.filters.instance.is_some(),
                cx,
            ))
            .child(self.render_filter_control(
                "filter-database",
                i18n::t("app.audit.filter_database"),
                database_label,
                Picker::Database,
                self.filters.database.is_some(),
                cx,
            ))
            .child(self.render_label_box(cx))
            .child(self.render_statement_box(cx))
            .child(self.render_filter_control(
                "filter-outcome",
                i18n::t("app.audit.filter_result"),
                outcome_label.to_string(),
                Picker::Outcome,
                self.filters.success.is_some(),
                cx,
            ))
            .child(self.render_include_batches_toggle(cx))
            .child(self.render_flat_view_toggle(cx));

        let mut tabs: Vec<AnyElement> = Vec::new();
        let all_active = self.filters.category.is_none();
        tabs.push(self.render_tab(
            "all",
            i18n::t("app.audit.tab_all"),
            overview.event_count,
            all_active,
            None,
            cx,
        ));
        for (category_key, label) in category_entries() {
            let active = self.filters.category.as_deref() == Some(category_key);
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            tabs.push(self.render_tab(category_key, label, count, active, Some(category_key), cx));
        }
        let label_note = div()
            .pb(px(4.0))
            .text_size(px(10.0))
            .text_color(rgb(theme().faint))
            .child(i18n::t("app.audit.label_note"));
        let clear_button = action_button("clear-filters", i18n::t("app.audit.clear_filters"), theme().text)
            .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx)));
        let tabs_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.0))
                    .children(tabs),
            )
            .child(clear_button);

        let selection_hint = match events.items.get(selected) {
            Some(event) if !events.items.is_empty() => {
                let mut hint = i18n::t_fmt(
                    "app.audit.selected",
                    &[
                        ("selected", &(selected + 1).to_string()),
                        ("total", &events.items.len().to_string()),
                        ("action", &event.action),
                    ],
                );
                if self.expanded_event.is_some() {
                    hint.push_str(i18n::t("app.audit.hint_collapse"));
                } else {
                    hint.push_str(i18n::t("app.audit.hint_expand"));
                    if !self.filters.is_empty() {
                        hint.push_str(i18n::t("app.audit.hint_clear"));
                    }
                }
                if self.filters.grouped
                    && events
                        .items
                        .get(selected)
                        .is_some_and(|item| item.has_children())
                {
                    hint.push_str(i18n::t("app.audit.hint_group"));
                }
                hint
            }
            _ => String::new(),
        };
        let list_head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.audit.events_section")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .truncate()
                    .child(selection_hint),
            );

        let table_head = div()
            .flex()
            .items_center()
            .h(px(28.0))
            .bg(rgb(theme().bg2))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(theme().line))
            .child(header_bar())
            .child(header_gutter())
            .child(fixed_cell(header_cell(i18n::t("app.col.time"), None), W_TIME))
            .child(header_cell(i18n::t("app.col.instance"), None))
            .child(header_cell(i18n::t("app.col.database"), None))
            .child(header_cell(i18n::t("app.col.category"), Some(W_CAT)))
            .child(header_cell(i18n::t("app.col.action"), Some(W_ACTION)))
            .child(header_cell(i18n::t("app.col.principal"), None))
            .child(header_cell(i18n::t("app.col.result"), Some(W_OUTCOME)))
            .child(header_cell(i18n::t("app.col.client_host"), Some(W_HOST)));

        let mut rows: Vec<AnyElement> = Vec::new();
        let grouped_mode = self.filters.grouped;
        for (index, item) in events.items.iter().enumerate() {
            let event = &item.event;
            let is_selected = index == selected;
            let is_expanded = expanded == Some(event.id.as_str());
            let group_expanded = grouped_mode && group_is_expanded(&self.expanded_groups, item);
            let has_group_control = group_has_expand_control(item, grouped_mode);
            let child_count = item.child_count();
            let group_key = audit_group_key(item).to_string();
            let mut time_content = div().flex().items_center().gap(px(3.0));
            if has_group_control {
                let tip = group_toggle_tip(group_expanded, child_count);
                let toggle_key = group_key.clone();
                time_content = time_content.child(
                    div()
                        .id(SharedString::from(format!("group-toggle-{}", event.id)))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .cursor_pointer()
                        .tooltip(sidebar::tooltip(tip))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_group_expanded(toggle_key.clone(), cx);
                        }))
                        .child(
                            div()
                                .text_size(px(9.0))
                                .text_color(rgb(theme().muted))
                                .child(if group_expanded { "▾" } else { "▸" }),
                        )
                        .child(
                            div()
                                .min_w(px(12.0))
                                .px(px(2.0))
                                .rounded_sm()
                                .bg(rgb(theme().bg3))
                                .text_size(px(9.0))
                                .text_color(rgb(theme().muted))
                                .child(child_count.to_string()),
                        ),
                );
            }
            if shows_split_marker(item.split_part) {
                time_content = time_content.child(split_part_marker(&event.id));
            }
            if let Some(warning) = group_link_warning(&item.group_link) {
                time_content = time_content.child(group_link_marker(&event.id, warning));
            }
            time_content = time_content.child(
                div()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(format::format_relative(&event.occurred_at, now)),
            );
            let time_cell = fixed_cell(
                div()
                    .flex()
                    .items_center()
                    .px(px(6.0))
                    .overflow_hidden()
                    .child(time_content),
                W_TIME,
            );
            let row = selectable_row(format!("event-row-{}", event.id), is_selected)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.click_row(View::Audit, index, cx);
                }))
                .child(row_bar(is_selected))
                .child(row_gutter(is_selected))
                .child(with_tip(
                    time_cell,
                    format!("ev-time-{}", event.id),
                    &format::format_exact(&event.occurred_at),
                ))
                .child(with_tip(
                    cell_text(&event.instance_id, theme().muted, None, false, 11.0),
                    format!("ev-inst-{}", event.id),
                    &event.instance_id,
                ))
                .child(match &event.database_name {
                    Some(database) => with_tip(
                        cell_text(database, theme().muted, None, false, 11.0),
                        format!("ev-db-{}", event.id),
                        database,
                    ),
                    None => with_tip(
                        cell_text(
                            i18n::t("app.audit.server"),
                            theme().faint,
                            None,
                            false,
                            11.0,
                        ),
                        format!("ev-db-{}", event.id),
                        i18n::t("app.audit.server"),
                    ),
                })
                .child(category_cell(event, Some(W_CAT)))
                .child(with_tip(
                    cell_text(&event.action, theme().text, Some(W_ACTION), true, 11.0),
                    format!("ev-action-{}", event.id),
                    &event.action,
                ))
                .child(with_tip(
                    cell_text(&event.principal, theme().text, None, false, 11.0),
                    format!("ev-principal-{}", event.id),
                    &event.principal,
                ))
                .child(outcome_query_cell(event, Some(W_OUTCOME)))
                .child(with_tip(
                    cell_text(
                        event.client_host.as_deref().unwrap_or("—"),
                        theme().faint,
                        Some(W_HOST),
                        false,
                        11.0,
                    ),
                    format!("ev-host-{}", event.id),
                    event.client_host.as_deref().unwrap_or("—"),
                ));
            rows.push(row.into_any_element());
            if is_expanded {
                rows.push(
                    render_event_detail(
                        event,
                        self.event_detail
                            .as_ref()
                            .filter(|state| state.id == event.id),
                        now,
                        &self.detail_scroll,
                        self.can_mutate(),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            if group_expanded {
                for child in &item.children {
                    let child_event = &child.event;
                    let child_open = expanded == Some(child_event.id.as_str());
                    let child_click_id = child_event.id.clone();
                    let child_time = {
                        let mut content = div().flex().items_center().gap(px(3.0));
                        content = content.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().faint))
                                .child("↳"),
                        );
                        if shows_split_marker(child.split_part) {
                            content = content.child(split_part_marker(&child_event.id));
                        }
                        if let Some(warning) = group_link_warning(&child.group_link) {
                            content = content.child(group_link_marker(&child_event.id, warning));
                        }
                        content = content.child(
                            div()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().muted))
                                .child(format::format_relative(&child_event.occurred_at, now)),
                        );
                        fixed_cell(
                            div()
                                .flex()
                                .items_center()
                                .pl(px(10.0))
                                .pr(px(6.0))
                                .overflow_hidden()
                                .child(content),
                            W_TIME,
                        )
                    };
                    let statement_text = child
                        .statement
                        .as_deref()
                        .map(|text| statement_preview(statement_body(text)))
                        .unwrap_or_else(|| "—".to_string());
                    let child_row =
                        selectable_row(format!("event-child-row-{}", child_event.id), child_open)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.click_child_event(child_click_id.clone(), index, cx);
                            }))
                            .child(row_bar(child_open))
                            .child(row_gutter(child_open))
                            .child(with_tip(
                                child_time,
                                format!("ev-child-time-{}", child_event.id),
                                &format::format_exact(&child_event.occurred_at),
                            ))
                            .child(category_cell(child_event, Some(W_CAT)))
                            .child(with_tip(
                                cell_text(
                                    &child_event.action,
                                    theme().text,
                                    Some(W_ACTION),
                                    true,
                                    10.5,
                                ),
                                format!("ev-child-action-{}", child_event.id),
                                &child_event.action,
                            ))
                            .child(with_tip(
                                cell_text(
                                    &child_event.principal,
                                    theme().text,
                                    None,
                                    false,
                                    10.5,
                                ),
                                format!("ev-child-principal-{}", child_event.id),
                                &child_event.principal,
                            ))
                            .child(with_tip(
                                cell_text(
                                    child_event.object_name.as_deref().unwrap_or("—"),
                                    theme().muted,
                                    None,
                                    false,
                                    10.5,
                                ),
                                format!("ev-child-object-{}", child_event.id),
                                child_event.object_name.as_deref().unwrap_or("—"),
                            ))
                            .child(outcome_query_cell(child_event, Some(W_OUTCOME)))
                            .child(with_tip(
                                div()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .px(px(6.0))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(rgb(theme().muted))
                                            .child(statement_text.clone()),
                                    ),
                                format!("ev-child-stmt-{}", child_event.id),
                                &statement_text,
                            ));
                    rows.push(child_row.into_any_element());
                    if child_open {
                        rows.push(
                            render_event_detail(
                                child_event,
                                self.event_detail
                                    .as_ref()
                                    .filter(|state| state.id == child_event.id),
                                now,
                                &self.detail_scroll,
                                self.can_mutate(),
                                cx,
                            )
                            .into_any_element(),
                        );
                    }
                }
                if let Some(notice) =
                    children_truncated_notice(item.children.len(), item.child_count())
                {
                    rows.push(
                        div()
                            .flex()
                            .items_center()
                            .h(px(24.0))
                            .bg(rgb(theme().bg2))
                            .border_b_1()
                            .border_color(rgb(theme().line))
                            .child(row_bar(false))
                            .child(div().flex_none().w(px(W_GUTTER)))
                            .child(
                                div()
                                    .pl(px(10.0))
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme().warn))
                                    .child(notice),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        let mut scroll = div()
            .id("events-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Audit.index()]);
        if events.items.is_empty() {
            scroll = scroll.child(self.empty_events());
        } else {
            scroll = scroll.children(rows);
        }

        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(self.render_archived_banner(cx))
            .child(header)
            .when(self.archive.consult.session().is_none(), |view| {
                view.child(overview_row)
            })
            .child(filter_row)
            .child(label_note)
            .child(tabs_row);
        if self.evidence.is_open() {
            content = content.child(self.render_evidence_panel(cx));
        }
        if let Some(notice) = audit_scan_capped_notice(events) {
            content = content.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .bg(rgb(theme().bg2))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().warn))
                    .child("ℹ")
                    .child(div().min_w_0().child(notice)),
            );
        }
        content
            .child(list_head)
            .child(table_head)
            .child(scroll)
    }

    fn empty_events(&self) -> Div {
        if self.filters.is_empty() {
            empty_state(
                i18n::t("app.audit.empty_title"),
                i18n::t("app.audit.empty_detail"),
            )
        } else {
            empty_state(
                i18n::t("app.audit.no_match_title"),
                i18n::t("app.audit.no_match_detail"),
            )
        }
    }

    fn render_instances(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let instances = &snapshot.instances;
        let subtitle = match &self.filters.instance {
            Some(instance) => i18n::t_fmt(
                "app.instances.subtitle_filter",
                &[
                    ("count", &instances.len().to_string()),
                    ("instance", instance),
                ],
            ),
            None => i18n::t_fmt(
                "app.instances.subtitle_registered",
                &[("count", &instances.len().to_string())],
            ),
        };
        let header = view_header(
            i18n::t("app.instances.title"),
            subtitle,
            i18n::t("app.instances.hint"),
        );
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(
                gated_button(
                    self.can_mutate(),
                    "instances-add",
                    i18n::t("app.instances.add"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_add_server_form(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "instances-edit",
                    i18n::t("app.instances.edit"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.edit_selected_instance(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "instances-prepare",
                    i18n::t("app.instances.prepare"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.ask_prepare_os(cx))),
            )
            .child(
                action_button("instances-scripts", i18n::t("app.instances.scripts"), theme().text)
                    .on_click(cx.listener(|this, _, _, cx| this.open_scripts(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "instances-certificates",
                    i18n::t("app.instances.certificates"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_certificates(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "instances-revoke",
                    i18n::t("app.instances.revoke"),
                    theme().danger,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_revoke_form(cx))),
            );
        let table_head = table_head(&[
            (i18n::t("app.col.instance"), None),
            (i18n::t("app.col.engine"), Some(78.0)),
            (i18n::t("app.col.host_port"), Some(136.0)),
            (i18n::t("app.col.environment"), Some(90.0)),
            (i18n::t("app.col.events"), Some(64.0)),
            (i18n::t("app.col.last_event"), Some(98.0)),
            (i18n::t("app.col.agent"), Some(132.0)),
            (i18n::t("app.col.revoked"), Some(W_REVOKED)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if instances.is_empty() {
            rows.push(
                empty_state(
                    i18n::t("app.instances.empty_title"),
                    i18n::t("app.instances.empty_detail"),
                )
                .into_any_element(),
            );
        } else {
            for (index, instance) in instances.iter().enumerate() {
                let is_selected = index == selected;
                let agent_version = agent_version_for_instance(&snapshot.agents, &instance.id);
                rows.push(
                    selectable_row(format!("instance-row-{}", instance.id), is_selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.click_row(View::Instances, index, cx);
                        }))
                        .child(row_bar(is_selected))
                        .child(row_gutter(is_selected))
                        .child(cell_text(&instance.id, theme().text, None, true, 11.0))
                        .child(cell_text(
                            non_empty(&instance.engine),
                            theme().muted,
                            Some(78.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &host_label(instance),
                            theme().muted,
                            Some(136.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            non_empty(&instance.environment),
                            theme().muted,
                            Some(90.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &format::format_count(instance.event_count),
                            theme().faint,
                            Some(64.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &relative_or_dash(instance.last_event_at.as_deref(), now),
                            theme().muted,
                            Some(98.0),
                            false,
                            11.0,
                        ))
                        .child(instance_agent_cell(
                            instance,
                            agent_version,
                            now,
                            Some(132.0),
                        ))
                        .child(revoked_cell(
                            instance.revoked,
                            instance.revoked_at.as_deref(),
                            now,
                            Some(W_REVOKED),
                        ))
                        .into_any_element(),
                );
            }
        }
        let scroll = div()
            .id("instances-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Instances.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(actions)
            .child(table_head)
            .child(scroll)
    }

    fn render_databases(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_table_tracking(snapshot, now, cx)
    }

    fn render_agents(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let agents = health_view::filter_agents(&snapshot.agents, self.agents_filter.as_deref());
        let online = agents.iter().filter(|agent| agent.online).count();
        let updates = agents.iter().filter(|agent| agent.update_available).count();
        let subtitle = if updates > 0 {
            let suffix = if updates == 1 {
                ""
            } else {
                i18n::t("app.agents.plural_suffix")
            };
            i18n::t_fmt(
                "app.agents.subtitle_updates",
                &[
                    ("count", &agents.len().to_string()),
                    ("online", &online.to_string()),
                    ("updates", &updates.to_string()),
                    ("suffix", suffix),
                ],
            )
        } else {
            i18n::t_fmt(
                "app.agents.subtitle",
                &[
                    ("count", &agents.len().to_string()),
                    ("online", &online.to_string()),
                ],
            )
        };
        let subtitle = match &self.agents_filter {
            Some(instance) => i18n::t_fmt(
                "app.agents.subtitle_filter",
                &[("instance", instance), ("subtitle", &subtitle)],
            ),
            None => subtitle,
        };
        let header = view_header(
            i18n::t("app.agents.title"),
            subtitle,
            i18n::t("app.agents.hint"),
        );
        let remote = self.remote_supported == Some(true);
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(
                gated_button(
                    self.can_mutate(),
                    "agents-certificates",
                    i18n::t("app.instances.certificates"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_certificates(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "agents-revoke",
                    i18n::t("app.instances.revoke"),
                    theme().danger,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_revoke_form(cx))),
            )
            .children((remote && self.can_mutate()).then(|| {
                action_button("agents-restart", i18n::t("app.agents.restart"), theme().text).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.open_remote_selected(Some(remote_view::RemoteAction::Restart), cx)
                    }),
                )
            }))
            .children((remote && self.can_mutate()).then(|| {
                action_button("agents-read", i18n::t("app.agents.read"), theme().text).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.open_remote_selected(
                            Some(remote_view::RemoteAction::ReadInventory),
                            cx,
                        )
                    }),
                )
            }))
            .children(remote.then(|| {
                action_button("agents-orders", i18n::t("app.agents.orders"), theme().text)
                    .on_click(cx.listener(|this, _, _, cx| this.open_remote_selected(None, cx)))
            }));
        let table_head = table_head_actions(
            &[
                (i18n::t("app.col.agent"), None),
                (i18n::t("app.col.instance"), None),
                (i18n::t("app.col.status"), Some(88.0)),
                (i18n::t("app.col.health"), Some(W_HEALTH)),
                (i18n::t("app.col.last_seen"), Some(96.0)),
                (i18n::t("app.col.version"), Some(78.0)),
                (i18n::t("app.col.revoked"), Some(W_REVOKED)),
            ],
            &[(i18n::t("app.col.update"), AGENT_UPDATE_WIDTH)],
        );
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if agents.is_empty() {
            rows.push(
                empty_state(
                    i18n::t("app.agents.empty_title"),
                    i18n::t("app.agents.empty_detail"),
                )
                .into_any_element(),
            );
        } else {
            for (index, agent) in agents.iter().enumerate() {
                let is_selected = index == selected;
                let update_state = self
                    .agent_updates
                    .get(&agent.id)
                    .cloned()
                    .unwrap_or_default();
                let row = agent_row(
                    agent,
                    &update_state,
                    index,
                    is_selected,
                    now,
                    self.can_mutate(),
                    cx,
                );
                // One scroll child per agent: keyboard selection counts them.
                rows.push(match remote_view::update_wait_line(agent) {
                    Some(wait) => div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .child(row)
                        .child(
                            div()
                                .px(px(34.0))
                                .py(px(4.0))
                                .border_b_1()
                                .border_color(rgb(theme().line))
                                .text_size(px(10.5))
                                .text_color(rgb(theme().warn))
                                .whitespace_normal()
                                .child(wait),
                        )
                        .into_any_element(),
                    None => row,
                });
                if self.expanded_agent.as_deref() == Some(agent.id.as_str()) {
                    rows.push(
                        health_view::render_agent_detail(
                            agent,
                            now,
                            self.coverage_uncovered_only,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        let scroll = div()
            .id("agents-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Agents.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(actions)
            .child(table_head)
            .child(scroll)
    }

    fn render_alarms(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let alarms = &snapshot.alarms;
        let header = view_header(
            i18n::t("app.alarms.title"),
            i18n::t_fmt(
                "app.alarms.subtitle",
                &[
                    ("incidents", &alarms.incidents.len().to_string()),
                    ("rules", &alarms.rules.len().to_string()),
                ],
            ),
            i18n::t("app.alarms.hint"),
        );
        let in_incidents = self.alarm_pane == AlarmPane::Incidents;
        let incidents = self.incidents_for_display();
        let sel_incident =
            self.selected[View::Alarms.index()].min(incidents.len().saturating_sub(1));
        let sel_rule = self.selected[6].min(alarms.rules.len().saturating_sub(1));
        let recommended_tab = self.recommended_tab(cx);
        let actions_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .pb(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(self.render_pane_tab(
                        "alarm-pane-incidents",
                        i18n::t("app.alarms.tab_incidents"),
                        AlarmPane::Incidents,
                        in_incidents,
                        cx,
                    ))
                    .child(self.render_pane_tab(
                        "alarm-pane-rules",
                        i18n::t("app.alarms.tab_rules"),
                        AlarmPane::Rules,
                        self.alarm_pane == AlarmPane::Rules,
                        cx,
                    ))
                    .children(recommended_tab)
                    .child(self.render_pane_tab(
                        "alarm-pane-maintenance",
                        i18n::t("maintenance.tab"),
                        AlarmPane::Maintenance,
                        self.alarm_pane == AlarmPane::Maintenance,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        gated_button(
                            self.can_mutate(),
                            "alarms-new-rule",
                            i18n::t("app.alarms.new_rule"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_rule_form(cx))),
                    )
                    .child(
                        gated_button(
                            self.can_mutate(),
                            "alarms-template",
                            i18n::t("app.alarms.template"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.create_template_rule(cx))),
                    ),
            );
        let incident_filters = in_incidents.then(|| {
            let rule_label = self
                .incident_rule_filter
                .as_ref()
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| i18n::t("app.picker.all_rules").to_string());
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pb(px(4.0))
                .child(self.render_filter_control(
                    "alarms-rule-filter",
                    i18n::t("app.alarms.filter_rule"),
                    rule_label,
                    Picker::IncidentRule,
                    self.incident_rule_filter.is_some(),
                    cx,
                ))
                .child(self.render_filter_control(
                    "alarms-status",
                    i18n::t("app.alarms.filter_status"),
                    self.incident_status.label().to_string(),
                    Picker::IncidentStatus,
                    self.incident_status != IncidentStatus::default(),
                    cx,
                ))
        });

        let mut incident_rows: Vec<AnyElement> = Vec::new();
        if self.alarm_incidents_loading && incidents.is_empty() {
            incident_rows.push(
                div()
                    .py(px(12.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("app.alarms.loading_incidents"))
                    .into_any_element(),
            );
        } else if incidents.is_empty() {
            if self.incident_rule_filter.is_some() {
                incident_rows.push(
                    empty_state(
                        i18n::t("app.alarms.rule_empty_title"),
                        i18n::t("app.alarms.rule_empty_detail"),
                    )
                    .into_any_element(),
                );
            } else if self.incident_status == IncidentStatus::Active {
                incident_rows.push(
                    empty_state(
                        i18n::t("app.alarms.no_open_title"),
                        i18n::t("app.alarms.no_open_detail"),
                    )
                        .into_any_element(),
                );
            } else {
                incident_rows.push(
                    empty_state(
                        i18n::t("app.alarms.no_incidents_title"),
                        i18n::t("app.alarms.no_incidents_detail"),
                    )
                        .into_any_element(),
                );
            }
        }
        for (index, incident) in incidents.iter().enumerate() {
            let is_selected = in_incidents && index == sel_incident;
            let status_color = match incident.status.as_str() {
                "open" => theme().danger,
                "ack" => theme().warn,
                _ => theme().success,
            };
            incident_rows.push(
                selectable_row(format!("incident-row-{}", incident.id), is_selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                        this.open_selected_incident(cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(
                        &incident.rule_name,
                        theme().text,
                        None,
                        true,
                        11.0,
                    ))
                    .child(cell_text(
                        &incident.group_key,
                        theme().muted,
                        None,
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &format::format_count(incident.event_count),
                        theme().faint,
                        Some(64.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.opened_at.as_deref(), now),
                        theme().muted,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.last_event_at.as_deref(), now),
                        theme().muted,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(status_cell(
                        incident_status_label(&incident.status),
                        status_color,
                        Some(88.0),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .w(px(actions_width(&incident_action_labels())))
                            .child(
                                gated_button(
                                    self.can_mutate(),
                                    SharedString::from(format!("incident-ack-{}", incident.id)),
                                    i18n::t("app.incident.ack_lower"),
                                    theme().success,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                                        this.incident_action("ack", cx);
                                    },
                                )),
                            )
                            .child(
                                gated_button(
                                    self.can_mutate(),
                                    SharedString::from(format!("incident-resolve-{}", incident.id)),
                                    i18n::t("app.incident.resolve_lower"),
                                    theme().accent,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                                        this.incident_action("resolve", cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let mut rule_rows: Vec<AnyElement> = Vec::new();
        if alarms.rules.is_empty() {
            rule_rows.push(
                empty_state(
                    i18n::t("app.alarms.no_rules_title"),
                    i18n::t("app.alarms.no_rules_detail"),
                )
                .into_any_element(),
            );
        }
        for (index, rule) in alarms.rules.iter().enumerate() {
            let is_selected = !in_incidents && index == sel_rule;
            let pending_delete = self.confirm_delete.as_deref() == Some(rule.id.as_str());
            let group_by = if rule.group_by.is_empty() {
                "—".to_string()
            } else {
                rule.group_by.join(", ")
            };
            rule_rows.push(
                selectable_row(format!("rule-row-{}", rule.id), is_selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(
                        &rule.name,
                        if pending_delete {
                            theme().warn
                        } else {
                            theme().text
                        },
                        None,
                        true,
                        11.0,
                    ))
                    .child(cell_text(
                        &rule_condition_summary(rule, &format::zone_label()),
                        theme().muted,
                        None,
                        false,
                        11.0,
                    ))
                    .child(cell_text(&group_by, theme().muted, None, false, 11.0))
                    .child(cell_text(
                        &format::format_threshold(rule.threshold, rule.window_seconds),
                        theme().text,
                        Some(100.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &rule_channel_summary(rule),
                        theme().muted,
                        Some(170.0),
                        false,
                        11.0,
                    ))
                    .child(if rule.enabled {
                        status_cell(
                            i18n::t("app.rule.state_enabled"),
                            theme().success,
                            Some(88.0),
                        )
                    } else {
                        status_cell(
                            i18n::t("app.rule.state_disabled"),
                            theme().faint,
                            Some(88.0),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .w(px(actions_width(&rule_action_labels())))
                            .child(
                                gated_button(
                                    self.can_mutate(),
                                    SharedString::from(format!("rule-edit-{}", rule.id)),
                                    i18n::t("app.rule.edit_action"),
                                    theme().text,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                                        this.edit_rule(cx);
                                    },
                                )),
                            )
                            .child(
                                gated_button(
                                    self.can_mutate(),
                                    SharedString::from(format!("rule-toggle-{}", rule.id)),
                                    if rule.enabled {
                                        i18n::t("app.rule.disable_action")
                                    } else {
                                        i18n::t("app.rule.enable_action")
                                    },
                                    theme().text,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                                        this.toggle_rule(cx);
                                    },
                                )),
                            )
                            .child(
                                gated_button(
                                    self.can_mutate(),
                                    SharedString::from(format!("rule-delete-{}", rule.id)),
                                    if pending_delete {
                                        i18n::t("app.rule.confirm_delete")
                                    } else {
                                        i18n::t("app.rule.delete_action")
                                    },
                                    if pending_delete {
                                        theme().warn
                                    } else {
                                        theme().danger
                                    },
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                                        this.delete_rule(cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(actions_row);
        if self.alarm_pane == AlarmPane::Maintenance {
            return column.child(self.render_maintenance(snapshot, now, cx));
        }
        if self.alarm_pane == AlarmPane::Recommended {
            return column.child(self.render_recommended(now, cx));
        }
        if let Some(filters) = incident_filters {
            column = column.child(filters);
        }
        if let Some((_, rule_name)) = &self.incident_rule_filter {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().accent))
                            .child(i18n::t_fmt(
                                "app.alarms.filter_rule_active",
                                &[("rule_name", rule_name)],
                            )),
                    )
                    .child(
                        action_button(
                            "alarms-clear-rule-filter",
                            i18n::t("app.alarms.clear_rule_filter"),
                            theme().muted,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.clear_incident_rule_filter(cx)),
                        ),
                    ),
            );
        }
        if let Some(error) = &alarms.error {
            column = column.child(
                div()
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt("app.alarms.error", &[("error", error)])),
            );
        }
        if let Some(error) = &self.alarm_incidents_error {
            column = column.child(
                div()
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt(
                        "app.alarms.incidents_error",
                        &[("error", error)],
                    )),
            );
        }
        let incidents_scroll = div()
            .id("incidents-scroll")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Alarms.index()])
            .children(incident_rows);
        // With the detail open the list shrinks so the panel fits at 900x600.
        let incidents_scroll = if self.incident_panel_open() {
            incidents_scroll.flex_none().max_h(px(112.0))
        } else {
            incidents_scroll.flex_1()
        };
        let incidents_title = i18n::t_fmt(
            "app.incidents.title",
            &[("status", self.incident_status.label())],
        );
        column = column
            .child(section_label(
                &incidents_title,
                in_incidents,
                i18n::t("app.incidents.hint"),
            ))
            .child(table_head_actions(
                &[
                    (i18n::t("app.col.rule"), None),
                    (i18n::t("app.col.group_key"), None),
                    (i18n::t("app.col.events"), Some(64.0)),
                    (i18n::t("app.col.opened"), Some(98.0)),
                    (i18n::t("app.col.last_event"), Some(98.0)),
                    (i18n::t("app.col.status"), Some(88.0)),
                ],
                &[(
                    i18n::t("app.col.actions"),
                    actions_width(&incident_action_labels()),
                )],
            ))
            .child(incidents_scroll);
        if self.incident_panel_open() {
            if let Some(panel) = self.render_incident_panel(now, cx) {
                return column.child(panel);
            }
        }
        column = column.child(section_label(
            i18n::t("app.rules.title"),
            !in_incidents,
            i18n::t("app.rules.hint"),
        ));
        let selected_rule_label = alarms
            .rules
            .get(sel_rule)
            .map(|rule| i18n::t_fmt("app.rules.selected", &[("name", &rule.name)]))
            .unwrap_or_else(|| i18n::t("app.rules.none_selected").to_string());
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pb(px(4.0))
                .child(
                    action_button("rule-events", i18n::t("app.rules.events"), theme().text)
                        .on_click(cx.listener(|this, _, _, cx| this.open_rule_events(cx))),
                )
                .child(
                    action_button("rule-incidents", i18n::t("app.rules.incidents"), theme().text)
                        .on_click(cx.listener(|this, _, _, cx| this.open_rule_incidents(cx))),
                )
                .child(
                    action_button("rule-preview", i18n::t("app.rules.preview"), theme().text)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_rule_preview(cx))),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .truncate()
                        .child(selected_rule_label),
                ),
        );
        if let Some(rule) = self.selected_rule() {
            let conditions = rule.conditions.texts(&format::zone_label());
            if !conditions.is_empty() {
                column = column.child(note_line(
                    i18n::t_fmt(
                        "app.alarms.condition",
                        &[("conditions", &conditions.join(" · "))],
                    ),
                    theme().warn,
                ));
            }
        }
        if let Some(saved) = &self.saved_preview {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme().accent))
                                    .child(i18n::t_fmt(
                                        "app.alarms.preview_saved",
                                        &[("rule", &saved.rule_name)],
                                    )),
                            )
                            .child(
                                action_button(
                                    "saved-preview-close",
                                    i18n::t("app.common.close_esc"),
                                    theme().muted,
                                )
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.close_saved_preview(cx)),
                                    ),
                            ),
                    )
                    .child(render_preview_panel(
                        &saved.state,
                        PreviewKind::Saved,
                        now,
                        cx,
                    )),
            );
        }
        column
            .child(table_head_actions(
                &[
                    (i18n::t("app.col.name"), None),
                    (i18n::t("app.col.filter"), None),
                    (i18n::t("app.col.group_by"), None),
                    (i18n::t("app.col.threshold"), Some(100.0)),
                    (i18n::t("app.col.channel"), Some(170.0)),
                    (i18n::t("app.col.enabled"), Some(88.0)),
                ],
                &[(
                    i18n::t("app.col.actions"),
                    actions_width(&rule_action_labels()),
                )],
            ))
            .child(
                div()
                    .id("rules-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll[6])
                    .children(rule_rows),
            )
    }

    fn render_theme_section(&self, cx: &mut Context<Self>) -> Div {
        let current = theme::current();
        dash_section(
            i18n::t("app.settings.theme_title"),
            i18n::t("app.settings.theme_hint").to_string(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(current.label()),
                )
                .child(
                    action_button(
                        "settings-theme-toggle",
                        theme_toggle_label(),
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
                ),
        )
    }

    fn render_language_section(&self, cx: &mut Context<Self>) -> Div {
        let current = i18n::current();
        let es_label = i18n::t("app.settings.language_es");
        let en_label = i18n::t("app.settings.language_en");
        let current_label = match current {
            i18n::Lang::Es => es_label,
            i18n::Lang::En => en_label,
        };
        dash_section(
            i18n::t("app.settings.language_title"),
            i18n::t("app.settings.language_hint").to_string(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t_fmt(
                            "app.settings.language_current",
                            &[("lang", current_label)],
                        )),
                )
                .child(
                    action_button(
                        "settings-language-es",
                        es_label,
                        if current == i18n::Lang::Es {
                            theme().accent
                        } else {
                            theme().muted
                        },
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_language(i18n::Lang::Es, cx)),
                    ),
                )
                .child(
                    action_button(
                        "settings-language-en",
                        en_label,
                        if current == i18n::Lang::En {
                            theme().accent
                        } else {
                            theme().muted
                        },
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_language(i18n::Lang::En, cx)),
                    ),
                ),
        )
    }

    fn render_settings(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let (availability, active) = self.settings_active();
        let subtitle = if self.storage_loading {
            i18n::t("app.settings.subtitle_loading").to_string()
        } else {
            i18n::t("app.settings.subtitle").to_string()
        };
        let shortcuts_open = self.settings_nav.shortcuts_open();
        let header = header_row(i18n::t("app.settings.title"), subtitle).child(
            action_button(
                "settings-shortcuts-button",
                i18n::t("app.settings.shortcuts_button"),
                if shortcuts_open {
                    theme().accent
                } else {
                    theme().muted
                },
            )
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.toggle_settings_shortcuts(cx);
            })),
        );
        let theme_section = self.render_theme_section(cx);
        let language_section = self.render_language_section(cx);
        let control_plane_section = dash_section(
            i18n::t("app.settings.control_plane_title"),
            i18n::t("app.settings.control_plane_hint").to_string(),
        )
        .child(self.render_server_fields(cx))
        .child(div().pt(px(6.0)).child(self.render_update_status(now, cx)));
        let root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header);
        if self.storage.is_none() {
            let error = self
                .storage_error
                .clone()
                .or_else(|| self.startup_error.clone());
            let status = match error {
                Some(error) => render_error_state(&error),
                None => div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .py(px(24.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme().text))
                            .child(i18n::t("app.settings.loading")),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t_fmt(
                                "app.settings.from",
                                &[("api_base", &self.api_base)],
                            )),
                    ),
            };
            let mut pane_content = div().flex().flex_col().gap(px(10.0));
            match active {
                settings_nav::SettingsSection::Appearance => {
                    pane_content = pane_content
                        .child(theme_section)
                        .child(language_section)
                        .child(status);
                }
                settings_nav::SettingsSection::Server => {
                    pane_content = pane_content
                        .child(control_plane_section)
                        .child(self.render_portal_tls_section(cx))
                        .child(status);
                }
                _ => {
                    pane_content = pane_content.child(status);
                }
            }
            return root.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(self.render_settings_nav(availability, active, cx))
                    .child(self.render_settings_pane(pane_content)),
            );
        }
        let storage = self
            .storage
            .as_ref()
            .expect("storage was checked before");
        let mut storage_section = dash_section(
            i18n::t("app.settings.storage_title"),
            i18n::t("app.settings.storage_hint").to_string(),
        );
        if storage.events == 0 {
            storage_section = storage_section.child(
                div()
                    .py(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.settings.no_storage_events")),
            );
        }
        storage_section = storage_section
            .child(settings_row(
                i18n::t("app.settings.db_size"),
                i18n::t_fmt(
                    "app.settings.db_size_value",
                    &[
                        (
                            "total",
                            &format::format_size(storage.db_bytes + storage.wal_bytes),
                        ),
                        ("db", &format::format_size(storage.db_bytes)),
                        ("wal", &format::format_size(storage.wal_bytes)),
                    ],
                ),
            ))
            .child(settings_row(
                i18n::t("app.settings.events"),
                format::format_count(storage.events),
            ))
            .child(settings_row(
                i18n::t("app.settings.oldest_event"),
                event_time_label(storage.oldest_event_at.as_deref(), now),
            ))
            .child(settings_row(
                i18n::t("app.settings.newest_event"),
                event_time_label(storage.newest_event_at.as_deref(), now),
            ))
            .child(settings_row(
                i18n::t("app.settings.search_index"),
                archive_model::index_status(
                    &storage.search_index_state,
                    storage.search_index_percent,
                )
                .text,
            ));
        if let Some(late) = archive_model::late_rows_text(storage.archive_late_rows) {
            storage_section = storage_section
                .child(settings_row(i18n::t("app.settings.archive_late"), late));
        }
        let focused = self.retention_focused;
        let retention_field = div()
            .id("settings-retention-field")
            .flex()
            .items_center()
            .h(px(30.0))
            .w(px(140.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if focused {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if focused {
                theme().selection
            } else {
                theme().bg2
            }))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(rgb(theme().text))
            .child(self.text_field(FieldId::Retention, "", cx))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                if this.deny_viewer(cx) {
                    return;
                }
                this.smtp.blur();
                this.archive.blur();
                this.channels.focused = false;
                this.ldap.blur();
                this.archive.blur();
                this.retention_focused = true;
                this.archive.blur();
                cx.notify();
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            });
        let retention_section = dash_section(
            i18n::t("app.settings.retention_title"),
            i18n::t("app.settings.retention_hint").to_string(),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t("app.settings.retention_label")),
                )
                .child(retention_field)
                .child(
                    gated_button(
                        self.can_mutate(),
                        "settings-save-retention",
                        i18n::t("app.common.save"),
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.submit_retention(cx))),
                ),
        )
        .child(
            div()
                .pt(px(6.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("app.settings.retention_note")),
        );
        let log_section = dash_section(
            i18n::t("app.settings.log_title"),
            i18n::t("app.settings.log_hint").to_string(),
        )
        .child(settings_row(
            i18n::t("app.settings.log_file"),
            logging::log_path().display().to_string(),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .child(
                    action_button(
                        "settings-log-folder",
                        i18n::t("app.settings.open_log_folder"),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_desktop_logs(logging::LogAction::OpenFolder, cx)
                    })),
                )
                .child(
                    action_button(
                        "settings-log-file",
                        i18n::t("app.settings.open_log_file"),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_desktop_logs(logging::LogAction::OpenFile, cx)
                    })),
                ),
        )
        .child(self.render_desktop_log_viewer(cx))
        .child(
            div()
                .pt(px(6.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("app.settings.log_rotation")),
        );
        let backup_section = dash_section(
            i18n::t("app.settings.backup_title"),
            i18n::t("app.settings.backup_hint").to_string(),
        )
        .child(
            action_button(
                "settings-backup",
                i18n::t("app.settings.download_backup"),
                theme().accent,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.open_backup_form(cx);
            })),
        )
        .children(self.render_backup_form(cx))
        .child(
            div()
                .pt(px(6.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().warn))
                .whitespace_normal()
                .child(i18n::t("app.settings.backup_warning")),
        );
        let mut pane_content = div().flex().flex_col().gap(px(10.0));
        if let Some(error) = &self.storage_error {
            pane_content = pane_content.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt("app.error.refresh", &[("error", error)])),
            );
        }
        let pane_content = match active {
            settings_nav::SettingsSection::Appearance => pane_content
                .child(theme_section)
                .child(language_section),
            settings_nav::SettingsSection::Server => pane_content
                .child(control_plane_section)
                .child(self.render_portal_tls_section(cx)),
            settings_nav::SettingsSection::StorageRetention => pane_content
                .child(storage_section)
                .child(retention_section),
            settings_nav::SettingsSection::TimeZone => {
                if let Some(section) = self.render_zone_section(now, cx) {
                    pane_content.child(section)
                } else {
                    pane_content
                }
            }
            settings_nav::SettingsSection::Archive => {
                pane_content.child(self.render_archive_section(cx))
            }
            settings_nav::SettingsSection::Logs => pane_content.child(log_section),
            settings_nav::SettingsSection::ManualBackup => pane_content.child(backup_section),
            settings_nav::SettingsSection::ScheduledBackups => {
                pane_content.child(self.render_backup_schedule_section(cx))
            }
            settings_nav::SettingsSection::Ldap => {
                pane_content.child(self.render_ldap_section(cx))
            }
            settings_nav::SettingsSection::Mfa => {
                pane_content.child(self.render_security_mfa_section(cx))
            }
            settings_nav::SettingsSection::Tokens => {
                pane_content.child(self.render_security_tokens_section(cx))
            }
            settings_nav::SettingsSection::Sessions => {
                pane_content.child(self.render_security_sessions_section(cx))
            }
            settings_nav::SettingsSection::Audit => {
                pane_content.child(self.render_security_audit_section(cx))
            }
            settings_nav::SettingsSection::Smtp => {
                pane_content.child(self.render_smtp_section(cx))
            }
            settings_nav::SettingsSection::Channels => {
                pane_content.child(self.render_channels_section(cx))
            }
            settings_nav::SettingsSection::Deliveries => {
                pane_content.child(self.render_deliveries_section(now, cx))
            }
            settings_nav::SettingsSection::HealthChannels => {
                pane_content.child(self.render_health_channels_section(cx))
            }
            settings_nav::SettingsSection::AdminOnly => {
                pane_content.child(self.render_admin_only_section())
            }
        };
        root.child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .gap(px(10.0))
                .child(self.render_settings_nav(availability, active, cx))
                .child(self.render_settings_pane(pane_content)),
        )
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(pending) = self.render_pending_exclude(cx) {
            return Some(pending);
        }
        if let Some(pending) = &self.pending_prepare {
            let instance_id = &pending.instance_id;
            let kind = pending.kind;
            let label_key = match kind {
                PrepareKind::Installer => "app.prepare.download_for",
                PrepareKind::Bundle => "app.prepare.bundle_for",
            };
            let windows_id = instance_id.clone();
            let linux_id = instance_id.clone();
            let bundle_id = instance_id.clone();
            let color = self
                .notice
                .as_ref()
                .map(|notice| notice.color)
                .unwrap_or(theme().accent);
            let bar = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .px(px(16.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .text_size(px(11.0))
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(color))
                        .child(i18n::t_fmt(label_key, &[("instance_id", instance_id)])),
                )
                .child(
                    action_button("prepare-windows", "Windows (w)", theme().text).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.prepare_agent(windows_id.clone(), "windows", kind, cx);
                        }),
                    ),
                )
                .child(
                    action_button("prepare-linux", "Linux (l)", theme().text).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.prepare_agent(linux_id.clone(), "linux", kind, cx);
                        }),
                    ),
                );
            let bar = if kind == PrepareKind::Installer {
                bar.child(
                    action_button(
                        "prepare-bundle",
                        i18n::t("app.prepare.bundle_action"),
                        theme().text,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_prepare_bundle_for(bundle_id.clone(), cx);
                    })),
                )
            } else {
                bar
            };
            return Some(
                bar.child(
                    action_button(
                        "prepare-cancel",
                        i18n::t("app.prepare.cancel"),
                        theme().muted,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_prepare = None;
                        this.notice = None;
                        cx.notify();
                    })),
                ),
            );
        }
        self.notice.as_ref().map(|notice| {
            div()
                .flex_none()
                .px(px(16.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .text_size(px(11.0))
                .text_color(rgb(notice.color))
                .truncate()
                .child(notice.text.clone())
        })
    }

    fn key_hints(&self) -> &'static str {
        if self.evidence.is_open() {
            return i18n::t("evidence.key_hints");
        }
        if self.revoke_form.is_some() {
            return i18n::t("app.hint.revoke");
        }
        if self.certificate_panel.is_some() {
            return i18n::t("app.hint.certificates");
        }
        if self.remote_open() {
            return i18n::t("app.hint.remote");
        }
        if self.form.is_some() {
            return i18n::t("app.hint.form");
        }
        if self.view == View::Noise && self.noise.form.is_some() {
            return i18n::t("app.hint.noise_form");
        }
        if self.view == View::Instances && self.scripts_open() {
            return i18n::t("app.hint.scripts");
        }
        if self.view == View::Settings && self.zone.focused {
            return i18n::t("app.hint.zone");
        }
        if self.view == View::Settings && self.channels.focused {
            return i18n::t("app.hint.channels");
        }
        if self.view == View::Settings && self.smtp.focused {
            return i18n::t("app.hint.smtp");
        }
        if self.view == View::Settings && self.ldap.focused {
            return i18n::t("app.hint.ldap");
        }
        if self.view == View::Databases {
            if self.tables.follow_form.is_some() {
                return i18n::t("app.hint.tables_follow");
            }
            if self.tables.procedure_form_focused() {
                return i18n::t("app.hint.tables_procedure");
            }
            if self.tables.open_database.is_some() {
                return i18n::t("app.hint.tables_open");
            }
            return i18n::t("app.hint.tables");
        }
        match self.view {
            View::Dashboard => i18n::t("app.hint.dashboard"),
            View::Audit => i18n::t("app.hint.audit"),
            View::Databases => i18n::t("app.hint.databases"),
            View::Agents => i18n::t("app.hint.agents"),
            View::Instances => i18n::t("app.hint.instances"),
            View::Noise => i18n::t("app.hint.noise"),
            View::Alarms => i18n::t("app.hint.alarms"),
            View::Settings => i18n::t("app.hint.settings"),
            View::Logs => i18n::t("app.hint.logs"),
            View::Reports => i18n::t("app.hint.reports"),
            View::Timeline => i18n::t("app.hint.timeline"),
            View::Integridad => i18n::t("app.hint.integrity"),
        }
    }

    fn render_status_bar(&self, now: SystemTime, cx: &mut Context<Self>) -> Div {
        let (dot_color, status) = connection_status(
            self.unauthorized,
            self.error.is_some(),
            self.snapshot.is_some(),
            self.loading,
        );
        let view = self.view.label().to_lowercase();
        let filters = self.filters_summary();
        let len = self.current_len();
        let row = if len == 0 {
            i18n::t("app.status.row_zero").to_string()
        } else {
            i18n::t_fmt(
                "app.status.row",
                &[
                    ("row", &(self.selected_index() + 1).to_string()),
                    ("total", &len.to_string()),
                ],
            )
        };
        let left = if self.view == View::Noise {
            self.noise.status_line()
        } else if self.view == View::Timeline {
            i18n::t_fmt(
                "app.status.view_timeline",
                &[
                    ("account", self.timeline.principal.trim()),
                    ("ip", self.timeline.client_host.trim()),
                    ("range", self.timeline.range.key()),
                    ("row", &row),
                ],
            )
        } else if self.view == View::Dashboard {
            i18n::t_fmt(
                "app.status.view_dashboard",
                &[
                    ("pane", self.dashboard_pane.label()),
                    ("range", self.dashboard_range.key()),
                    (
                        "instance",
                        self.dashboard_instance
                            .as_deref()
                            .unwrap_or(i18n::t("app.picker.all")),
                    ),
                ],
            )
        } else if self.view == View::Settings {
            i18n::t("app.status.view_settings").to_string()
        } else if self.view == View::Logs {
            format!("{} · {row}", self.logs.status_line())
        } else if self.view == View::Reports {
            format!("{} · {row}", self.reports.status_line())
        } else if self.view == View::Integridad {
            format!("{} · {row}", self.integrity.status_line())
        } else if self.view == View::Databases {
            format!(
                "{} · {row}",
                self.tables.status_line(
                    self.snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.databases.as_slice())
                        .unwrap_or(&[])
                )
            )
        } else {
            i18n::t_fmt(
                "app.status.view",
                &[("view", &view), ("filters", &filters), ("row", &row)],
            )
        };
        // Every other view shows its hints in its header; these two do not.
        let left = if matches!(self.view, View::Dashboard | View::Audit) {
            format!("{left} · {}", self.key_hints())
        } else {
            left
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(26.0))
            .px(px(16.0))
            .bg(rgb(theme().bg2))
            .border_t_1()
            .border_color(rgb(theme().line2))
            .text_size(px(10.5))
            // Dot + state are direct, non-shrinking children of the bar.
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(rgb(theme().text))
                            .child(status),
                    ),
            )
            // URL and view text truncate inside their own box.
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_shrink(1.0)
                            .min_w_0()
                            .max_w(px(240.0))
                            .truncate()
                            .text_color(rgb(theme().text))
                            .child(self.api_base.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme().muted))
                            .child(left),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(rgb(theme().muted))
                    // The zone of every time on screen; the reports name their
                    // own.
                    .when(self.view != View::Reports, |bar| {
                        bar.child(i18n::t_fmt(
                            "app.status.hours",
                            &[("zone", &format::zone_label())],
                        ))
                    })
                    .children(self.render_health_status(cx))
                    .children(self.render_stream_status())
                    .child(format::format_freshness(self.last_updated, now))
                    .child(
                        action_button("status-refresh", "↻ r", theme().text)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
    }
}

impl Render for ControlPlane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.needs_login() {
            self.security.reset();
        }
        let now = Utc::now();
        let system_now = SystemTime::now();
        let bar = titlebar::titlebar(
            i18n::t("app.titlebar"),
            true,
            window,
            |window, _| window.remove_window(),
        );
        let mut content = div()
            .relative()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(self.render_sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_main(now, cx))
                    .children(self.render_notice(cx))
                    .child(self.render_status_bar(system_now, cx)),
            );
        if self.needs_login() {
            self.palette.close();
            self.settings_nav.close_shortcuts();
            content = self.render_login_screen(cx);
        } else {
            content = content
                .children(self.render_toasts(cx))
                .children(self.render_notes(cx))
                .children(self.render_palette(cx))
                .children(self.render_settings_shortcuts_dialog(cx));
        }
        let mut body = div()
            .id("root")
            .key_context("sql-audit")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.search_focused {
                        this.search_focused = false;
                        cx.notify();
                    }
                    if this.logs.search_focused {
                        this.logs.search_focused = false;
                        cx.notify();
                    }
                    if this.statement_focused {
                        this.statement_focused = false;
                        cx.notify();
                    }
                    if this.desktop_log.focused {
                        this.desktop_log.blur();
                        cx.notify();
                    }
                    if this.label_focused {
                        this.label_focused = false;
                        this.statement_focused = false;
                        cx.notify();
                    }
                    if this.view == View::Timeline
                        && this.timeline.focus != timeline_view::TimelineFocus::List
                    {
                        this.timeline.focus = timeline_view::TimelineFocus::List;
                        cx.notify();
                    }
                    if this.noise.filter_focused {
                        this.noise.filter_focused = false;
                        cx.notify();
                    }
                    if this.tables.search_is_focused() {
                        this.tables.blur_search();
                        cx.notify();
                    }
                    if this.zone.focused {
                        this.zone.focused = false;
                        cx.notify();
                    }
                    if this.server.focused.is_some() {
                        this.server.blur();
                        cx.notify();
                    }
                    if this.portal_tls.focused.is_some() {
                        this.portal_tls.blur();
                        cx.notify();
                    }
                    if this.evidence.focused {
                        this.evidence.focused = false;
                        cx.notify();
                    }
                    if this.smtp.focused
                        || this.ldap.focused
                        || this.channels.focused
                        || this.archive.focused
                    {
                        this.smtp.blur();
                        this.archive.blur();
                        this.channels.focused = false;
                        this.ldap.blur();
                        this.archive.blur();
                        cx.notify();
                    }
                }),
            )
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme().bg))
            .text_color(rgb(theme().text))
            .font_family(MONO)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(bar)
            .child(content);
        if self.dropdown.is_open() {
            body = body.child(
                div()
                    .id("dropdown-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.dropdown.close();
                            cx.notify();
                        }),
                    ),
            );
        }
        titlebar::frame(window, body)
    }
}

fn label_filter_value(draft: &str) -> Option<String> {
    let trimmed = draft.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LabelKeyAction {
    Ignored,
    Submit,
    ClearAndReload,
    LeaveField,
}

fn label_key_action(key: &str, held: bool, filled: bool) -> LabelKeyAction {
    if held {
        return LabelKeyAction::Ignored;
    }
    match key {
        "enter" => LabelKeyAction::Submit,
        "escape" if filled => LabelKeyAction::ClearAndReload,
        "escape" => LabelKeyAction::LeaveField,
        _ => LabelKeyAction::Ignored,
    }
}

fn filters_summary_text(filters: &Filters) -> String {
    let mut parts = Vec::new();
    if let Some(category) = &filters.category {
        parts.push(i18n::t_fmt(
            "app.filters.category",
            &[("category", category)],
        ));
    }
    let q = filters.q.trim();
    if !q.is_empty() {
        parts.push(i18n::t_fmt("app.filters.search", &[("q", q)]));
    }
    let statement_q = filters.statement_q.trim();
    if !statement_q.is_empty() {
        parts.push(i18n::t_fmt(
            "app.filters.statement",
            &[("statement", statement_q)],
        ));
    }
    if let Some((from, to)) = &filters.window {
        parts.push(i18n::t_fmt(
            "app.filters.window_exact",
            &[("from", from), ("to", to)],
        ));
    } else if filters.range != RangePreset::All {
        parts.push(i18n::t_fmt(
            "app.filters.window_range",
            &[("range", filters.range.key())],
        ));
    }
    if let Some(instance) = &filters.instance {
        parts.push(i18n::t_fmt(
            "app.filters.instance",
            &[("instance", instance)],
        ));
    }
    if let Some(database) = &filters.database {
        parts.push(i18n::t_fmt(
            "app.filters.database",
            &[("database", database)],
        ));
    }
    if let Some(object) = &filters.object {
        parts.push(i18n::t_fmt("app.filters.object", &[("object", object)]));
    }
    if let Some(principal) = &filters.principal {
        parts.push(format!("principal={principal}"));
    }
    if let Some(client_host) = &filters.client_host {
        parts.push(i18n::t_fmt(
            "app.filters.client_host",
            &[("client_host", client_host)],
        ));
    }
    if let Some(label) = &filters.label {
        let label = label.trim();
        if !label.is_empty() {
            parts.push(i18n::t_fmt("app.filters.label", &[("label", label)]));
        }
    }
    match filters.success {
        Some(true) => parts.push(i18n::t("app.filters.success").to_string()),
        Some(false) => parts.push(i18n::t("app.filters.failed").to_string()),
        None => {}
    }
    if filters.include_batches {
        parts.push(i18n::t("app.filters.include_batches").to_string());
    }
    if parts.is_empty() {
        i18n::t("app.filters.none").to_string()
    } else {
        parts.join(" · ")
    }
}

fn toggled_event_expansion(current: Option<&str>, target: &str) -> Option<String> {
    if current == Some(target) {
        None
    } else {
        Some(target.to_string())
    }
}

/// Expansion after a left click on an agent row: opens the clicked row's
/// detail, or closes it when that row was already selected and its detail open.
fn clicked_agent_expansion(
    was_selected: bool,
    current: Option<&str>,
    target: &str,
) -> Option<String> {
    if was_selected && current == Some(target) {
        None
    } else {
        Some(target.to_string())
    }
}

fn audit_row_offset(
    page: &api::AuditEventsResponse,
    expanded_groups: &HashSet<String>,
    expanded_event: Option<&str>,
    index: usize,
) -> usize {
    page.items
        .iter()
        .take(index)
        .map(|item| {
            let mut rows = 1;
            if expanded_event == Some(item.id.as_str()) {
                rows += 1;
            }
            if group_has_expand_control(item, true) && group_is_expanded(expanded_groups, item) {
                rows += item.children.len();
                rows += item
                    .children
                    .iter()
                    .filter(|child| expanded_event == Some(child.id.as_str()))
                    .count();
                if item.children_truncated {
                    rows += 1;
                }
            }
            rows
        })
        .sum()
}

fn audit_page_contains_event(page: &api::AuditEventsResponse, id: &str) -> bool {
    page.items
        .iter()
        .any(|item| item.id == id || item.children.iter().any(|child| child.id == id))
}

fn find_audit_event<'a>(page: &'a api::AuditEventsResponse, id: &str) -> Option<&'a Event> {
    for item in &page.items {
        if item.id == id {
            return Some(&item.event);
        }
        if let Some(child) = item.children.iter().find(|child| child.id == id) {
            return Some(&child.event);
        }
    }
    None
}

fn audit_scan_capped_notice(page: &api::AuditEventsResponse) -> Option<&'static str> {
    page.scan_capped
        .then(|| i18n::t("app.audit.scan_capped_notice"))
}

fn audit_group_key(item: &api::AuditEvent) -> &str {
    if item.group_id.is_empty() {
        &item.id
    } else {
        &item.group_id
    }
}

fn group_has_expand_control(item: &api::AuditEvent, grouped_mode: bool) -> bool {
    grouped_mode && item.has_children()
}

fn group_is_expanded(expanded: &HashSet<String>, item: &api::AuditEvent) -> bool {
    expanded.contains(audit_group_key(item))
}

/// Toggles a parent group's children; returns whether it is now expanded.
fn toggle_group_expansion(expanded: &mut HashSet<String>, key: &str) -> bool {
    if expanded.remove(key) {
        false
    } else {
        expanded.insert(key.to_string());
        true
    }
}

fn group_toggle_tip(expanded: bool, count: usize) -> String {
    let count = count.to_string();
    if expanded {
        i18n::t_fmt("app.group.collapse", &[("count", &count)])
    } else {
        i18n::t_fmt("app.group.expand", &[("count", &count)])
    }
}

fn children_truncated_notice(shown: usize, total: usize) -> Option<String> {
    (total > shown).then(|| {
        i18n::t_fmt(
            "app.group.children_truncated",
            &[("shown", &shown.to_string()), ("total", &total.to_string())],
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupLinkWarning {
    Ambiguous,
    Missing,
}

impl GroupLinkWarning {
    fn from_link(link: &str) -> Option<Self> {
        match link {
            "ambiguous" => Some(Self::Ambiguous),
            "missing" => Some(Self::Missing),
            _ => None,
        }
    }

    fn glyph(self) -> &'static str {
        "⚠"
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ambiguous => i18n::t("app.group.link_ambiguous"),
            Self::Missing => i18n::t("app.group.link_missing"),
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Self::Ambiguous => i18n::t("app.group.link_ambiguous_tip"),
            Self::Missing => i18n::t("app.group.link_missing_tip"),
        }
    }
}

fn group_link_warning(link: &str) -> Option<GroupLinkWarning> {
    GroupLinkWarning::from_link(link)
}

fn group_link_badge(link: &str) -> Option<&'static str> {
    match link {
        "linked" => Some(i18n::t("app.group.link_linked")),
        "ambiguous" => Some(i18n::t("app.group.link_ambiguous")),
        "missing" => Some(i18n::t("app.group.link_missing")),
        _ => None,
    }
}

fn shows_split_marker(split_part: bool) -> bool {
    split_part
}

fn statement_preview(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() > 160 {
        let mut preview: String = line.chars().take(160).collect();
        preview.push('…');
        preview
    } else {
        line.to_string()
    }
}

fn apply_expanded_event(
    expanded: &mut Option<String>,
    detail_scroll: &ScrollHandle,
    next: Option<String>,
) -> bool {
    if *expanded == next {
        return false;
    }
    *expanded = next;
    detail_scroll.set_offset(point(px(0.0), px(0.0)));
    true
}

fn reset_audit_page_position(
    selected: &mut usize,
    expanded: &mut Option<String>,
    expanded_groups: &mut HashSet<String>,
    detail_scroll: &ScrollHandle,
    events_scroll: &ScrollHandle,
) {
    *selected = 0;
    *expanded = None;
    expanded_groups.clear();
    detail_scroll.set_offset(point(px(0.0), px(0.0)));
    events_scroll.set_offset(point(px(0.0), px(0.0)));
}

fn reset_audit_for_filter_change(
    event_offset: &mut usize,
    selected: &mut usize,
    expanded: &mut Option<String>,
    expanded_groups: &mut HashSet<String>,
    detail_scroll: &ScrollHandle,
    events_scroll: &ScrollHandle,
) {
    *event_offset = 0;
    reset_audit_page_position(
        selected,
        expanded,
        expanded_groups,
        detail_scroll,
        events_scroll,
    );
}

fn preview_group_field_label(field: &str) -> &str {
    match field {
        "principal" => i18n::t("app.field.principal"),
        "object_name" => i18n::t("app.field.object"),
        "instance_id" => i18n::t("app.field.instance"),
        "database_name" => i18n::t("app.field.database"),
        "client_host" => i18n::t("app.field.client_host"),
        "action" => i18n::t("app.field.action"),
        other => other,
    }
}

fn preview_group_value(value: &Value) -> String {
    match value {
        Value::Null => "—".to_string(),
        Value::String(text) if text.is_empty() => "—".to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn preview_group_label(group: &AlarmPreviewGroup, group_by: &[String]) -> String {
    let key = match &group.key {
        Value::String(raw) => {
            serde_json::from_str::<Value>(raw).unwrap_or_else(|_| Value::String(raw.clone()))
        }
        other => other.clone(),
    };
    if let Value::Object(map) = key {
        let mut parts = Vec::new();
        let mut used: Vec<&str> = Vec::new();
        for field in group_by {
            if let Some(value) = map.get(field.as_str()) {
                parts.push(format!(
                    "{}={}",
                    preview_group_field_label(field),
                    preview_group_value(value)
                ));
                used.push(field.as_str());
            }
        }
        for (field, value) in &map {
            if !used.contains(&field.as_str()) {
                parts.push(format!(
                    "{}={}",
                    preview_group_field_label(field),
                    preview_group_value(value)
                ));
            }
        }
        if parts.is_empty() {
            "—".to_string()
        } else {
            parts.join(" · ")
        }
    } else {
        let text = preview_group_value(&key);
        if text.is_empty() {
            "—".to_string()
        } else {
            text
        }
    }
}

fn sorted_preview_groups(preview: &AlarmPreview) -> Vec<&AlarmPreviewGroup> {
    let mut groups: Vec<&AlarmPreviewGroup> = preview.groups.iter().collect();
    groups.sort_by(|a, b| {
        b.breaching
            .cmp(&a.breaching)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| b.last_at.cmp(&a.last_at))
    });
    groups
}

fn render_preview_panel(
    state: &PreviewState,
    kind: PreviewKind,
    now: DateTime<Utc>,
    cx: &mut Context<ControlPlane>,
) -> Div {
    let id_prefix = match kind {
        PreviewKind::Form => "form-preview",
        PreviewKind::Saved => "saved-preview",
        PreviewKind::Template => "template-preview",
    };
    let mut ranges = div().flex().items_center().gap(px(4.0));
    for range in PreviewRange::ALL {
        let active = state.range == range;
        ranges = ranges.child(
            div()
                .id(SharedString::from(format!(
                    "{}-range-{}",
                    id_prefix,
                    range.key()
                )))
                .flex()
                .items_center()
                .h(px(20.0))
                .px(px(7.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(if active {
                    theme().sel_bar
                } else {
                    theme().line2
                }))
                .bg(rgb(if active {
                    theme().selection
                } else {
                    theme().bg3
                }))
                .cursor_pointer()
                .text_size(px(10.0))
                .text_color(rgb(if active { theme().text } else { theme().muted }))
                .child(range.label())
                .on_click(cx.listener(move |this, _, _, cx| match kind {
                    PreviewKind::Form => this.set_form_preview_range(range, cx),
                    PreviewKind::Saved => this.set_saved_preview_range(range, cx),
                    PreviewKind::Template => this.set_template_range(range, cx),
                }))
                .hover(|style| {
                    style
                        .bg(rgb(theme().selection))
                        .border_color(rgb(theme().sel_bar))
                }),
        );
    }
    let refresh_label = if state.loading {
        i18n::t("app.preview.refreshing")
    } else {
        i18n::t("app.preview.refresh")
    };
    let toolbar = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().accent))
                        .child(i18n::t("app.preview.title")),
                )
                .child(ranges)
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(theme().faint))
                        .child(i18n::t("app.preview.range_hint")),
                ),
        )
        .child(
            action_button(
                SharedString::from(format!("{id_prefix}-preview-refresh")),
                refresh_label,
                theme().text,
            )
            .on_click(cx.listener(move |this, _, _, cx| match kind {
                PreviewKind::Form => this.refresh_form_preview(cx),
                PreviewKind::Saved => this.refresh_saved_preview(cx),
                PreviewKind::Template => this.refresh_template_preview(cx),
            })),
        );
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(8.0))
        .border_1()
        .border_color(rgb(theme().line))
        .rounded_sm()
        .bg(rgb(theme().bg2))
        .child(toolbar);
    if let Some(error) = &state.error {
        body = body.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().danger))
                .whitespace_normal()
                .child(i18n::t_fmt("app.preview.failed", &[("error", error)])),
        );
    } else if state.loading {
        body = body.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(i18n::t("app.preview.loading")),
        );
    } else if let Some(preview) = &state.preview {
        let headline = i18n::t_fmt(
            "app.preview.headline",
            &[
                ("matched", &format::format_count(preview.matched)),
                ("total", &format::format_count(preview.total)),
                ("window", &state.range.window_label().to_string()),
            ],
        );
        body = body.child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().text))
                .child(headline),
        );
        body = body.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(if preview.breaching_groups > 0 {
                    theme().danger
                } else {
                    theme().muted
                }))
                .child(i18n::t_fmt(
                    "app.preview.breaching",
                    &[("groups", &format::format_count(preview.breaching_groups))],
                )),
        );
        let groups = sorted_preview_groups(preview);
        let mut groups_col = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.preview.groups")),
            );
        if groups.is_empty() {
            groups_col = groups_col.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.preview.no_groups")),
            );
        } else {
            for group in groups.iter().take(10) {
                let label = preview_group_label(group, &preview.group_by);
                let badge = if group.breaching {
                    i18n::t("app.preview.would_fire")
                } else {
                    "ok"
                };
                let badge_color = if group.breaching {
                    theme().danger
                } else {
                    theme().success
                };
                groups_col = groups_col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(18.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().text))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(44.0))
                                .text_size(px(10.5))
                                .text_color(rgb(theme().text))
                                .child(format::format_count(group.count)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.0))
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().muted))
                                .child(relative_or_dash(group.last_at.as_deref(), now)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(56.0))
                                .text_size(px(10.0))
                                .text_color(rgb(badge_color))
                                .child(badge),
                        ),
                );
            }
            if groups.len() > 10 {
                groups_col = groups_col.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .child(i18n::t_fmt(
                            "app.preview.more",
                            &[("count", &format::format_count((groups.len() - 10) as i64))],
                        )),
                );
            }
        }

        let mut samples_col = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.preview.samples_title")),
            );
        if preview.sample.is_empty() {
            samples_col = samples_col.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.preview.no_samples")),
            );
        } else {
            samples_col = samples_col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child(div().flex_none().w(px(64.0)).child(i18n::t("app.col.time")))
                    .child(div().flex_1().min_w_0().child(i18n::t("app.col.instance")))
                    .child(div().flex_1().min_w_0().child(i18n::t("app.col.database")))
                    .child(div().flex_1().min_w_0().child(i18n::t("app.col.action")))
                    .child(div().flex_1().min_w_0().child(i18n::t("app.col.principal"))),
            );
            for event in preview.sample.iter().take(5) {
                samples_col = samples_col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(18.0))
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.0))
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().muted))
                                .child(format::format_relative(&event.occurred_at, now)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().muted))
                                .child(event.instance_id.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(match &event.database_name {
                                    Some(_) => theme().muted,
                                    None => theme().faint,
                                }))
                                .child(
                                    event
                                        .database_name
                                        .clone()
                                        .unwrap_or_else(|| i18n::t("app.audit.server").to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().text))
                                .child(event.action.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().text))
                                .child(event.principal.clone()),
                        ),
                );
            }
        }
        body = body.child(
            div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .child(groups_col)
                .child(samples_col),
        );
    } else if kind == PreviewKind::Form && state.body.is_none() {
        body = body.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("app.preview.invalid_prompt")),
        );
    } else {
        body = body.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child(i18n::t("app.preview.choose_range")),
        );
    }
    body
}

/// Connection state shown in the status bar: dot color and label.
fn connection_status(
    unauthorized: bool,
    has_error: bool,
    has_snapshot: bool,
    loading: bool,
) -> (u32, &'static str) {
    if unauthorized {
        (theme().danger, i18n::t("app.status.unauthorized"))
    } else if has_error {
        (theme().danger, i18n::t("app.status.offline"))
    } else if has_snapshot {
        if loading {
            (theme().warn, i18n::t("app.status.updating"))
        } else {
            (theme().success, i18n::t("app.status.connected"))
        }
    } else if loading {
        (theme().warn, i18n::t("app.status.connecting"))
    } else {
        (theme().faint, i18n::t("app.status.inactive"))
    }
}

fn theme_toggle_label() -> String {
    let current = theme::current();
    format!("{} {} (F2)", current.icon(), current.label())
}

fn category_color(category: &str) -> u32 {
    match category {
        "login" => theme().login,
        "ddl" => theme().ddl,
        "dml" => theme().dml,
        "permission" => theme().permission,
        "admin" => theme().admin,
        _ => theme().muted,
    }
}

fn sized_cell(cell: Div, width: Option<f32>) -> Div {
    match width {
        Some(width) => cell.flex_shrink(1.0).min_w_0().w(px(width)),
        None => cell.flex_1().min_w(px(FLEX_MIN_W)),
    }
}

/// Approximate width (px) of a text cell of `chars` characters at `size` px,
/// plus the 12px cell padding (same approximation as `actions_width`).
#[cfg(test)]
fn text_cell_width(chars: usize, size: f32) -> f32 {
    (chars as f32 * size * 0.6 + 12.0).ceil()
}

/// A category tab with no events and not selected has nothing to show.
fn tab_enabled(count: i64, active: bool) -> bool {
    active || count > 0
}

/// "⋯" before the time of an event that is one part of a split statement.
fn split_part_marker(id: &str) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("split-{id}")))
        .tooltip(sidebar::tooltip(
            i18n::t("app.split_part_tip").to_string(),
        ))
        .text_size(px(10.5))
        .text_color(rgb(theme().muted))
        .child("⋯")
}

/// Compact warning marker when the API could not confidently link a group.
fn group_link_marker(id: &str, warning: GroupLinkWarning) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("group-link-{id}")))
        .tooltip(sidebar::tooltip(format!(
            "{}: {}",
            warning.label(),
            warning.tooltip()
        )))
        .text_size(px(10.0))
        .text_color(rgb(match warning {
            GroupLinkWarning::Ambiguous => theme().warn,
            GroupLinkWarning::Missing => theme().muted,
        }))
        .child(warning.glyph())
}

/// Full value shown on hover for a cell whose text may be truncated.
fn with_tip(cell: Div, id: String, text: &str) -> Stateful<Div> {
    cell.id(SharedString::from(id))
        .tooltip(sidebar::tooltip(text.to_string()))
}

/// Column that never shrinks: used for per-row action buttons so they are
/// never clipped; the other columns give up space (and truncate) instead.
fn fixed_cell(cell: Div, width: f32) -> Div {
    cell.flex_none().w(px(width))
}

/// Conservative width (px) of a cell holding `labels` as `action_button`s
/// side by side: label text at 10.5px, button padding/border, gaps and the
/// cell padding. Pass the longest label each button can show.
fn actions_width(labels: &[&str]) -> f32 {
    const CHAR_W: f32 = 6.4;
    const BUTTON_CHROME: f32 = 18.0;
    const GAP: f32 = 4.0;
    const CELL_PAD: f32 = 12.0;
    let buttons: f32 = labels
        .iter()
        .map(|label| label.chars().count() as f32 * CHAR_W + BUTTON_CHROME)
        .sum();
    let gaps = GAP * labels.len().saturating_sub(1) as f32;
    (buttons + gaps + CELL_PAD).ceil()
}

fn incident_action_labels() -> [&'static str; 2] {
    [
        i18n::t("app.incident.ack_lower"),
        i18n::t("app.incident.resolve_lower"),
    ]
}

fn rule_action_labels() -> [&'static str; 3] {
    [
        i18n::t("app.rule.edit_action"),
        i18n::t("app.rule.disable_action"),
        i18n::t("app.rule.confirm_delete"),
    ]
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .px(px(8.0))
        .rounded_sm()
        .whitespace_nowrap()
        .border_1()
        .border_color(rgb(theme().line2))
        .bg(rgb(theme().bg3))
        .cursor_pointer()
        .text_size(px(10.5))
        .text_color(rgb(color))
        .child(label.into())
        .hover(|style| {
            style
                .bg(rgb(theme().accent_soft))
                .border_color(rgb(theme().sel_bar))
        })
}

/// Button of a mutating action. A viewer sees it muted, without hover; the
/// caller's click handler still runs and answers with the viewer hint.
fn gated_button(
    allowed: bool,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    if allowed {
        return action_button(id, label, color);
    }
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .px(px(8.0))
        .rounded_sm()
        .whitespace_nowrap()
        .border_1()
        .border_color(rgb(theme().line))
        .bg(rgb(theme().bg2))
        .cursor_default()
        .text_size(px(10.5))
        .text_color(rgb(theme().faint))
        .child(label.into())
}

fn pager_button(id: &'static str, label: &'static str, enabled: bool) -> Stateful<Div> {
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .px(px(8.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(if enabled { theme().line2 } else { theme().line }))
        .bg(rgb(if enabled { theme().bg3 } else { theme().bg2 }))
        .text_size(px(10.5))
        .text_color(rgb(if enabled { theme().text } else { theme().faint }))
        .child(label);
    if enabled {
        button.cursor_pointer().hover(|style| {
            style
                .bg(rgb(theme().accent_soft))
                .border_color(rgb(theme().sel_bar))
        })
    } else {
        button
    }
}

fn header_bar() -> Div {
    div().flex_none().w(px(W_BAR))
}

fn header_gutter() -> Div {
    div().flex_none().w(px(W_GUTTER))
}

fn header_cell(label: &str, width: Option<f32>) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme().faint))
        .child(label.to_string());
    sized_cell(cell, width)
}

/// The console's text input: a bordered box with its prefix (`/` on a search
/// box, else a short label) in front of the field. The caller gives it a width
/// and the click that focuses it.
fn input_box(
    id: impl Into<SharedString>,
    prefix: &'static str,
    focused: bool,
    field: Div,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(8.0))
        .border_1()
        .border_color(rgb(if focused {
            theme().sel_bar
        } else {
            theme().line2
        }))
        .rounded_sm()
        .bg(rgb(if focused {
            theme().selection
        } else {
            theme().bg2
        }))
        .cursor_pointer()
        .child(
            div()
                .flex_none()
                .text_size(px(if prefix == "/" { 10.5 } else { 10.0 }))
                .text_color(rgb(if focused {
                    theme().accent
                } else {
                    theme().faint
                }))
                .child(prefix),
        )
        .child(field.text_size(px(11.0)).text_color(rgb(theme().text)))
        .hover(|style| {
            style
                .border_color(rgb(theme().sel_bar))
                .bg(rgb(theme().bg3))
        })
}

fn table_head(columns: &[(&str, Option<f32>)]) -> Div {
    table_head_actions(columns, &[])
}

/// Table header whose trailing `actions` columns are fixed-width (never
/// shrink), matching rows that use `fixed_cell` for their action buttons.
fn table_head_actions(columns: &[(&str, Option<f32>)], actions: &[(&str, f32)]) -> Div {
    let mut head = div()
        .flex()
        .items_center()
        .h(px(28.0))
        .bg(rgb(theme().bg2))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(theme().line))
        .child(header_bar())
        .child(header_gutter());
    for (label, width) in columns {
        head = head.child(header_cell(label, *width));
    }
    for (label, width) in actions {
        head = head.child(fixed_cell(header_cell(label, None), *width));
    }
    head
}

fn selectable_row(id: String, selected: bool) -> Stateful<Div> {
    let row = div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .h(px(28.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .cursor_pointer();
    if selected {
        row.bg(rgb(theme().selection))
    } else {
        row.hover(|style| style.bg(rgb(theme().hover)))
    }
}

fn row_bar(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_BAR))
        .h(px(27.0))
        .bg(rgb(if selected {
            theme().sel_bar
        } else {
            theme().bg
        }))
}

fn row_gutter(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_GUTTER))
        .h(px(28.0))
        .flex()
        .items_center()
        .pl(px(4.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme().sel_bar))
        .child(if selected { "›" } else { "" })
}

fn cell_text(text: &str, color: u32, width: Option<f32>, bold: bool, size: f32) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.to_string());
    let cell = if bold {
        cell.font_weight(FontWeight::SEMIBOLD)
    } else {
        cell
    };
    sized_cell(cell, width)
}

fn category_cell(event: &Event, width: Option<f32>) -> Div {
    let color = category_color(&event.category);
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(div().truncate().child(event.category.to_uppercase()));
    sized_cell(cell, width)
}

fn outcome_cell(success: bool, width: Option<f32>) -> Div {
    let (glyph, label, color) = if success {
        ("✓", i18n::t("app.picker.success"), theme().success)
    } else {
        ("✗", i18n::t("app.picker.failed"), theme().danger)
    };
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(glyph.to_string())
        .child(label.to_string());
    sized_cell(cell, width)
}

/// Rows of the "Resultado de la consulta" block: counts and duration once for
/// the whole batch, tables in access order, or the unlinked notice without
/// numbers.
fn query_result_lines(result: &api::QueryResult) -> Vec<String> {
    if result.is_unlinked() {
        return vec![i18n::t("app.query_result.unlinked").to_string()];
    }
    let count = |value: Option<i64>| {
        value
            .map(format::format_count)
            .unwrap_or_else(|| "—".to_string())
    };
    let duration = result
        .duration_ms
        .map(|ms| format!("{ms} ms"))
        .unwrap_or_else(|| "—".to_string());
    let tables = if result.tables.is_empty() {
        "—".to_string()
    } else {
        result.tables.join(" → ")
    };
    vec![
        i18n::t_fmt(
            "app.query.rows_line",
            &[
                ("returned", &count(result.rows_returned)),
                ("affected", &count(result.rows_affected)),
                ("duration", &duration),
            ],
        ),
        i18n::t_fmt("app.query.tables", &[("tables", &tables)]),
    ]
}

fn query_chip_text(event: &Event) -> Option<String> {
    if let Some(rows) = event.query_rows {
        return Some(if rows == 1 {
            i18n::t("app.query.one_row").to_string()
        } else {
            i18n::t_fmt(
                "app.query.rows",
                &[("count", &format::format_count(rows))],
            )
        });
    }
    event
        .query_unlinked
        .then(|| i18n::t("app.query.no_batch").to_string())
}

fn query_chip_tip(event: &Event) -> Option<String> {
    if let Some(_rows) = event.query_rows {
        let text = query_chip_text(event)?;
        return Some(match event.query_ms {
            Some(ms) => format!("{text} · {ms} ms"),
            None => text,
        });
    }
    event
        .query_unlinked
        .then(|| i18n::t("app.query_result.unlinked").to_string())
}

fn query_chip(event: &Event) -> Option<Stateful<Div>> {
    let text = query_chip_text(event)?;
    let tip = query_chip_tip(event)?;
    let linked = event.query_rows.is_some();
    Some(
        div()
            .id(SharedString::from(format!("query-chip-{}", event.id)))
            .flex()
            .flex_none()
            .items_center()
            .h(px(17.0))
            .px(px(4.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(if linked {
                theme().accent
            } else {
                theme().line2
            }))
            .bg(rgb(if linked {
                theme().accent_soft
            } else {
                theme().bg3
            }))
            .text_size(px(9.5))
            .text_color(rgb(if linked {
                theme().accent
            } else {
                theme().muted
            }))
            .child(text)
            .tooltip(sidebar::tooltip(tip)),
    )
}

fn outcome_query_cell(event: &Event, width: Option<f32>) -> Div {
    let (glyph, label, color) = if event.success {
        ("✓", i18n::t("app.picker.success"), theme().success)
    } else {
        ("✗", i18n::t("app.picker.failed"), theme().danger)
    };
    let mut cell = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(div().flex_none().child(glyph))
        .child(div().truncate().child(label));
    if let Some(chip) = query_chip(event) {
        cell = cell.child(chip);
    }
    sized_cell(cell, width)
}

fn query_cell(event: &Event, width: Option<f32>) -> Div {
    let cell = div().flex().items_center().px(px(6.0)).overflow_hidden();
    let cell = match query_chip(event) {
        Some(chip) => cell.child(chip),
        None => cell.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .child("—"),
        ),
    };
    sized_cell(cell, width)
}

/// Blue block of the event detail: the linked batch counts and tables in
/// order, or the unlinked notice with no numbers.
fn query_result_section(event: &Event, detail: Option<&EventDetailState>) -> Option<Stateful<Div>> {
    let result = detail
        .and_then(|state| state.detail.as_ref())
        .and_then(|detail| detail.query_result.as_ref())?;
    let unlinked = result.is_unlinked();
    let mut block = div()
        .id(SharedString::from(format!("query-result-{}", event.id)))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .w_full()
        .p(px(8.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(theme().accent))
        .bg(rgb(theme().accent_soft))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().accent))
                .child(i18n::t("app.query_result.title")),
        );
    for (index, line) in query_result_lines(result).into_iter().enumerate() {
        block = block.child(
            div()
                .id(SharedString::from(format!(
                    "query-result-line-{}-{index}",
                    event.id
                )))
                .text_size(px(10.5))
                .text_color(rgb(if unlinked {
                    theme().warn
                } else {
                    theme().detail_text
                }))
                .whitespace_normal()
                .child(line),
        );
    }
    Some(block)
}

fn revoked_cell(
    revoked: bool,
    revoked_at: Option<&str>,
    now: DateTime<Utc>,
    width: Option<f32>,
) -> Div {
    let cell = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .overflow_hidden();
    let cell = match certificates::revoked_badge(revoked, revoked_at, now) {
        Some(text) => cell.child(
            div()
                .min_w_0()
                .truncate()
                .px(px(5.0))
                .py(px(1.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().danger))
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme().danger))
                .child(text),
        ),
        None => cell.child(
            div()
                .px(px(5.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .child("—"),
        ),
    };
    sized_cell(cell, width)
}

fn status_cell(label: &str, color: u32, width: Option<f32>) -> Div {
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(label.to_string());
    sized_cell(cell, width)
}

/// Event values the Audit log can be filtered by from the detail pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventFilter {
    Principal,
    Instance,
    Database,
    ClientHost,
    Application,
    Action,
}

impl EventFilter {
    fn label(self) -> &'static str {
        match self {
            EventFilter::Principal => i18n::t("app.field.principal"),
            EventFilter::Instance => i18n::t("app.field.instance"),
            EventFilter::Database => i18n::t("app.field.database"),
            EventFilter::ClientHost => i18n::t("app.field.client_host"),
            EventFilter::Application => i18n::t("app.field.application"),
            EventFilter::Action => i18n::t("app.field.action"),
        }
    }

    fn for_field(field: &str) -> Option<EventFilter> {
        match field {
            "principal" => Some(EventFilter::Principal),
            "instance_id" => Some(EventFilter::Instance),
            "database_name" => Some(EventFilter::Database),
            "client_host" => Some(EventFilter::ClientHost),
            "application_name" => Some(EventFilter::Application),
            "action" => Some(EventFilter::Action),
            _ => None,
        }
    }
}

/// Principal, client host and action go to the free-text search (`q`); the
/// instance and database use their pickers.
fn apply_event_filter(filters: &mut Filters, kind: EventFilter, value: &str) {
    match kind {
        EventFilter::Instance => {
            filters.instance = Some(value.to_string());
            filters.database = None;
        }
        EventFilter::Database => filters.database = Some(value.to_string()),
        EventFilter::Principal
        | EventFilter::ClientHost
        | EventFilter::Application
        | EventFilter::Action => {
            filters.q = value.to_string();
        }
    }
}

const EVENT_FIELDS: [&str; 16] = [
    "id",
    "occurred_at",
    "received_at",
    "instance_id",
    "database_name",
    "engine",
    "category",
    "action",
    "principal",
    "outcome",
    "severity",
    "client_host",
    "application_name",
    "object_name",
    "session_id",
    "sequence_no",
];

fn event_field_label(field: &str) -> &'static str {
    match field {
        "id" => "id",
        "occurred_at" => i18n::t("app.field.occurred_at"),
        "received_at" => i18n::t("app.field.received_at"),
        "instance_id" => i18n::t("app.field.instance"),
        "database_name" => i18n::t("app.field.database"),
        "engine" => i18n::t("app.field.engine"),
        "category" => i18n::t("app.field.category"),
        "action" => i18n::t("app.field.action"),
        "principal" => i18n::t("app.field.principal"),
        "outcome" => i18n::t("app.field.outcome"),
        "severity" => i18n::t("app.field.severity"),
        "client_host" => i18n::t("app.field.client_host"),
        "application_name" => i18n::t("app.field.application"),
        "object_name" => i18n::t("app.field.object"),
        "session_id" => i18n::t("app.field.session"),
        "sequence_no" => i18n::t("app.field.sequence"),
        _ => i18n::t("app.field.other"),
    }
}

/// Plain value of one event field, as copied to the clipboard (empty when
/// the field has no value).
fn event_field_text(event: &Event, field: &str) -> String {
    match field {
        "id" => event.id.clone(),
        "occurred_at" => event.occurred_at.clone(),
        "received_at" => event.received_at.clone(),
        "instance_id" => event.instance_id.clone(),
        "database_name" => event.database_name.clone().unwrap_or_default(),
        "engine" => event.engine.clone(),
        "category" => event.category.clone(),
        "action" => event.action.clone(),
        "principal" => event.principal.clone(),
        "outcome" => if event.success { "success" } else { "failed" }.to_string(),
        "severity" => event.severity.clone(),
        "client_host" => event.client_host.clone().unwrap_or_default(),
        "application_name" => event.application_name.clone().unwrap_or_default(),
        "object_name" => event.object_name.clone().unwrap_or_default(),
        "session_id" => event.session_id.clone(),
        "sequence_no" => event.sequence_no.to_string(),
        _ => String::new(),
    }
}

fn event_field_display(event: &Event, field: &str, now: DateTime<Utc>) -> String {
    match field {
        "occurred_at" => format!(
            "{} · {}",
            format::format_exact_detail(&event.occurred_at),
            format::format_relative(&event.occurred_at, now)
        ),
        "received_at" => format::format_exact_detail(&event.received_at),
        "database_name" if event.database_name.is_none() => {
            i18n::t("app.field.server_level").to_string()
        }
        "outcome" => if event.success {
            i18n::t("app.picker.success")
        } else {
            i18n::t("app.picker.failed")
        }
        .to_string(),
        "client_host" | "application_name" | "object_name"
            if event_field_text(event, field).is_empty() =>
        {
            "—".to_string()
        }
        _ => event_field_text(event, field),
    }
}

/// Marker the agent appends when it cuts the statement at the byte cap.
const STATEMENT_TRUNCATION_MARKER: &str = " [truncated]";

/// Whether the agent cut the statement at the byte cap.
fn statement_is_truncated(statement: &str) -> bool {
    statement.ends_with(STATEMENT_TRUNCATION_MARKER)
}

/// Statement text without the truncation marker.
fn statement_body(statement: &str) -> &str {
    statement
        .strip_suffix(STATEMENT_TRUNCATION_MARKER)
        .unwrap_or(statement)
}

/// Statement of the detail view with its truncation flag; `None` when the
/// event carries no statement text.
fn statement_lines(event: &Event) -> Option<(&str, bool)> {
    let statement = event
        .statement
        .as_deref()
        .filter(|text| !text.trim().is_empty())?;
    Some((statement_body(statement), statement_is_truncated(statement)))
}

/// Pretty-printed raw payload (`{}` when the event carries none).
fn raw_json_text(event: &Event) -> String {
    let raw = format::pretty_raw_json(&event.raw);
    if raw.is_empty() {
        "{}".to_string()
    } else {
        raw
    }
}

/// Labeled attribution values the agent keeps in the raw payload, in
/// display order. Absent, null or empty values are skipped, and the session
/// principal is hidden when it equals the event principal.
fn attribution_rows(event: &Event) -> Vec<(&'static str, String)> {
    let Ok(raw) = serde_json::from_str::<serde_json::Value>(&event.raw) else {
        return Vec::new();
    };
    let text = |key: &str| -> Option<String> {
        match raw.get(key)? {
            serde_json::Value::String(value) if !value.is_empty() => Some(value.clone()),
            serde_json::Value::Number(value) => Some(value.to_string()),
            _ => None,
        }
    };
    let mut rows = Vec::new();
    if let Some(session) = text("session_server_principal_name").filter(|s| *s != event.principal) {
        rows.push((i18n::t("app.detail.session_as"), session));
    }
    if let Some(value) = text("database_principal_name") {
        rows.push((i18n::t("app.detail.database_user"), value));
    }
    let target_server = text("target_server_principal_name");
    let target_database = text("target_database_principal_name");
    let target = match (target_server, target_database) {
        (Some(server), Some(database)) if server != database => {
            Some(format!("{server} · {database}"))
        }
        (Some(value), _) | (None, Some(value)) => Some(value),
        (None, None) => None,
    };
    if let Some(value) = target {
        rows.push((i18n::t("app.detail.target"), value));
    }
    // SQL Server fills the counts and the duration only on completed batch
    // and RPC events; elsewhere their zero means "not reported".
    let counted = ["BATCH_COMPLETED", "RPC_COMPLETED"]
        .iter()
        .any(|suffix| event.action.ends_with(suffix));
    let mut unreported = None;
    for (label, key) in [
        (i18n::t("app.detail.affected_rows"), "affected_rows"),
        (i18n::t("app.detail.returned_rows"), "response_rows"),
        (i18n::t("app.detail.duration_ms"), "duration_milliseconds"),
    ] {
        match text(key) {
            Some(value) if !counted && value == "0" => {
                unreported.get_or_insert(rows.len());
            }
            Some(value) => rows.push((label, value)),
            None => {}
        }
    }
    if let Some(position) = unreported {
        rows.insert(
            position,
            (
                i18n::t("app.detail.rows_duration"),
                i18n::t("app.detail.not_reported").to_string(),
            ),
        );
    }
    for (label, key) in [
        ("Host", "host_name"),
        (i18n::t("app.detail.transaction"), "transaction_id"),
    ] {
        if let Some(value) = text(key) {
            rows.push((label, value));
        }
    }
    rows
}

/// Every event field as pretty JSON, with the raw payload nested.
fn event_json_text(event: &Event) -> String {
    let raw = serde_json::from_str::<serde_json::Value>(&event.raw)
        .unwrap_or_else(|_| serde_json::Value::String(event.raw.clone()));
    let value = serde_json::json!({
        "id": event.id,
        "occurred_at": event.occurred_at,
        "received_at": event.received_at,
        "instance_id": event.instance_id,
        "database_name": event.database_name,
        "engine": event.engine,
        "category": event.category,
        "action": event.action,
        "principal": event.principal,
        "client_host": event.client_host,
        "application_name": event.application_name,
        "object_name": event.object_name,
        "statement": event.statement,
        "success": event.success,
        "severity": event.severity,
        "session_id": event.session_id,
        "sequence_no": event.sequence_no,
        "raw": raw,
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

fn fact_item(
    event: &Event,
    field: &'static str,
    now: DateTime<Utc>,
    cx: &mut Context<ControlPlane>,
) -> Div {
    let display = event_field_display(event, field, now);
    let copy = event_field_text(event, field);
    let color = match field {
        "category" => category_color(&event.category),
        "outcome" if event.success => theme().success,
        "outcome" => theme().danger,
        _ => theme().text,
    };
    let mut label_row = div().flex().flex_wrap().items_center().gap(px(6.0)).child(
        div()
            .min_w_0()
            .text_size(px(9.5))
            .text_color(rgb(theme().faint))
            .child(event_field_label(field).to_uppercase()),
    );
    if let Some(kind) = EventFilter::for_field(field).filter(|_| !copy.is_empty()) {
        let value = copy.clone();
        label_row = label_row.child(
            action_button(
                SharedString::from(format!("filter-{}-{field}", event.id)),
                i18n::t("app.detail.filter_by"),
                theme().accent,
            )
            .h(px(16.0))
            .px(px(5.0))
            .text_size(px(9.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter_by(kind, value.clone(), cx);
            })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(label_row)
        .child(
            div()
                .id(SharedString::from(format!("copy-{}-{field}", event.id)))
                .cursor_pointer()
                .rounded_sm()
                .hover(|style| style.bg(rgb(theme().hover)))
                .text_size(px(11.0))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(display)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_text(event_field_label(field), copy.clone(), cx);
                })),
        )
}

/// Header of the joined statement: only a statement stored as several audit
/// records (more than one part) offers it.
fn parts_summary(parts: usize) -> Option<String> {
    (parts > 1).then(|| {
        i18n::t_fmt(
            "app.detail.parts_summary",
            &[("parts", &parts.to_string())],
        )
    })
}

/// Sequence ranges of the missing parts of an incomplete statement, in the
/// web format ("1–2, 4").
fn missing_parts_text(ranges: &[api::EventPartRange]) -> String {
    ranges
        .iter()
        .map(|range| {
            if range.from == range.to {
                range.from.to_string()
            } else {
                format!("{}–{}", range.from, range.to)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Warning of an incomplete statement, mirroring the web `missingPartsNotice`
/// (missing ranges first, otherwise only the missing end).
fn missing_parts_notice(
    statement_incomplete: bool,
    ranges: &[api::EventPartRange],
    missing_end: bool,
) -> Option<String> {
    if !statement_incomplete {
        return None;
    }
    let parts = missing_parts_text(ranges);
    let mut notice = if parts.is_empty() {
        i18n::t("statement_parts.missing_end").to_string()
    } else {
        i18n::t_fmt("statement_parts.missing", &[("parts", &parts)])
    };
    if !parts.is_empty() && missing_end {
        notice.push(' ');
        notice.push_str(i18n::t("statement_parts.missing_also_end"));
    }
    Some(notice)
}

/// Heading of the parts block: complete or incomplete summary when the
/// statement was stored as more than one audit record.
fn parts_heading(parts: usize, statement_incomplete: bool) -> Option<String> {
    if parts <= 1 {
        return None;
    }
    if statement_incomplete {
        Some(i18n::t_fmt(
            "statement_parts.incomplete_summary",
            &[("parts", &parts.to_string())],
        ))
    } else {
        parts_summary(parts)
    }
}

/// Caption under the joined statement, naming where it comes from.
fn joined_statement_caption(parts: usize) -> String {
    i18n::t_fmt(
        "app.detail.reconstructed",
        &[("parts", &parts.to_string())],
    )
}

/// Complete SQL shown by default in the detail: `joined_statement` when the
/// API reconstructed it, else the statement stored on the event.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PrimarySql {
    text: String,
    truncated: bool,
    reconstructed: bool,
}

fn normalized_statement_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn show_part_body(reconstructed: bool, primary_text: Option<&str>, part_text: &str) -> bool {
    if reconstructed || part_text.trim().is_empty() {
        return false;
    }
    match primary_text {
        Some(primary) => normalized_statement_text(primary) != normalized_statement_text(part_text),
        None => true,
    }
}

fn should_show_group_base(group_role: &str, base_text: &str, primary_text: Option<&str>) -> bool {
    if group_role == "parent" || base_text.trim().is_empty() {
        return false;
    }
    match primary_text {
        Some(primary) => normalized_statement_text(base_text) != normalized_statement_text(primary),
        None => true,
    }
}

fn show_group_child_sql(
    event_id: &str,
    child_id: &str,
    child_text: &str,
    primary_text: Option<&str>,
    base_text: Option<&str>,
) -> bool {
    if child_id == event_id || child_text.trim().is_empty() {
        return false;
    }
    let child = normalized_statement_text(child_text);
    if primary_text.is_some_and(|primary| normalized_statement_text(primary) == child) {
        return false;
    }
    if base_text.is_some_and(|base| normalized_statement_text(base) == child) {
        return false;
    }
    true
}

/// Bounded, scrollable SQL field styled like the raw payload block.
fn sql_scroll_box(id: SharedString, scroll: &ScrollHandle, text: String) -> AnyElement {
    div()
        .id(id)
        .max_h(px(260.0))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .occlude()
        .bg(rgb(theme().bg))
        .border_1()
        .border_color(rgb(theme().line))
        .rounded_sm()
        .p(px(8.0))
        .font_family(MONO)
        .text_size(px(10.5))
        .text_color(rgb(theme().detail_text))
        .whitespace_normal()
        .child(text)
        .into_any_element()
}

fn primary_sql(event: &Event, detail: Option<&api::EventDetail>) -> Option<PrimarySql> {
    if let Some(detail) = detail {
        if !detail.joined_statement.trim().is_empty() {
            let truncated = statement_is_truncated(&detail.joined_statement);
            return Some(PrimarySql {
                text: statement_body(&detail.joined_statement).to_string(),
                truncated,
                reconstructed: detail.parts.len() > 1 || detail.split_part,
            });
        }
    }
    statement_lines(event).map(|(body, truncated)| PrimarySql {
        text: body.to_string(),
        truncated,
        reconstructed: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CopyFeedback {
    Empty(String),
    Copied(String),
}

fn copy_feedback(label: &str, text: &str) -> CopyFeedback {
    if text.is_empty() {
        CopyFeedback::Empty(i18n::t_fmt("app.copy.empty", &[("label", label)]))
    } else {
        CopyFeedback::Copied(i18n::t_fmt("app.copy.copied", &[("label", label)]))
    }
}

fn part_line_number(joined: &str, offset: i64) -> usize {
    let end = (offset.max(0) as usize).min(joined.len());
    1 + joined.as_bytes()[..end]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

fn part_title_text(index: usize, total: usize) -> String {
    i18n::t_fmt(
        "app.detail.part_title",
        &[("index", &index.to_string()), ("total", &total.to_string())],
    )
}

fn part_span_text(joined: &str, offset: i64, length: i64) -> String {
    let start = offset.max(0);
    let line = part_line_number(joined, offset).to_string();
    let start = start.to_string();
    if length > 0 {
        let end = offset.max(0).saturating_add(length).to_string();
        i18n::t_fmt(
            "app.detail.part_span",
            &[("start", &start), ("line", &line), ("end", &end)],
        )
    } else {
        i18n::t_fmt(
            "app.detail.part_span_start",
            &[("start", &start), ("line", &line)],
        )
    }
}

/// Dedicated "Sentencia" section of the event detail: the complete SQL is
/// primary (joined when reconstructed), with copy feedback, truncated badge,
/// numbered split parts with offsets and incomplete warnings.
fn statement_section(
    event: &Event,
    detail: Option<&EventDetailState>,
    cx: &mut Context<ControlPlane>,
) -> Option<Div> {
    let loaded = detail.and_then(|state| state.detail.as_ref());
    let detail_state = detail;
    let missing_notice = loaded.and_then(|detail| {
        missing_parts_notice(
            detail.statement_incomplete,
            &detail.missing_parts,
            detail.missing_end,
        )
    });
    let primary = primary_sql(event, loaded);
    let stored_truncated = statement_lines(event).is_some_and(|(_, truncated)| truncated);
    let incomplete = loaded.is_some_and(|detail| detail.statement_incomplete);
    let show_parts = loaded.is_some_and(|detail| {
        detail.split_part
            || detail.parts.len() > 1
            || detail.statement_incomplete
            || !detail.missing_parts.is_empty()
    });
    let detail_error = detail.and_then(|state| state.error.as_deref());
    if primary.is_none() && !show_parts && missing_notice.is_none() && detail_error.is_none() {
        return None;
    }
    let mut section = div().flex().flex_col().gap(px(4.0)).w_full();
    if let Some(notice) = missing_notice {
        section = section.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().danger))
                .whitespace_normal()
                .child(notice),
        );
    }
    let primary_text = primary.as_ref().map(|primary| primary.text.as_str());
    let primary_reconstructed = primary
        .as_ref()
        .is_some_and(|primary| primary.reconstructed);
    if let Some(primary) = primary.as_ref() {
        let mut header = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().faint))
                .child(i18n::t("app.audit.statement_label")),
        );
        if primary.truncated || stored_truncated {
            header = header.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("app.detail.truncated")),
            );
        }
        let copy_sql = primary.text.clone();
        header = header.child(
            action_button(
                SharedString::from(format!("copy-sql-{}", event.id)),
                i18n::t("app.detail.copy_sql"),
                theme().text,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_text(i18n::t("app.copy.sql_label"), copy_sql.clone(), cx);
            })),
        );
        section = section.child(header);
        if primary.reconstructed {
            if let Some(detail) = loaded {
                if detail.parts.len() > 1 {
                    section = section.child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(theme().faint))
                            .child(joined_statement_caption(detail.parts.len())),
                    );
                }
            }
        }
        let statement_scroll = detail_state
            .map(|state| state.sql_scroll(format!("statement-{}", event.id)))
            .unwrap_or_default();
        section = section.child(sql_scroll_box(
            SharedString::from(format!("statement-{}", event.id)),
            &statement_scroll,
            primary.text.clone(),
        ));
    }
    if let Some(detail) = detail_state {
        if let Some(error) = &detail.error {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt("app.detail.statement_error", &[("error", error)])),
            );
        }
    }
    if show_parts {
        if let Some(detail) = loaded {
            let total = detail.parts.len();
            if let Some(summary) = parts_heading(total, incomplete) {
                section = section.child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(theme().muted))
                        .child(summary),
                );
            }
            for (idx, part) in detail.parts.iter().enumerate() {
                let mut part_head = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(9.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().text))
                            .child(part_title_text(idx + 1, total)),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(theme().faint))
                            .child(part_span_text(
                                &detail.joined_statement,
                                part.offset,
                                part.length,
                            )),
                    );
                if part.is_this {
                    part_head = part_head.child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(theme().accent))
                            .child(i18n::t("app.detail.part_this")),
                    );
                }
                let part_text = statement_body(&part.statement);
                let show_body = show_part_body(primary_reconstructed, primary_text, part_text);
                if part_text.trim().is_empty() {
                    part_head = part_head.child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(theme().faint))
                            .child("—"),
                    );
                }
                let mut part_block = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .pb(px(4.0))
                    .child(part_head);
                if statement_is_truncated(&part.statement) {
                    part_block = part_block.child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(theme().muted))
                            .child(i18n::t("app.detail.truncated")),
                    );
                }
                if show_body {
                    let part_scroll = detail_state
                        .map(|state| state.sql_scroll(format!("part-{}-{idx}", event.id)))
                        .unwrap_or_default();
                    part_block = part_block.child(sql_scroll_box(
                        SharedString::from(format!("part-{}-{idx}", event.id)),
                        &part_scroll,
                        part_text.to_string(),
                    ));
                }
                section = section.child(part_block);
            }
        }
    }
    Some(section)
}

/// Detail group block: base query/batch SQL plus its linked child events,
/// each with expandable SQL and copy.
fn group_section(
    event: &Event,
    detail: Option<&EventDetailState>,
    cx: &mut Context<ControlPlane>,
) -> Option<Div> {
    let state = detail?;
    let loaded = state.detail.as_ref();
    let group = loaded?.group.as_ref()?;
    let structured = group.group_role == "parent"
        || group.group_role == "child"
        || !group.children.is_empty()
        || group.statement_incomplete
        || group.split_part;
    if !structured {
        return None;
    }
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .w_full()
        .p(px(8.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(theme().line2))
        .bg(rgb(theme().bg));
    let mut title = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().faint))
                .child(i18n::t("app.group.section_title")),
        );
    if let Some(badge) = group_link_badge(&group.group_link) {
        let color = if group.group_link == "linked" {
            theme().success
        } else {
            theme().warn
        };
        title = title.child(
            div()
                .px(px(4.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(color))
                .text_size(px(9.0))
                .text_color(rgb(color))
                .child(badge),
        );
    }
    section = section.child(title);
    if let Some(notice) = missing_parts_notice(
        group.statement_incomplete,
        &group.missing_parts,
        group.missing_end,
    ) {
        section = section.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().danger))
                .whitespace_normal()
                .child(notice),
        );
    }
    let primary_text = primary_sql(event, loaded).map(|primary| primary.text);
    let base_text = group
        .base_statement()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .filter(|text| should_show_group_base(&group.group_role, text, primary_text.as_deref()));
    let base_body = base_text.map(statement_body);
    if let Some(base_text) = base_text {
        let truncated = statement_is_truncated(base_text);
        let body = statement_body(base_text).to_string();
        let copy_base = body.clone();
        let mut base_head = div().flex().items_center().gap(px(6.0)).child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().muted))
                .child(i18n::t("app.group.parent_label")),
        );
        if truncated {
            base_head = base_head.child(
                div()
                    .text_size(px(9.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("app.detail.truncated")),
            );
        }
        base_head = base_head.child(
            action_button(
                SharedString::from(format!("copy-group-base-{}", event.id)),
                i18n::t("app.detail.copy_sql"),
                theme().text,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_text(i18n::t("app.copy.sql_label"), copy_base.clone(), cx);
            })),
        );
        let base_scroll = state.sql_scroll(format!("group-base-{}", event.id));
        section = section.child(base_head).child(sql_scroll_box(
            SharedString::from(format!("group-base-{}", event.id)),
            &base_scroll,
            body,
        ));
    }
    if !group.children.is_empty() {
        let total = group.children_total.max(group.children.len() as i64) as usize;
        section = section.child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().muted))
                .child(i18n::t_fmt(
                    "app.group.children_title",
                    &[("count", &total.to_string())],
                )),
        );
        for child in &group.children {
            let expanded = state.expanded_group_children.contains(&child.id);
            let show_label = if expanded {
                i18n::t("app.group.child_sql_hide")
            } else {
                i18n::t("app.group.child_sql_show")
            };
            let toggle_id = child.id.clone();
            let copy_text = child
                .statement
                .as_deref()
                .map(|text| statement_body(text).to_string())
                .unwrap_or_default();
            let mut row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().text))
                        .child(child.action.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().muted))
                        .child(format::format_exact_detail(&child.occurred_at)),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().muted))
                        .child(child.principal.clone()),
                );
            if let Some(badge) = group_link_badge(&child.group_link) {
                row = row.child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(theme().faint))
                        .child(badge),
                );
            }
            row = row
                .child(
                    action_button(
                        SharedString::from(format!("group-child-toggle-{}", child.id)),
                        show_label,
                        theme().accent,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_group_child_sql(toggle_id.clone(), cx);
                    })),
                )
                .child(
                    action_button(
                        SharedString::from(format!("group-child-copy-{}", child.id)),
                        i18n::t("app.detail.copy_sql"),
                        theme().text,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_text(i18n::t("app.copy.sql_label"), copy_text.clone(), cx);
                    })),
                );
            section = section.child(row);
            if expanded {
                let child_text = child
                    .statement
                    .as_deref()
                    .map(statement_body)
                    .unwrap_or("");
                if show_group_child_sql(
                    &event.id,
                    &child.id,
                    child_text,
                    primary_text.as_deref(),
                    base_body,
                ) {
                    let child_scroll = state
                        .sql_scroll(format!("group-child-sql-{}", child.id));
                    section = section.child(sql_scroll_box(
                        SharedString::from(format!("group-child-sql-{}", child.id)),
                        &child_scroll,
                        child_text.to_string(),
                    ));
                } else if child_text.trim().is_empty() {
                    section = section.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().muted))
                            .child("—"),
                    );
                }
            }
        }
        if let Some(notice) = children_truncated_notice(group.children.len(), total) {
            section = section.child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().warn))
                    .child(notice),
            );
        }
    }
    Some(section)
}

fn render_event_detail(
    event: &Event,
    event_detail: Option<&EventDetailState>,
    now: DateTime<Utc>,
    detail_scroll: &ScrollHandle,
    can_mutate: bool,
    cx: &mut Context<ControlPlane>,
) -> Div {
    let event = event_detail
        .and_then(|state| state.detail.as_ref())
        .map(|detail| &detail.event)
        .unwrap_or(event);
    let mut fact_rows: Vec<AnyElement> = Vec::new();
    let excluded = event.clone();
    fact_rows.push(
        div()
            .flex()
            .child(
                gated_button(
                    can_mutate,
                    SharedString::from(format!("exclude-event-{}", event.id)),
                    i18n::t("app.detail.exclude"),
                    theme().warn,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.exclude_event(&excluded, cx))),
            )
            .into_any_element(),
    );
    for chunk in EVENT_FIELDS.chunks(3) {
        let mut row = div().flex().items_start().gap(px(16.0)).w_full();
        for field in chunk {
            row = row.child(fact_item(event, field, now, cx));
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        fact_rows.push(row.into_any_element());
    }
    for chunk in attribution_rows(event).chunks(3) {
        let mut row = div().flex().items_start().gap(px(16.0)).w_full();
        for (label, value) in chunk {
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(theme().faint))
                            .child(label.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .whitespace_normal()
                            .child(value.clone()),
                    ),
            );
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        fact_rows.push(row.into_any_element());
    }

    let raw_json = raw_json_text(event);
    let event_json = event_json_text(event);
    let copy_raw = raw_json.clone();
    let raw_block = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(9.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().faint))
                        .child(i18n::t("app.detail.raw_payload")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            action_button(
                                SharedString::from(format!("copy-json-{}", event.id)),
                                i18n::t("app.detail.copy_json"),
                                theme().text,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.copy_text(
                                        i18n::t("app.copy.raw_json_label"),
                                        copy_raw.clone(),
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            action_button(
                                SharedString::from(format!("copy-event-{}", event.id)),
                                i18n::t("app.detail.copy_event"),
                                theme().text,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.copy_text(
                                        i18n::t("app.detail.event_json_label"),
                                        event_json.clone(),
                                        cx,
                                    );
                                },
                            )),
                        ),
                ),
        )
        .child(
            div()
                .id(SharedString::from(format!("raw-{}", event.id)))
                .max_h(px(260.0))
                .overflow_y_scroll()
                .track_scroll(detail_scroll)
                .occlude()
                .bg(rgb(theme().bg))
                .border_1()
                .border_color(rgb(theme().line))
                .rounded_sm()
                .p(px(8.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().detail_text))
                .whitespace_normal()
                .child(raw_json),
        );

    div()
        .flex()
        .bg(rgb(theme().bg2))
        .border_b_1()
        .border_color(rgb(theme().line2))
        .child(div().flex_none().w(px(W_BAR)).bg(rgb(theme().sel_bar)))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(px(20.0))
                .px(px(14.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .children(fact_rows)
                        .children(query_result_section(event, event_detail))
                        .children(statement_section(event, event_detail, cx))
                        .children(group_section(event, event_detail, cx)),
                )
                .child(raw_block),
        )
}

/// A ranked row of a Panel breakdown list and what activating it does.
struct BreakdownRow {
    value: String,
    detail: String,
    count: i64,
    action: DashboardRowAction,
}

/// Recent incidents with their rich fields, falling back to the legacy
/// `incidents.latest` rows until the API sends `recent_incidents`.
fn dashboard_incident_rows(dashboard: &Dashboard) -> Vec<DashboardRecentIncident> {
    if !dashboard.recent_incidents.is_empty() {
        return dashboard.recent_incidents.clone();
    }
    dashboard
        .incidents
        .latest
        .iter()
        .map(DashboardRecentIncident::from_incident)
        .collect()
}

fn dash_section_focus(title: &str, hint: String, focused: bool) -> Div {
    let section = dash_section(title, hint);
    if focused {
        section.border_color(rgb(theme().sel_bar))
    } else {
        section
    }
}

fn dash_empty(message: &str) -> Div {
    div()
        .py(px(8.0))
        .text_size(px(11.0))
        .text_color(rgb(theme().faint))
        .child(message.to_string())
}

fn health_label(text: &str) -> Div {
    div()
        .flex_none()
        .w(px(220.0))
        .text_size(px(10.5))
        .text_color(rgb(theme().muted))
        .child(text.to_string())
}

fn dashboard_list_row(id: String, selected: bool, clickable: bool) -> Stateful<Div> {
    let row = div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .h(px(26.0))
        .border_b_1()
        .border_color(rgb(theme().line));
    let row = if selected {
        row.bg(rgb(theme().selection))
    } else if clickable {
        row.hover(|style| style.bg(rgb(theme().hover)))
    } else {
        row
    };
    if clickable {
        row.cursor_pointer()
    } else {
        row
    }
}

fn dash_section(title: &str, hint: String) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(4.0))
        .p(px(8.0))
        .border_1()
        .border_color(rgb(theme().line))
        .rounded_sm()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().accent))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .truncate()
                        .child(hint),
                ),
        )
}

fn summary_chip(
    id: &'static str,
    label: &'static str,
    value: i64,
    color: u32,
    previous: Option<i64>,
    target: DashboardTarget,
    cx: &mut Context<ControlPlane>,
) -> AnyElement {
    let delta = api::dashboard_delta(value, previous);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.0))
        .h(px(30.0))
        .px(px(10.0))
        .border_1()
        .border_color(rgb(theme().line2))
        .rounded_sm()
        .bg(rgb(theme().bg3))
        .cursor_pointer()
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(label),
        )
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(color))
                .child(format::format_count(value)),
        )
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(delta_color(delta)))
                .child(delta.label()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.dashboard_click(target.clone(), cx);
        }))
        .hover(|style| {
            style
                .bg(rgb(theme().selection))
                .border_color(rgb(theme().sel_bar))
        })
        .into_any_element()
}

fn delta_color(delta: DashboardDelta) -> u32 {
    match delta.trend {
        DeltaTrend::Up => theme().warn,
        DeltaTrend::Down => theme().success,
        DeltaTrend::Flat => theme().muted,
        DeltaTrend::NoPrevious | DeltaTrend::NoBase => theme().faint,
    }
}

/// One entry of a ranked list: value, count, last seen, click target.
struct RankedRow {
    value: String,
    count: i64,
    last_at: Option<String>,
    target: DashboardTarget,
}

fn render_ranked(
    id: &'static str,
    title: &str,
    empty: &str,
    rows: Vec<RankedRow>,
    now: DateTime<Utc>,
    cx: &mut Context<ControlPlane>,
) -> Div {
    let mut section = dash_section(
        title,
        i18n::t("app.dashboard.ranked_hint").to_string(),
    )
    .flex_1();
    if rows.is_empty() {
        section = section.child(
            div()
                .py(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child(empty.to_string()),
        );
    }
    for (index, row) in rows.into_iter().enumerate() {
        let target = row.target;
        section = section.child(
            selectable_row(format!("{id}-{index}"), false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dashboard_click(target.clone(), cx);
                }))
                .child(cell_text(&row.value, theme().text, None, false, 11.0))
                .child(cell_text(
                    &format::format_count(row.count),
                    theme().danger,
                    Some(64.0),
                    true,
                    11.0,
                ))
                .child(cell_text(
                    &relative_or_dash(row.last_at.as_deref(), now),
                    theme().muted,
                    Some(90.0),
                    false,
                    11.0,
                )),
        );
    }
    section
}

fn instance_title(id: &str, name: &str) -> String {
    if name.is_empty() || name == id {
        id.to_string()
    } else {
        format!("{name} ({id})")
    }
}

fn dashboard_empty_state(range: DashRange) -> (&'static str, String) {
    let message = if range == DashRange::All {
        i18n::t("app.dashboard.empty_all")
    } else {
        i18n::t("app.dashboard.empty_window")
    };
    (
        message,
        i18n::t_fmt(
            "app.dashboard.empty_window_label",
            &[("window", &range.window_label().to_string())],
        ),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttentionSeverity {
    Critical,
    Warn,
    Info,
    Other,
}

impl AttentionSeverity {
    fn parse(value: &str) -> Self {
        match value.trim() {
            "critical" => Self::Critical,
            "warn" => Self::Warn,
            "info" => Self::Info,
            _ => Self::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Critical => i18n::t("app.severity.critical"),
            Self::Warn => i18n::t("app.severity.warn"),
            Self::Info => "info",
            Self::Other => i18n::t("app.severity.other"),
        }
    }
}

fn attention_severity_color(severity: AttentionSeverity) -> u32 {
    match severity {
        AttentionSeverity::Critical => theme().danger,
        AttentionSeverity::Warn => theme().warn,
        AttentionSeverity::Info => theme().accent,
        AttentionSeverity::Other => theme().muted,
    }
}

fn attention_code_label(code: &str) -> String {
    match code.trim() {
        "agent_offline" => i18n::t("app.attention.agent_offline").to_string(),
        "audit_error" => i18n::t("app.attention.audit_error").to_string(),
        "coverage_at_risk" => i18n::t("app.attention.coverage_at_risk").to_string(),
        "coverage_exceeded" => i18n::t("app.attention.coverage_exceeded").to_string(),
        "exclusions_degraded" => i18n::t("app.attention.exclusions_degraded").to_string(),
        "integrity_invalid" => i18n::t("app.attention.integrity_invalid").to_string(),
        "integrity_missing_hours" => {
            i18n::t("app.attention.integrity_missing_hours").to_string()
        }
        "deliveries_failed" => i18n::t("app.attention.deliveries_failed").to_string(),
        "baseline_changes" => i18n::t("app.attention.baseline_changes").to_string(),
        "" => i18n::t("app.attention.default").to_string(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AttentionAction {
    Agents { instance_id: Option<String> },
    Settings,
    Integrity { instance_id: Option<String> },
}

impl AttentionAction {
    fn label(&self) -> &'static str {
        match self {
            AttentionAction::Agents { .. } => i18n::t("app.attention.open_agents"),
            AttentionAction::Settings => i18n::t("app.attention.open_settings"),
            AttentionAction::Integrity { .. } => i18n::t("app.attention.open_integrity"),
        }
    }
}

fn attention_action(item: &DashboardAttentionItem) -> Option<AttentionAction> {
    let instance_id = item
        .instance_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    match item.kind.trim() {
        "agent" => Some(AttentionAction::Agents { instance_id }),
        // Settings already hosts the channels and delivery history sections.
        "delivery" => Some(AttentionAction::Settings),
        "integrity" => Some(AttentionAction::Integrity { instance_id }),
        _ => match item.code.trim() {
            "integrity_missing_hours" | "integrity_invalid" => {
                Some(AttentionAction::Integrity { instance_id })
            }
            _ => None,
        },
    }
}

fn attention_actionable(dashboard: &Dashboard) -> Vec<AttentionAction> {
    dashboard
        .attention
        .as_ref()
        .map(|attention| {
            attention
                .items
                .iter()
                .filter_map(attention_action)
                .collect()
        })
        .unwrap_or_default()
}

fn attention_activation(dashboard: &Dashboard, selected: usize) -> Option<DashboardRowAction> {
    attention_actionable(dashboard)
        .get(selected)
        .cloned()
        .map(DashboardRowAction::Attention)
}

fn attention_instance_label(
    instance_id: Option<&str>,
    instance_name: Option<&str>,
) -> Option<String> {
    let id = instance_id.map(str::trim).filter(|value| !value.is_empty());
    let name = instance_name.map(str::trim).filter(|value| !value.is_empty());
    match (id, name) {
        (None, None) => None,
        (Some(id), None) => Some(id.to_string()),
        (None, Some(name)) => Some(name.to_string()),
        (Some(id), Some(name)) => Some(instance_title(id, name)),
    }
}

fn attention_time_value(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        "—".to_string()
    } else {
        format::format_exact(value)
    }
}

fn attention_time_label(value: Option<&str>, now: DateTime<Utc>) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => format!(
            "{} · {}",
            format::format_relative(value, now),
            format::format_exact(value)
        ),
        None => "—".to_string(),
    }
}

fn attention_item_meta(item: &DashboardAttentionItem, now: DateTime<Utc>) -> String {
    let mut parts = Vec::new();
    if item.count > 0 {
        parts.push(format!("× {}", format::format_count(item.count)));
    }
    if let Some(last_at) = item
        .last_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        parts.push(format::format_relative(last_at, now));
    }
    parts.join(" · ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AttentionRowView {
    label: String,
    severity: AttentionSeverity,
    severity_label: &'static str,
    instance: Option<String>,
    meta: String,
    action: Option<AttentionAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IntegrityWidgetView {
    last_seal: String,
    missing_hours: i64,
    invalid_instances: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeliveriesWidgetView {
    failed: i64,
    last_failed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BaselineWidgetView {
    changes: i64,
    last_change: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaintenanceNoticeView {
    instance: String,
    starts_at: String,
    ends_at: String,
    note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AttentionView {
    rows: Vec<AttentionRowView>,
    all_clear: bool,
    integrity: IntegrityWidgetView,
    deliveries: DeliveriesWidgetView,
    baseline: BaselineWidgetView,
    maintenance: Vec<MaintenanceNoticeView>,
}

fn attention_view(attention: &DashboardAttention, now: DateTime<Utc>) -> AttentionView {
    let rows: Vec<AttentionRowView> = attention
        .items
        .iter()
        .map(|item| {
            let severity = AttentionSeverity::parse(&item.severity);
            AttentionRowView {
                label: attention_code_label(&item.code),
                severity,
                severity_label: severity.label(),
                instance: attention_instance_label(
                    item.instance_id.as_deref(),
                    item.instance_name.as_deref(),
                ),
                meta: attention_item_meta(item, now),
                action: attention_action(item),
            }
        })
        .collect();
    let maintenance: Vec<MaintenanceNoticeView> = attention
        .maintenance_active
        .iter()
        .map(|window| {
            let instance = attention_instance_label(
                window.instance_id.as_deref(),
                window.instance_name.as_deref(),
            )
            .unwrap_or_else(|| i18n::t("app.dashboard.all_instances").to_string());
            let note = window.note.trim();
            MaintenanceNoticeView {
                instance,
                starts_at: attention_time_value(&window.starts_at),
                ends_at: attention_time_value(&window.ends_at),
                note: (!note.is_empty()).then(|| note.to_string()),
            }
        })
        .collect();
    let invalid_instances = attention
        .integrity
        .instances
        .iter()
        .filter(|instance| instance.valid == Some(false))
        .count();
    let all_clear = rows.is_empty() && maintenance.is_empty();
    AttentionView {
        rows,
        all_clear,
        integrity: IntegrityWidgetView {
            last_seal: attention_time_label(
                attention.integrity.last_seal_at.as_deref(),
                now,
            ),
            missing_hours: attention.integrity.missing_hours,
            invalid_instances,
        },
        deliveries: DeliveriesWidgetView {
            failed: attention.deliveries.failed,
            last_failed: attention_time_label(
                attention.deliveries.last_failed_at.as_deref(),
                now,
            ),
        },
        baseline: BaselineWidgetView {
            changes: attention.baseline.changes,
            last_change: attention_time_label(
                attention.baseline.last_change_at.as_deref(),
                now,
            ),
        },
        maintenance,
    }
}

fn attention_widget_line(label: &str, value: String, color: u32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(2.0))
        .child(
            div()
                .flex_none()
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .truncate()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .child(value),
        )
}

impl ControlPlane {
    fn render_dashboard(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let instance_label = self
            .dashboard_instance
            .clone()
            .unwrap_or_else(|| i18n::t("app.picker.all").to_string());
        let mut range_buttons = div().flex().items_center().gap(px(4.0));
        for range in DashRange::ALL {
            let active = self.dashboard_range == range;
            range_buttons = range_buttons.child(
                div()
                    .id(SharedString::from(format!("dash-range-{}", range.key())))
                    .flex()
                    .items_center()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg3
                    }))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(rgb(if active { theme().text } else { theme().muted }))
                    .child(range.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.dashboard_range != range {
                            this.dashboard_range = range;
                            this.refresh_dashboard(cx);
                        }
                    }))
                    .hover(|style| {
                        style
                            .bg(rgb(theme().selection))
                            .border_color(rgb(theme().sel_bar))
                    }),
            );
        }
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme().text))
                            .child(i18n::t("app.dashboard.title")),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().muted))
                            .truncate()
                            .child(i18n::t_fmt(
                                "app.dashboard.subtitle",
                                &[
                                    (
                                        "window",
                                        &self.dashboard_range.window_label().to_string(),
                                    ),
                                    ("instance", &instance_label),
                                ],
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .child(range_buttons)
                    .child(self.render_filter_control(
                        "dash-instance",
                        i18n::t("app.audit.filter_instance"),
                        instance_label,
                        Picker::DashInstance,
                        self.dashboard_instance.is_some(),
                        cx,
                    ))
                    .child(
                        action_button(
                            "dash-refresh",
                            if self.dashboard_loading {
                                i18n::t("app.preview.refreshing")
                            } else {
                                i18n::t("app.dashboard.refresh")
                            },
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            );
        let root = div().flex().flex_col().flex_1().min_h_0().child(header);
        let error = self
            .dashboard_error
            .clone()
            .or_else(|| self.startup_error.clone());
        match (&self.dashboard, error) {
            (None, Some(error)) => root.child(render_error_state(&error)),
            (None, None) => root.child(render_loading_state(&self.api_base)),
            (Some(dashboard), error) => {
                root.child(self.render_dashboard_body(dashboard, error, now, cx))
            }
        }
    }

    fn render_dashboard_attention(
        &self,
        attention: &DashboardAttention,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let view = attention_view(attention, now);
        let actionable = view.rows.iter().any(|row| row.action.is_some());
        let focused = self.dashboard_pane == DashboardPane::Attention;
        let selected = self.dashboard_selected[DashboardPane::Attention.index()];
        let hint = if view.all_clear {
            i18n::t("app.dashboard.attention_hint_none").to_string()
        } else if actionable {
            if focused {
                i18n::t("app.dashboard.hint_row").to_string()
            } else {
                i18n::t("app.dashboard.hint_tab").to_string()
            }
        } else {
            i18n::t("app.dashboard.hint_info").to_string()
        };
        let mut band = dash_section_focus(
            i18n::t("app.dashboard.attention_title"),
            hint,
            focused && actionable,
        );
        if view.all_clear {
            band = band.child(
                div()
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().success))
                    .child(i18n::t("app.dashboard.attention_clear")),
            );
        }
        let mut actionable_index = 0usize;
        for (index, row) in view.rows.iter().enumerate() {
            let color = attention_severity_color(row.severity);
            let is_actionable = row.action.is_some();
            let is_focused =
                focused && is_actionable && actionable_index == selected;
            if is_actionable {
                actionable_index += 1;
            }
            let mut element = dashboard_list_row(
                format!("dash-attention-{index}"),
                is_focused,
                is_actionable,
            );
            if let Some(action) = &row.action {
                let action = action.clone();
                element = element.on_click(cx.listener(move |this, _, _, cx| {
                    this.dashboard_row_action(DashboardRowAction::Attention(action.clone()), cx);
                }));
            }
            let mut line = element
                .child(row_gutter(is_focused))
                .child(div().flex_none().w(px(3.0)).h(px(24.0)).bg(rgb(color)))
                .child(status_cell(row.severity_label, color, Some(96.0)))
                .child(cell_text(&row.label, theme().text, None, true, 11.0));
            if let Some(instance) = &row.instance {
                line = line.child(cell_text(instance, theme().muted, Some(150.0), false, 10.5));
            }
            if !row.meta.is_empty() {
                line = line.child(cell_text(&row.meta, theme().muted, Some(140.0), false, 10.5));
            }
            if let Some(action) = &row.action {
                line = line.child(cell_text(
                    action.label(),
                    theme().accent,
                    Some(112.0),
                    true,
                    10.5,
                ));
            }
            band = band.child(line);
        }
        for notice in &view.maintenance {
            let mut text = i18n::t_fmt(
                "app.dashboard.maintenance",
                &[
                    ("instance", &notice.instance),
                    ("start", &notice.starts_at),
                    ("end", &notice.ends_at),
                ],
            );
            if let Some(note) = &notice.note {
                text.push_str(&format!(" · {note}"));
            }
            band = band.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .py(px(3.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().warn))
                    .child("◆")
                    .child(text),
            );
        }
        let widgets = div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(10.0))
            .child(
                dash_section(
                    i18n::t("app.dashboard.integrity_title"),
                    i18n::t("app.dashboard.integrity_hint").to_string(),
                )
                .flex_1()
                .min_w(px(210.0))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.last_seal"),
                    view.integrity.last_seal.clone(),
                    theme().text,
                ))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.missing_hours"),
                    format::format_count(view.integrity.missing_hours),
                    if view.integrity.missing_hours > 0 {
                        theme().warn
                    } else {
                        theme().muted
                    },
                ))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.invalid_instances"),
                    format::format_count(view.integrity.invalid_instances as i64),
                    if view.integrity.invalid_instances > 0 {
                        theme().danger
                    } else {
                        theme().muted
                    },
                )),
            )
            .child(
                dash_section(
                    i18n::t("app.dashboard.deliveries_title"),
                    i18n::t("app.dashboard.in_range").to_string(),
                )
                .flex_1()
                .min_w(px(210.0))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.failed"),
                    format::format_count(view.deliveries.failed),
                    if view.deliveries.failed > 0 {
                        theme().warn
                    } else {
                        theme().muted
                    },
                ))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.last_failed"),
                    view.deliveries.last_failed.clone(),
                    theme().text,
                )),
            )
            .child(
                dash_section(
                    i18n::t("app.dashboard.baseline_title"),
                    i18n::t("app.dashboard.in_range").to_string(),
                )
                .flex_1()
                .min_w(px(210.0))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.changes"),
                    format::format_count(view.baseline.changes),
                    if view.baseline.changes > 0 {
                        theme().accent
                    } else {
                        theme().muted
                    },
                ))
                .child(attention_widget_line(
                    i18n::t("app.dashboard.last_change"),
                    view.baseline.last_change.clone(),
                    theme().text,
                )),
            );
        div().flex().flex_col().gap(px(10.0)).child(band).child(widgets)
    }

    fn render_dashboard_body(
        &self,
        d: &Dashboard,
        error: Option<String>,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut body = div()
            .id("dashboard-scroll")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Dashboard.index()]);
        if let Some(error) = error {
            body = body.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt("app.error.refresh", &[("error", &error)])),
            );
        }
        if let Some(attention) = d.attention.as_ref() {
            body = body.child(self.render_dashboard_attention(attention, now, cx));
        }
        body = body.child(self.render_health_card(cx));
        body = body.child(self.render_activity(d, cx));

        let totals = &d.totals;
        let previous = d.previous.as_ref();
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(summary_chip(
                    "dash-total-events",
                    i18n::t("app.col.events"),
                    totals.events,
                    theme().text,
                    previous.map(|p| p.events),
                    DashboardTarget::Events,
                    cx,
                ))
                .child(summary_chip(
                    "dash-total-failed",
                    i18n::t("app.dashboard.total_failed"),
                    totals.failed,
                    theme().danger,
                    previous.map(|p| p.failed),
                    DashboardTarget::Failed,
                    cx,
                ))
                .child(summary_chip(
                    "dash-total-failed-logins",
                    i18n::t("app.dashboard.total_failed_logins"),
                    totals.failed_logins,
                    theme().danger,
                    previous.map(|p| p.failed_logins),
                    DashboardTarget::FailedLogins,
                    cx,
                ))
                .child(summary_chip(
                    "dash-total-ddl",
                    "DDL",
                    totals.ddl,
                    theme().ddl,
                    previous.map(|p| p.ddl),
                    DashboardTarget::Ddl,
                    cx,
                ))
                .child(summary_chip(
                    "dash-total-permission",
                    i18n::t("app.dashboard.total_permission"),
                    totals.permission,
                    theme().permission,
                    previous.map(|p| p.permission_changes),
                    DashboardTarget::Permission,
                    cx,
                )),
        );

        body = body.child(self.render_breakdowns(d, cx));

        let principals = d
            .top_failed_principals
            .iter()
            .map(|item| RankedRow {
                value: item.principal.clone(),
                count: item.count,
                last_at: item.last_at.clone(),
                target: DashboardTarget::Principal(item.principal.clone()),
            })
            .collect();
        let hosts = d
            .top_failed_hosts
            .iter()
            .map(|item| RankedRow {
                value: item.client_host.clone(),
                count: item.count,
                last_at: item.last_at.clone(),
                target: DashboardTarget::Host(item.client_host.clone()),
            })
            .collect();
        body = body.child(
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(render_ranked(
                    "dash-principal",
                    i18n::t("app.dashboard.top_failed_principals"),
                    i18n::t("app.dashboard.no_failed_events"),
                    principals,
                    now,
                    cx,
                ))
                .child(render_ranked(
                    "dash-host",
                    i18n::t("app.dashboard.top_failed_hosts"),
                    i18n::t("app.dashboard.no_failed_events"),
                    hosts,
                    now,
                    cx,
                )),
        );

        body = body.child(self.render_recent_changes(d, now, cx));
        body = body.child(self.render_fleet(d, now, cx));
        body = body.child(self.render_fleet_health(d));
        body.child(self.render_dashboard_alarms(d, now, cx))
    }

    fn render_activity(&self, d: &Dashboard, cx: &mut Context<Self>) -> Div {
        let mut section = dash_section(
            i18n::t("app.dashboard.activity_title"),
            i18n::t("app.dashboard.activity_hint").to_string(),
        );
        if d.totals.events == 0 {
            let (message, window) = dashboard_empty_state(self.dashboard_range);
            return section.child(empty_state(message, &window));
        }
        let series = &d.series;
        let bucket_seconds = d.range.bucket_seconds;
        let max = series
            .iter()
            .map(|point| point.total())
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let scale = (CHART_H - 4.0) / max;

        let mut legend = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .text_size(px(10.0));
        for (key, label) in category_entries() {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(rgb(theme().muted))
                    .child(div().flex_none().size(px(7.0)).bg(rgb(category_color(key))))
                    .child(label),
            );
        }
        legend = legend.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_color(rgb(theme().muted))
                .child(
                    div()
                        .flex_none()
                        .w(px(7.0))
                        .h(px(3.0))
                        .bg(rgb(theme().danger)),
                )
                .child(i18n::t("app.dashboard.failed_marker")),
        );

        let readout = match self.hover_bucket.and_then(|index| series.get(index)) {
            Some(point) => i18n::t_fmt(
                "app.dashboard.readout",
                &[
                    (
                        "bucket",
                        &format::format_bucket_tooltip(&point.t, &point.end, bucket_seconds),
                    ),
                    ("total", &format::format_count(point.total())),
                    ("login", &point.login.to_string()),
                    ("ddl", &point.ddl.to_string()),
                    ("dml", &point.dml.to_string()),
                    ("permission", &point.permission.to_string()),
                    ("admin", &point.admin.to_string()),
                    ("failed", &point.failed.to_string()),
                ],
            ),
            None => "—".to_string(),
        };

        let mut columns: Vec<AnyElement> = Vec::new();
        let mut axis: Vec<AnyElement> = Vec::new();
        let labelled = format::axis_label_indexes(series.len());
        for (index, point) in series.iter().enumerate() {
            let hovered = self.hover_bucket == Some(index);
            let t = point.t.clone();
            let end = point.end.clone();
            let mut column = div()
                .id(SharedString::from(format!("bar-{index}")))
                .flex()
                .flex_col()
                .justify_end()
                .flex_1()
                .min_w_0()
                .h_full()
                .cursor_pointer()
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hover_bucket = Some(index);
                    } else if this.hover_bucket == Some(index) {
                        this.hover_bucket = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dashboard_click(
                        DashboardTarget::Bucket {
                            t: t.clone(),
                            end: end.clone(),
                        },
                        cx,
                    );
                }));
            if hovered {
                column = column.bg(rgb(theme().bg3));
            }
            if point.failed > 0 {
                column = column.child(
                    div()
                        .flex_none()
                        .w_full()
                        .h(px(3.0))
                        .bg(rgb(theme().danger)),
                );
            }
            for (count, color) in [
                (point.admin, theme().admin),
                (point.permission, theme().permission),
                (point.dml, theme().dml),
                (point.ddl, theme().ddl),
                (point.login, theme().login),
            ] {
                if count > 0 {
                    let height = (count as f32 * scale).max(1.0);
                    column = column.child(div().flex_none().w_full().h(px(height)).bg(rgb(color)));
                }
            }
            columns.push(column.into_any_element());

            let mut cell = div().relative().flex_1().min_w_0().h_full();
            if labelled.contains(&index) {
                cell = cell.child(
                    div()
                        .absolute()
                        .left_0()
                        .whitespace_nowrap()
                        .text_size(px(9.5))
                        .text_color(rgb(theme().faint))
                        .child(format::format_bucket_label(&point.t, bucket_seconds)),
                );
            }
            axis.push(cell.into_any_element());
        }

        section = section
            .child(legend)
            .child(
                div()
                    .h(px(16.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .truncate()
                    .child(readout),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(1.0))
                    .h(px(CHART_H))
                    .border_b_1()
                    .border_color(rgb(theme().line2))
                    .children(columns),
            )
            .child(div().flex().gap(px(1.0)).h(px(16.0)).children(axis));
        section
    }

    fn render_breakdowns(&self, d: &Dashboard, cx: &mut Context<Self>) -> Div {
        let databases: Vec<BreakdownRow> = d
            .by_database
            .iter()
            .map(|row| BreakdownRow {
                value: row.database_name.clone(),
                detail: row.instance_id.clone(),
                count: row.count,
                action: DashboardRowAction::Drill(DashboardTarget::Database {
                    instance_id: row.instance_id.clone(),
                    database_name: row.database_name.clone(),
                }),
            })
            .collect();
        let objects: Vec<BreakdownRow> = d
            .top_objects
            .iter()
            .map(|row| BreakdownRow {
                value: row.object_name.clone(),
                detail: String::new(),
                count: row.count,
                action: DashboardRowAction::Drill(DashboardTarget::Object(row.object_name.clone())),
            })
            .collect();
        let applications: Vec<BreakdownRow> = d
            .top_applications
            .iter()
            .map(|row| BreakdownRow {
                value: row.application_name.clone(),
                detail: String::new(),
                count: row.count,
                // No exact application filter exists in the audit log.
                action: DashboardRowAction::None,
            })
            .collect();
        div()
            .flex()
            .items_start()
            .gap(px(10.0))
            .child(self.render_breakdown(
                "dash-by-database",
                i18n::t("app.dashboard.by_database"),
                i18n::t("app.dashboard.by_database_empty"),
                databases,
                DashboardPane::Databases,
                cx,
            ))
            .child(self.render_breakdown(
                "dash-top-object",
                i18n::t("app.dashboard.top_objects"),
                i18n::t("app.dashboard.objects_empty"),
                objects,
                DashboardPane::Objects,
                cx,
            ))
            .child(self.render_breakdown(
                "dash-top-application",
                i18n::t("app.dashboard.top_applications"),
                i18n::t("app.dashboard.applications_empty"),
                applications,
                DashboardPane::Applications,
                cx,
            ))
    }

    fn render_breakdown(
        &self,
        id: &'static str,
        title: &str,
        empty: &str,
        rows: Vec<BreakdownRow>,
        pane: DashboardPane,
        cx: &mut Context<Self>,
    ) -> Div {
        let focused = self.dashboard_pane == pane;
        let selected = self.dashboard_selected[pane.index()];
        let has_action = rows
            .iter()
            .any(|row| !matches!(&row.action, DashboardRowAction::None));
        let hint = if !has_action {
            i18n::t("app.dashboard.hint_read_only").to_string()
        } else if focused {
            i18n::t("app.dashboard.hint_open_row").to_string()
        } else {
            i18n::t("app.dashboard.hint_tab").to_string()
        };
        let mut section = dash_section_focus(title, hint, focused).flex_1().min_w_0();
        if rows.is_empty() {
            return section.child(dash_empty(empty));
        }
        for (index, row) in rows.into_iter().enumerate() {
            let is_selected = focused && index == selected;
            let clickable = !matches!(&row.action, DashboardRowAction::None);
            let action = row.action.clone();
            let mut element = dashboard_list_row(format!("{id}-{index}"), is_selected, clickable);
            if clickable {
                element = element.on_click(cx.listener(move |this, _, _, cx| {
                    this.dashboard_row_action(action.clone(), cx);
                }));
            }
            section = section.child(
                element
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(&row.value, theme().text, None, true, 11.0))
                    .child(cell_text(&row.detail, theme().muted, None, false, 10.5))
                    .child(cell_text(
                        &format::format_count(row.count),
                        theme().faint,
                        Some(54.0),
                        false,
                        11.0,
                    )),
            );
        }
        section
    }

    fn render_recent_changes(
        &self,
        d: &Dashboard,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut section = dash_section(
            i18n::t("app.dashboard.recent_changes"),
            i18n::t("app.dashboard.recent_hint").to_string(),
        );
        if d.recent_changes.is_empty() {
            return section.child(
                div()
                    .py(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.dashboard.recent_empty")),
            );
        }
        for (index, event) in d.recent_changes.iter().enumerate() {
            let target = DashboardTarget::Change(Box::new(event.clone()));
            section = section.child(
                selectable_row(format!("dash-change-{index}"), false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard_click(target.clone(), cx);
                    }))
                    .child(fixed_cell(
                        cell_text(
                            &format::format_relative(&event.occurred_at, now),
                            theme().muted,
                            None,
                            false,
                            11.0,
                        ),
                        W_TIME,
                    ))
                    .child(category_cell(event, Some(W_CAT)))
                    .child(cell_text(
                        &event.action,
                        theme().text,
                        Some(W_ACTION),
                        true,
                        11.0,
                    ))
                    .child(cell_text(&event.principal, theme().text, None, false, 11.0))
                    .child(cell_text(
                        &event.instance_id,
                        theme().muted,
                        None,
                        false,
                        11.0,
                    ))
                    .child(match &event.database_name {
                        Some(database) => cell_text(database, theme().muted, None, false, 11.0),
                        None => cell_text(
                            i18n::t("app.audit.server"),
                            theme().faint,
                            None,
                            false,
                            11.0,
                        ),
                    })
                    .child(outcome_cell(event.success, Some(W_OUTCOME))),
            );
        }
        section
    }

    fn render_fleet(&self, d: &Dashboard, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let fleet = &d.fleet;
        let mut section = dash_section(
            i18n::t("app.dashboard.fleet_title"),
            i18n::t("app.dashboard.fleet_hint").to_string(),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(12.0))
                .text_size(px(11.0))
                .child(
                    div()
                        .text_color(rgb(theme().text))
                        .child(i18n::t_fmt(
                            "app.dashboard.instances_count",
                            &[("count", &fleet.instances.to_string())],
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(theme().success))
                        .child(i18n::t_fmt(
                            "app.dashboard.agents_online_count",
                            &[("count", &fleet.agents_online.to_string())],
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(if fleet.agents_offline > 0 {
                            theme().danger
                        } else {
                            theme().muted
                        }))
                        .child(i18n::t_fmt(
                            "app.dashboard.offline_count",
                            &[("count", &fleet.agents_offline.to_string())],
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(theme().muted))
                        .child(i18n::t_fmt(
                            "app.dashboard.no_agent_count",
                            &[("count", &fleet.instances_without_agent.to_string())],
                        )),
                ),
        );
        if fleet.items.is_empty() {
            return section.child(
                div()
                    .py(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.instances.empty_title")),
            );
        }
        section = section.child(table_head(&[
            (i18n::t("app.col.instance"), None),
            (i18n::t("app.col.agent"), Some(100.0)),
            (i18n::t("app.col.last_seen"), Some(110.0)),
            (i18n::t("app.col.last_event"), Some(110.0)),
            (i18n::t("app.col.events"), Some(80.0)),
        ]));
        for (index, item) in fleet.items.iter().enumerate() {
            let id = item.id.clone();
            let agent = if item.agent_online {
                status_cell(i18n::t("app.status.online"), theme().success, Some(100.0))
            } else if item.agent_last_seen_at.is_none() {
                status_cell(i18n::t("app.status.no_agent"), theme().faint, Some(100.0))
            } else {
                status_cell(
                    i18n::t("app.status.disconnected"),
                    theme().danger,
                    Some(100.0),
                )
            };
            section = section.child(
                selectable_row(format!("dash-fleet-{index}"), false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard_click(DashboardTarget::Instance(id.clone()), cx);
                    }))
                    .child(row_bar(false))
                    .child(row_gutter(false))
                    .child(cell_text(
                        &instance_title(&item.id, &item.name),
                        theme().text,
                        None,
                        true,
                        11.0,
                    ))
                    .child(agent)
                    .child(cell_text(
                        &relative_or_dash(item.agent_last_seen_at.as_deref(), now),
                        theme().muted,
                        Some(110.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(item.last_event_at.as_deref(), now),
                        theme().muted,
                        Some(110.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &format::format_count(item.events_in_range),
                        theme().text,
                        Some(80.0),
                        false,
                        11.0,
                    )),
            );
        }
        section
    }

    fn render_fleet_health(&self, d: &Dashboard) -> Div {
        let mut section = dash_section(
            i18n::t("app.dashboard.fleet_health_title"),
            i18n::t("app.dashboard.fleet_health_hint").to_string(),
        );
        let mut versions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(4.0));
        if d.agents_by_version.is_empty() {
            versions = versions.child(dash_empty(i18n::t("app.dashboard.no_versions")));
        } else {
            for item in &d.agents_by_version {
                let label = if item.version.trim().is_empty() {
                    i18n::t("app.dashboard.unknown_version").to_string()
                } else {
                    api::version_label(&item.version)
                };
                versions = versions.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(11.0))
                        .child(div().text_color(rgb(theme().text)).child(label))
                        .child(
                            div()
                                .text_color(rgb(theme().faint))
                                .child(format!("× {}", format::format_count(item.count))),
                        ),
                );
            }
        }
        section = section.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(health_label(i18n::t("app.dashboard.agents_by_version")))
                .child(versions.flex_1().min_w_0()),
        );

        let certs = d.certs_expiring_30d;
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(health_label(i18n::t("app.dashboard.certs_expiring")))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if certs > 0 {
                            theme().warn
                        } else {
                            theme().muted
                        }))
                        .child(format::format_count(certs)),
                ),
        );

        let mut inventory = div().flex().flex_col().gap(px(2.0));
        if d.instances_without_inventory.is_empty() {
            inventory = inventory.child(dash_empty(i18n::t("app.dashboard.all_inventory")));
        } else {
            for item in &d.instances_without_inventory {
                inventory = inventory.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().text))
                        .child(instance_title(&item.instance_id, &item.name)),
                );
            }
        }
        section = section.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(health_label(&i18n::t_fmt(
                    "app.dashboard.instances_without_inventory",
                    &[("count", &d.instances_without_inventory.len().to_string())],
                )))
                .child(inventory.flex_1().min_w_0()),
        );
        section
    }

    fn render_dashboard_alarms(
        &self,
        d: &Dashboard,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let incidents = &d.incidents;
        let focused = self.dashboard_pane == DashboardPane::Incidents;
        let selected = self.dashboard_selected[DashboardPane::Incidents.index()];
        let mut section = dash_section_focus(
            i18n::t("app.alarms.title"),
            i18n::t("app.dashboard.alarms_hint").to_string(),
            focused,
        )
        .child(
            div()
                .flex()
                .gap_x(px(12.0))
                .text_size(px(11.0))
                .child(
                    div()
                        .text_color(rgb(if incidents.open > 0 {
                            theme().danger
                        } else {
                            theme().muted
                        }))
                        .child(i18n::t_fmt(
                            "app.dashboard.open_count",
                            &[("count", &incidents.open.to_string())],
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(if incidents.ack > 0 {
                            theme().warn
                        } else {
                            theme().muted
                        }))
                        .child(i18n::t_fmt(
                            "app.dashboard.ack_count",
                            &[("count", &incidents.ack.to_string())],
                        )),
                ),
        );
        let rows = dashboard_incident_rows(d);
        if rows.is_empty() {
            return section.child(dash_empty(i18n::t("app.alarms.no_open_title")));
        }
        for (index, incident) in rows.iter().enumerate() {
            let status_color = match incident.status.as_str() {
                "open" => theme().danger,
                "ack" => theme().warn,
                _ => theme().success,
            };
            let is_selected = focused && index == selected;
            let rule_id = incident.rule_id.clone();
            let rule_name = incident.rule_name.clone();
            section = section.child(
                dashboard_list_row(format!("dash-incident-{}", incident.id), is_selected, true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_alarm_for_rule(rule_id.clone(), rule_name.clone(), cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(
                        &incident.rule_name,
                        theme().text,
                        None,
                        true,
                        11.0,
                    ))
                    .child(cell_text(
                        &incident.group_key,
                        theme().muted,
                        None,
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &format::format_count(incident.event_count),
                        theme().faint,
                        Some(64.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.opened_at.as_deref(), now),
                        theme().muted,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.last_event_at.as_deref(), now),
                        theme().muted,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(status_cell(
                        incident_status_label(&incident.status),
                        status_color,
                        Some(88.0),
                    )),
            );
        }
        section
    }
}

/// Width of the agents table's update column.
const AGENT_UPDATE_WIDTH: f32 = 470.0;
const W_HEALTH: f32 = 112.0;

fn agent_row(
    agent: &Agent,
    update_state: &AgentUpdateState,
    index: usize,
    is_selected: bool,
    now: DateTime<Utc>,
    can_mutate: bool,
    cx: &mut Context<ControlPlane>,
) -> AnyElement {
    let update_cell = match api::update_badge(agent) {
        Some(badge) => {
            let instance_id = agent.instance_id.clone();
            let (badge, badge_color) = match update_state.status_line(agent) {
                Some((line, is_error)) => (
                    line,
                    if is_error {
                        theme().danger
                    } else {
                        theme().accent
                    },
                ),
                None => (badge, theme().warn),
            };
            let cell = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(6.0))
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(badge_color))
                        .child(badge),
                )
                .child(
                    gated_button(
                        can_mutate,
                        SharedString::from(format!("agent-update-{}", agent.id)),
                        i18n::t("app.agent.update_button"),
                        theme().text,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select_row(View::Agents, index, cx);
                        this.ask_prepare_os_for(instance_id.clone(), cx);
                    })),
                );
            let cell = match update_state.button_label(agent) {
                Some(label) => {
                    let agent_id = agent.id.clone();
                    cell.child(
                        gated_button(
                            can_mutate,
                            SharedString::from(format!("agent-update-remote-{}", agent.id)),
                            label,
                            theme().text,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.select_row(View::Agents, index, cx);
                            this.agent_update_click(agent_id.clone(), cx);
                        })),
                    )
                }
                None => cell,
            };
            let cell = if matches!(update_state, AgentUpdateState::Confirming) {
                let agent_id = agent.id.clone();
                cell.child(
                    action_button(
                        SharedString::from(format!("agent-update-cancel-{}", agent.id)),
                        i18n::t("app.common.cancel"),
                        theme().muted,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.select_row(View::Agents, index, cx);
                        this.agent_update_cancel(&agent_id, cx);
                    })),
                )
            } else {
                cell
            };
            fixed_cell(cell, AGENT_UPDATE_WIDTH)
        }
        None => fixed_cell(
            div().flex().items_center().px(px(6.0)).child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.agent.up_to_date")),
            ),
            AGENT_UPDATE_WIDTH,
        ),
    };
    let row_agent_id = agent.id.clone();
    selectable_row(format!("agent-row-{}", agent.id), is_selected)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.click_agent_row(index, row_agent_id.clone(), cx);
        }))
        .child(row_bar(is_selected))
        .child(row_gutter(is_selected))
        .child(cell_text(&agent.id, theme().text, None, true, 11.0))
        .child(cell_text(
            non_empty(&agent.instance_id),
            theme().muted,
            None,
            false,
            11.0,
        ))
        .child(status_cell(
            if agent.online {
                i18n::t("app.status.online")
            } else {
                i18n::t("app.status.disconnected")
            },
            if agent.online {
                theme().success
            } else {
                theme().danger
            },
            Some(88.0),
        ))
        .child(health_view::health_cell(agent, cx))
        .child(cell_text(
            &relative_or_dash(agent.last_seen_at.as_deref(), now),
            theme().muted,
            Some(96.0),
            false,
            11.0,
        ))
        .child(cell_text(
            &api::version_label(&agent.version),
            theme().muted,
            Some(78.0),
            false,
            11.0,
        ))
        .child(revoked_cell(
            agent.revoked,
            agent.revoked_at.as_deref(),
            now,
            Some(W_REVOKED),
        ))
        .child(update_cell)
        .into_any_element()
}

fn agent_version_for_instance<'a>(agents: &'a [Agent], instance_id: &str) -> Option<&'a str> {
    agents
        .iter()
        .filter(|agent| agent.instance_id == instance_id)
        .map(|agent| agent.version.trim())
        .find(|version| !version.is_empty())
}

fn instance_agent_cell(
    instance: &Instance,
    version: Option<&str>,
    now: DateTime<Utc>,
    width: Option<f32>,
) -> Div {
    let last_seen = instance.agent_last_seen_at.as_deref();
    let (label, color) = if last_seen.is_none() {
        (i18n::t("app.status.no_agent"), theme().faint)
    } else if format::is_online(last_seen, now) {
        (i18n::t("app.status.online"), theme().success)
    } else {
        (i18n::t("app.status.disconnected"), theme().danger)
    };
    let mut cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(label.to_string());
    if let Some(version) = version {
        cell = cell.child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme().muted))
                .child(api::version_label(version)),
        );
    }
    sized_cell(cell, width)
}

fn host_label(instance: &Instance) -> String {
    if instance.host.is_empty() {
        "—".to_string()
    } else if instance.port > 0 {
        format!("{}:{}", instance.host, instance.port)
    } else {
        instance.host.clone()
    }
}

fn non_empty(value: &str) -> &str {
    if value.is_empty() {
        "—"
    } else {
        value
    }
}

fn relative_or_dash(value: Option<&str>, now: DateTime<Utc>) -> String {
    match value {
        Some(value) if !value.is_empty() => format::format_relative(value, now),
        _ => "—".to_string(),
    }
}

fn incident_status_label(status: &str) -> &str {
    match status {
        "open" => i18n::t("app.incident_status.open"),
        "ack" => i18n::t("app.incident_status.ack"),
        _ => i18n::t("app.incident_status.closed"),
    }
}

/// Filter of a rule plus the conditions it has on top of it.
fn rule_condition_summary(rule: &AlarmRule, zone: &str) -> String {
    let mut parts = vec![rule.filter.summary()];
    parts.extend(rule.conditions.texts(zone));
    parts.join(" · ")
}

fn rule_channel_summary(rule: &AlarmRule) -> String {
    let channel = if rule.channels.is_empty() {
        i18n::t("app.rule.log_only").to_string()
    } else {
        rule.channels
            .iter()
            .map(|channel| channel.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if rule.silence_minutes > 0 {
        i18n::t_fmt(
            "app.rule.silence",
            &[
                ("channel", &channel),
                ("minutes", &rule.silence_minutes.to_string()),
            ],
        )
    } else {
        channel
    }
}

fn event_time_label(value: Option<&str>, now: DateTime<Utc>) -> String {
    match value.filter(|value| !value.is_empty()) {
        Some(value) => format!(
            "{} · {}",
            format::format_relative(value, now),
            format::format_exact(value)
        ),
        None => i18n::t("app.settings.no_events").to_string(),
    }
}

/// Color of the update failure line: the release publishing no descriptor is
/// not an error of the console, so it is muted; every other failure is red.
fn update_failure_color(error: &str) -> u32 {
    if error == api::NO_DESCRIPTOR_ERROR {
        theme().muted
    } else {
        theme().danger
    }
}

fn footer_line(text: impl Into<String>, color: u32) -> Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text.into())
}

fn settings_row(label: &str, value: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .child(
            div()
                .flex_none()
                .w(px(220.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.5))
                .text_color(rgb(theme().text))
                .whitespace_normal()
                .child(value),
        )
}

fn view_header(title: &str, subtitle: String, hint: &str) -> Div {
    header_row(title, subtitle).child(
        div()
            .flex_shrink(1.0)
            .min_w_0()
            .truncate()
            .text_size(px(10.5))
            .text_color(rgb(theme().faint))
            .child(hint.to_string()),
    )
}

/// Like [`view_header`], showing whole hints only: each ` · ` part wraps as a
/// unit and the lines below the first are clipped, so put the most useful
/// first. The subtitle is not cut to make room for them.
fn view_header_fitted(title: &str, subtitle: String, hint: &str) -> Div {
    let hints = hint.split(" · ").enumerate().map(|(index, part)| {
        let separator = if index == 0 { "" } else { "· " };
        div().flex_none().child(format!("{separator}{part}"))
    });
    header_row(title, subtitle).child(
        div()
            .flex_1()
            .min_w_0()
            .h(px(16.0))
            .overflow_hidden()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_x(px(6.0))
            .whitespace_nowrap()
            .line_height(px(16.0))
            .text_size(px(10.5))
            .text_color(rgb(theme().faint))
            .children(hints),
    )
}

/// Title and subtitle of a view header; the caller adds the hints.
fn header_row(title: &str, subtitle: String) -> Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(12.0))
        .pb(px(8.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme().text))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .truncate()
                        .child(subtitle),
                ),
        )
}

fn section_label(title: &str, active: bool, hint: &str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if active {
                    theme().accent
                } else {
                    theme().faint
                }))
                .child(if active {
                    format!("› {title}")
                } else {
                    title.to_string()
                }),
        )
        .child(
            div()
                .min_w_0()
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .truncate()
                .child(if active { hint } else { "" }.to_string()),
        )
}

/// Applies a form save result: success closes the form and returns the notice
/// to show; an error keeps the form open with its message.
fn apply_rule_save_result(
    form: &mut Option<TextForm>,
    result: Result<String, String>,
) -> Option<String> {
    match result {
        Ok(notice) => {
            *form = None;
            Some(notice)
        }
        Err(error) => {
            if let Some(form) = form.as_mut() {
                form.submitting = false;
                form.error = Some(error);
            }
            None
        }
    }
}

fn format_minutes(minutes: f64) -> String {
    if (minutes.fract()).abs() < 1e-9 {
        format!("{}", minutes.round() as i64)
    } else {
        format!("{minutes}")
    }
}

fn valid_schedule_time(raw: &str, allow_24: bool) -> bool {
    let Some((hours, minutes)) = raw.trim().split_once(':') else {
        return false;
    };
    if hours.len() != 2 || minutes.len() != 2 {
        return false;
    }
    let (Ok(h), Ok(m)) = (hours.parse::<u32>(), minutes.parse::<u32>()) else {
        return false;
    };
    if h == 24 {
        allow_24 && m == 0
    } else {
        h <= 23 && m <= 59
    }
}

fn normalized_schedule_days(raw: &str) -> Result<Vec<&'static str>, String> {
    let tokens: Vec<String> = raw
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(|token| token.trim().to_lowercase())
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return Err(i18n::t("app.error.schedule_days").to_string());
    }
    let mut chosen: Vec<&'static str> = Vec::new();
    for token in tokens {
        let Some((key, _)) = alerts::DAYS
            .iter()
            .find(|(key, label)| *key == token.as_str() || label.to_lowercase() == token)
        else {
            return Err(i18n::t_fmt(
                "app.error.schedule_day",
                &[("token", &token)],
            ));
        };
        if !chosen.contains(key) {
            chosen.push(key);
        }
    }
    Ok(alerts::DAYS
        .iter()
        .map(|(key, _)| *key)
        .filter(|key| chosen.contains(key))
        .collect())
}

fn rule_draft_from_form(form: &TextForm) -> api::RuleDraft {
    let mut group_by = Vec::new();
    for (offset, field) in api::GROUP_BY_FIELDS.iter().enumerate() {
        if form.fields[RULE_GROUP_BY_START + offset].value == "1" {
            group_by.push((*field).to_string());
        }
    }
    let mut filter = form.filter_base.clone();
    for (index, _) in api::RULE_FILTER_KEYS.iter().enumerate() {
        let operator =
            api::FilterOperator::from_label(&form.fields[RULE_FILTER_OP_START + index].value)
                .unwrap_or_default();
        let value = form.fields[RULE_FILTER_VALUE_START + index].value.clone();
        *filter.key_mut(index) = api::FilterKeyState { operator, value };
    }
    for index in 0..api::RULE_FILTER_KEYS.len() {
        let conditions: Vec<api::FilterCondition> = form
            .filter_extra_keys
            .iter()
            .enumerate()
            .filter(|(_, key)| **key == index)
            .map(|(position, _)| {
                let field = RULE_FILTER_EXTRA_START + position * 2;
                api::FilterCondition {
                    operator: api::FilterOperator::from_label(&form.fields[field].value)
                        .unwrap_or_default(),
                    value: form.fields[field + 1].value.clone(),
                }
            })
            .collect();
        let empty =
            conditions.is_empty() && filter.key(index).operator == api::FilterOperator::None;
        filter.set_extra(index, conditions);
        if empty {
            filter.set_array(index, false);
        }
    }
    filter.set_success(success_from_label(&form.fields[RULE_SUCCESS_FIELD].value));
    api::RuleDraft {
        name: form.fields[0].value.clone(),
        filter,
        group_by,
        threshold: form.fields[RULE_THRESHOLD_FIELD].value.clone(),
        window_minutes: form.fields[RULE_WINDOW_FIELD].value.clone(),
        channel_ids: form.channel_ids.clone(),
        silence_minutes: form.fields[RULE_SILENCE_FIELD].value.clone(),
    }
}

impl ControlPlane {
    fn render_form(
        &self,
        form: &TextForm,
        preview: &PreviewState,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows: Vec<AnyElement> = Vec::new();
        for index in form.field_order() {
            let field = &form.fields[index];
            if !form.is_visible(index) {
                continue;
            }
            let active = index == form.active && form.is_navigable(index);
            let navigable = form.is_navigable(index);
            let cursor = if active { "▏" } else { "" };
            let is_choice = matches!(field.kind, FieldKind::Choice { .. });
            let is_categories = matches!(field.kind, FieldKind::Categories);
            let is_channels = matches!(field.kind, FieldKind::Channels);
            let picker = Picker::FormChoice(index);
            let open = is_choice && self.dropdown.is_open_for(picker);
            let mut row = div()
                .id(SharedString::from(format!("form-field-{index}")))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(rgb(theme().line))
                .bg(rgb(if active {
                    theme().selection
                } else {
                    theme().bg
                }));
            row = if is_categories || is_channels {
                row.min_h(px(30.0)).py(px(3.0))
            } else {
                row.h(px(30.0))
            };
            row = row
                .child(
                    div()
                        .flex_none()
                        .w(px(W_BAR))
                        .h(px(29.0))
                        .bg(rgb(if active { theme().sel_bar } else { theme().bg })),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(220.0))
                        .px(px(10.0))
                        .text_size(px(11.0))
                        .text_color(rgb(if active { theme().text } else { theme().muted }))
                        .child(field.label.to_string()),
                );
            if is_channels {
                row = row.child(self.render_rule_channels(form, active, cx));
            } else if is_categories {
                let selection = CategorySelection::parse(&field.value);
                let mut chips = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .flex_1()
                    .min_w_0()
                    .pr(px(8.0));
                if selection.is_all() {
                    chips = chips.child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(22.0))
                            .px(px(6.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(theme().accent))
                            .text_size(px(11.0))
                            .text_color(rgb(theme().accent))
                            .child(i18n::t("app.picker.all")),
                    );
                }
                for (option, (category_key, label)) in
                    form_category_entries().iter().enumerate()
                {
                    let on = selection.is_on(category_key);
                    let focused = active && form.category_focus == option;
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("form-category-{option}")))
                            .flex()
                            .items_center()
                            .h(px(22.0))
                            .px(px(6.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(if focused {
                                theme().sel_bar
                            } else if on {
                                theme().success
                            } else {
                                theme().line2
                            }))
                            .bg(rgb(if on { theme().selection } else { theme().bg2 }))
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .text_color(rgb(if on { theme().text } else { theme().muted }))
                            .child(format!("{} {label}", if on { "[x]" } else { "[ ]" }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                if let Some(form) =
                                    this.form.as_mut().filter(|form| !form.submitting)
                                {
                                    form.active = CATEGORY_FIELD;
                                    form.category_focus = option;
                                    form.toggle_category(option);
                                }
                                cx.notify();
                            })),
                    );
                }
                for unknown in selection.unknown() {
                    let value = unknown.to_string();
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("form-category-unknown-{value}")))
                            .flex()
                            .items_center()
                            .h(px(22.0))
                            .px(px(6.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(theme().warn))
                            .text_size(px(11.0))
                            .text_color(rgb(theme().warn))
                            .cursor_pointer()
                            .child(i18n::t_fmt(
                                "app.form.unknown_category",
                                &[("value", &value)],
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                if let Some(form) =
                                    this.form.as_mut().filter(|form| !form.submitting)
                                {
                                    form.active = CATEGORY_FIELD;
                                    form.remove_category(&value);
                                }
                                cx.notify();
                            })),
                    );
                }
                row = row.child(chips);
            } else if is_choice {
                let control = div()
                    .id(SharedString::from(format!("form-choice-{index}")))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .h(px(26.0))
                    .px(px(8.0))
                    .border_1()
                    .border_color(rgb(if open || active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .rounded_sm()
                    .bg(rgb(if open { theme().selection } else { theme().bg2 }))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(rgb(if active || open {
                        theme().text
                    } else {
                        theme().muted
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{}{cursor}", field.value)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(if open { theme().accent } else { theme().faint }))
                            .child(dropdown::CHEVRON),
                    )
                    .hover(|style| {
                        style
                            .bg(rgb(theme().hover))
                            .border_color(rgb(theme().sel_bar))
                    });
                let mut value_cell = div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(30.0))
                    .items_center()
                    .pr(px(8.0))
                    .child(control);
                if form.mode == FormMode::NewRule
                    && (RULE_FILTER_OP_START..RULE_FILTER_OP_START + api::RULE_FILTER_KEYS.len())
                        .contains(&index)
                {
                    let key = index - RULE_FILTER_OP_START;
                    value_cell = value_cell.child(
                        action_button(
                            format!("form-add-condition-{key}"),
                            i18n::t("app.form.add_condition"),
                            theme().accent,
                        )
                        .ml(px(6.0))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&this.focus_handle, cx);
                                let added = this
                                    .form
                                    .as_mut()
                                    .is_some_and(|form| form.add_filter_condition(key));
                                if added {
                                    this.scroll_form_to_active();
                                    this.schedule_rule_form_preview(cx);
                                    cx.notify();
                                }
                            },
                        )),
                    );
                }
                if let Some(position) = form.extra_position_of_field(index) {
                    if index == RULE_FILTER_EXTRA_START + position * 2 {
                        value_cell = value_cell.child(
                            action_button(
                                format!("form-remove-condition-{position}"),
                                i18n::t("app.form.remove_condition"),
                                theme().danger,
                            )
                            .ml(px(6.0))
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    window.focus(&this.focus_handle, cx);
                                    let removed = this
                                        .form
                                        .as_mut()
                                        .is_some_and(|form| form.remove_filter_condition(position));
                                    if removed {
                                        this.scroll_form_to_active();
                                        this.schedule_rule_form_preview(cx);
                                        cx.notify();
                                    }
                                },
                            )),
                        );
                    }
                }
                if open {
                    let options = self.picker_options(picker);
                    let current = self.picker_current_value(picker);
                    let panel = self.render_dropdown_panel(picker, options, &current, cx);
                    value_cell = value_cell.child(deferred(
                        anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .position(point(px(0.0), px(30.0)))
                            .snap_to_window_with_margin(px(4.0))
                            .child(panel),
                    ));
                }
                row = row.child(value_cell);
            } else {
                let static_value = match &field.kind {
                    FieldKind::Text { .. } => {
                        row = row.child(
                            self.text_field(
                                FieldId::Form(index),
                                form.text_placeholder(index).unwrap_or_default(),
                                cx,
                            )
                            .text_size(px(12.0))
                            .text_color(rgb(theme().text)),
                        );
                        None
                    }
                    FieldKind::Choice { .. } => {
                        Some((format!("‹ {} ›{cursor}", field.value), theme().text))
                    }
                    FieldKind::Toggle => {
                        let on = field.value == "1";
                        Some((
                            format!(
                                "{} {}{cursor}",
                                if on { "[x]" } else { "[ ]" },
                                if on {
                                    i18n::t("app.choice.yes")
                                } else {
                                    i18n::t("app.choice.no")
                                }
                            ),
                            if on { theme().success } else { theme().muted },
                        ))
                    }
                    FieldKind::Categories | FieldKind::Channels => None,
                    FieldKind::Static => Some((field.value.clone(), theme().muted)),
                };
                if let Some((value, value_color)) = static_value {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(value_color))
                            .child(value),
                    );
                }
            }
            if navigable {
                row = row
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        let field_type = {
                            let Some(form) = this.form.as_mut().filter(|form| !form.submitting)
                            else {
                                return;
                            };
                            if !form.is_navigable(index) {
                                return;
                            }
                            form.active = index;
                            let field_type = form.field_type(index);
                            if field_type == FieldType::Toggle {
                                form.toggle(index);
                            }
                            form.error = None;
                            field_type
                        };
                        match field_type {
                            FieldType::Choice => this.toggle_picker(Picker::FormChoice(index), cx),
                            FieldType::Text
                            | FieldType::Toggle
                            | FieldType::Categories
                            | FieldType::Channels => {
                                this.schedule_rule_form_preview(cx);
                                cx.notify();
                            }
                            FieldType::Static => {}
                        }
                    }));
                if !active && !open {
                    row = row.hover(|style| style.bg(rgb(theme().hover)));
                }
            }
            rows.push(row.into_any_element());
        }
        let editing_rule = form.mode == FormMode::NewRule && form.editing_id.is_some();
        let status = if form.submitting {
            let text = match form.mode {
                FormMode::AddServer => i18n::t("app.form.adding_server"),
                FormMode::EditServer => i18n::t("app.form.saving_changes"),
                FormMode::NewRule if editing_rule => i18n::t("app.form.saving_rule"),
                FormMode::NewRule => i18n::t("app.form.creating_rule"),
            };
            Some((text.to_string(), theme().accent))
        } else {
            form.error.clone().map(|error| (error, theme().danger))
        };
        let (title, subtitle, footer) = match form.mode {
            FormMode::AddServer => (
                i18n::t("app.form.add_server_title"),
                i18n::t("app.form.add_server_subtitle").to_string(),
                i18n::t("app.form.add_server_footer"),
            ),
            FormMode::EditServer => (
                i18n::t("app.form.edit_server_title"),
                i18n::t_fmt(
                    "app.form.update_id",
                    &[("id", form.editing_id.as_deref().unwrap_or_default())],
                ),
                i18n::t("app.form.password_keep"),
            ),
            FormMode::NewRule if editing_rule => (
                i18n::t("app.form.edit_rule_title"),
                i18n::t_fmt(
                    "app.form.update_id",
                    &[("id", form.editing_id.as_deref().unwrap_or_default())],
                ),
                i18n::t("app.form.rule_options_footer"),
            ),
            FormMode::NewRule => (
                i18n::t("app.form.new_rule_title"),
                i18n::t("app.form.new_rule_subtitle").to_string(),
                i18n::t("app.form.rule_options_footer"),
            ),
        };
        let help = match form.mode {
            FormMode::NewRule => {
                let target_help = i18n::t("app.form.help_channels");
                let silence_help = i18n::t("app.form.help_silence");
                let enabled_help = if editing_rule {
                    i18n::t("app.form.help_enabled")
                } else {
                    ""
                };
                let filter_help = i18n::t("app.form.help_filters");
                let negation_help = api::filter_negation_help();
                format!("{enabled_help}{target_help} · {filter_help} · {negation_help} · {silence_help}")
            }
            FormMode::AddServer | FormMode::EditServer => {
                let selection = form.category_selection();
                let unknown = selection.unknown();
                let base = i18n::t("app.form.help_categories");
                let instance_id = form.fields.get(1).map_or("", |field| field.value.as_str());
                let base = format!(
                    "{base} · {} · {}",
                    instance_help::NAMED_INSTANCE_HELP,
                    instance_help::service_name_line(instance_id)
                );
                if unknown.is_empty() {
                    base
                } else {
                    i18n::t_fmt(
                        "app.form.help_unknown",
                        &[("base", &base), ("values", &unknown.join(", "))],
                    )
                }
            }
        };
        let save_label = match form.mode {
            FormMode::AddServer => i18n::t("app.form.save_server"),
            FormMode::EditServer => i18n::t("app.form.save_changes"),
            FormMode::NewRule if editing_rule => i18n::t("app.form.save_changes"),
            FormMode::NewRule => i18n::t("app.form.create_rule"),
        };
        let save_button = action_button("form-save", save_label, theme().success)
            .on_click(cx.listener(|this, _, _, cx| this.submit_form(cx)));
        let cancel_button = action_button("form-cancel", i18n::t("app.common.cancel"), theme().muted).on_click(
            cx.listener(|this, _, _, cx| {
                if this.form.as_ref().is_some_and(|form| !form.submitting) {
                    this.dropdown.close();
                    this.form = None;
                    this.reset_form_preview();
                    cx.notify();
                }
            }),
        );
        let mut form_view = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_w(px(if form.mode == FormMode::NewRule {
                980.0
            } else {
                760.0
            }))
            .child(view_header(
                title,
                subtitle,
                i18n::t("app.form.hint"),
            ))
            .child(
                div()
                    .id("form-fields")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.form_scroll)
                    .children(rows),
            );
        if form.mode == FormMode::NewRule {
            let unshown = form.filter_base.unshown();
            if !unshown.is_empty() {
                form_view = form_view.child(note_line(
                    i18n::t_fmt(
                        "app.form.unshown",
                        &[("fields", &unshown.join(", "))],
                    ),
                    theme().warn,
                ));
            }
        }
        if !help.is_empty() {
            form_view = form_view.child(
                div()
                    .pt(px(6.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(help),
            );
        }
        if form.mode == FormMode::NewRule {
            form_view = form_view.child(div().pt(px(8.0)).child(render_preview_panel(
                preview,
                PreviewKind::Form,
                now,
                cx,
            )));
        }
        form_view
            .children(status.map(|(text, color)| {
                div()
                    .pt(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(color))
                    .child(text)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .child(save_button)
                    .child(cancel_button)
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().faint))
                            .child(footer),
                    ),
            )
    }
}

/// A wrapping line of small text.
fn note_line(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_none()
        .pt(px(4.0))
        .text_size(px(11.0))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text.into())
}

fn empty_state(title: &str, detail: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .py(px(44.0))
        .w_full()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme().text))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(detail.to_string()),
        )
}

fn unauthorized_lines(no_token: bool, searched: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if no_token {
        let paths = if searched.is_empty() {
            api::DEFAULT_TOKEN_FILE.to_string()
        } else {
            searched.join(", ")
        };
        lines.push(i18n::t_fmt("app.unauthorized.tokens", &[("paths", &paths)]));
        lines.push(i18n::t("app.unauthorized.control_plane").to_string());
    }
    lines.push(i18n::t("app.common.retry_prompt").to_string());
    lines
}

fn render_unauthorized_state(no_token: bool, api_base: &str) -> Div {
    let searched = if no_token {
        api::token_search_paths_for_base(api_base)
    } else {
        Vec::new()
    };
    let mut state = div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().danger))
                .text_center()
                .child(api::unauthorized_message()),
        );
    for line in unauthorized_lines(no_token, &searched) {
        state = state.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .text_center()
                .child(line),
        );
    }
    state
}

fn render_error_state(error: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().danger))
                .text_center()
                .child(error.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .text_center()
                .child(i18n::t("app.common.retry_prompt")),
        )
}

fn render_loading_state(api_base: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme().text))
                .child(i18n::t("app.loading.audit")),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child(i18n::t_fmt(
                    "app.settings.from",
                    &[("api_base", api_base)],
                )),
        )
}

/// Whether a confirmed apply may start the relaunch helper: the request must
/// have passed confirmation (`Applying`) and have a token. A failed token
/// check never reaches the POST or the helper.
fn relaunch_helper_allowed(state: &UpdateApplyState, token: Option<&str>) -> bool {
    matches!(state, UpdateApplyState::Applying { .. })
        && token.is_some_and(|token| !token.trim().is_empty())
}

/// Starts the best-effort relaunch helper before `POST /api/update/apply`.
/// Missing executable or spawn errors are logged and never block the request.
#[cfg(windows)]
fn trigger_relaunch_before_apply(state: &UpdateApplyState, token: Option<&str>) {
    if !relaunch_helper_allowed(state, token) {
        return;
    }
    let current_exe = std::env::current_exe().ok();
    let result = spawn_relaunch_helper_before_apply(
        current_exe.as_deref(),
        std::process::id(),
        relaunch_after_update::unix_now_ms(),
    );
    match result {
        Ok(()) => logging::info(i18n::t("app.log.relaunch_started")),
        Err(error) => logging::warn(i18n::t_fmt(
            "app.log.relaunch_error",
            &[("error", &error)],
        )),
    }
}

#[cfg(not(windows))]
fn trigger_relaunch_before_apply(_state: &UpdateApplyState, _token: Option<&str>) {}

/// Builds the helper command from the current executable and spawns it on
/// Windows; on other platforms nothing is spawned.
fn spawn_relaunch_helper_before_apply(
    current_exe: Option<&std::path::Path>,
    old_pid: u32,
    started_unix_ms: u64,
) -> Result<(), String> {
    let spawn = |helper: &std::path::Path,
                 args: &relaunch_after_update::RelaunchArgs|
     -> Result<(), String> {
        #[cfg(windows)]
        {
            relaunch_after_update::spawn_helper_process(helper, args)
        }
        #[cfg(not(windows))]
        {
            let _ = (helper, args);
            Ok(())
        }
    };
    relaunch_after_update::trigger_relaunch_helper(current_exe, old_pid, started_unix_ms, spawn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_table_english_copy_covers_representative_screens() {
        for (key, es, en) in [
            ("app.view.audit", "Registro de auditoría", "Audit log"),
            ("app.view.settings", "Ajustes", "Settings"),
            ("app.audit.empty_title", "Aún no hay eventos", "No events yet"),
            ("app.instances.add", "+ Añadir servidor (n)", "+ Add server (n)"),
            ("app.form.add_server_title", "AÑADIR SERVIDOR", "ADD SERVER"),
            ("app.form.save_changes", "Guardar cambios", "Save changes"),
            ("app.settings.backup_title", "BACKUP", "BACKUP"),
            ("app.dashboard.title", "PANEL", "DASHBOARD"),
            ("app.hint.dashboard", "j/k fila · Tab lista · Enter/Espacio abrir · clic en barras/números/filas · t rango · r actualizar · F2 tema · 1-9 vistas · Ctrl+B panel · q salir", "j/k row · Tab list · Enter/Space open · click bars/numbers/rows · t range · r refresh · F2 theme · 1-9 views · Ctrl+B panel · q quit"),
            ("app.hint.integrity", "i instancia · s sellar (admin) · e exportar JSON · v verificar · r actualizar · j/k fila · F2 tema · 1-9 vistas · Ctrl+B panel · q salir", "i instance · s seal (admin) · e export JSON · v verify · r refresh · j/k row · F2 theme · 1-9 views · Ctrl+B panel · q quit"),
            ("app.logs.auto_paused", "auto pausada", "auto paused"),
            ("app.logs.subtitle_paused", "{loaded} cargados de {total} · actualización automática en pausa", "{loaded} loaded of {total} · auto-refresh paused"),
        ] {
            assert_eq!(table_text(i18n::Lang::Es, key), es, "ES {key}");
            assert_eq!(table_text(i18n::Lang::En, key), en, "EN {key}");
        }
    }

    #[test]
    fn prepare_prompt_offers_bundle_beside_the_installer_without_changing_installer_keys() {
        assert_eq!(
            prepare_prompt_key(PrepareKind::Installer, "w"),
            PreparePromptKey::Windows
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Installer, "l"),
            PreparePromptKey::Linux
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Installer, "b"),
            PreparePromptKey::Bundle
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Bundle, "w"),
            PreparePromptKey::Windows
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Bundle, "l"),
            PreparePromptKey::Linux
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Bundle, "b"),
            PreparePromptKey::Ignore
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Installer, "escape"),
            PreparePromptKey::Cancel
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Bundle, "escape"),
            PreparePromptKey::Cancel
        );
        assert_eq!(
            prepare_prompt_key(PrepareKind::Installer, "x"),
            PreparePromptKey::Ignore
        );
        assert_eq!(
            agent_artifact_filename(PrepareKind::Installer, "sql-01", "windows"),
            "sqlaudit-agent-setup-sql-01.exe"
        );
        assert_eq!(
            agent_artifact_filename(PrepareKind::Bundle, "sql-01", "windows"),
            "sqlaudit-agent-sql-01-windows.zip"
        );
        assert_eq!(
            agent_artifact_filename(PrepareKind::Bundle, "sql-01", "linux"),
            "sqlaudit-agent-sql-01-linux.zip"
        );
    }

    #[test]
    fn manual_bundle_copy_keeps_the_web_wording_in_both_languages() {
        assert_eq!(
            table_text(i18n::Lang::Es, "app.prepare.bundle_action"),
            "paquete manual (.zip)"
        );
        assert_eq!(
            table_text(i18n::Lang::En, "app.prepare.bundle_action"),
            "manual bundle (.zip)"
        );
        assert_eq!(
            table_text(i18n::Lang::Es, "app.bundle.saved"),
            "Bundle manual guardado: {path}"
        );
        assert_eq!(
            table_text(i18n::Lang::En, "app.bundle.saved"),
            "Manual bundle saved: {path}"
        );
    }

    #[test]
    fn categories_and_form_categories_keep_both_languages() {
        assert_eq!(
            categories_for(i18n::Lang::Es),
            &[
                ("login", "Acceso"),
                ("ddl", "DDL"),
                ("dml", "DML"),
                ("permission", "Permisos"),
                ("admin", "Administración"),
            ]
        );
        assert_eq!(
            categories_for(i18n::Lang::En),
            &[
                ("login", "Login"),
                ("ddl", "DDL"),
                ("dml", "DML"),
                ("permission", "Permissions"),
                ("admin", "Administration"),
            ]
        );
        assert_eq!(
            form_category_entries(),
            [
                ("login", "Iniciar sesión"),
                ("permission", "Permisos"),
                ("ddl", "DDL"),
                ("dml", "DML"),
                ("admin", "Administración"),
            ]
        );
    }

    #[test]
    fn key_hints_reference_the_full_view_range() {
        // Build the strings so this test never matches itself. Only single
        // digits are keys, so the typable range ends at 9 even with more views.
        let last = 9;
        assert!(View::ALL.len() > last);
        let stale = format!("1-{}", last - 1);
        let source = include_str!("app.rs");
        let stale_hints: Vec<_> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(&format!("{stale} ")))
            .map(|(i, _)| i + 1)
            .collect();
        assert!(
            stale_hints.is_empty(),
            "stale hints at lines {stale_hints:?}"
        );
    }

    #[test]
    fn connection_status_keeps_the_sidebar_states() {
        let label = |unauthorized, error, snapshot, loading| {
            connection_status(unauthorized, error, snapshot, loading).1
        };
        assert_eq!(label(true, true, true, true), "no autorizado");
        assert_eq!(label(false, true, true, true), "sin conexión");
        assert_eq!(label(false, false, true, true), "actualizando…");
        assert_eq!(label(false, false, true, false), "conectado");
        assert_eq!(label(false, false, false, true), "conectando…");
        assert_eq!(label(false, false, false, false), "inactivo");
    }

    #[test]
    fn nav_shortcuts_follow_position_in_view_all() {
        for (position, view) in View::ALL.into_iter().enumerate() {
            let key = (position + 1).to_string();
            if position < 9 {
                assert_eq!(view.shortcut(), key);
                assert_eq!(View::from_shortcut(&key), Some(view));
            } else {
                // Past the ninth view there is no single-digit key.
                assert_eq!(view.shortcut(), "");
                assert_eq!(View::from_shortcut(&key), None);
            }
        }
        assert_eq!(View::from_shortcut("0"), None);
        assert_eq!(View::from_shortcut("10"), None);
        assert_eq!(View::from_shortcut("x"), None);
        assert_eq!(View::from_shortcut("6"), Some(View::Logs));
        assert_eq!(View::from_shortcut("9"), Some(View::Settings));
        assert_eq!(View::Reports.shortcut(), "");
        assert_eq!(View::Integridad.shortcut(), "");
        assert_eq!(View::Integridad.index(), 12);
        assert_eq!(View::ALL.len(), 12);
    }

    #[test]
    fn update_failure_is_muted_only_for_the_missing_descriptor() {
        assert_eq!(
            update_failure_color("no update descriptor published"),
            theme().muted
        );
        assert_eq!(
            update_failure_color("fetch latest.json: unexpected HTTP status 500"),
            theme().danger
        );
    }

    #[test]
    fn update_apply_offers_the_button_only_with_an_update_and_asks_first() {
        let mut state = UpdateApplyState::default();
        assert_eq!(state.button_label(None), None);
        assert!(!state.click(None));
        assert_eq!(state, UpdateApplyState::Idle);

        assert_eq!(state.button_label(Some("0.1.7")), Some("Actualizar"));
        assert!(!state.click(Some("0.1.7")));
        assert_eq!(
            state,
            UpdateApplyState::Confirming {
                target: "0.1.7".into()
            }
        );
        assert_eq!(
            state.button_label(Some("0.1.7")),
            Some("Confirmar actualización")
        );
        assert_eq!(
            state.status_line(),
            Some((
                "Se reiniciará el host. ¿Actualizar a v0.1.7?".to_string(),
                false
            ))
        );

        assert!(state.click(Some("0.1.7")));
        assert_eq!(
            state,
            UpdateApplyState::Applying {
                target: "0.1.7".into()
            }
        );
        assert_eq!(state.button_label(Some("0.1.7")), None);
        assert_eq!(
            state.status_line(),
            Some(("aplicando v0.1.7…".to_string(), false))
        );
        // A third click never sends a second apply.
        assert!(!state.click(Some("0.1.7")));
    }

    #[test]
    fn update_apply_cancel_returns_to_idle() {
        let mut state = UpdateApplyState::Confirming {
            target: "0.1.7".into(),
        };
        state.cancel();
        assert_eq!(state, UpdateApplyState::Idle);
        assert_eq!(state.button_label(Some("0.1.7")), Some("Actualizar"));
        // Cancel only undoes a pending confirmation, never an in-flight apply.
        let mut applying = UpdateApplyState::Applying {
            target: "0.1.7".into(),
        };
        applying.cancel();
        assert_eq!(
            applying,
            UpdateApplyState::Applying {
                target: "0.1.7".into()
            }
        );
    }

    #[test]
    fn update_apply_reports_the_accepted_target_and_a_retryable_failure() {
        let mut state = UpdateApplyState::Applying {
            target: "0.1.7".into(),
        };
        state.accepted("0.1.8");
        assert_eq!(
            state,
            UpdateApplyState::Applied {
                target: "0.1.8".into()
            }
        );
        assert_eq!(state.button_label(Some("0.1.7")), None);
        assert_eq!(
            state.status_line(),
            Some((
                "actualización v0.1.8 iniciada; el host se reiniciará".to_string(),
                false
            ))
        );

        let mut state = UpdateApplyState::Applying {
            target: "0.1.7".into(),
        };
        state.failed("HTTP 409: no update available".into());
        assert_eq!(
            state,
            UpdateApplyState::Failed {
                target: "0.1.7".into(),
                message: "HTTP 409: no update available".into()
            }
        );
        // The failure is shown and the button retries (the offer still stands).
        assert_eq!(state.button_label(Some("0.1.7")), Some("Actualizar"));
        assert_eq!(
            state.status_line(),
            Some((
                "actualización a v0.1.7: HTTP 409: no update available".to_string(),
                true
            ))
        );
    }

    #[test]
    fn relaunch_helper_only_runs_for_a_confirmed_apply_with_a_token() {
        let applying = UpdateApplyState::Applying {
            target: "0.1.7".into(),
        };
        assert!(relaunch_helper_allowed(&applying, Some("tok")));
        assert!(!relaunch_helper_allowed(&applying, None));
        assert!(!relaunch_helper_allowed(&applying, Some("   ")));
        assert!(!relaunch_helper_allowed(
            &UpdateApplyState::Idle,
            Some("tok")
        ));
        assert!(!relaunch_helper_allowed(
            &UpdateApplyState::Confirming {
                target: "0.1.7".into()
            },
            Some("tok")
        ));
        assert!(!relaunch_helper_allowed(
            &UpdateApplyState::Applied {
                target: "0.1.7".into()
            },
            Some("tok")
        ));
        assert!(!relaunch_helper_allowed(
            &UpdateApplyState::Failed {
                target: "0.1.7".into(),
                message: "x".into()
            },
            Some("tok")
        ));
    }

    #[test]
    fn relaunch_helper_spawn_failure_is_reported_and_never_blocks_the_apply() {
        // The apply flow logs this error and still sends the POST.
        assert!(spawn_relaunch_helper_before_apply(None, 1234, 1).is_err());
        let missing = std::env::temp_dir()
            .join(format!("sql-audit-missing-helper-{}", std::process::id()))
            .join("sql-audit-desktop.exe");
        #[cfg(windows)]
        assert!(spawn_relaunch_helper_before_apply(Some(&missing), 1234, 1).is_err());
        #[cfg(not(windows))]
        assert!(spawn_relaunch_helper_before_apply(Some(&missing), 1234, 1).is_ok());
    }

    #[test]
    fn installer_action_is_only_offered_to_an_admin_with_an_update() {
        let state = InstallerSaveState::default();
        assert_eq!(
            state.button_label(true, Some("0.2.0")),
            Some("Descargar instalador")
        );
        assert_eq!(state.button_label(false, Some("0.2.0")), None);
        assert_eq!(state.button_label(true, None), None);
        assert_eq!(state.button_label(false, None), None);
    }

    #[test]
    fn installer_save_state_transitions_and_cancel_writes_nothing() {
        let mut state = InstallerSaveState::default();
        assert!(state.begin());
        assert_eq!(state, InstallerSaveState::Downloading);
        assert_eq!(
            state.button_label(true, Some("0.2.0")),
            Some("Descargando…")
        );
        assert!(!state.begin());
        state.downloaded();
        assert_eq!(state, InstallerSaveState::Choosing);
        assert_eq!(state.button_label(true, Some("0.2.0")), None);
        assert!(!state.begin());
        state.chosen();
        assert_eq!(state, InstallerSaveState::Saving);
        state.saved();
        assert_eq!(state, InstallerSaveState::Idle);

        // Cancel returns to idle and a late answer cannot reopen the flow.
        assert!(state.begin());
        state.downloaded();
        state.cancelled();
        assert_eq!(state, InstallerSaveState::Idle);
        state.downloaded();
        state.chosen();
        assert_eq!(state, InstallerSaveState::Idle);

        // A failure is shown and the action can be retried.
        assert!(state.begin());
        state.failed("HTTP 404".into());
        assert_eq!(
            state,
            InstallerSaveState::Failed {
                message: "HTTP 404".into()
            }
        );
        assert_eq!(state.status_line(), Some(("HTTP 404".to_string(), true)));
        assert_eq!(
            state.button_label(true, Some("0.2.0")),
            Some("Descargar instalador")
        );
        assert!(state.begin());
        assert_eq!(state, InstallerSaveState::Downloading);
    }

    #[test]
    fn installer_status_line_reports_each_active_state() {
        let mut state = InstallerSaveState::default();
        assert_eq!(state.status_line(), None);
        state.begin();
        assert_eq!(
            state.status_line(),
            Some(("descargando instalador…".to_string(), false))
        );
        state.downloaded();
        assert_eq!(
            state.status_line(),
            Some(("elige dónde guardar el instalador…".to_string(), false))
        );
        state.chosen();
        assert_eq!(
            state.status_line(),
            Some(("guardando instalador…".to_string(), false))
        );
        state.saved();
        assert_eq!(state.status_line(), None);
    }

    fn updatable_agent() -> Agent {
        Agent {
            update_available: true,
            latest_version: Some("0.2.0".into()),
            ..sample_agent("sql-01", "0.1.0")
        }
    }

    #[test]
    fn agent_update_offers_the_button_only_with_an_update_and_asks_first() {
        let mut state = AgentUpdateState::default();
        let uptodate = sample_agent("sql-01", "0.2.0");
        assert_eq!(state.button_label(&uptodate), None);
        assert!(!state.click(&uptodate));
        assert_eq!(state, AgentUpdateState::Idle);

        let agent = updatable_agent();
        assert_eq!(state.button_label(&agent), Some("Actualizar agente"));
        assert_eq!(state.status_line(&agent), None);
        // The first click only asks (the agent restarts); nothing is sent.
        assert!(!state.click(&agent));
        assert_eq!(state, AgentUpdateState::Confirming);
        assert_eq!(state.button_label(&agent), Some("Confirmar actualización"));
        assert_eq!(
            state.status_line(&agent),
            Some(("Se reiniciará el agente. ¿Actualizar?".to_string(), false))
        );
        // Cancel returns to idle without sending.
        state.cancel();
        assert_eq!(state, AgentUpdateState::Idle);
        // The second click sends.
        assert!(!state.click(&agent));
        assert!(state.click(&agent));
        assert_eq!(state, AgentUpdateState::Sending);
        assert_eq!(state.button_label(&agent), None);
        assert!(!state.click(&agent));
        state.cancel();
        assert_eq!(state, AgentUpdateState::Sending);
    }

    #[test]
    fn agent_update_shows_the_pending_target_and_hides_the_button() {
        let state = AgentUpdateState::default();
        let mut agent = updatable_agent();
        agent.update_target = "0.2.0".into();
        assert_eq!(state.button_label(&agent), None);
        assert_eq!(
            state.status_line(&agent),
            Some(("actualización pendiente → v0.2.0".to_string(), false))
        );
        let mut confirming = AgentUpdateState::Confirming;
        assert!(!confirming.click(&agent));
        assert_eq!(confirming, AgentUpdateState::Confirming);
    }

    #[test]
    fn agent_update_failure_is_shown_and_retryable() {
        let agent = updatable_agent();
        let mut idle = AgentUpdateState::Idle;
        idle.failed("ignored".into());
        assert_eq!(idle, AgentUpdateState::Idle);

        let mut state = AgentUpdateState::Sending;
        state.failed("HTTP 409: agent is up to date".into());
        assert_eq!(
            state.status_line(&agent),
            Some(("HTTP 409: agent is up to date".to_string(), true))
        );
        assert_eq!(state.button_label(&agent), Some("Actualizar agente"));
        assert!(!state.click(&agent));
        assert_eq!(state, AgentUpdateState::Confirming);
    }

    #[test]
    fn actions_width_is_zero_chrome_for_no_buttons_and_grows_with_labels() {
        assert_eq!(actions_width(&[]), 12.0);
        let one = actions_width(&["abc"]);
        assert_eq!(one, (3.0_f32 * 6.4 + 18.0 + 12.0).ceil());
        let two = actions_width(&["abc", "abc"]);
        assert_eq!(two, (2.0_f32 * (3.0 * 6.4 + 18.0) + 4.0 + 12.0).ceil());
        assert!(actions_width(&["abcd"]) > one);
    }

    #[test]
    fn time_column_fits_the_longest_relative_label() {
        let now = format::parse_time("2026-06-30T12:00:00Z").unwrap();
        let longest = [
            4,
            59,
            3599,
            86_399,
            86_400,
            29 * 86_400,
            40 * 86_400,
            300 * 86_400,
        ]
        .iter()
        .map(|secs| {
            let at = now - chrono::Duration::seconds(*secs);
            format::format_relative(&at.to_rfc3339(), now)
                .chars()
                .count()
        })
        .max()
        .unwrap();
        assert_eq!(longest, 11);
        assert!(W_TIME >= text_cell_width(longest, 11.0));
    }

    #[test]
    fn text_cell_width_grows_with_chars_and_size() {
        assert!(text_cell_width(4, 11.0) < text_cell_width(5, 11.0));
        assert!(text_cell_width(4, 10.0) < text_cell_width(4, 11.0));
        assert_eq!(text_cell_width(0, 11.0), 12.0);
    }

    #[test]
    fn category_tab_is_enabled_when_it_has_events_or_is_active() {
        assert!(!tab_enabled(0, false));
        assert!(tab_enabled(0, true));
        assert!(tab_enabled(1, false));
        assert!(tab_enabled(99_025, true));
    }

    #[test]
    fn flexible_columns_keep_a_readable_minimum() {
        assert!(FLEX_MIN_W >= 80.0);
    }

    #[test]
    fn actions_width_counts_chars_not_bytes() {
        assert_eq!(actions_width(&["¿ñ?"]), actions_width(&["abc"]));
    }

    #[test]
    fn alarm_action_columns_fit_their_buttons() {
        // Widest labels at 10.5px (~6.4px/char) plus chrome, gaps and padding.
        assert!(actions_width(&incident_action_labels()) >= 182.0);
        assert!(actions_width(&rule_action_labels()) >= 250.0);
    }

    #[test]
    fn dashboard_empty_state_names_the_window_and_suggests_a_wider_range() {
        assert_eq!(
            dashboard_empty_state(DashRange::Last24h),
            (
                "Sin eventos en esta ventana — prueba 7d, 30d o Todo",
                "Ventana: últimas 24 h".to_string()
            )
        );
        assert_eq!(
            dashboard_empty_state(DashRange::Last7d),
            (
                "Sin eventos en esta ventana — prueba 7d, 30d o Todo",
                "Ventana: últimos 7 d".to_string()
            )
        );
        assert_eq!(
            dashboard_empty_state(DashRange::Last30d),
            (
                "Sin eventos en esta ventana — prueba 7d, 30d o Todo",
                "Ventana: últimos 30 d".to_string()
            )
        );
        assert_eq!(
            dashboard_empty_state(DashRange::All),
            (
                "Aún no hay eventos de auditoría",
                "Ventana: todo el tiempo".to_string()
            )
        );
    }

    #[test]
    fn settings_event_time_label_combines_relative_and_absolute() {
        let now = format::parse_time("2026-03-05T14:35:10Z").unwrap();
        assert_eq!(
            event_time_label(Some("2026-03-05T14:30:10Z"), now),
            "hace 5 min · 2026-03-05 14:30:10 UTC"
        );
        assert_eq!(event_time_label(None, now), "Sin eventos almacenados");
    }

    #[test]
    fn smtp_security_dropdown_lists_the_three_modes_in_order() {
        let options = smtp_view::tls_picker_options();
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, vec!["starttls", "tls", "none"]);
        let values: Vec<PickerValue> = options.iter().map(|option| option.value.clone()).collect();
        assert_eq!(values[1], PickerValue::SmtpTls("tls".to_string()));
        assert_eq!(
            dropdown::current_index(&values, &PickerValue::SmtpTls("none".to_string())),
            2
        );
        assert_eq!(
            dropdown::current_index(&values, &PickerValue::SmtpTls("bogus".to_string())),
            0
        );
    }

    #[test]
    fn picker_ids_stay_stable_and_the_smtp_dropdown_has_its_own() {
        assert_eq!(picker_id(Picker::Window), "window");
        assert_eq!(picker_id(Picker::IncidentStatus), "incident-status");
        assert_eq!(picker_id(Picker::FormChoice(3)), "form-choice-3");
        assert_eq!(picker_id(Picker::NoiseFormChoice(1)), "noise-form-choice-1");
        assert_eq!(
            picker_id(Picker::ScriptFormChoice(2)),
            "script-form-choice-2"
        );
        assert_eq!(picker_id(Picker::SmtpTls), "smtp-tls");
        assert_eq!(
            picker_id(Picker::MaintenanceInstance),
            "maintenance-instance"
        );
    }

    #[test]
    fn rule_channel_summary_shows_silence_only_when_positive() {
        let with_silence: AlarmRule =
            serde_json::from_str(r#"{"id":"r1","name":"R","channels":[],"silence_minutes":60}"#)
                .unwrap();
        assert_eq!(
            rule_channel_summary(&with_silence),
            "solo registro · silencio 60m"
        );
        let without_silence: AlarmRule = serde_json::from_str(
            r#"{"id":"r2","name":"R","channels":[{"id":"a","name":"Ops","type":"slack"},{"id":"b","name":"Mail","type":"email"}]}"#,
        )
        .unwrap();
        assert_eq!(rule_channel_summary(&without_silence), "Ops, Mail");
    }

    #[test]
    fn toggled_event_expansion_opens_switches_and_collapses() {
        assert_eq!(toggled_event_expansion(None, "a"), Some("a".to_string()));
        assert_eq!(
            toggled_event_expansion(Some("a"), "b"),
            Some("b".to_string())
        );
        assert_eq!(toggled_event_expansion(Some("a"), "a"), None);
    }

    #[test]
    fn clicked_agent_expansion_opens_and_only_closes_the_selected_open_row() {
        // A click on another row opens its detail, even when it was already open.
        assert_eq!(
            clicked_agent_expansion(false, None, "a"),
            Some("a".to_string())
        );
        assert_eq!(
            clicked_agent_expansion(false, Some("a"), "a"),
            Some("a".to_string())
        );
        // A click on the selected row opens a closed detail or switches it.
        assert_eq!(
            clicked_agent_expansion(true, None, "a"),
            Some("a".to_string())
        );
        assert_eq!(
            clicked_agent_expansion(true, Some("b"), "a"),
            Some("a".to_string())
        );
        // A click on the selected row with its detail open closes it.
        assert_eq!(clicked_agent_expansion(true, Some("a"), "a"), None);
    }

    #[test]
    fn filter_change_resets_event_offset_selection_expansion_and_scroll() {
        let mut offset = 400;
        let mut selected = 3;
        let mut expanded = Some("ev-1".to_string());
        let mut expanded_groups = HashSet::from(["g1".to_string()]);
        let detail = ScrollHandle::new();
        let events = ScrollHandle::new();
        detail.set_offset(point(px(0.0), px(-40.0)));
        events.set_offset(point(px(0.0), px(-120.0)));

        reset_audit_for_filter_change(
            &mut offset,
            &mut selected,
            &mut expanded,
            &mut expanded_groups,
            &detail,
            &events,
        );

        assert_eq!(offset, 0);
        assert_eq!(selected, 0);
        assert_eq!(expanded, None);
        assert!(expanded_groups.is_empty());
        assert_eq!(detail.offset(), point(px(0.0), px(0.0)));
        assert_eq!(events.offset(), point(px(0.0), px(0.0)));
    }

    #[test]
    fn detail_scroll_resets_when_expanded_event_changes() {
        let handle = ScrollHandle::new();
        handle.set_offset(point(px(-12.0), px(-80.0)));
        let mut expanded = Some("a".to_string());
        assert!(!apply_expanded_event(
            &mut expanded,
            &handle,
            Some("a".to_string())
        ));
        assert_eq!(handle.offset(), point(px(-12.0), px(-80.0)));
        assert!(apply_expanded_event(
            &mut expanded,
            &handle,
            Some("b".to_string())
        ));
        assert_eq!(expanded.as_deref(), Some("b"));
        assert_eq!(handle.offset(), point(px(0.0), px(0.0)));

        handle.set_offset(point(px(0.0), px(-40.0)));
        assert!(apply_expanded_event(&mut expanded, &handle, None));
        assert_eq!(expanded, None);
        assert_eq!(handle.offset(), point(px(0.0), px(0.0)));
    }

    #[test]
    fn detail_sql_scroll_handles_are_independent_and_fresh_per_detail_state() {
        let state = EventDetailState::default();
        let primary = state.sql_scroll("statement-a".to_string());
        primary.set_offset(point(px(0.0), px(-64.0)));
        assert_eq!(
            state.sql_scroll("statement-a".to_string()).offset(),
            point(px(0.0), px(-64.0))
        );
        assert_eq!(
            state.sql_scroll("group-base-a".to_string()).offset(),
            point(px(0.0), px(0.0))
        );
        let fresh = EventDetailState::default();
        assert_eq!(
            fresh.sql_scroll("statement-a".to_string()).offset(),
            point(px(0.0), px(0.0))
        );
    }

    #[test]
    fn preview_groups_sort_breaching_first_and_label_in_group_by_order() {
        let preview: AlarmPreview = serde_json::from_str(
            r#"{
                "group_by":["principal","instance_id"],
                "groups":[
                    {"key":{"instance_id":"localhost","principal":"sa"},"count":2,"last_at":"2026-03-05T14:00:00Z","breaching":false},
                    {"key":{"instance_id":"db01","principal":"app"},"count":5,"last_at":"2026-03-05T14:10:00Z","breaching":true},
                    {"key":{"instance_id":"db02","principal":"ops"},"count":4,"last_at":"2026-03-05T14:20:00Z","breaching":false}
                ]
            }"#,
        )
        .unwrap();
        let groups = sorted_preview_groups(&preview);
        assert!(groups[0].breaching);
        assert_eq!(groups[0].count, 5);
        assert_eq!(groups[1].count, 4);
        assert_eq!(groups[2].count, 2);
        assert_eq!(
            preview_group_label(groups[0], &preview.group_by),
            "principal=app · instancia=db01"
        );
        assert_eq!(
            preview_group_label(
                &AlarmPreviewGroup {
                    key: Value::String(
                        "{\"instance_id\":\"localhost\",\"principal\":\"sa\"}".into()
                    ),
                    ..AlarmPreviewGroup::default()
                },
                &preview.group_by
            ),
            "principal=sa · instancia=localhost"
        );
    }

    #[test]
    fn audit_row_offset_accounts_for_group_children_and_detail_rows() {
        let page: api::AuditEventsResponse = serde_json::from_str(
            r#"{"items":[{"id":"a","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}","group_id":"g","group_role":"parent","group_count":1,"group_link":"linked","children":[{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":2,"group_id":"g","group_role":"child","group_parent_id":"g","group_link":"linked"}]},{"id":"b","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":3,"raw":"{}","group_id":"b","group_role":"standalone","group_count":0,"group_link":"missing"}],"total":2,"limit":200,"offset":0}"#,
        )
        .unwrap();
        assert_eq!(audit_row_offset(&page, &HashSet::new(), None, 1), 1);
        assert_eq!(audit_row_offset(&page, &HashSet::new(), Some("a"), 1), 2);
        let expanded = HashSet::from(["g".to_string()]);
        assert_eq!(audit_row_offset(&page, &expanded, None, 1), 2);
        assert_eq!(audit_row_offset(&page, &expanded, Some("a1"), 1), 3);
    }

    fn sample_event() -> Event {
        Event {
            id: "ev-1".to_string(),
            occurred_at: "2026-03-05T14:30:10Z".to_string(),
            received_at: "2026-03-05T14:30:12Z".to_string(),
            instance_id: "sql-01".to_string(),
            database_name: Some("Sales".to_string()),
            engine: "sqlserver".to_string(),
            category: "ddl".to_string(),
            action: "CREATE_TABLE".to_string(),
            principal: "alice".to_string(),
            client_host: None,
            application_name: Some("SSMS".to_string()),
            object_name: Some("dbo.t".to_string()),
            statement: None,
            success: false,
            severity: "info".to_string(),
            session_id: "s1".to_string(),
            sequence_no: 7,
            raw: "{\"a\":{\"b\":1}}".to_string(),
            query_rows: None,
            query_ms: None,
            query_unlinked: false,
        }
    }

    #[test]
    fn zeros_the_server_never_fills_are_replaced_by_one_note() {
        let mut event = sample_event();
        event.raw = serde_json::json!({
            "affected_rows": 0, "response_rows": 0, "duration_milliseconds": 0,
            "host_name": "WS01"
        })
        .to_string();
        let untouched = raw_json_text(&event);
        event.action = "SELECT".to_string();
        assert_eq!(
            attribution_rows(&event),
            vec![
                (
                    "Filas y duración",
                    "SQL Server no informa este dato en este tipo de evento".to_string()
                ),
                ("Host", "WS01".to_string()),
            ]
        );
        assert_eq!(raw_json_text(&event), untouched);
        for action in [
            "BATCH_COMPLETED",
            "RPC_COMPLETED",
            "SENSITIVE_BATCH_COMPLETED",
        ] {
            event.action = action.to_string();
            let rows = attribution_rows(&event);
            assert_eq!(rows.len(), 4, "{action}");
            assert_eq!(rows[0], ("Filas afectadas", "0".to_string()));
        }
        // A non-zero value is always shown; the zeros still get the note.
        event.action = "SELECT".to_string();
        event.raw = serde_json::json!({"affected_rows": 0, "response_rows": 7}).to_string();
        let labels: Vec<&str> = attribution_rows(&event).iter().map(|row| row.0).collect();
        assert_eq!(labels, ["Filas y duración", "Filas devueltas"]);
    }

    #[test]
    fn attribution_rows_show_only_present_labeled_values() {
        let mut event = sample_event();
        assert!(attribution_rows(&event).is_empty());

        // Counts are real on this action, zero included.
        event.action = "BATCH_COMPLETED".to_string();
        event.raw = serde_json::json!({
            "session_server_principal_name": "bob",
            "database_principal_name": "dbo",
            "target_server_principal_name": "srv_login",
            "target_database_principal_name": "db_user",
            "affected_rows": 12,
            "response_rows": 0,
            "duration_milliseconds": 45,
            "host_name": "WS01",
            "transaction_id": 99,
            "other": "ignored"
        })
        .to_string();
        let expected = vec![
            ("Sesión como", "bob".to_string()),
            ("Usuario de BD", "dbo".to_string()),
            ("Destinatario", "srv_login · db_user".to_string()),
            ("Filas afectadas", "12".to_string()),
            ("Filas devueltas", "0".to_string()),
            ("Duración (ms)", "45".to_string()),
            ("Host", "WS01".to_string()),
            ("Transacción", "99".to_string()),
        ];
        assert_eq!(attribution_rows(&event), expected);
        // Raw JSON is untouched.
        assert!(raw_json_text(&event).contains("\"other\""));

        // Session equal to the event principal, empty and null values hide.
        event.raw = serde_json::json!({
            "session_server_principal_name": "alice",
            "target_database_principal_name": "db_user",
            "host_name": "",
            "affected_rows": null
        })
        .to_string();
        assert_eq!(
            attribution_rows(&event),
            vec![("Destinatario", "db_user".to_string())]
        );

        event.raw = "not json".to_string();
        assert!(attribution_rows(&event).is_empty());
    }

    #[test]
    fn copy_text_builders_pretty_print_json_and_field_values() {
        let event = sample_event();
        assert_eq!(raw_json_text(&event), "{\n  \"a\": {\n    \"b\": 1\n  }\n}");
        let mut empty = event.clone();
        empty.raw = String::new();
        assert_eq!(raw_json_text(&empty), "{}");

        assert_eq!(event_field_text(&event, "outcome"), "failed");
        assert_eq!(event_field_text(&event, "sequence_no"), "7");
        assert_eq!(
            event_field_text(&event, "occurred_at"),
            "2026-03-05T14:30:10Z"
        );
        assert_eq!(event_field_text(&event, "client_host"), "");

        let full: serde_json::Value = serde_json::from_str(&event_json_text(&event)).unwrap();
        assert_eq!(full["action"], "CREATE_TABLE");
        assert_eq!(full["success"], false);
        assert!(full["client_host"].is_null());
        assert_eq!(full["raw"]["a"]["b"], 1);
    }

    #[test]
    fn event_filters_map_to_search_and_pickers() {
        let mut filters = Filters::default();
        apply_event_filter(&mut filters, EventFilter::Principal, "alice");
        assert_eq!(filters.q, "alice");
        apply_event_filter(&mut filters, EventFilter::ClientHost, "10.0.0.5");
        assert_eq!(filters.q, "10.0.0.5");
        filters.database = Some("old".to_string());
        apply_event_filter(&mut filters, EventFilter::Instance, "sql-02");
        assert_eq!(filters.instance.as_deref(), Some("sql-02"));
        assert_eq!(filters.database, None);
        apply_event_filter(&mut filters, EventFilter::Database, "Sales");
        assert_eq!(filters.database.as_deref(), Some("Sales"));
    }

    #[test]
    fn application_name_is_copyable_filterable_and_in_event_json() {
        let mut event = sample_event();
        assert_eq!(event_field_text(&event, "application_name"), "SSMS");
        assert_eq!(
            EventFilter::for_field("application_name"),
            Some(EventFilter::Application)
        );
        let mut filters = Filters::cleared();
        apply_event_filter(&mut filters, EventFilter::Application, "SSMS");
        assert_eq!(filters.q, "SSMS");
        assert!(event_json_text(&event).contains("\"application_name\": \"SSMS\""));
        event.application_name = None;
        assert_eq!(
            event_field_display(&event, "application_name", Utc::now()),
            "—"
        );
        assert!(EVENT_FIELDS.contains(&"application_name"));
    }

    #[test]
    fn statement_truncation_marker_is_detected_and_stripped() {
        let cut = format!("DROP TABLE dbo.Clientes{STATEMENT_TRUNCATION_MARKER}");
        assert!(statement_is_truncated(&cut));
        assert_eq!(statement_body(&cut), "DROP TABLE dbo.Clientes");
        assert!(!statement_is_truncated("DROP TABLE dbo.Clientes"));
        assert_eq!(
            statement_body("DROP TABLE dbo.Clientes"),
            "DROP TABLE dbo.Clientes"
        );
        assert_eq!(statement_body(""), "");
    }

    #[test]
    fn event_statement_lines_skip_absent_and_blank_text() {
        let mut event = sample_event();
        assert_eq!(statement_lines(&event), None);
        event.statement = Some("   ".to_string());
        assert_eq!(statement_lines(&event), None);
        event.statement = Some("SELECT 1".to_string());
        assert_eq!(statement_lines(&event), Some(("SELECT 1", false)));
        event.statement = Some(format!("SELECT 1{STATEMENT_TRUNCATION_MARKER}"));
        assert_eq!(statement_lines(&event), Some(("SELECT 1", true)));
    }

    #[test]
    fn parts_summary_only_announces_a_really_split_statement() {
        assert_eq!(parts_summary(0), None);
        assert_eq!(parts_summary(1), None);
        assert_eq!(
            parts_summary(2).as_deref(),
            Some("Sentencia completa: 2 partes")
        );
        assert_eq!(
            parts_summary(64).as_deref(),
            Some("Sentencia completa: 64 partes")
        );
        assert_eq!(
            joined_statement_caption(3),
            "Reconstruida a partir de 3 registros de auditoría"
        );
    }

    #[test]
    fn incomplete_statement_notice_and_heading_mirror_web() {
        let ranges = vec![
            api::EventPartRange { from: 1, to: 2 },
            api::EventPartRange { from: 4, to: 4 },
        ];
        assert_eq!(missing_parts_notice(false, &ranges, true), None);
        assert_eq!(
            missing_parts_notice(true, &ranges, false).as_deref(),
            Some("Faltan partes de esta sentencia (1–2, 4): el texto no está completo.")
        );
        assert_eq!(
            missing_parts_notice(true, &ranges, true).as_deref(),
            Some("Faltan partes de esta sentencia (1–2, 4): el texto no está completo. También puede faltar el final.")
        );
        assert_eq!(
            missing_parts_notice(true, &[], false).as_deref(),
            Some("Puede que falte el final de esta sentencia: el texto podría no estar completo.")
        );
        assert_eq!(missing_parts_text(&[]), "");
        assert_eq!(missing_parts_text(&ranges), "1–2, 4");

        assert_eq!(parts_summary(1), None);
        assert_eq!(
            parts_heading(3, false).as_deref(),
            Some("Sentencia completa: 3 partes")
        );
        assert_eq!(
            parts_heading(3, true).as_deref(),
            Some("Sentencia incompleta: 3 partes")
        );
        assert_eq!(parts_heading(1, true), None);
    }

    #[test]
    fn split_part_marker_uses_only_the_api_flag() {
        let mut event = sample_event();
        let base: api::AuditEvent = serde_json::from_value(serde_json::json!({
            "id":"a","occurred_at":"t","received_at":"t","instance_id":"i",
            "engine":"e","category":"c","action":"a","principal":"p","success":true,
            "severity":"s","session_id":"s","sequence_no":1,"raw":"{}",
            "split_part":false
        }))
        .unwrap();
        assert!(!shows_split_marker(base.split_part));
        event.session_id = base.session_id.clone();
        event.occurred_at = base.occurred_at.clone();
        assert!(!shows_split_marker(event.id != base.id && base.split_part));
        let flagged: api::AuditEvent = serde_json::from_value(serde_json::json!({
            "id":"b","occurred_at":"t","received_at":"t","instance_id":"i",
            "engine":"e","category":"c","action":"a","principal":"p","success":true,
            "severity":"s","session_id":"s","sequence_no":2,"raw":"{}",
            "split_part":true
        }))
        .unwrap();
        assert!(shows_split_marker(flagged.split_part));
    }

    #[test]
    fn event_json_includes_the_statement_when_present() {
        let mut event = sample_event();
        let full: serde_json::Value = serde_json::from_str(&event_json_text(&event)).unwrap();
        assert!(full["statement"].is_null());
        event.statement = Some("SELECT 1".to_string());
        let full: serde_json::Value = serde_json::from_str(&event_json_text(&event)).unwrap();
        assert_eq!(full["statement"], "SELECT 1");
    }


    #[test]
    fn group_children_expand_state_and_child_count_helpers() {
        let item: api::AuditEvent = serde_json::from_str(
            r#"{"id":"b1","occurred_at":"2026-05-01T10:00:10Z","received_at":"2026-05-01T10:00:10Z","instance_id":"i1","database_name":"App","engine":"sql_server","category":"admin","action":"BATCH_COMPLETED","principal":"alice","client_host":null,"object_name":"App","statement":"SELECT 1","success":true,"severity":"info","session_id":"s1","sequence_no":10,"raw":"{}","group_id":"b1","group_role":"parent","group_count":2,"group_link":"linked","children_total":2,"children_truncated":true,"split_part":false,"children":[{"id":"a1","occurred_at":"2026-05-01T10:00:01Z","received_at":"2026-05-01T10:00:01Z","instance_id":"i1","database_name":"App","engine":"sql_server","category":"dml","action":"SELECT","principal":"alice","success":true,"severity":"info","session_id":"s1","sequence_no":7,"statement":"SELECT 1","split_part":false,"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked"},{"id":"a2","occurred_at":"2026-05-01T10:00:02Z","received_at":"2026-05-01T10:00:02Z","instance_id":"i1","database_name":"App","engine":"sql_server","category":"dml","action":"SELECT","principal":"alice","success":true,"severity":"info","session_id":"s1","sequence_no":8,"statement":"SELECT 2","split_part":false,"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked"}]}"#,
        )
        .unwrap();
        assert_eq!(item.child_count(), 2);
        assert!(item.has_children());
        assert_eq!(audit_group_key(&item), "b1");
        assert!(group_has_expand_control(&item, true));
        assert!(!group_has_expand_control(&item, false));

        let mut expanded = HashSet::new();
        assert!(!group_is_expanded(&expanded, &item));
        assert!(toggle_group_expansion(&mut expanded, audit_group_key(&item)));
        assert!(group_is_expanded(&expanded, &item));
        assert!(!toggle_group_expansion(&mut expanded, audit_group_key(&item)));
        assert!(!group_is_expanded(&expanded, &item));

        assert_eq!(
            children_truncated_notice(100, 120).as_deref(),
            Some("Mostrando 100 de 120 eventos hijos; el resto está en el detalle.")
        );
        assert_eq!(children_truncated_notice(2, 2), None);
        assert_eq!(
            group_toggle_tip(false, 2),
            "Ver 2 eventos hijos"
        );
        assert_eq!(
            group_toggle_tip(true, 2),
            "Ocultar 2 eventos hijos"
        );
    }

    #[test]
    fn group_link_warning_badges_cover_ambiguous_and_missing_only() {
        assert!(group_link_warning("linked").is_none());
        assert!(group_link_warning("").is_none());
        let ambiguous = group_link_warning("ambiguous").unwrap();
        assert_eq!(ambiguous.glyph(), "⚠");
        assert_eq!(ambiguous.label(), "enlace ambiguo");
        assert!(!ambiguous.tooltip().is_empty());
        let missing = group_link_warning("missing").unwrap();
        assert_eq!(missing.glyph(), "⚠");
        assert_eq!(missing.label(), "sin lote vinculado");
        assert!(!missing.tooltip().is_empty());
        assert_eq!(group_link_badge("linked"), Some("vinculado"));
        assert_eq!(group_link_badge("ambiguous"), Some("enlace ambiguo"));
        assert_eq!(group_link_badge("missing"), Some("sin lote vinculado"));
    }

    #[test]
    fn primary_sql_prefers_joined_statement_and_flags_truncation() {
        let mut event = sample_event();
        event.statement = Some(format!("SELECT 1{STATEMENT_TRUNCATION_MARKER}"));
        let fallback = primary_sql(&event, None).unwrap();
        assert_eq!(fallback.text, "SELECT 1");
        assert!(fallback.truncated);
        assert!(!fallback.reconstructed);

        let detail: api::EventDetail = serde_json::from_value(serde_json::json!({
            "id":"p2","occurred_at":"t","received_at":"t","instance_id":"i",
            "engine":"e","category":"dml","action":"SELECT","principal":"p",
            "success":true,"severity":"s","session_id":"s","sequence_no":2,"raw":"{}",
            "split_part":true,"parts":[
                {"id":"p1","sequence_no":1,"statement":"SELECT 1 ","is_this":false,"offset":0,"length":9},
                {"id":"p2","sequence_no":2,"statement":"WHERE x = 1","is_this":true,"offset":9,"length":11}
            ],"joined_statement":"SELECT 1 WHERE x = 1"
        }))
        .unwrap();
        let joined = primary_sql(&event, Some(&detail)).unwrap();
        assert_eq!(joined.text, "SELECT 1 WHERE x = 1");
        assert!(!joined.truncated);
        assert!(joined.reconstructed);

        let empty_joined: api::EventDetail = serde_json::from_value(serde_json::json!({
            "id":"p2","occurred_at":"t","received_at":"t","instance_id":"i",
            "engine":"e","category":"dml","action":"SELECT","principal":"p",
            "success":true,"severity":"s","session_id":"s","sequence_no":2,"raw":"{}",
            "joined_statement":""
        }))
        .unwrap();
        assert_eq!(
            primary_sql(&event, Some(&empty_joined)).unwrap().text,
            "SELECT 1"
        );
        assert!(primary_sql(&Event { statement: None, ..event }, None).is_none());
    }

    #[test]
    fn statement_parts_only_show_body_when_not_reconstructed_or_duplicated() {
        assert!(!show_part_body(true, None, "SELECT 1"));
        assert!(!show_part_body(true, Some("SELECT 1 WHERE x = 1"), "SELECT 1"));
        assert!(!show_part_body(
            false,
            Some("SELECT 1 WHERE x = 1"),
            "SELECT 1   WHERE\n x = 1"
        ));
        assert!(!show_part_body(false, None, "   "));
        assert!(show_part_body(false, Some("SELECT 1"), "SELECT 2"));
        assert!(show_part_body(false, None, "SELECT 1"));
    }

    #[test]
    fn group_base_hides_for_parent_and_duplicate_primary_only() {
        assert!(!should_show_group_base("parent", "SELECT 1", Some("SELECT 2")));
        assert!(!should_show_group_base(
            "child",
            "SELECT 1  WHERE x = 1",
            Some("SELECT 1 WHERE x = 1")
        ));
        assert!(!should_show_group_base("standalone", "   ", Some("SELECT 1")));
        assert!(should_show_group_base(
            "child",
            "SELECT * FROM t",
            Some("SELECT 1")
        ));
        assert!(should_show_group_base("child", "SELECT * FROM t", None));
    }

    #[test]
    fn group_child_sql_skips_current_event_and_duplicates() {
        assert!(!show_group_child_sql(
            "e1",
            "e1",
            "SELECT 1",
            Some("SELECT 1"),
            None
        ));
        assert!(!show_group_child_sql(
            "e1",
            "c1",
            "SELECT 1",
            Some("SELECT 1"),
            None
        ));
        assert!(!show_group_child_sql(
            "e1",
            "c1",
            "SELECT 2",
            Some("SELECT 1"),
            Some("SELECT 2")
        ));
        assert!(!show_group_child_sql(
            "e1",
            "c1",
            "  ",
            Some("SELECT 1"),
            None
        ));
        assert!(show_group_child_sql(
            "e1",
            "c1",
            "SELECT 2",
            Some("SELECT 1"),
            Some("SELECT 3")
        ));
        assert!(show_group_child_sql("e1", "c1", "SELECT 2", None, None));
    }

    #[test]
    fn split_part_numbering_and_start_positions() {
        assert_eq!(part_line_number("a\nb\nc", 0), 1);
        assert_eq!(part_line_number("a\nb\nc", 2), 2);
        assert_eq!(part_line_number("a\nb\nc", 4), 3);
        assert_eq!(part_line_number("ñ\nx", 3), 2);
        assert_eq!(part_line_number("abc", -5), 1);
        assert_eq!(part_line_number("abc", 999), 1);
        assert_eq!(part_title_text(1, 3), "Parte 1/3");
        assert_eq!(
            part_span_text("SELECT 1\nFROM t", 0, 8),
            "inicia en byte 0, línea 1 · termina en byte 8"
        );
        assert_eq!(
            part_span_text("SELECT 1\nFROM t", 9, 0),
            "inicia en byte 9, línea 2"
        );
    }

    #[test]
    fn copy_sql_feedback_uses_existing_copy_notice() {
        let label = i18n::t("app.copy.sql_label");
        assert_eq!(
            copy_feedback(label, "SELECT 1"),
            CopyFeedback::Copied("Copiado SQL".to_string())
        );
        assert_eq!(
            copy_feedback(label, ""),
            CopyFeedback::Empty("SQL está vacío, no se copió nada".to_string())
        );
    }

    #[test]
    fn grouped_page_helpers_find_children_and_offset_rendered_rows() {
        let page: api::AuditEventsResponse = serde_json::from_str(
            r#"{"items":[{"id":"b1","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"admin","action":"BATCH_COMPLETED","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}","group_id":"b1","group_role":"parent","group_count":2,"group_link":"linked","children_total":2,"children_truncated":true,"split_part":false,"children":[{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"dml","action":"SELECT","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":2,"statement":"SELECT 1","split_part":false,"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked"},{"id":"a2","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"dml","action":"SELECT","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":3,"statement":"SELECT 2","split_part":true,"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked"}]},{"id":"l1","occurred_at":"t2","received_at":"t2","instance_id":"i","engine":"e","category":"login","action":"LOGIN_SUCCESS","principal":"p","success":true,"severity":"s","session_id":"s2","sequence_no":4,"raw":"{}","group_id":"l1","group_role":"standalone","group_count":0,"group_link":"missing","split_part":false}],"total":2,"limit":200,"offset":0}"#,
        )
        .unwrap();
        assert!(audit_page_contains_event(&page, "a2"));
        assert!(!audit_page_contains_event(&page, "missing"));
        assert_eq!(
            find_audit_event(&page, "a2").map(|event| event.id.as_str()),
            Some("a2")
        );
        assert_eq!(audit_row_offset(&page, &HashSet::new(), None, 1), 1);
        let mut expanded = HashSet::new();
        expanded.insert("b1".to_string());
        // parent + two children + truncated notice before the second top-level row
        assert_eq!(audit_row_offset(&page, &expanded, None, 1), 4);
        assert_eq!(
            audit_row_offset(&page, &expanded, Some("a2"), 1),
            5
        );
        assert_eq!(audit_row_offset(&page, &HashSet::new(), Some("b1"), 1), 2);
        assert!(shows_split_marker(true));
        assert!(!shows_split_marker(false));
        assert_eq!(
            find_audit_event(&page, "a2")
                .and_then(|event| event.statement.as_deref()),
            Some("SELECT 2")
        );
        assert_eq!(statement_preview("SELECT 1\nFROM t"), "SELECT 1");
    }

    #[test]
    fn scan_capped_notice_tracks_the_response_flag() {
        let mut page: api::AuditEventsResponse =
            serde_json::from_str(r#"{"items":[],"total":0}"#).unwrap();
        assert_eq!(audit_scan_capped_notice(&page), None);
        page = serde_json::from_str(r#"{"items":[],"total":25,"scan_capped":true}"#).unwrap();
        assert_eq!(
            audit_scan_capped_notice(&page).as_deref(),
            Some(i18n::t("app.audit.scan_capped_notice"))
        );
        page = serde_json::from_str(r#"{"items":[],"total":25,"scan_capped":false}"#).unwrap();
        assert_eq!(audit_scan_capped_notice(&page), None);
    }

    #[test]
    fn group_and_flat_labels_exist_in_both_languages() {
        for (key, es, en) in [
            ("app.audit.flat_view", "Vista plana", "Flat view"),
            ("app.audit.flat_view_tip", "Mostrar cada evento por separado en lugar de agrupar por consulta o lote", "Show each event separately instead of grouping by query or batch"),
            ("app.audit.scan_capped_notice", "Se agruparon los eventos más recientes; afiná los filtros o usá Vista plana.", "The most recent events were grouped; narrow the filters or use Flat view."),
            ("app.detail.copy_sql", "Copiar SQL", "Copy SQL"),
            ("app.copy.sql_label", "SQL", "SQL"),
            ("app.detail.part_title", "Parte {index}/{total}", "Part {index}/{total}"),
            ("app.detail.part_span", "inicia en byte {start}, línea {line} · termina en byte {end}", "starts at byte {start}, line {line} · ends at byte {end}"),
            ("app.detail.part_span_start", "inicia en byte {start}, línea {line}", "starts at byte {start}, line {line}"),
            ("app.group.section_title", "Grupo de la consulta", "Query group"),
            ("app.group.parent_label", "Consulta/lote base", "Base query/batch"),
            ("app.group.children_title", "Eventos hijos ({count})", "Child events ({count})"),
            ("app.group.link_ambiguous", "enlace ambiguo", "ambiguous link"),
            ("app.group.link_missing", "sin lote vinculado", "no linked batch"),
            ("app.group.link_linked", "vinculado", "linked"),
            ("app.group.expand", "Ver {count} eventos hijos", "Show {count} child events"),
            ("app.group.collapse", "Ocultar {count} eventos hijos", "Hide {count} child events"),
            ("app.group.children_truncated", "Mostrando {shown} de {total} eventos hijos; el resto está en el detalle.", "Showing {shown} of {total} child events; the rest are in the detail."),
        ] {
            assert_eq!(table_text(i18n::Lang::Es, key), es, "ES {key}");
            assert_eq!(table_text(i18n::Lang::En, key), en, "EN {key}");
        }
    }

    fn sample_instance() -> Instance {
        Instance {
            id: "sql-01".to_string(),
            name: "SQL 01".to_string(),
            engine: "sqlserver".to_string(),
            host: "db01.example".to_string(),
            port: 1433,
            environment: "prod".to_string(),
            sql_username: "sa".to_string(),
            audit_path: "D:\\SqlAudit".to_string(),
            sql_auth: "sql".to_string(),
            categories: vec!["login".to_string(), "ddl".to_string()],
            event_count: 0,
            last_event_at: None,
            agent_status: None,
            agent_last_seen_at: None,
            revoked: false,
            revoked_at: None,
        }
    }

    fn sample_agent(instance_id: &str, version: &str) -> Agent {
        Agent {
            id: format!("agent-{instance_id}"),
            instance_id: instance_id.to_string(),
            version: version.to_string(),
            latest_version: None,
            update_available: false,
            status: "online".to_string(),
            online: true,
            last_seen_at: None,
            revoked: false,
            revoked_at: None,
            update_target: String::new(),
            update_blocked: String::new(),
            health: None,
        }
    }

    #[test]
    fn agent_version_lookup_uses_matching_agents_instance() {
        let agents = vec![
            sample_agent("sql-01", "0.1.6"),
            sample_agent("sql-02", "0.1.0"),
            sample_agent("sql-03", "  "),
        ];
        assert_eq!(agent_version_for_instance(&agents, "sql-01"), Some("0.1.6"));
        assert_eq!(agent_version_for_instance(&agents, "sql-02"), Some("0.1.0"));
        assert_eq!(agent_version_for_instance(&agents, "sql-03"), None);
        assert_eq!(agent_version_for_instance(&agents, "missing"), None);
    }

    #[test]
    fn edit_server_form_prefills_snapshot_and_keeps_password_blank() {
        let form = TextForm::edit_server(&sample_instance());
        assert_eq!(form.mode, FormMode::EditServer);
        assert_eq!(form.editing_id.as_deref(), Some("sql-01"));
        assert_eq!(form.fields[0].value, "SQL 01");
        assert_eq!(form.fields[1].value, "sql-01");
        assert_eq!(form.fields[1].field_type(), FieldType::Static);
        assert_eq!(form.fields[2].value, "db01.example");
        assert_eq!(form.fields[3].value, "1433");
        assert_eq!(form.fields[4].value, "prod");
        assert_eq!(form.fields[5].value, "sql");
        assert_eq!(form.fields[6].value, "sa");
        assert_eq!(form.fields[7].value, "");
        match &form.fields[7].kind {
            FieldKind::Text {
                secret: true,
                placeholder: Some("déjalo vacío para mantener la actual"),
            } => {}
            _ => panic!("password field must be a secret with the keep-current placeholder"),
        }
        assert_eq!(form.fields[8].value, "D:\\SqlAudit");
        assert_eq!(form.fields[9].value, "login,ddl");
        assert!(!form.is_navigable(1), "static id field is skipped by Tab");
    }

    #[test]
    fn category_selection_parses_toggles_and_preserves_unknown_values() {
        let selection = CategorySelection::parse("ddl, future ,login,DDL");
        assert!(selection.is_on("login"));
        assert!(selection.is_on("ddl"));
        assert!(!selection.is_on("permission"));
        assert_eq!(selection.unknown(), vec!["future"]);
        assert_eq!(selection.to_csv(), "ddl,future,login");
        assert!(!selection.is_all());
    }

    #[test]
    fn category_selection_toggle_composes_stable_csv() {
        let mut selection = CategorySelection::parse("ddl,login");
        assert_eq!(selection.to_csv(), "ddl,login");
        selection.toggle("permission");
        assert_eq!(selection.to_csv(), "ddl,login,permission");
        selection.toggle("ddl");
        assert_eq!(selection.to_csv(), "login,permission");
        selection.toggle("ddl");
        assert_eq!(selection.to_csv(), "login,permission,ddl");

        let mut selection = CategorySelection::parse("future,login");
        selection.toggle("ddl");
        assert_eq!(selection.to_csv(), "future,login,ddl");
        selection.remove("future");
        assert_eq!(selection.to_csv(), "login,ddl");
    }

    #[test]
    fn category_selection_empty_means_all() {
        let selection = CategorySelection::parse(" , ");
        assert!(selection.is_all());
        assert_eq!(selection.to_csv(), "");
        assert!(selection.unknown().is_empty());
    }

    #[test]
    fn category_toggles_share_tab_focus_and_space_toggles_the_focused_one() {
        let mut form = TextForm::add_server();
        form.active = CATEGORY_FIELD;
        form.category_focus = 0;
        assert_eq!(form.field_type(CATEGORY_FIELD), FieldType::Categories);
        for expected in 1..CATEGORY_OPTION_COUNT {
            form.move_active(1);
            assert_eq!(form.active, CATEGORY_FIELD);
            assert_eq!(form.category_focus, expected);
        }
        form.move_active(1);
        assert_ne!(form.active, CATEGORY_FIELD);
        form.move_active(-1);
        assert_eq!(form.active, CATEGORY_FIELD);
        assert_eq!(form.category_focus, CATEGORY_OPTION_COUNT - 1);

        form.active = CATEGORY_FIELD;
        form.category_focus = 2;
        assert!(!form.type_text("x"));
        assert!(form.type_text(" "));
        assert!(form.category_selection().is_on("ddl"));
        assert!(form.type_text(" "));
        assert!(!form.category_selection().is_on("ddl"));
    }

    #[test]
    fn edit_server_form_keeps_unknown_categories_in_the_selection() {
        let mut instance = sample_instance();
        instance.categories = vec!["ddl".to_string(), "future".to_string()];
        let form = TextForm::edit_server(&instance);
        assert_eq!(form.fields[CATEGORY_FIELD].value, "ddl,future");
        let selection = form.category_selection();
        assert!(selection.is_on("ddl"));
        assert_eq!(selection.unknown(), vec!["future"]);
        assert!(!selection.is_all());
    }

    #[test]
    fn new_rule_form_collects_payload_with_the_selected_channel_ids() {
        let mut form = TextForm::new_rule();
        assert!(!form.is_visible(RULE_FILTER_VALUE_START));
        form.fields[0].value = "Burst".to_string();
        form.fields[RULE_FILTER_OP_START].value = "contiene".to_string();
        assert!(form.is_visible(RULE_FILTER_VALUE_START));
        form.fields[RULE_FILTER_VALUE_START].value = "Clientes".to_string();
        form.fields[RULE_FILTER_OP_START + 3].value = "igual".to_string();
        form.fields[RULE_FILTER_VALUE_START + 3].value = "LOGIN_FAILED".to_string();
        form.fields[RULE_FILTER_OP_START + 4].value = "igual".to_string();
        form.fields[RULE_FILTER_VALUE_START + 4].value = "login".to_string();
        form.fields[RULE_FILTER_OP_START + 5].value = "igual".to_string();
        form.fields[RULE_FILTER_VALUE_START + 5].value = "Billing".to_string();
        form.fields[RULE_FILTER_OP_START + 6].value = "igual".to_string();
        form.fields[RULE_FILTER_VALUE_START + 6].value = "sql-01".to_string();
        form.fields[RULE_SUCCESS_FIELD].value = "fallido".to_string();
        form.toggle(RULE_GROUP_BY_START);
        form.toggle(RULE_GROUP_BY_START + 2);
        form.channel_ids = vec!["c1".to_string(), "c2".to_string()];
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(body["name"], "Burst");
        assert_eq!(
            body["filter"]["object"],
            serde_json::json!({"contains":"Clientes"})
        );
        assert_eq!(body["filter"]["action"], "LOGIN_FAILED");
        assert_eq!(body["filter"]["success"], false);
        assert_eq!(body["filter"]["instance"], "sql-01");
        assert_eq!(body["filter"]["database"], "Billing");
        assert_eq!(body["filter"]["category"], "login");
        assert_eq!(
            body["group_by"],
            serde_json::json!(["principal", "instance_id"])
        );
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(body["channel_ids"], serde_json::json!(["c1", "c2"]));
        assert!(body.get("notify_target").is_none());
        assert_eq!(body["silence_minutes"], 0);
    }

    #[test]
    fn new_rule_form_from_existing_filter_keeps_unedited_keys() {
        let filter: api::RuleFilter = serde_json::from_value(serde_json::json!({
            "category":"login",
            "statement":{"contains":"DROP"}
        }))
        .unwrap();
        let mut form = TextForm::new_rule_with_filter(&filter);
        assert_eq!(form.fields[RULE_FILTER_OP_START + 4].value, "igual");
        assert_eq!(form.fields[RULE_FILTER_VALUE_START + 4].value, "login");
        form.fields[0].value = "Editada".to_string();
        form.toggle(RULE_GROUP_BY_START);
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(body["filter"]["category"], "login");
        assert_eq!(
            body["filter"]["statement"],
            serde_json::json!({"contains":"DROP"})
        );
    }

    fn rule_filter_key(name: &str) -> usize {
        api::RULE_FILTER_KEYS
            .iter()
            .position(|key| *key == name)
            .expect("filter key exists")
    }

    fn extra_filter_field(position: usize) -> usize {
        RULE_FILTER_EXTRA_START + position * 2
    }

    #[test]
    fn rule_form_adds_and_removes_extra_filter_conditions() {
        let mut form = TextForm::new_rule();
        let key = rule_filter_key("statement");
        form.fields[RULE_FILTER_OP_START + key].value = "contiene".to_string();
        form.fields[RULE_FILTER_VALUE_START + key].value = "DELETE".to_string();
        assert!(form.add_filter_condition(key));
        assert_eq!(form.filter_extra_keys, vec![key]);
        let op = extra_filter_field(0);
        assert_eq!(form.active, op, "the new condition takes the focus");
        form.fields[op].value = "no contiene".to_string();
        form.fields[op + 1].value = "WHERE".to_string();
        form.fields[0].value = "Rule".to_string();
        form.toggle(RULE_GROUP_BY_START);
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(
            body["filter"]["statement"],
            serde_json::json!([{"contains":"DELETE"},{"not_contains":"WHERE"}])
        );
        assert!(form.remove_filter_condition(0));
        assert!(form.filter_extra_keys.is_empty());
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(
            body["filter"]["statement"],
            serde_json::json!({"contains":"DELETE"})
        );
    }

    #[test]
    fn rule_form_limits_filter_conditions_to_eight() {
        let mut form = TextForm::new_rule();
        let key = rule_filter_key("object");
        form.fields[RULE_FILTER_OP_START + key].value = "igual".to_string();
        form.fields[RULE_FILTER_VALUE_START + key].value = "a".to_string();
        for _ in 0..7 {
            assert!(form.add_filter_condition(key));
        }
        assert_eq!(form.filter_extra_keys.len(), 7);
        assert!(!form.add_filter_condition(key));
        assert_eq!(form.filter_extra_keys.len(), 7);
    }

    #[test]
    fn new_rule_form_loads_condition_arrays_and_round_trips_them() {
        let filter: api::RuleFilter = serde_json::from_value(serde_json::json!({
            "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],
            "unknown":{"x":1}
        }))
        .unwrap();
        let mut form = TextForm::new_rule_with_filter(&filter);
        let key = rule_filter_key("statement");
        assert_eq!(form.fields[RULE_FILTER_OP_START + key].value, "contiene");
        assert_eq!(form.fields[RULE_FILTER_VALUE_START + key].value, "DELETE");
        assert_eq!(form.filter_extra_keys, vec![key]);
        assert_eq!(form.fields[extra_filter_field(0)].value, "no contiene");
        assert_eq!(form.fields[extra_filter_field(0) + 1].value, "WHERE");
        form.fields[0].value = "Rule".to_string();
        form.toggle(RULE_GROUP_BY_START);
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(
            body["filter"]["statement"],
            serde_json::json!([{"contains":"DELETE"},{"not_contains":"WHERE"}])
        );
        assert_eq!(body["filter"]["unknown"], serde_json::json!({"x":1}));
    }

    #[test]
    fn form_navigation_visits_extra_conditions_after_their_key() {
        let mut form = TextForm::new_rule();
        let key = rule_filter_key("object");
        form.fields[RULE_FILTER_OP_START + key].value = "contiene".to_string();
        assert!(form.add_filter_condition(key));
        let op = extra_filter_field(0);
        form.active = RULE_FILTER_VALUE_START + key;
        form.move_active(1);
        assert_eq!(form.active, op);
        form.move_active(1);
        assert_eq!(form.active, op + 1);
        form.move_active(-1);
        assert_eq!(form.active, op);
        form.move_active(-1);
        assert_eq!(form.active, RULE_FILTER_VALUE_START + key);
    }

    #[test]
    fn altgr_at_sign_is_typed_into_an_extra_filter_value() {
        let mut form = TextForm::new_rule();
        let key = rule_filter_key("statement");
        form.fields[RULE_FILTER_OP_START + key].value = "contiene".to_string();
        assert!(form.add_filter_condition(key));
        let op = extra_filter_field(0);
        form.fields[op].value = "no contiene".to_string();
        let value = op + 1;
        assert!(form.is_visible(value));
        form.active = value;
        assert_eq!(form.field_type(form.active), FieldType::Text);
        assert_eq!(
            key_modifiers(&keystroke("2", Some("@"), true, true)),
            (false, false)
        );
        let field = &mut form.fields[value];
        let opts = crate::text_edit::EditOpts::default();
        assert!(
            crate::text_edit::Editor::new(&mut field.value, &mut field.edit, opts).insert("a@b")
        );
        assert_eq!(field.value, "a@b");
    }

    fn keystroke(key: &str, key_char: Option<&str>, control: bool, alt: bool) -> Keystroke {
        Keystroke {
            modifiers: gpui::Modifiers {
                control,
                alt,
                ..Default::default()
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn altgr_at_sign_is_typed_into_the_rule_form_name() {
        let mut form = TextForm::new_rule();
        form.active = 0;
        // AltGr+2 on a Spanish layout: Ctrl+Alt with key_char "@".
        assert_eq!(
            key_modifiers(&keystroke("2", Some("@"), true, true)),
            (false, false)
        );
        let field = &mut form.fields[0];
        let opts = crate::text_edit::EditOpts::default();
        for text in ["ops", "@", "empresa.com"] {
            assert!(
                crate::text_edit::Editor::new(&mut field.value, &mut field.edit, opts).insert(text)
            );
        }
        assert_eq!(field.value, "ops@empresa.com");
        // Control characters are rejected and leave the field untouched.
        assert!(
            !crate::text_edit::Editor::new(&mut field.value, &mut field.edit, opts)
                .insert("\u{7f}")
        );
        assert_eq!(field.value, "ops@empresa.com");
    }

    #[test]
    fn altgr_at_sign_is_typed_into_a_filter_value() {
        let mut form = TextForm::new_rule();
        form.fields[RULE_FILTER_OP_START].value = "contiene".to_string();
        assert!(form.is_visible(RULE_FILTER_VALUE_START));
        form.active = RULE_FILTER_VALUE_START;
        assert_eq!(form.field_type(form.active), FieldType::Text);
        // AltGr+2 on a Spanish layout: Ctrl+Alt with key_char "@".
        assert_eq!(
            key_modifiers(&keystroke("2", Some("@"), true, true)),
            (false, false)
        );
        let field = &mut form.fields[RULE_FILTER_VALUE_START];
        let opts = crate::text_edit::EditOpts::default();
        assert!(
            crate::text_edit::Editor::new(&mut field.value, &mut field.edit, opts).insert("a@b")
        );
        assert_eq!(field.value, "a@b");
    }

    #[test]
    fn key_modifiers_keep_app_shortcuts_as_shortcuts() {
        // Ctrl+Q (quit), Ctrl+V, Ctrl+K and Alt+T are not text.
        assert_eq!(
            key_modifiers(&keystroke("q", Some("q"), true, false)),
            (true, false)
        );
        assert_eq!(
            key_modifiers(&keystroke("v", None, true, false)),
            (true, false)
        );
        assert_eq!(
            key_modifiers(&keystroke("t", Some("t"), false, true)),
            (false, true)
        );
        // AltGr+Q = "@" on a Spanish layout must not quit the app.
        assert_eq!(
            key_modifiers(&keystroke("q", Some("@"), true, true)),
            (false, false)
        );
    }

    #[test]
    fn dashboard_keys_are_gated_to_its_lists() {
        assert_eq!(dashboard_key_action("j"), Some(DashboardKey::Next));
        assert_eq!(dashboard_key_action("down"), Some(DashboardKey::Next));
        assert_eq!(dashboard_key_action("k"), Some(DashboardKey::Previous));
        assert_eq!(dashboard_key_action("up"), Some(DashboardKey::Previous));
        assert_eq!(dashboard_key_action("tab"), Some(DashboardKey::NextPane));
        assert_eq!(dashboard_key_action("enter"), Some(DashboardKey::Activate));
        assert_eq!(dashboard_key_action("space"), Some(DashboardKey::Activate));
        for key in ["r", "t", "1", "a", "escape", "/", "q"] {
            assert_eq!(
                dashboard_key_action(key),
                None,
                "{key} keeps its global meaning"
            );
        }
        assert_eq!(
            DashboardPane::ALL.map(DashboardPane::next),
            [
                DashboardPane::Databases,
                DashboardPane::Objects,
                DashboardPane::Applications,
                DashboardPane::Incidents,
                DashboardPane::Health,
                DashboardPane::Attention,
            ]
        );
        assert_eq!(
            DashboardPane::ALL.map(DashboardPane::index),
            [0, 1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn attention_keyboard_activation_routes_actionable_items_and_skips_others() {
        let dashboard: Dashboard = serde_json::from_str(
            r#"{
                "attention": {
                    "items": [
                        {"kind":"integrity","code":"integrity_invalid","severity":"critical","count":1},
                        {"kind":"agent","code":"agent_offline","severity":"critical",
                         "instance_id":"sql-01","instance_name":"SQL 01","count":2,
                         "last_at":"2026-03-05T14:00:00Z"},
                        {"kind":"baseline","code":"baseline_changes","severity":"info","count":3},
                        {"kind":"delivery","code":"deliveries_failed","severity":"warn","count":2}
                    ]
                }
            }"#,
        )
        .unwrap();
        let actions = attention_actionable(&dashboard);
        assert_eq!(actions.len(), 3, "non-actionable rows are skipped");
        assert_eq!(actions[0], AttentionAction::Integrity { instance_id: None });
        assert_eq!(
            actions[1],
            AttentionAction::Agents {
                instance_id: Some("sql-01".to_string())
            }
        );
        assert_eq!(actions[2], AttentionAction::Settings);
        assert!(matches!(
            attention_activation(&dashboard, 0),
            Some(DashboardRowAction::Attention(AttentionAction::Integrity {
                instance_id: None
            }))
        ));
        assert!(matches!(
            attention_activation(&dashboard, 1),
            Some(DashboardRowAction::Attention(AttentionAction::Agents {
                instance_id: Some(ref id)
            })) if id == "sql-01"
        ));
        assert!(matches!(
            attention_activation(&dashboard, 2),
            Some(DashboardRowAction::Attention(AttentionAction::Settings))
        ));
        assert!(attention_activation(&dashboard, 3).is_none());

        // A delivery-only dashboard activates Settings from the first row.
        let delivery: Dashboard = serde_json::from_str(
            r#"{"attention":{"items":[
                {"kind":"delivery","code":"deliveries_failed","severity":"warn","count":2}
            ]}}"#,
        )
        .unwrap();
        assert!(matches!(
            attention_activation(&delivery, 0),
            Some(DashboardRowAction::Attention(AttentionAction::Settings))
        ));

        // Non-actionable-only attention can't be activated or trap focus.
        let info_only: Dashboard = serde_json::from_str(
            r#"{"attention":{"items":[
                {"kind":"baseline","code":"baseline_changes","severity":"info","count":3}
            ]}}"#,
        )
        .unwrap();
        assert!(attention_actionable(&info_only).is_empty());
        assert!(attention_activation(&info_only, 0).is_none());

        // An older payload without attention is safe.
        let old: Dashboard =
            serde_json::from_str(r#"{"totals":{"events":0}}"#).unwrap();
        assert!(attention_actionable(&old).is_empty());
        assert!(attention_activation(&old, 0).is_none());

        // Hidden or non-actionable attention is skipped by Tab instead of
        // becoming a dead focus stop.
        assert_eq!(
            next_attention_aware_pane(DashboardPane::Health, false),
            DashboardPane::Databases
        );
        assert_eq!(
            next_attention_aware_pane(DashboardPane::Health, true),
            DashboardPane::Attention
        );
        assert_eq!(
            next_attention_aware_pane(DashboardPane::Attention, false),
            DashboardPane::Databases
        );
    }

    #[test]
    fn attention_item_labels_cover_every_code_and_fallback() {
        for (code, label) in [
            ("agent_offline", "Agente sin conexión"),
            ("audit_error", "Error de auditoría"),
            ("coverage_at_risk", "Cobertura de auditoría en riesgo"),
            ("coverage_exceeded", "Cobertura de auditoría superada"),
            ("exclusions_degraded", "Reglas de exclusión reducidas"),
            ("integrity_invalid", "Cadena de integridad inválida"),
            ("integrity_missing_hours", "Horas sin sello de integridad"),
            ("deliveries_failed", "Entregas de notificación fallidas"),
            ("baseline_changes", "Cambios en la línea base"),
        ] {
            assert_eq!(attention_code_label(code), label, "{code}");
        }
        assert_eq!(attention_code_label(""), "Elemento de atención");
        assert_eq!(attention_code_label("nuevo_codigo"), "nuevo_codigo");
    }

    #[test]
    fn attention_severity_maps_to_labels_and_theme_colors() {
        assert_eq!(
            AttentionSeverity::parse("critical"),
            AttentionSeverity::Critical
        );
        assert_eq!(AttentionSeverity::parse("warn"), AttentionSeverity::Warn);
        assert_eq!(AttentionSeverity::parse("info"), AttentionSeverity::Info);
        assert_eq!(AttentionSeverity::parse("weird"), AttentionSeverity::Other);
        assert_eq!(AttentionSeverity::parse(""), AttentionSeverity::Other);
        for (severity, label, color) in [
            (
                AttentionSeverity::Critical,
                "crítico",
                theme().danger,
            ),
            (AttentionSeverity::Warn, "advertencia", theme().warn),
            (AttentionSeverity::Info, "info", theme().accent),
            (AttentionSeverity::Other, "atención", theme().muted),
        ] {
            assert_eq!(severity.label(), label);
            assert_eq!(attention_severity_color(severity), color);
        }
    }

    #[test]
    fn attention_band_lists_items_with_instance_count_and_time() {
        format::set_zone(None);
        let now = format::parse_time("2026-03-05T15:00:00Z").unwrap();
        let attention: DashboardAttention = serde_json::from_str(
            r#"{"items":[
                {"kind":"agent","code":"agent_offline","severity":"critical",
                 "instance_id":"sql-01","instance_name":"SQL 01","count":2,
                 "last_at":"2026-03-05T14:00:00Z"},
                {"kind":"integrity","code":"integrity_invalid","severity":"critical",
                 "instance_id":null,"instance_name":null,"count":1,"last_at":null},
                {"kind":"baseline","code":"baseline_changes","severity":"info",
                 "instance_id":null,"instance_name":null,"count":4,
                 "last_at":"2026-03-05T14:30:00Z"}
            ]}"#,
        )
        .unwrap();
        let view = attention_view(&attention, now);
        assert!(!view.all_clear);
        assert_eq!(view.rows.len(), 3);
        assert_eq!(view.rows[0].label, "Agente sin conexión");
        assert_eq!(view.rows[0].severity, AttentionSeverity::Critical);
        assert_eq!(view.rows[0].severity_label, "crítico");
        assert_eq!(
            view.rows[0].instance.as_deref(),
            Some("SQL 01 (sql-01)")
        );
        assert_eq!(view.rows[0].meta, "× 2 · hace 1 h");
        assert_eq!(
            view.rows[0].action,
            Some(AttentionAction::Agents {
                instance_id: Some("sql-01".to_string())
            })
        );
        assert_eq!(view.rows[1].label, "Cadena de integridad inválida");
        assert_eq!(view.rows[1].instance, None);
        assert_eq!(view.rows[1].meta, "× 1");
        assert_eq!(
            view.rows[1].action,
            Some(AttentionAction::Integrity { instance_id: None })
        );
        assert_eq!(view.rows[2].label, "Cambios en la línea base");
        assert_eq!(view.rows[2].severity, AttentionSeverity::Info);
        assert_eq!(view.rows[2].meta, "× 4 · hace 30 min");
        assert_eq!(view.rows[2].action, None);
    }

    #[test]
    fn attention_all_clear_is_shown_only_for_present_empty_attention() {
        format::set_zone(None);
        let now = format::parse_time("2026-03-05T15:00:00Z").unwrap();
        let old: Dashboard =
            serde_json::from_str(r#"{"totals":{"events":0}}"#).unwrap();
        assert!(old.attention.is_none());
        let empty: Dashboard = serde_json::from_str(r#"{"attention":{}}"#).unwrap();
        let view = attention_view(empty.attention.as_ref().unwrap(), now);
        assert!(view.all_clear);
        assert!(view.rows.is_empty());
        assert!(view.maintenance.is_empty());
        assert_eq!(view.integrity.last_seal, "—");
        assert_eq!(view.deliveries.last_failed, "—");
        assert_eq!(view.baseline.last_change, "—");
        let with_item: Dashboard = serde_json::from_str(
            r#"{"attention":{"items":[{"kind":"delivery","code":"deliveries_failed","severity":"warn","count":1}]}}"#,
        )
        .unwrap();
        assert!(!attention_view(with_item.attention.as_ref().unwrap(), now).all_clear);
        let with_maintenance: Dashboard = serde_json::from_str(
            r#"{"attention":{"maintenance_active":[{"id":"m","starts_at":"2026-03-05T14:00:00Z","ends_at":"2026-03-05T16:00:00Z"}]}}"#,
        )
        .unwrap();
        let view = attention_view(with_maintenance.attention.as_ref().unwrap(), now);
        assert!(!view.all_clear);
        assert_eq!(view.maintenance.len(), 1);

        let sparse: DashboardAttention = serde_json::from_str(
            r#"{"items":[{}]}"#,
        )
        .unwrap();
        let view = attention_view(&sparse, now);
        assert_eq!(view.rows[0].label, "Elemento de atención");
        assert_eq!(view.rows[0].severity, AttentionSeverity::Other);
        assert_eq!(view.rows[0].severity_label, "atención");
        assert_eq!(view.rows[0].instance, None);
        assert_eq!(view.rows[0].meta, "");
        assert_eq!(view.rows[0].action, None);
    }

    #[test]
    fn attention_widgets_summarize_integrity_deliveries_and_baseline() {
        format::set_zone(None);
        let now = format::parse_time("2026-03-05T15:00:00Z").unwrap();
        let attention: DashboardAttention = serde_json::from_str(
            r#"{
                "integrity": {
                    "last_seal_at": "2026-03-05T14:50:00Z",
                    "missing_hours": 6,
                    "instances": [
                        {"instance_id":"sql-01","name":"SQL 01","valid":false},
                        {"instance_id":"sql-02","name":"SQL 02","valid":true},
                        {"instance_id":"sql-03","name":"SQL 03","valid":null},
                        {"instance_id":"sql-04","name":"SQL 04","valid":false}
                    ]
                },
                "deliveries": {"failed": 3, "last_failed_at": "2026-03-05T14:55:00Z"},
                "baseline": {"changes": 4, "last_change_at": "2026-03-05T14:40:00Z"}
            }"#,
        )
        .unwrap();
        let view = attention_view(&attention, now);
        assert_eq!(
            view.integrity.last_seal,
            "hace 10 min · 2026-03-05 14:50:00 UTC"
        );
        assert_eq!(view.integrity.missing_hours, 6);
        assert_eq!(view.integrity.invalid_instances, 2);
        assert_eq!(view.deliveries.failed, 3);
        assert_eq!(
            view.deliveries.last_failed,
            "hace 5 min · 2026-03-05 14:55:00 UTC"
        );
        assert_eq!(view.baseline.changes, 4);
        assert_eq!(
            view.baseline.last_change,
            "hace 20 min · 2026-03-05 14:40:00 UTC"
        );
    }

    #[test]
    fn attention_maintenance_uses_instance_or_global_and_local_times() {
        let now = format::parse_time("2026-03-05T15:00:00Z").unwrap();
        format::set_zone(format::Zone::new(
            "Prueba",
            vec![(
                format::parse_time("2000-01-01T00:00:00Z").unwrap(),
                3600,
            )],
        ));
        let attention: DashboardAttention = serde_json::from_str(
            r#"{"maintenance_active":[
                {"id":"m1","instance_id":"sql-01","instance_name":"SQL 01",
                 "starts_at":"2026-03-05T14:00:00Z","ends_at":"2026-03-05T16:00:00Z",
                 "note":"Mantenimiento programado"},
                {"id":"m2","instance_id":null,"instance_name":null,
                 "starts_at":"2026-03-05T15:00:00Z","ends_at":"2026-03-05T15:30:00Z",
                 "note":""}
            ]}"#,
        )
        .unwrap();
        let view = attention_view(&attention, now);
        assert_eq!(view.maintenance.len(), 2);
        assert_eq!(view.maintenance[0].instance, "SQL 01 (sql-01)");
        assert_eq!(view.maintenance[0].starts_at, "2026-03-05 15:00:00");
        assert_eq!(view.maintenance[0].ends_at, "2026-03-05 17:00:00");
        assert_eq!(
            view.maintenance[0].note.as_deref(),
            Some("Mantenimiento programado")
        );
        assert_eq!(view.maintenance[1].instance, "todas las instancias");
        assert_eq!(view.maintenance[1].starts_at, "2026-03-05 16:00:00");
        assert_eq!(view.maintenance[1].note, None);
        format::set_zone(None);
    }

    #[test]
    fn attention_navigation_opens_existing_views_and_skips_missing_ones() {
        let item = |kind: &str, instance_id: Option<&str>| DashboardAttentionItem {
            kind: kind.to_string(),
            instance_id: instance_id.map(str::to_string),
            ..DashboardAttentionItem::default()
        };
        assert_eq!(
            attention_action(&item("agent", Some("sql-01"))),
            Some(AttentionAction::Agents {
                instance_id: Some("sql-01".to_string())
            })
        );
        assert_eq!(
            attention_action(&item("agent", None)),
            Some(AttentionAction::Agents { instance_id: None })
        );
        assert_eq!(
            attention_action(&item("delivery", None)),
            Some(AttentionAction::Settings)
        );
        assert_eq!(
            attention_action(&item("integrity", Some("sql-01"))),
            Some(AttentionAction::Integrity {
                instance_id: Some("sql-01".to_string())
            })
        );
        assert_eq!(
            attention_action(&item("integrity", None)),
            Some(AttentionAction::Integrity { instance_id: None })
        );
        // Baseline and unknown kinds have no desktop destination yet: they
        // render as plain information, never a dead keybinding.
        assert_eq!(attention_action(&item("baseline", None)), None);
        assert_eq!(attention_action(&item("", None)), None);
        assert_eq!(
            AttentionAction::Agents { instance_id: None }.label(),
            "Abrir Agentes ›"
        );
        assert_eq!(AttentionAction::Settings.label(), "Abrir Ajustes ›");
        assert_eq!(
            AttentionAction::Integrity { instance_id: None }.label(),
            "Abrir Integridad ›"
        );
    }

    fn sample_alarm_rule() -> api::AlarmRule {
        serde_json::from_value(serde_json::json!({
            "id":"r 1",
            "name":"Burst",
            "filter":{
                "category":"login",
                "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],
                "unknown":{"x":1},
                "success":false
            },
            "group_by":["principal","instance_id"],
            "threshold":7,
            "window_seconds":600,
            "notify_channel":"slack",
            "notify_target":"",
            "channels":[{"id":"c1","name":"Ops Slack","type":"slack"}],
            "silence_minutes":15,
            "enabled":false
        }))
        .unwrap()
    }

    #[test]
    fn edit_rule_form_prefills_rule_and_builds_put_body() {
        let rule = sample_alarm_rule();
        let mut form = TextForm::edit_rule(&rule);
        assert_eq!(form.mode, FormMode::NewRule);
        assert_eq!(form.editing_id.as_deref(), Some("r 1"));
        assert_eq!(form.fields[0].value, "Burst");
        let category = rule_filter_key("category");
        assert_eq!(form.fields[RULE_FILTER_OP_START + category].value, "igual");
        assert_eq!(
            form.fields[RULE_FILTER_VALUE_START + category].value,
            "login"
        );
        let statement = rule_filter_key("statement");
        assert_eq!(
            form.fields[RULE_FILTER_OP_START + statement].value,
            "contiene"
        );
        assert_eq!(
            form.fields[RULE_FILTER_VALUE_START + statement].value,
            "DELETE"
        );
        assert_eq!(form.filter_extra_keys, vec![statement]);
        assert_eq!(form.fields[extra_filter_field(0)].value, "no contiene");
        assert_eq!(form.fields[extra_filter_field(0) + 1].value, "WHERE");
        assert_eq!(form.fields[RULE_SUCCESS_FIELD].value, "fallido");
        assert_eq!(form.fields[RULE_GROUP_BY_START].value, "1");
        assert_eq!(form.fields[RULE_GROUP_BY_START + 1].value, "");
        assert_eq!(form.fields[RULE_GROUP_BY_START + 2].value, "1");
        assert_eq!(form.fields[RULE_GROUP_BY_START + 3].value, "");
        assert_eq!(form.fields[RULE_THRESHOLD_FIELD].value, "7");
        assert_eq!(form.fields[RULE_WINDOW_FIELD].value, "10");
        assert_eq!(form.channel_ids, ["c1"]);
        assert_eq!(form.channel_options[0].name, "Ops Slack");
        assert_eq!(form.field_type(RULE_CHANNEL_FIELD), FieldType::Channels);
        assert_eq!(form.fields[RULE_SILENCE_FIELD].value, "15");
        assert!(!form.rule_enabled());
        assert!(form.is_visible(RULE_ENABLED_FIELD));
        assert!(!TextForm::new_rule().is_visible(RULE_ENABLED_FIELD));

        let body = form.rule_update_body().unwrap();
        assert_eq!(body["enabled"], false);
        assert_eq!(body["name"], "Burst");
        assert_eq!(body["threshold"], 7);
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(
            body["filter"]["statement"],
            serde_json::json!([{"contains":"DELETE"},{"not_contains":"WHERE"}])
        );
        assert_eq!(body["filter"]["unknown"], serde_json::json!({"x":1}));
        assert_eq!(
            body["group_by"],
            serde_json::json!(["principal", "instance_id"])
        );

        form.toggle(RULE_ENABLED_FIELD);
        assert!(form.rule_enabled());
        assert_eq!(form.rule_update_body().unwrap()["enabled"], true);
    }

    #[test]
    fn editing_classified_rule_keeps_object_name_grouping() {
        let mut rule = sample_alarm_rule();
        rule.group_by = vec![
            "principal".into(),
            "object_name".into(),
            "instance_id".into(),
        ];
        rule.conditions = serde_json::from_value(serde_json::json!({"classified": true})).unwrap();
        let form = TextForm::edit_rule(&rule);
        let body = form.rule_update_body().unwrap();
        assert_eq!(
            body["group_by"],
            serde_json::json!(["principal", "object_name", "instance_id"])
        );
        let preview = form.preview_body(PreviewRange::default()).unwrap();
        assert_eq!(
            preview["group_by"],
            serde_json::json!(["principal", "object_name", "instance_id"])
        );
    }

    #[test]
    fn editing_a_rule_with_conditions_keeps_and_previews_them() {
        let mut rule = sample_alarm_rule();
        rule.filter = serde_json::from_value(serde_json::json!({
            "object": {"in": ["a,b"]},
            "statement": {"contains_any": ["grant", "deny"]}
        }))
        .unwrap();
        rule.conditions = serde_json::from_value(serde_json::json!({
            "after_failures": {"count": 5, "window_seconds": 300}, "rows_over": 100
        }))
        .unwrap();
        let form = TextForm::edit_rule(&rule);
        let statement = rule_filter_key("statement");
        assert_eq!(
            form.fields[RULE_FILTER_OP_START + statement].value,
            "contiene alguno de"
        );

        // The edited rule sends its chosen conditions back, not omits them.
        let body = form.rule_update_body().unwrap();
        assert_eq!(
            body["filter"],
            serde_json::to_value(&rule.filter.0).unwrap()
        );
        assert_eq!(body["after_failures"]["count"], 5);
        assert_eq!(body["after_failures"]["window_seconds"], 300);
        assert_eq!(body["rows_over"], 100);
        assert!(body.get("outside_schedule").is_none());
        assert!(body.get("classified").is_none());

        let preview = form.preview_body(PreviewRange::default()).unwrap();
        assert_eq!(preview["after_failures"]["count"], 5);
        assert_eq!(preview["rows_over"], 100);
        let plain = TextForm::edit_rule(&sample_alarm_rule());
        assert!(plain
            .preview_body(PreviewRange::default())
            .unwrap()
            .get("rows_over")
            .is_none());
    }

    #[test]
    fn rule_form_edits_all_conditions_and_clears_loaded_ones_with_null() {
        let mut rule = sample_alarm_rule();
        rule.conditions = serde_json::from_value(serde_json::json!({
            "after_failures": {"count": 3, "window_seconds": 300},
            "outside_schedule": {"days": ["mon", "fri"], "from": "08:00", "to": "18:00"},
            "first_seen": {"learning_days": 7},
            "rows_over": 100,
            "classified": true
        }))
        .unwrap();
        let form = TextForm::edit_rule(&rule);
        assert_eq!(form.fields[RULE_AFTER_COUNT_FIELD].value, "3");
        assert_eq!(form.fields[RULE_AFTER_MINUTES_FIELD].value, "5");
        assert_eq!(form.fields[RULE_SCHEDULE_DAYS_FIELD].value, "mon,fri");
        assert_eq!(form.fields[RULE_SCHEDULE_FROM_FIELD].value, "08:00");
        assert_eq!(form.fields[RULE_SCHEDULE_TO_FIELD].value, "18:00");
        assert_eq!(form.fields[RULE_FIRST_SEEN_DAYS_FIELD].value, "7");
        assert_eq!(form.fields[RULE_ROWS_OVER_FIELD].value, "100");
        assert_eq!(form.fields[RULE_CLASSIFIED_FIELD].value, "sí");

        let body = form.rule_update_body().unwrap();
        assert_eq!(body["after_failures"]["window_seconds"], 300);
        assert_eq!(
            body["outside_schedule"]["days"],
            serde_json::json!(["mon", "fri"])
        );
        assert_eq!(body["first_seen"]["learning_days"], 7);
        assert_eq!(body["rows_over"], 100);
        assert_eq!(body["classified"], true);
        let preview = form.preview_body(PreviewRange::default()).unwrap();
        assert_eq!(preview["classified"], true);
        assert_eq!(preview["outside_schedule"]["to"], "18:00");

        let mut cleared = TextForm::edit_rule(&rule);
        cleared.fields[RULE_AFTER_COUNT_FIELD].value.clear();
        cleared.fields[RULE_AFTER_MINUTES_FIELD].value.clear();
        cleared.fields[RULE_SCHEDULE_DAYS_FIELD].value.clear();
        cleared.fields[RULE_SCHEDULE_FROM_FIELD].value.clear();
        cleared.fields[RULE_SCHEDULE_TO_FIELD].value.clear();
        cleared.fields[RULE_FIRST_SEEN_DAYS_FIELD].value.clear();
        cleared.fields[RULE_ROWS_OVER_FIELD].value.clear();
        cleared.fields[RULE_CLASSIFIED_FIELD].value = "sin condición".to_string();
        let body = cleared.rule_update_body().unwrap();
        for key in [
            "after_failures",
            "outside_schedule",
            "first_seen",
            "rows_over",
            "classified",
        ] {
            assert_eq!(body[key], Value::Null, "{key}");
            assert!(
                cleared
                    .preview_body(PreviewRange::default())
                    .unwrap()
                    .get(key)
                    .is_none(),
                "{key}"
            );
        }

        let mut fresh = TextForm::new_rule();
        fresh.fields[0].value = "X".into();
        fresh.fields[RULE_GROUP_BY_START].value = "1".into();
        let body = fresh.rule_update_body().unwrap();
        for key in [
            "after_failures",
            "outside_schedule",
            "first_seen",
            "rows_over",
            "classified",
        ] {
            assert!(body.get(key).is_none(), "new unsets omit {key}");
        }
        fresh.fields[RULE_ROWS_OVER_FIELD].value = "10000".to_string();
        fresh.fields[RULE_CLASSIFIED_FIELD].value = "no".to_string();
        let body = fresh.rule_create_body().unwrap();
        assert_eq!(body["rows_over"], 10000);
        assert_eq!(body["classified"], false);
    }

    #[test]
    fn rule_form_validates_special_conditions_like_the_server() {
        let mut form = TextForm::new_rule();
        form.fields[0].value = "X".into();
        form.fields[RULE_GROUP_BY_START].value = "1".into();
        let errors = |edit: &dyn Fn(&mut TextForm)| -> String {
            let mut probe = TextForm::new_rule();
            probe.fields[0].value = "X".into();
            probe.fields[RULE_GROUP_BY_START].value = "1".into();
            edit(&mut probe);
            match probe.preview_body(PreviewRange::default()) {
                Ok(_) => String::new(),
                Err(message) => message,
            }
        };
        assert!(errors(&|f| {
            f.fields[RULE_AFTER_COUNT_FIELD].value = "0".into();
            f.fields[RULE_AFTER_MINUTES_FIELD].value = "5".into();
        })
        .contains("fallos"));
        assert!(errors(&|f| {
            f.fields[RULE_AFTER_COUNT_FIELD].value = "5".into();
            f.fields[RULE_AFTER_MINUTES_FIELD].value = "1441".into();
        })
        .contains("minutos"));
        assert!(errors(&|f| {
            f.fields[RULE_SCHEDULE_DAYS_FIELD].value = "mon".into();
            f.fields[RULE_SCHEDULE_FROM_FIELD].value = "08:00".into();
            f.fields[RULE_SCHEDULE_TO_FIELD].value = "08:00".into();
        })
        .contains("distintos"));
        assert!(errors(&|f| {
            f.fields[RULE_SCHEDULE_DAYS_FIELD].value = "mon".into();
            f.fields[RULE_SCHEDULE_FROM_FIELD].value = "25:00".into();
            f.fields[RULE_SCHEDULE_TO_FIELD].value = "18:00".into();
        })
        .contains("horas"));
        assert!(errors(&|f| {
            f.fields[RULE_FIRST_SEEN_DAYS_FIELD].value = "366".into();
        })
        .contains("365"));
        assert!(errors(&|f| {
            f.fields[RULE_ROWS_OVER_FIELD].value = "0".into();
        })
        .contains("filas"));
        assert!(errors(&|f| {
            f.fields[RULE_CLASSIFIED_FIELD].value = "quizá".into();
        })
        .contains("clasificados"));
        form.fields[RULE_SCHEDULE_DAYS_FIELD].value = "lun, vie".into();
        form.fields[RULE_SCHEDULE_FROM_FIELD].value = "22:00".into();
        form.fields[RULE_SCHEDULE_TO_FIELD].value = "24:00".into();
        let body = form.rule_create_body().unwrap();
        assert_eq!(
            body["outside_schedule"]["days"],
            serde_json::json!(["mon", "fri"])
        );
        assert_eq!(body["outside_schedule"]["to"], "24:00");
    }

    #[test]
    fn rule_list_names_the_conditions_next_to_the_filter() {
        let mut rule = sample_alarm_rule();
        let plain = rule_condition_summary(&rule, "UTC");
        assert_eq!(plain, rule.filter.summary());
        rule.conditions =
            serde_json::from_value(serde_json::json!({"first_seen": {"learning_days": 7}}))
                .unwrap();
        assert_eq!(
            rule_condition_summary(&rule, "UTC"),
            format!("{plain} · solo el primer acceso de una cuenta desde un equipo (aprendizaje: 7 días)")
        );
    }

    #[test]
    fn edit_rule_form_keeps_exact_window_seconds_until_the_field_changes() {
        let mut rule = sample_alarm_rule();
        rule.window_seconds = 90;
        let mut form = TextForm::edit_rule(&rule);
        assert_eq!(form.fields[RULE_WINDOW_FIELD].value, "1");
        assert_eq!(form.rule_update_body().unwrap()["window_seconds"], 90);
        form.fields[RULE_WINDOW_FIELD].value = "2".to_string();
        assert_eq!(form.rule_update_body().unwrap()["window_seconds"], 120);
    }

    #[test]
    fn rule_save_error_keeps_form_and_success_returns_notice() {
        let mut form = Some(TextForm::new_rule());
        form.as_mut().unwrap().submitting = true;
        assert_eq!(
            apply_rule_save_result(&mut form, Err("sin conexión".to_string())),
            None
        );
        let kept = form.as_ref().expect("an error keeps the form open");
        assert!(!kept.submitting);
        assert_eq!(kept.error.as_deref(), Some("sin conexión"));
        assert_eq!(
            apply_rule_save_result(&mut form, Ok("Regla Burst actualizada".to_string())),
            Some("Regla Burst actualizada".to_string())
        );
        assert!(form.is_none(), "success closes the form");
    }

    #[test]
    fn new_rule_form_selects_channels_with_keys_and_builds_ids_and_silence() {
        let mut form = TextForm::new_rule();
        assert_eq!(form.fields[RULE_SILENCE_FIELD].value, "0");
        assert!(
            form.channel_ids.is_empty(),
            "no channel: the rule only logs"
        );
        let loaded: Vec<channels_model::Channel> = serde_json::from_str(
            r#"[{"id":"c2","name":"Slack","type":"slack","enabled":true},{"id":"c1","name":"Mail","type":"email","enabled":false}]"#,
        )
        .unwrap();
        form.set_channel_options(&loaded, &[]);
        let names: Vec<&str> = form
            .channel_options
            .iter()
            .map(|o| o.name.as_str())
            .collect();
        assert_eq!(names, ["Mail", "Slack"]);
        form.active = RULE_CHANNEL_FIELD;
        assert!(form.type_text(" "), "Espacio toggles the focused channel");
        assert_eq!(form.channel_ids, ["c1"]);
        form.move_channel_focus(1);
        form.move_channel_focus(5);
        assert_eq!(form.channel_focus, 1, "focus stays inside the list");
        form.toggle_channel(form.channel_focus);
        assert_eq!(form.channel_ids, ["c1", "c2"]);
        form.toggle_channel(0);
        assert_eq!(form.channel_ids, ["c2"]);
        form.fields[RULE_SILENCE_FIELD].value = "60".to_string();
        form.fields[0].value = "Mail rule".to_string();
        form.toggle(RULE_GROUP_BY_START);
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(body["channel_ids"], serde_json::json!(["c2"]));
        assert_eq!(body["silence_minutes"], 60);
        // A reload keeps the selected channel visible even if it vanished.
        form.set_channel_options(&[], &[]);
        assert_eq!(form.channel_options.len(), 1);
        assert_eq!(form.channel_options[0].id, "c2");
    }

    #[test]
    fn form_navigation_skips_static_and_hidden_fields() {
        let mut form = TextForm::new_rule();
        form.active = RULE_CHANNEL_FIELD;
        form.move_active(1);
        assert_eq!(
            form.active, RULE_SILENCE_FIELD,
            "the channels field is followed by the silence field"
        );
        form.move_active(-1);
        assert_eq!(form.active, RULE_CHANNEL_FIELD);

        form.active = RULE_FILTER_OP_START + api::RULE_FILTER_KEYS.len() - 1;
        form.move_active(1);
        assert_eq!(
            form.active, RULE_SUCCESS_FIELD,
            "hidden filter values are skipped while their operators are sin filtro"
        );
        form.fields[RULE_FILTER_OP_START + api::RULE_FILTER_KEYS.len() - 1].value =
            "contiene".to_string();
        form.active = RULE_FILTER_OP_START + api::RULE_FILTER_KEYS.len() - 1;
        form.move_active(1);
        assert_eq!(
            form.active,
            RULE_FILTER_VALUE_START + api::RULE_FILTER_KEYS.len() - 1
        );

        let mut edit = TextForm::edit_server(&sample_instance());
        edit.active = 0;
        edit.move_active(1);
        assert_eq!(edit.active, 2, "static id field is skipped");
    }

    #[test]
    fn picker_option_lists_keep_natural_order_and_highlight_current() {
        let windows = range_picker_options();
        let labels: Vec<&str> = windows.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Todo el tiempo",
                "Últimos 15 minutos",
                "Última hora",
                "Últimas 24 horas",
                "Últimos 7 días",
                "Últimos 30 días",
            ]
        );
        let values: Vec<PickerValue> = windows.iter().map(|option| option.value.clone()).collect();
        assert_eq!(
            dropdown::current_index(&values, &PickerValue::Window(RangePreset::Last1h)),
            2
        );

        let outcomes = outcome_picker_options();
        let labels: Vec<&str> = outcomes
            .iter()
            .map(|option| option.label.as_str())
            .collect();
        assert_eq!(labels, vec!["cualquier resultado", "éxito", "fallido"]);

        let instance = sample_instance();
        let missing = "missing".to_string();
        let instances = instance_picker_options(
            Some(&missing),
            std::slice::from_ref(&instance),
            PickerValue::Instance,
        );
        let labels: Vec<&str> = instances
            .iter()
            .map(|option| option.label.as_str())
            .collect();
        assert_eq!(
            labels,
            vec!["todas las instancias", "SQL 01 (sql-01)", "missing"]
        );

        let statuses = incident_status_picker_options();
        let labels: Vec<&str> = statuses
            .iter()
            .map(|option| option.label.as_str())
            .collect();
        assert_eq!(
            labels,
            vec![
                "todas",
                "abiertas",
                "reconocidas",
                "resueltas",
                "abiertas + reconocidas"
            ]
        );
    }

    #[test]
    fn unauthorized_lines_report_searched_tokens_and_service_hint() {
        let searched = vec![
            "controld-data/admin.token".to_string(),
            "C:\\ProgramData\\SQL Audit Platform\\admin.token".to_string(),
        ];
        assert_eq!(
            unauthorized_lines(true, &searched),
            vec![
                "Tokens buscados: controld-data/admin.token, C:\\ProgramData\\SQL Audit Platform\\admin.token",
                "¿Está en ejecución el servicio del plano de control? (sc query SqlAuditPlatformControl)",
                "Pulsa r para reintentar.",
            ]
        );
        assert_eq!(
            unauthorized_lines(false, &searched),
            vec!["Pulsa r para reintentar."]
        );
    }

    #[test]
    fn label_filter_trims_and_omits_empty_values() {
        assert_eq!(label_filter_value("  PII  ").as_deref(), Some("PII"));
        assert_eq!(label_filter_value("   "), None);
        assert_eq!(label_filter_value(""), None);
    }

    #[test]
    fn label_keys_apply_clear_or_leave_and_ignore_shortcuts_and_held_keys() {
        assert_eq!(
            label_key_action("enter", false, false),
            LabelKeyAction::Submit
        );
        assert_eq!(
            label_key_action("escape", false, true),
            LabelKeyAction::ClearAndReload
        );
        assert_eq!(
            label_key_action("escape", false, false),
            LabelKeyAction::LeaveField
        );
        for key in ["j", "k", "r", "1", "f", "tab", "space"] {
            assert_eq!(
                label_key_action(key, false, true),
                LabelKeyAction::Ignored,
                "{key}"
            );
        }
        assert_eq!(
            label_key_action("enter", true, true),
            LabelKeyAction::Ignored
        );
        assert_eq!(
            label_key_action("escape", true, true),
            LabelKeyAction::Ignored
        );
    }

    #[test]
    fn filters_summary_text_includes_the_trimmed_label() {
        let mut filters = Filters::cleared();
        filters.object = Some("dbo.Clientes".to_string());
        filters.label = Some("  PII  ".to_string());
        assert_eq!(
            filters_summary_text(&filters),
            "objeto=dbo.Clientes · etiqueta=PII"
        );
        filters.label = Some("   ".to_string());
        assert_eq!(filters_summary_text(&filters), "objeto=dbo.Clientes");
        assert_eq!(filters_summary_text(&Filters::cleared()), "ninguno");
    }

    #[test]
    fn include_batches_toggle_label_and_summary_are_explicit() {
        assert_eq!(
            i18n::t("app.include_batches_label"),
            "incluir lotes (BATCH_COMPLETED)"
        );
        let mut filters = Filters::cleared();
        filters.include_batches = true;
        assert!(filters_summary_text(&filters).contains("incluir lotes"));
        filters.include_batches = false;
        assert_eq!(filters_summary_text(&filters), "ninguno");
    }

    #[test]
    fn query_result_lines_show_counts_duration_and_tables_in_access_order() {
        assert_eq!(
            i18n::t("app.query_result.title"),
            "Resultado de la consulta"
        );
        let linked = api::QueryResult {
            rows_returned: Some(7),
            rows_affected: Some(3),
            duration_ms: Some(1000),
            tables: vec!["dbo.A".into(), "sales.B".into()],
            batch_id: "b1".into(),
            batch_occurred_at: Some("2026-04-01T12:00:11Z".into()),
            unlinked: String::new(),
        };
        let lines = query_result_lines(&linked);
        assert_eq!(
            lines,
            vec![
                "Filas devueltas: 7 · Filas afectadas: 3 · Duración: 1000 ms".to_string(),
                "Tablas tocadas: dbo.A → sales.B".to_string(),
            ]
        );
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.starts_with("Filas devueltas"))
                .count(),
            1,
            "the counts belong to the whole batch and appear once"
        );
        let no_tables = api::QueryResult {
            tables: vec![],
            ..linked.clone()
        };
        assert_eq!(query_result_lines(&no_tables)[1], "Tablas tocadas: —");
        let unlinked = api::QueryResult {
            unlinked: "ambiguous".into(),
            ..Default::default()
        };
        assert_eq!(
            query_result_lines(&unlinked),
            vec!["No se pudo determinar a qué lote corresponde".to_string()]
        );
        assert!(!query_result_lines(&unlinked)
            .join(" ")
            .contains("Filas devueltas"));
    }

    #[test]
    fn query_chip_shows_rows_with_duration_tip_or_unlinked_notice() {
        let mut event = sample_event();
        assert_eq!(query_chip_text(&event), None);
        assert_eq!(query_chip_tip(&event), None);
        event.query_rows = Some(12);
        event.query_ms = Some(45);
        assert_eq!(query_chip_text(&event).as_deref(), Some("12 filas"));
        let tip = query_chip_tip(&event).unwrap();
        assert!(tip.contains("12 filas") && tip.contains("45 ms"), "{tip}");
        event.query_rows = Some(1);
        assert_eq!(query_chip_text(&event).as_deref(), Some("1 fila"));
        event.query_rows = None;
        event.query_ms = None;
        event.query_unlinked = true;
        assert_eq!(query_chip_text(&event).as_deref(), Some("sin lote"));
        assert_eq!(
            query_chip_tip(&event).as_deref(),
            Some("No se pudo determinar a qué lote corresponde")
        );
        assert!(!query_chip_text(&event).unwrap().contains('0'));
    }
}
