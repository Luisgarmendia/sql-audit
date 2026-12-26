//! Scheduled reports administration: pure form state, validation, payloads,
//! labels and list state for the Reports view. No GPUI types live here.

use serde_json::{Map, Value};

use super::reports_view::RiskPreset;
use crate::api;
use crate::format;
use crate::i18n;
use crate::text_edit::EditState;

pub const KINDS: [&str; 3] = ["principal", "instance", "risk"];
pub const RANGES: [&str; 4] = ["24h", "7d", "30d", "all"];
pub const CADENCES: [&str; 2] = ["daily", "weekly"];
pub const FORMATS: [&str; 2] = ["csv", "pdf"];
pub const WEEKDAYS: [i64; 7] = [0, 1, 2, 3, 4, 5, 6];

pub const DEFAULT_KIND: &str = "instance";
pub const DEFAULT_RANGE: &str = "24h";
pub const DEFAULT_CADENCE: &str = "daily";
pub const DEFAULT_TIME: &str = "08:00";
pub const DEFAULT_FORMAT: &str = "csv";

/// Text field slots of `FieldId::ReportSchedule`.
pub const NAME_FIELD: usize = 0;
pub const PRINCIPAL_FIELD: usize = 1;
pub const TIME_FIELD: usize = 2;

/// Risk presets offered by the schedule form, in their domain order.
pub const PRESETS: [RiskPreset; 5] = RiskPreset::ALL;

/// Focusable field or control of the schedule form, in visual order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleFocus {
    Name,
    Kind,
    Instance,
    Principal,
    Preset,
    Range,
    Cadence,
    Weekday,
    Time,
    Format,
    Channel(usize),
    Enabled,
}

impl ScheduleFocus {
    /// Text field slot owned by this focus, if it is a text input.
    pub fn text_slot(self) -> Option<usize> {
        match self {
            ScheduleFocus::Name => Some(NAME_FIELD),
            ScheduleFocus::Principal => Some(PRINCIPAL_FIELD),
            ScheduleFocus::Time => Some(TIME_FIELD),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleErrors {
    pub name: Option<&'static str>,
    pub kind: Option<&'static str>,
    pub range: Option<&'static str>,
    pub cadence: Option<&'static str>,
    pub weekday: Option<&'static str>,
    pub time_of_day: Option<&'static str>,
    pub format: Option<&'static str>,
    pub channel_ids: Option<&'static str>,
}

impl ScheduleErrors {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.kind.is_none()
            && self.range.is_none()
            && self.cadence.is_none()
            && self.weekday.is_none()
            && self.time_of_day.is_none()
            && self.format.is_none()
            && self.channel_ids.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleForm {
    pub editing_id: Option<String>,
    pub editing_name: String,
    pub name: String,
    pub kind: String,
    pub instance_id: String,
    pub principal: String,
    pub preset: String,
    pub range: String,
    pub cadence: String,
    pub weekday: String,
    pub time_of_day: String,
    pub format: String,
    pub channel_ids: Vec<String>,
    pub enabled: bool,
    pub name_edit: EditState,
    pub principal_edit: EditState,
    pub time_edit: EditState,
    pub focused_field: Option<usize>,
    /// Focused field or control while tabbing across the whole form.
    pub focus: Option<ScheduleFocus>,
    pub errors: ScheduleErrors,
    pub save_error: Option<String>,
    pub saving: bool,
}

impl Default for ScheduleForm {
    fn default() -> Self {
        Self::new()
    }
}

impl ScheduleForm {
    pub fn new() -> Self {
        Self {
            editing_id: None,
            editing_name: String::new(),
            name: String::new(),
            kind: DEFAULT_KIND.to_string(),
            instance_id: String::new(),
            principal: String::new(),
            preset: String::new(),
            range: DEFAULT_RANGE.to_string(),
            cadence: DEFAULT_CADENCE.to_string(),
            weekday: String::new(),
            time_of_day: DEFAULT_TIME.to_string(),
            format: DEFAULT_FORMAT.to_string(),
            channel_ids: Vec::new(),
            enabled: true,
            name_edit: EditState::default(),
            principal_edit: EditState::default(),
            time_edit: EditState::default(),
            focused_field: None,
            focus: None,
            errors: ScheduleErrors::default(),
            save_error: None,
            saving: false,
        }
    }

    pub fn editing(&self) -> bool {
        self.editing_id.is_some()
    }

    /// Focusable controls of the form in visual order, skipping conditional
    /// fields that are not rendered. Channel chips follow the format picker
    /// and the enabled checkbox closes the form.
    pub fn focus_order(&self, channel_count: usize) -> Vec<ScheduleFocus> {
        focus_order(&self.kind, &self.cadence, channel_count)
    }

    /// Moves the form focus forward or backward, wrapping around.
    pub fn move_focus(&mut self, forward: bool, channel_count: usize) -> bool {
        let order = self.focus_order(channel_count);
        let next = step_focus(&order, self.focus, forward);
        self.set_focus(next);
        next.is_some()
    }

    pub fn set_focus(&mut self, focus: Option<ScheduleFocus>) {
        self.focus = focus;
        self.focused_field = focus.and_then(ScheduleFocus::text_slot);
    }

    pub fn set_focused_slot(&mut self, slot: Option<usize>) {
        let focus = match slot {
            Some(NAME_FIELD) => Some(ScheduleFocus::Name),
            Some(PRINCIPAL_FIELD) => Some(ScheduleFocus::Principal),
            Some(TIME_FIELD) => Some(ScheduleFocus::Time),
            _ => None,
        };
        self.focus = focus;
        self.focused_field = slot;
    }

    pub fn clear_field_error(&mut self, slot: usize) {
        match slot {
            NAME_FIELD => self.errors.name = None,
            TIME_FIELD => self.errors.time_of_day = None,
            _ => {}
        }
        self.save_error = None;
    }
}

/// Editable form from a stored schedule (or defaults for a new one).
/// Unknown categorical values fall back like the web `scheduleFormFrom`.
pub fn form_from(schedule: Option<&api::ReportSchedule>) -> ScheduleForm {
    let Some(s) = schedule else {
        return ScheduleForm::new();
    };
    ScheduleForm {
        editing_id: (!s.id.trim().is_empty()).then(|| s.id.clone()),
        editing_name: s.name.clone(),
        name: s.name.clone(),
        kind: if KINDS.contains(&s.kind.as_str()) {
            s.kind.clone()
        } else {
            DEFAULT_KIND.to_string()
        },
        instance_id: s.instance_id.clone(),
        principal: s.principal.clone(),
        preset: s.preset.clone(),
        range: if RANGES.contains(&s.range.as_str()) {
            s.range.clone()
        } else {
            DEFAULT_RANGE.to_string()
        },
        cadence: if CADENCES.contains(&s.cadence.as_str()) {
            s.cadence.clone()
        } else {
            DEFAULT_CADENCE.to_string()
        },
        weekday: s.weekday.map(|day| day.to_string()).unwrap_or_default(),
        time_of_day: if s.time_of_day.is_empty() {
            DEFAULT_TIME.to_string()
        } else {
            s.time_of_day.clone()
        },
        format: if FORMATS.contains(&s.format.as_str()) {
            s.format.clone()
        } else {
            DEFAULT_FORMAT.to_string()
        },
        channel_ids: s.channel_ids.clone(),
        enabled: s.enabled,
        ..ScheduleForm::new()
    }
}

pub fn parse_weekday(raw: &str) -> Option<i64> {
    let value = raw.trim().parse::<i64>().ok()?;
    (0..=6).contains(&value).then_some(value)
}

pub fn valid_time(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let digit = |b: u8| b.is_ascii_digit();
    if !bytes[..2].iter().all(|b| digit(*b)) || !bytes[3..].iter().all(|b| digit(*b)) {
        return false;
    }
    let hour = (bytes[0] - b'0') * 10 + (bytes[1] - b'0');
    let minute = (bytes[3] - b'0') * 10 + (bytes[4] - b'0');
    hour <= 23 && minute <= 59
}

/// Validation mirroring the web `validateScheduleForm` and server rules.
pub fn validate(form: &ScheduleForm) -> ScheduleErrors {
    let mut errors = ScheduleErrors::default();
    let name = form.name.trim();
    if name.is_empty() {
        errors.name = Some("report_schedules.err.nameRequired");
    } else if name.chars().count() > api::REPORT_SCHEDULE_NAME_MAX {
        errors.name = Some("report_schedules.err.nameLong");
    }
    if !KINDS.contains(&form.kind.as_str()) {
        errors.kind = Some("report_schedules.err.kind");
    }
    if !RANGES.contains(&form.range.as_str()) {
        errors.range = Some("report_schedules.err.range");
    }
    if !CADENCES.contains(&form.cadence.as_str()) {
        errors.cadence = Some("report_schedules.err.cadence");
    }
    if form.cadence == "weekly" && parse_weekday(&form.weekday).is_none() {
        errors.weekday = Some("report_schedules.err.weekdayRequired");
    }
    if !valid_time(&form.time_of_day) {
        errors.time_of_day = Some("report_schedules.err.time");
    }
    if !FORMATS.contains(&form.format.as_str()) {
        errors.format = Some("report_schedules.err.format");
    }
    if form.channel_ids.len() > api::REPORT_SCHEDULE_CHANNELS_MAX {
        errors.channel_ids = Some("report_schedules.err.channelsMax");
    } else if form
        .channel_ids
        .iter()
        .any(|id| id.trim().is_empty())
    {
        errors.channel_ids = Some("report_schedules.err.channelsEmpty");
    }
    errors
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchedulePayload {
    pub ok: bool,
    pub errors: ScheduleErrors,
    pub body: Value,
}

/// Validation result plus the POST/PUT body. Weekday is sent only for weekly
/// cadence (null for daily); principal and preset only for their kinds.
pub fn schedule_payload(form: &ScheduleForm) -> SchedulePayload {
    let errors = validate(form);
    let cadence = if form.cadence == "weekly" {
        "weekly"
    } else {
        "daily"
    };
    let mut ids: Vec<String> = Vec::new();
    for id in &form.channel_ids {
        let id = id.trim();
        if !id.is_empty() && !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    }
    let mut body = Map::new();
    body.insert("name".into(), Value::String(form.name.trim().to_string()));
    body.insert("kind".into(), Value::String(form.kind.clone()));
    body.insert(
        "instance_id".into(),
        Value::String(form.instance_id.trim().to_string()),
    );
    body.insert("range".into(), Value::String(form.range.clone()));
    body.insert("cadence".into(), Value::String(cadence.to_string()));
    body.insert(
        "weekday".into(),
        if cadence == "weekly" {
            let day = parse_weekday(&form.weekday)
                .or_else(|| form.weekday.trim().parse::<i64>().ok())
                .unwrap_or(0);
            Value::Number(day.into())
        } else {
            Value::Null
        },
    );
    body.insert(
        "time_of_day".into(),
        Value::String(form.time_of_day.trim().to_string()),
    );
    body.insert("format".into(), Value::String(form.format.clone()));
    body.insert(
        "channel_ids".into(),
        Value::Array(ids.into_iter().map(Value::String).collect()),
    );
    body.insert("enabled".into(), Value::Bool(form.enabled));
    if form.kind == "principal" {
        body.insert(
            "principal".into(),
            Value::String(form.principal.trim().to_string()),
        );
    }
    if form.kind == "risk" {
        body.insert(
            "preset".into(),
            Value::String(form.preset.trim().to_string()),
        );
    }
    SchedulePayload {
        ok: errors.is_empty(),
        errors,
        body: Value::Object(body),
    }
}

/// Adds or removes a channel id, preserving selection order like the web picker.
pub fn toggle_channel(form: &mut ScheduleForm, id: &str) {
    if let Some(index) = form.channel_ids.iter().position(|known| known == id) {
        form.channel_ids.remove(index);
    } else {
        form.channel_ids.push(id.to_string());
    }
    form.save_error = None;
}

/// Visual focus order of the schedule form for a kind, cadence and loaded
/// channel count. Conditional fields match the rendered form: principal only
/// for kind principal, preset only for kind risk, weekday only for weekly.
pub fn focus_order(kind: &str, cadence: &str, channel_count: usize) -> Vec<ScheduleFocus> {
    let mut order = vec![
        ScheduleFocus::Name,
        ScheduleFocus::Kind,
        ScheduleFocus::Instance,
    ];
    if kind == "principal" {
        order.push(ScheduleFocus::Principal);
    }
    if kind == "risk" {
        order.push(ScheduleFocus::Preset);
    }
    order.push(ScheduleFocus::Range);
    order.push(ScheduleFocus::Cadence);
    if cadence == "weekly" {
        order.push(ScheduleFocus::Weekday);
    }
    order.push(ScheduleFocus::Time);
    order.push(ScheduleFocus::Format);
    order.extend((0..channel_count).map(ScheduleFocus::Channel));
    order.push(ScheduleFocus::Enabled);
    order
}

/// Next or previous stop of `order`, wrapping around. A missing or no-longer
/// visible focus starts at the first (forward) or last (backward) stop.
pub fn step_focus(
    order: &[ScheduleFocus],
    current: Option<ScheduleFocus>,
    forward: bool,
) -> Option<ScheduleFocus> {
    if order.is_empty() {
        return None;
    }
    match current.and_then(|focus| order.iter().position(|known| *known == focus)) {
        Some(at) => {
            let step = if forward { 1 } else { -1 };
            let next = (at as isize + step).rem_euclid(order.len() as isize) as usize;
            Some(order[next])
        }
        None if forward => Some(order[0]),
        None => Some(order[order.len() - 1]),
    }
}

pub fn kind_label(kind: &str) -> String {
    match kind {
        "principal" => i18n::t("report_schedules.kind.principal").to_string(),
        "instance" => i18n::t("report_schedules.kind.instance").to_string(),
        "risk" => i18n::t("report_schedules.kind.risk").to_string(),
        other => other.to_string(),
    }
}

pub fn range_label(range: &str) -> String {
    match range {
        "24h" => i18n::t("report_schedules.range.24h").to_string(),
        "7d" => i18n::t("report_schedules.range.7d").to_string(),
        "30d" => i18n::t("report_schedules.range.30d").to_string(),
        "all" => i18n::t("report_schedules.range.all").to_string(),
        other => other.to_string(),
    }
}

pub fn cadence_label(cadence: &str) -> String {
    match cadence {
        "daily" => i18n::t("report_schedules.cadence.daily").to_string(),
        "weekly" => i18n::t("report_schedules.cadence.weekly").to_string(),
        other => other.to_string(),
    }
}

pub fn format_label(format: &str) -> String {
    match format {
        "csv" => i18n::t("report_schedules.format.csv").to_string(),
        "pdf" => i18n::t("report_schedules.format.pdf").to_string(),
        other => other.to_string(),
    }
}

/// Localized channel kind shown by the schedule channel picker.
pub fn channel_kind_label(kind: &str) -> String {
    match kind {
        "email" => i18n::t("report_schedules.channel_kind.email").to_string(),
        "webhook" => i18n::t("report_schedules.channel_kind.webhook").to_string(),
        "slack" => i18n::t("report_schedules.channel_kind.slack").to_string(),
        "teams" => i18n::t("report_schedules.channel_kind.teams").to_string(),
        other => other.to_string(),
    }
}

pub fn weekday_label(day: i64) -> String {
    match day {
        0 => i18n::t("report_schedules.weekday.0").to_string(),
        1 => i18n::t("report_schedules.weekday.1").to_string(),
        2 => i18n::t("report_schedules.weekday.2").to_string(),
        3 => i18n::t("report_schedules.weekday.3").to_string(),
        4 => i18n::t("report_schedules.weekday.4").to_string(),
        5 => i18n::t("report_schedules.weekday.5").to_string(),
        6 => i18n::t("report_schedules.weekday.6").to_string(),
        other => other.to_string(),
    }
}

pub fn cadence_text(schedule: &api::ReportSchedule) -> String {
    let time = schedule.time_of_day.as_str();
    if schedule.cadence == "weekly" {
        let day = schedule.weekday.map(weekday_label).unwrap_or_default();
        [
            cadence_label("weekly"),
            day,
            time.to_string(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
    } else {
        [cadence_label("daily"), time.to_string()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

pub fn channel_text(
    schedule: &api::ReportSchedule,
    channels: &[api::NotificationChannel],
) -> String {
    if schedule.channel_ids.is_empty() {
        return i18n::t("report_schedules.noChannels").to_string();
    }
    schedule
        .channel_ids
        .iter()
        .map(|id| {
            channels
                .iter()
                .find(|channel| &channel.id == id && !channel.name.is_empty())
                .map(|channel| channel.name.clone())
                .unwrap_or_else(|| id.clone())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn instance_label(current: &str, instances: &[api::Instance]) -> String {
    let id = current.trim();
    if id.is_empty() {
        return i18n::t("report_schedules.allInstances").to_string();
    }
    match instances.iter().find(|instance| instance.id == id) {
        Some(instance) if !instance.name.is_empty() && instance.name != instance.id => {
            format!("{} ({})", instance.name, instance.id)
        }
        _ => id.to_string(),
    }
}

/// Instance picker options, preserving a current id the snapshot does not know.
pub fn instance_choices(
    current: &str,
    instances: &[api::Instance],
) -> Vec<(Option<String>, String)> {
    let mut options = vec![(
        None,
        i18n::t("report_schedules.allInstances").to_string(),
    )];
    for instance in instances {
        let id = instance.id.trim();
        if id.is_empty() || options.iter().any(|(known, _)| known.as_deref() == Some(id)) {
            continue;
        }
        let label = if instance.name.is_empty() || instance.name == instance.id {
            instance.id.clone()
        } else {
            format!("{} ({})", instance.name, instance.id)
        };
        options.push((Some(id.to_string()), label));
    }
    let current = current.trim();
    if !current.is_empty() && !options.iter().any(|(known, _)| known.as_deref() == Some(current)) {
        options.push((Some(current.to_string()), current.to_string()));
    }
    options
}

pub fn last_run_text(schedule: &api::ReportSchedule) -> Option<String> {
    let value = schedule
        .last_run_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    Some(format::format_exact(value))
}

pub fn status_label(status: &str) -> &str {
    status
}

pub fn status_ok(status: &str) -> bool {
    status == "ok"
}

/// Name used by the saved notice: the saved response's name, else the stored
/// name of the schedule being edited (web `formSaved`).
pub fn saved_name(saved: Option<&api::ReportSchedule>, form: &ScheduleForm) -> String {
    if let Some(name) = saved
        .map(|schedule| schedule.name.as_str())
        .filter(|name| !name.is_empty())
    {
        return name.to_string();
    }
    if form.editing() && !form.editing_name.is_empty() {
        return form.editing_name.clone();
    }
    String::new()
}

/// State of the scheduled reports panel of the Reports view.
pub struct ReportSchedulesState {
    pub schedules: Option<Vec<api::ReportSchedule>>,
    pub loading: bool,
    pub error: Option<String>,
    pub channels: Vec<api::NotificationChannel>,
    pub channels_loading: bool,
    pub channels_error: Option<String>,
    pub action_error: Option<String>,
    pub notice: Option<String>,
    pub form: Option<ScheduleForm>,
    pub confirm_delete: Option<String>,
    pub busy_id: Option<String>,
    pub download_id: Option<String>,
    generation: u64,
    channels_generation: u64,
}

impl Default for ReportSchedulesState {
    fn default() -> Self {
        Self {
            schedules: None,
            loading: false,
            error: None,
            channels: Vec::new(),
            channels_loading: false,
            channels_error: None,
            action_error: None,
            notice: None,
            form: None,
            confirm_delete: None,
            busy_id: None,
            download_id: None,
            generation: 0,
            channels_generation: 0,
        }
    }
}

impl ReportSchedulesState {
    pub fn start_load(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.error = None;
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        generation == self.generation
    }

    pub fn finish_load(
        &mut self,
        generation: u64,
        result: Result<Vec<api::ReportSchedule>, String>,
    ) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(rows) => {
                self.schedules = Some(rows);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn abort_load(&mut self, generation: u64) {
        if generation == self.generation {
            self.loading = false;
        }
    }

    pub fn schedules(&self) -> &[api::ReportSchedule] {
        self.schedules.as_deref().unwrap_or(&[])
    }

    pub fn start_channels(&mut self) -> u64 {
        self.channels_generation = self.channels_generation.wrapping_add(1);
        self.channels_loading = true;
        self.channels_error = None;
        self.channels_generation
    }

    pub fn channels_current(&self, generation: u64) -> bool {
        generation == self.channels_generation
    }

    pub fn finish_channels(
        &mut self,
        generation: u64,
        result: Result<Vec<api::NotificationChannel>, String>,
    ) {
        if generation != self.channels_generation {
            return;
        }
        self.channels_loading = false;
        match result {
            Ok(channels) => {
                self.channels = channels;
                self.channels_error = None;
            }
            Err(error) => self.channels_error = Some(error),
        }
    }

    pub fn abort_channels(&mut self, generation: u64) {
        if generation == self.channels_generation {
            self.channels_loading = false;
        }
    }

    pub fn open_form(&mut self, schedule: Option<&api::ReportSchedule>) {
        let mut form = form_from(schedule);
        form.set_focus(Some(ScheduleFocus::Name));
        self.form = Some(form);
        self.confirm_delete = None;
        self.action_error = None;
        self.notice = None;
    }

    pub fn close_form(&mut self) {
        self.form = None;
    }

    /// Leaving the view drops transient state but keeps the cached list.
    pub fn leave(&mut self) {
        self.close_form();
        self.confirm_delete = None;
        self.action_error = None;
        self.notice = None;
        self.busy_id = None;
        self.download_id = None;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.channels_generation = self.channels_generation.wrapping_add(1);
        self.channels_loading = false;
    }

    pub fn focused_slot(&self) -> Option<usize> {
        let form = self.form.as_ref().filter(|form| !form.saving)?;
        let slot = form.focused_field?;
        match slot {
            NAME_FIELD | TIME_FIELD => Some(slot),
            PRINCIPAL_FIELD if form.kind == "principal" => Some(slot),
            _ => None,
        }
    }

    pub fn set_focused_field(&mut self, slot: Option<usize>) {
        if let Some(form) = self.form.as_mut().filter(|form| !form.saving) {
            form.set_focused_slot(slot);
        }
    }

    pub fn focused_control(&self) -> Option<ScheduleFocus> {
        let form = self.form.as_ref().filter(|form| !form.saving)?;
        form.focus
    }

    pub fn move_focus(&mut self, forward: bool, channel_count: usize) -> bool {
        let Some(form) = self.form.as_mut().filter(|form| !form.saving) else {
            return false;
        };
        form.move_focus(forward, channel_count)
    }

    /// First call asks for confirmation; the next on the same id deletes it.
    pub fn ask_delete(&mut self, id: &str) -> Option<String> {
        if self.confirm_delete.as_deref() == Some(id) {
            self.confirm_delete = None;
            return Some(id.to_string());
        }
        self.confirm_delete = Some(id.to_string());
        None
    }

    pub fn cancel_delete(&mut self) {
        self.confirm_delete = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schedule(id: &str) -> api::ReportSchedule {
        api::ReportSchedule {
            id: id.into(),
            name: "Daily".into(),
            kind: "instance".into(),
            instance_id: "i1".into(),
            range: "24h".into(),
            cadence: "weekly".into(),
            weekday: Some(1),
            time_of_day: "09:00".into(),
            format: "csv".into(),
            channel_ids: vec!["c1".into()],
            enabled: true,
            principal: "".into(),
            preset: "".into(),
            ..api::ReportSchedule::default()
        }
    }

    fn valid_form() -> ScheduleForm {
        let mut form = ScheduleForm::new();
        form.name = "Daily report".into();
        form
    }

    #[test]
    fn form_defaults_and_prefill_follow_web_rules() {
        let blank = ScheduleForm::new();
        assert_eq!(blank.editing_id, None);
        assert_eq!(blank.editing_name, "");
        assert!(!blank.editing());
        assert_eq!(blank.name, "");
        assert_eq!(blank.kind, "instance");
        assert_eq!(blank.instance_id, "");
        assert_eq!(blank.principal, "");
        assert_eq!(blank.preset, "");
        assert_eq!(blank.range, "24h");
        assert_eq!(blank.cadence, "daily");
        assert_eq!(blank.weekday, "");
        assert_eq!(blank.time_of_day, "08:00");
        assert_eq!(blank.format, "csv");
        assert!(blank.channel_ids.is_empty());
        assert!(blank.enabled);
        assert_eq!(blank.focused_field, None);
        assert!(blank.errors.is_empty());
        assert!(!blank.saving);

        let stored = api::ReportSchedule {
            id: "s1".into(),
            name: "Weekly risk".into(),
            kind: "risk".into(),
            instance_id: "i 1".into(),
            principal: "alice*".into(),
            preset: "xp_cmdshell_use".into(),
            range: "30d".into(),
            cadence: "weekly".into(),
            weekday: Some(6),
            time_of_day: "23:15".into(),
            format: "pdf".into(),
            channel_ids: vec!["c1".into(), "c2".into()],
            enabled: false,
            ..api::ReportSchedule::default()
        };
        let form = form_from(Some(&stored));
        assert_eq!(form.editing_id.as_deref(), Some("s1"));
        assert_eq!(form.editing_name, "Weekly risk");
        assert!(form.editing());
        assert_eq!(form.name, "Weekly risk");
        assert_eq!(form.kind, "risk");
        assert_eq!(form.instance_id, "i 1");
        assert_eq!(form.principal, "alice*");
        assert_eq!(form.preset, "xp_cmdshell_use");
        assert_eq!(form.range, "30d");
        assert_eq!(form.cadence, "weekly");
        assert_eq!(form.weekday, "6");
        assert_eq!(form.time_of_day, "23:15");
        assert_eq!(form.format, "pdf");
        assert_eq!(form.channel_ids, vec!["c1".to_string(), "c2".to_string()]);
        assert!(!form.enabled);

        let odd = api::ReportSchedule {
            id: "s2".into(),
            name: "Odd".into(),
            kind: "bogus".into(),
            range: "bogus".into(),
            cadence: "bogus".into(),
            weekday: None,
            time_of_day: "".into(),
            format: "bogus".into(),
            enabled: true,
            ..api::ReportSchedule::default()
        };
        let form = form_from(Some(&odd));
        assert_eq!(form.kind, "instance");
        assert_eq!(form.range, "24h");
        assert_eq!(form.cadence, "daily");
        assert_eq!(form.weekday, "");
        assert_eq!(form.time_of_day, "08:00");
        assert_eq!(form.format, "csv");
        assert_eq!(form_from(None), ScheduleForm::new());
    }

    #[test]
    fn validation_mirrors_web_error_keys() {
        let mut form = valid_form();
        assert!(validate(&form).is_empty());

        form.name = "   ".into();
        assert_eq!(
            validate(&form).name,
            Some("report_schedules.err.nameRequired")
        );
        form.name = "x".repeat(201);
        assert_eq!(
            validate(&form).name,
            Some("report_schedules.err.nameLong")
        );
        form.name = "x".repeat(200);
        assert_eq!(validate(&form).name, None);

        for (field, bad, key) in [
            ("kind", "bogus", "report_schedules.err.kind"),
            ("range", "today", "report_schedules.err.range"),
            ("cadence", "monthly", "report_schedules.err.cadence"),
            ("format", "xlsx", "report_schedules.err.format"),
        ] {
            let mut form = valid_form();
            match field {
                "kind" => form.kind = bad.into(),
                "range" => form.range = bad.into(),
                "cadence" => form.cadence = bad.into(),
                "format" => form.format = bad.into(),
                _ => unreachable!(),
            }
            let errors = validate(&form);
            let actual = match field {
                "kind" => errors.kind,
                "range" => errors.range,
                "cadence" => errors.cadence,
                "format" => errors.format,
                _ => unreachable!(),
            };
            assert_eq!(actual, Some(key), "{field}");
        }

        let mut weekly = valid_form();
        weekly.cadence = "weekly".into();
        for bad in ["", "7", "-1", "abc", "1.5"] {
            weekly.weekday = bad.into();
            assert_eq!(
                validate(&weekly).weekday,
                Some("report_schedules.err.weekdayRequired"),
                "{bad:?}"
            );
        }
        for good in ["0", "6", " 2 "] {
            weekly.weekday = good.into();
            assert_eq!(validate(&weekly).weekday, None, "{good:?}");
        }
        weekly.cadence = "daily".into();
        weekly.weekday = "bogus".into();
        assert_eq!(validate(&weekly).weekday, None);

        let mut timed = valid_form();
        for good in ["00:00", "08:00", "23:59", " 08:00 "] {
            timed.time_of_day = good.into();
            assert_eq!(validate(&timed).time_of_day, None, "{good:?}");
        }
        for bad in ["", "8:00", "24:00", "08:60", "08-00", "08:00:00", "ab:cd"] {
            timed.time_of_day = bad.into();
            assert_eq!(
                validate(&timed).time_of_day,
                Some("report_schedules.err.time"),
                "{bad:?}"
            );
        }

        let mut channels = valid_form();
        channels.channel_ids = (0..50).map(|i| format!("c{i}")).collect();
        assert_eq!(validate(&channels).channel_ids, None);
        channels.channel_ids.push("c50".into());
        assert_eq!(
            validate(&channels).channel_ids,
            Some("report_schedules.err.channelsMax")
        );
        channels.channel_ids = vec!["c1".into(), "  ".into()];
        assert_eq!(
            validate(&channels).channel_ids,
            Some("report_schedules.err.channelsEmpty")
        );
        channels.channel_ids = vec!["c1".into(), "c1".into()];
        assert_eq!(validate(&channels).channel_ids, None);
    }

    #[test]
    fn payload_trims_dedupes_and_sends_conditional_fields() {
        let mut form = valid_form();
        form.name = "  Report  ".into();
        form.kind = "principal".into();
        form.instance_id = " i1 ".into();
        form.principal = " alice_* ".into();
        form.preset = "ignored".into();
        form.range = "7d".into();
        form.cadence = "daily".into();
        form.weekday = "3".into();
        form.time_of_day = " 09:30 ".into();
        form.format = "pdf".into();
        form.channel_ids = vec![" c1 ".into(), "c1".into(), "c2".into()];
        form.enabled = false;
        let payload = schedule_payload(&form);
        assert!(payload.ok, "{:?}", payload.errors);
        assert_eq!(
            payload.body,
            json!({
                "name": "Report",
                "kind": "principal",
                "instance_id": "i1",
                "range": "7d",
                "cadence": "daily",
                "weekday": null,
                "time_of_day": "09:30",
                "format": "pdf",
                "channel_ids": ["c1", "c2"],
                "enabled": false,
                "principal": "alice_*",
            })
        );
        assert!(payload.body.get("preset").is_none());

        let mut weekly = valid_form();
        weekly.kind = "risk".into();
        weekly.principal = " ignored ".into();
        weekly.preset = " xp_cmdshell_use ".into();
        weekly.cadence = "weekly".into();
        weekly.weekday = "1".into();
        let payload = schedule_payload(&weekly);
        assert!(payload.ok);
        assert_eq!(payload.body["weekday"], 1);
        assert_eq!(payload.body["preset"], "xp_cmdshell_use");
        assert!(payload.body.get("principal").is_none());

        let mut instance = valid_form();
        instance.principal = "ignored".into();
        instance.preset = "ignored".into();
        instance.channel_ids = vec![];
        let payload = schedule_payload(&instance);
        assert!(payload.ok);
        assert_eq!(payload.body["channel_ids"], json!([]));
        assert_eq!(payload.body["weekday"], serde_json::Value::Null);
        assert!(payload.body.get("principal").is_none());
        assert!(payload.body.get("preset").is_none());

        let mut invalid = valid_form();
        invalid.name = "".into();
        let payload = schedule_payload(&invalid);
        assert!(!payload.ok);
        assert_eq!(payload.errors.name, Some("report_schedules.err.nameRequired"));
    }

    #[test]
    fn labels_cadence_channels_and_saved_name_mirror_web() {
        assert_eq!(kind_label("principal"), "Usuario");
        assert_eq!(kind_label("instance"), "Instancia");
        assert_eq!(kind_label("risk"), "Riesgo");
        assert_eq!(kind_label("other"), "other");
        assert_eq!(range_label("24h"), "últimas 24 h");
        assert_eq!(range_label("7d"), "últimos 7 días");
        assert_eq!(range_label("30d"), "últimos 30 días");
        assert_eq!(range_label("all"), "todo el tiempo");
        assert_eq!(range_label("other"), "other");
        assert_eq!(weekday_label(0), "domingo");
        assert_eq!(weekday_label(1), "lunes");
        assert_eq!(weekday_label(6), "sábado");
        assert_eq!(weekday_label(9), "9");

        let mut row = schedule("s1");
        assert_eq!(cadence_text(&row), "semanal lunes 09:00");
        row.cadence = "daily".into();
        assert_eq!(cadence_text(&row), "diaria 09:00");
        row.time_of_day = "".into();
        assert_eq!(cadence_text(&row), "diaria");
        row.cadence = "weekly".into();
        row.weekday = None;
        row.time_of_day = "08:00".into();
        assert_eq!(cadence_text(&row), "semanal 08:00");

        let channels = vec![
            api::NotificationChannel {
                id: "c1".into(),
                name: "Ops".into(),
                kind: "slack".into(),
                enabled: Some(true),
            },
            api::NotificationChannel {
                id: "c2".into(),
                name: "".into(),
                kind: "email".into(),
                enabled: Some(true),
            },
        ];
        let mut row = schedule("s1");
        row.channel_ids = vec![];
        assert_eq!(channel_text(&row, &channels), "Sin canales (solo se guarda el archivo)");
        row.channel_ids = vec!["c1".into(), "c2".into(), "gone".into()];
        assert_eq!(channel_text(&row, &channels), "Ops, c2, gone");

        let instances: Vec<api::Instance> = serde_json::from_value(serde_json::json!([
            {"id":"i1","name":"SQL 01","engine":"sqlserver","host":"h","port":1433,"environment":"prod","event_count":0,"last_event_at":null,"agent_last_seen_at":null}
        ]))
        .unwrap();
        assert_eq!(instance_label("", &instances), "Todas las instancias");
        assert_eq!(instance_label("i1", &instances), "SQL 01 (i1)");
        assert_eq!(instance_label("gone", &instances), "gone");
        assert_eq!(
            instance_choices("gone", &instances),
            vec![
                (None, "Todas las instancias".to_string()),
                (Some("i1".to_string()), "SQL 01 (i1)".to_string()),
                (Some("gone".to_string()), "gone".to_string()),
            ]
        );

        assert_eq!(status_label("ok"), "ok");
        assert_eq!(status_label("fail"), "fail");
        assert!(status_ok("ok"));
        assert!(!status_ok("fail"));
        assert_eq!(last_run_text(&schedule_without_run()), None);
        assert_eq!(
            last_run_text(&api::ReportSchedule {
                last_run_at: Some("not-a-time".into()),
                ..api::ReportSchedule::default()
            }),
            Some("not-a-time".to_string())
        );

        let mut form = valid_form();
        form.name = "Edited name".into();
        form.editing_id = Some("s1".into());
        form.editing_name = "Stored".into();
        assert_eq!(saved_name(Some(&schedule("s1")), &form), "Daily");
        let unnamed = api::ReportSchedule::default();
        assert_eq!(saved_name(Some(&unnamed), &form), "Stored");
        form.editing_id = None;
        assert_eq!(saved_name(Some(&unnamed), &form), "");
        assert_eq!(saved_name(None, &form), "");
    }

    fn schedule_without_run() -> api::ReportSchedule {
        api::ReportSchedule::default()
    }

    #[test]
    fn focus_order_follows_kind_cadence_and_controls() {
        use ScheduleFocus::*;
        assert_eq!(
            focus_order("instance", "daily", 0),
            vec![Name, Kind, Instance, Range, Cadence, Time, Format, Enabled]
        );
        assert_eq!(
            focus_order("principal", "weekly", 2),
            vec![
                Name,
                Kind,
                Instance,
                Principal,
                Range,
                Cadence,
                Weekday,
                Time,
                Format,
                Channel(0),
                Channel(1),
                Enabled,
            ]
        );
        assert_eq!(
            focus_order("risk", "daily", 1),
            vec![
                Name,
                Kind,
                Instance,
                Preset,
                Range,
                Cadence,
                Time,
                Format,
                Channel(0),
                Enabled,
            ]
        );
        assert_eq!(
            focus_order("risk", "weekly", 0),
            vec![
                Name,
                Kind,
                Instance,
                Preset,
                Range,
                Cadence,
                Weekday,
                Time,
                Format,
                Enabled,
            ]
        );
    }

    #[test]
    fn focus_cycling_wraps_and_updates_text_slot() {
        use ScheduleFocus::*;
        let mut form = ScheduleForm::new();
        form.kind = "principal".into();
        form.cadence = "weekly".into();
        form.focus = Some(Name);
        form.focused_field = Some(NAME_FIELD);
        assert_eq!(step_focus(&focus_order("principal", "weekly", 0), None, true), Some(Name));
        assert_eq!(step_focus(&focus_order("principal", "weekly", 0), None, false), Some(Enabled));
        assert_eq!(step_focus(&focus_order("principal", "weekly", 0), Some(Enabled), true), Some(Name));
        assert_eq!(step_focus(&focus_order("principal", "weekly", 0), Some(Name), false), Some(Enabled));
        // Conditional skip: a hidden field is never a stop, and an old hidden
        // focus falls back into the current order.
        form.kind = "instance".into();
        let order = form.focus_order(0);
        assert!(!order.contains(&Principal));
        assert_eq!(step_focus(&order, Some(Principal), true), Some(Name));
        form.kind = "principal".into();

        form.move_focus(true, 0);
        assert_eq!(form.focus, Some(Kind));
        assert_eq!(form.focused_field, None);
        form.move_focus(true, 0);
        assert_eq!(form.focus, Some(Instance));
        form.move_focus(true, 0);
        assert_eq!(form.focus, Some(Principal));
        assert_eq!(form.focused_field, Some(PRINCIPAL_FIELD));
        form.move_focus(false, 0);
        assert_eq!(form.focus, Some(Instance));
        assert_eq!(form.focused_field, None);
        form.focus = Some(Enabled);
        form.focused_field = None;
        form.move_focus(true, 0);
        assert_eq!(form.focus, Some(Name));
        assert_eq!(form.focused_field, Some(NAME_FIELD));
        form.move_focus(false, 0);
        assert_eq!(form.focus, Some(Enabled));
        assert_eq!(form.focused_field, None);

        let mut state = ReportSchedulesState::default();
        state.form = Some(form);
        state.move_focus(true, 0);
        assert_eq!(state.focused_control(), Some(Name));
        assert_eq!(state.focused_slot(), Some(NAME_FIELD));
    }

    #[test]
    fn channel_kind_labels_localize_email_and_keep_others() {
        assert_eq!(channel_kind_label("email"), "Correo");
        assert_eq!(channel_kind_label("webhook"), "Webhook");
        assert_eq!(channel_kind_label("slack"), "Slack");
        assert_eq!(channel_kind_label("teams"), "Teams");
        assert_eq!(channel_kind_label("other"), "other");
    }

    #[test]
    fn state_load_form_delete_toggle_and_generation_guard() {
        let mut state = ReportSchedulesState::default();
        assert!(state.schedules.is_none());
        assert!(!state.loading);
        assert!(state.channels.is_empty());
        assert!(state.form.is_none());

        let first = state.start_load();
        assert!(state.loading);
        let second = state.start_load();
        assert_ne!(first, second);
        state.finish_load(first, Ok(vec![schedule("old")]));
        assert!(state.loading, "stale answer ignored");
        assert!(state.schedules.is_none());
        let rows = vec![schedule("s1")];
        state.finish_load(second, Ok(rows.clone()));
        assert!(!state.loading);
        assert_eq!(state.schedules(), rows.as_slice());
        let third = state.start_load();
        state.finish_load(third, Err("boom".into()));
        assert_eq!(state.error.as_deref(), Some("boom"));
        assert_eq!(state.schedules(), rows.as_slice(), "failed reload keeps list");
        let aborted = state.start_load();
        state.abort_load(aborted);
        assert!(!state.loading);

        let first_channels = state.start_channels();
        let second_channels = state.start_channels();
        assert_ne!(first_channels, second_channels);
        let channels = vec![api::NotificationChannel {
            id: "c1".into(),
            name: "Ops".into(),
            ..api::NotificationChannel::default()
        }];
        state.finish_channels(first_channels, Ok(vec![]));
        assert!(state.channels.is_empty());
        state.finish_channels(second_channels, Ok(channels.clone()));
        assert_eq!(state.channels, channels);
        let third_channels = state.start_channels();
        state.finish_channels(third_channels, Err("no channels".into()));
        assert_eq!(state.channels_error.as_deref(), Some("no channels"));
        assert_eq!(state.channels, channels);
        let fourth_channels = state.start_channels();
        state.abort_channels(fourth_channels);
        assert!(!state.channels_loading);

        state.action_error = Some("old".into());
        state.notice = Some("old notice".into());
        state.confirm_delete = Some("s1".into());
        state.open_form(Some(&rows[0]));
        assert_eq!(
            state.form.as_ref().map(|form| form.editing_id.as_deref()),
            Some(Some("s1"))
        );
        assert_eq!(state.focused_slot(), Some(NAME_FIELD));
        assert_eq!(state.action_error, None);
        assert_eq!(state.notice, None);
        assert_eq!(state.confirm_delete, None);

        state.form.as_mut().unwrap().kind = "instance".into();
        state.set_focused_field(Some(PRINCIPAL_FIELD));
        assert_eq!(state.focused_slot(), None);
        state.form.as_mut().unwrap().kind = "principal".into();
        assert_eq!(state.focused_slot(), Some(PRINCIPAL_FIELD));
        state.set_focused_field(Some(TIME_FIELD));
        assert_eq!(state.focused_slot(), Some(TIME_FIELD));
        state.set_focused_field(Some(99));
        assert_eq!(state.focused_slot(), None);

        state.form.as_mut().unwrap().channel_ids = vec!["c1".into(), "c2".into()];
        let form = state.form.as_mut().unwrap();
        toggle_channel(form, "c3");
        assert_eq!(form.channel_ids, vec!["c1", "c2", "c3"]);
        toggle_channel(form, "c1");
        assert_eq!(form.channel_ids, vec!["c2", "c3"]);
        toggle_channel(form, "c3");
        assert_eq!(form.channel_ids, vec!["c2"]);
        toggle_channel(form, "c2");
        assert!(form.channel_ids.is_empty());

        assert_eq!(state.ask_delete("s1"), None);
        assert_eq!(state.confirm_delete.as_deref(), Some("s1"));
        assert_eq!(state.ask_delete("s1"), Some("s1".into()));
        assert_eq!(state.confirm_delete, None);
        state.ask_delete("s1");
        state.ask_delete("s2");
        assert_eq!(state.confirm_delete.as_deref(), Some("s2"));
        state.cancel_delete();
        assert_eq!(state.confirm_delete, None);

        state.open_form(None);
        state.busy_id = Some("s1".into());
        state.download_id = Some("s1".into());
        state.action_error = Some("err".into());
        state.notice = Some("notice".into());
        state.confirm_delete = Some("s2".into());
        let before = state.generation;
        let before_channels = state.channels_generation;
        state.leave();
        assert!(state.form.is_none());
        assert_eq!(state.focused_slot(), None);
        assert_eq!(state.busy_id, None);
        assert_eq!(state.download_id, None);
        assert_eq!(state.action_error, None);
        assert_eq!(state.notice, None);
        assert_eq!(state.confirm_delete, None);
        assert_ne!(state.generation, before);
        assert_ne!(state.channels_generation, before_channels);
        assert_eq!(state.schedules(), rows.as_slice());
    }
}
