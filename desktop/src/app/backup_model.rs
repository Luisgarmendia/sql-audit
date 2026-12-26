//! Scheduled backups and retention for Ajustes: pure form state, validation
//! mirroring the control plane, payloads, labels, list formatting and
//! generation-guarded refresh/save/run transitions. No GPUI types live here.

use serde_json::{json, Value};

use crate::api;
use crate::format;
use crate::i18n;
use crate::text_edit::EditState;

pub const CADENCES: [&str; 2] = ["daily", "weekly"];
pub const WEEKDAYS: [i64; 7] = [0, 1, 2, 3, 4, 5, 6];
pub const DEFAULT_CADENCE: &str = "daily";
pub const DEFAULT_TIME: &str = "02:00";
pub const DEFAULT_RETENTION: i64 = 7;
pub const MIN_RETENTION: i64 = 1;
pub const MAX_RETENTION: i64 = 50;

/// Text field slots of `FieldId::BackupSchedule`.
pub const TIME_FIELD: usize = 0;
pub const DESTINATION_FIELD: usize = 1;
pub const RETENTION_FIELD: usize = 2;
pub const FIELD_COUNT: usize = 3;

/// How a status is coloured by the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Bad,
    Muted,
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

/// Absolute local path, drive path or UNC share (same shape as the server).
pub fn is_absolute_destination(raw: &str) -> bool {
    let path = raw.trim();
    if path.is_empty() {
        return false;
    }
    if path.starts_with('/') || path.starts_with("\\\\") {
        return true;
    }
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

pub fn parse_retention(raw: &str) -> Option<i64> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| (MIN_RETENTION..=MAX_RETENTION).contains(value))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleForm {
    pub enabled: bool,
    pub cadence: String,
    pub weekday: i64,
    pub time_of_day: String,
    pub destination: String,
    pub retention_count: String,
    pub time_edit: EditState,
    pub destination_edit: EditState,
    pub retention_edit: EditState,
}

impl Default for ScheduleForm {
    fn default() -> Self {
        Self::new()
    }
}

impl ScheduleForm {
    pub fn new() -> Self {
        Self {
            enabled: false,
            cadence: DEFAULT_CADENCE.to_string(),
            weekday: 0,
            time_of_day: DEFAULT_TIME.to_string(),
            destination: String::new(),
            retention_count: DEFAULT_RETENTION.to_string(),
            time_edit: EditState::default(),
            destination_edit: EditState::default(),
            retention_edit: EditState::default(),
        }
    }

    /// Editable form from a stored schedule response (or defaults when missing).
    pub fn from_schedule(schedule: &api::BackupSchedule) -> Self {
        let cadence = if CADENCES.contains(&schedule.cadence.as_str()) {
            schedule.cadence.as_str()
        } else {
            DEFAULT_CADENCE
        };
        let weekday = if cadence == "weekly" {
            schedule.weekday.filter(|day| (0..=6).contains(day)).unwrap_or(0)
        } else {
            0
        };
        let time = schedule.time_of_day.trim();
        let retention = if (MIN_RETENTION..=MAX_RETENTION).contains(&schedule.retention_count) {
            schedule.retention_count
        } else {
            DEFAULT_RETENTION
        };
        Self {
            enabled: schedule.enabled,
            cadence: cadence.to_string(),
            weekday,
            time_of_day: if valid_time(time) {
                time.to_string()
            } else {
                DEFAULT_TIME.to_string()
            },
            destination: schedule.destination.trim().to_string(),
            retention_count: retention.to_string(),
            ..Self::new()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleErrors {
    pub cadence: Option<&'static str>,
    pub weekday: Option<&'static str>,
    pub time_of_day: Option<&'static str>,
    pub destination: Option<&'static str>,
    pub retention_count: Option<&'static str>,
}

impl ScheduleErrors {
    pub fn is_empty(&self) -> bool {
        self.cadence.is_none()
            && self.weekday.is_none()
            && self.time_of_day.is_none()
            && self.destination.is_none()
            && self.retention_count.is_none()
    }
}

/// Validation mirroring the control plane's schedule checks.
pub fn validate(form: &ScheduleForm) -> ScheduleErrors {
    let mut errors = ScheduleErrors::default();
    let destination = form.destination.trim();
    if destination.is_empty() {
        errors.destination = Some("backup.err.destinationRequired");
    } else if !is_absolute_destination(destination) {
        errors.destination = Some("backup.err.destinationAbsolute");
    }
    if !CADENCES.contains(&form.cadence.as_str()) {
        errors.cadence = Some("backup.err.cadence");
    }
    if form.cadence == "weekly" && !(0..=6).contains(&form.weekday) {
        errors.weekday = Some("backup.err.weekdayRequired");
    }
    if !valid_time(&form.time_of_day) {
        errors.time_of_day = Some("backup.err.time");
    }
    if parse_retention(&form.retention_count).is_none() {
        errors.retention_count = Some("backup.err.retention");
    }
    errors
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchedulePayload {
    pub ok: bool,
    pub errors: ScheduleErrors,
    pub body: Value,
}

/// Validation result plus the `PUT /api/backup-schedule` body. Weekday is
/// null for daily cadence and the chosen day for weekly cadence.
pub fn schedule_payload(form: &ScheduleForm) -> SchedulePayload {
    let errors = validate(form);
    let weekly = form.cadence == "weekly";
    let weekday = if weekly && (0..=6).contains(&form.weekday) {
        Value::from(form.weekday)
    } else {
        Value::Null
    };
    let retention = form.retention_count.trim().parse::<i64>().unwrap_or(0);
    let body = json!({
        "enabled": form.enabled,
        "cadence": if weekly { "weekly" } else { "daily" },
        "weekday": weekday,
        "time_of_day": form.time_of_day.trim(),
        "destination": form.destination.trim(),
        "retention_count": retention,
    });
    SchedulePayload {
        ok: errors.is_empty(),
        errors,
        body,
    }
}

pub fn cadence_label(cadence: &str) -> String {
    match cadence {
        "daily" => i18n::t("backup.cadence.daily").to_string(),
        "weekly" => i18n::t("backup.cadence.weekly").to_string(),
        other => other.to_string(),
    }
}

pub fn weekday_label(day: i64) -> String {
    match day {
        0 => i18n::t("backup.weekday.0").to_string(),
        1 => i18n::t("backup.weekday.1").to_string(),
        2 => i18n::t("backup.weekday.2").to_string(),
        3 => i18n::t("backup.weekday.3").to_string(),
        4 => i18n::t("backup.weekday.4").to_string(),
        5 => i18n::t("backup.weekday.5").to_string(),
        6 => i18n::t("backup.weekday.6").to_string(),
        other => other.to_string(),
    }
}

pub fn status_text(status: &str) -> String {
    match status {
        "ok" => i18n::t("backup.status.ok").to_string(),
        "error" => i18n::t("backup.status.error").to_string(),
        "" => i18n::t("backup.status.never").to_string(),
        other => other.to_string(),
    }
}

pub fn status_level(status: &str) -> Level {
    match status {
        "ok" => Level::Ok,
        "error" => Level::Bad,
        _ => Level::Muted,
    }
}

pub fn last_run_text(schedule: &api::BackupSchedule) -> Option<String> {
    let value = schedule
        .last_run_at
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    Some(format::format_exact(value))
}

pub fn last_run_value(schedule: &api::BackupSchedule) -> String {
    last_run_text(schedule).unwrap_or_else(|| i18n::t("backup.neverRun").to_string())
}

pub fn last_error_text(schedule: &api::BackupSchedule) -> Option<String> {
    let value = schedule.last_error.trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub fn last_file_text(schedule: &api::BackupSchedule) -> Option<String> {
    let value = schedule.last_file.trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub fn timezone_text(schedule: &api::BackupSchedule) -> String {
    let zone = schedule.timezone.trim();
    if zone.is_empty() {
        format::zone_label()
    } else {
        zone.to_string()
    }
}

pub fn passphrase_line(configured: bool) -> (String, Level) {
    if configured {
        (i18n::t("backup.passphraseOk").to_string(), Level::Ok)
    } else {
        (i18n::t("backup.passphraseMissing").to_string(), Level::Warn)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupRow {
    pub name: String,
    pub size: String,
    pub created: String,
}

pub fn backup_row(entry: &api::BackupEntry) -> BackupRow {
    let created = entry.created_at.trim();
    BackupRow {
        name: entry.name.clone(),
        size: format::format_size(entry.size_bytes),
        created: if created.is_empty() {
            "—".to_string()
        } else {
            format::format_exact(created)
        },
    }
}

pub fn saved_message() -> String {
    i18n::t("backup.saved").to_string()
}

pub fn save_failed_message(error: &str) -> String {
    format!("{}: {error}", i18n::t("backup.saveFailed"))
}

pub fn run_success_message(entry: &api::BackupEntry) -> String {
    i18n::t_fmt("backup.runDone", &[("name", &entry.name)])
}

pub fn run_failed_message(error: &str) -> String {
    format!("{}: {error}", i18n::t("backup.runFailed"))
}

/// Maps a running conflict (HTTP 409) to its localized text; other errors keep
/// the server detail.
pub fn run_error_message(error: &str) -> String {
    if error.contains("HTTP 409") {
        i18n::t("backup.runConflict").to_string()
    } else {
        run_failed_message(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupMessage {
    pub ok: bool,
    pub text: String,
}

/// State of the scheduled backup section in Ajustes.
pub struct BackupState {
    pub schedule: Option<api::BackupSchedule>,
    pub load_error: Option<String>,
    pub loading: bool,
    schedule_generation: u64,
    pub form: ScheduleForm,
    pub form_dirty: bool,
    pub focused_field: Option<usize>,
    pub saving: bool,
    save_generation: u64,
    pub save_errors: ScheduleErrors,
    pub save_message: Option<BackupMessage>,
    pub backups: Option<api::BackupList>,
    pub backups_error: Option<String>,
    pub backups_loading: bool,
    backups_generation: u64,
    pub running: bool,
    run_generation: u64,
    pub run_message: Option<BackupMessage>,
}

impl Default for BackupState {
    fn default() -> Self {
        Self::new()
    }
}

impl BackupState {
    pub fn new() -> Self {
        Self {
            schedule: None,
            load_error: None,
            loading: false,
            schedule_generation: 0,
            form: ScheduleForm::new(),
            form_dirty: false,
            focused_field: None,
            saving: false,
            save_generation: 0,
            save_errors: ScheduleErrors::default(),
            save_message: None,
            backups: None,
            backups_error: None,
            backups_loading: false,
            backups_generation: 0,
            running: false,
            run_generation: 0,
            run_message: None,
        }
    }

    pub fn start_schedule_load(&mut self) -> u64 {
        self.schedule_generation = self.schedule_generation.wrapping_add(1);
        self.loading = true;
        self.load_error = None;
        self.schedule_generation
    }

    pub fn is_schedule_current(&self, generation: u64) -> bool {
        generation == self.schedule_generation
    }

    pub fn finish_schedule_load(
        &mut self,
        generation: u64,
        result: Result<api::BackupSchedule, String>,
    ) {
        if generation != self.schedule_generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(schedule) => {
                self.load_error = None;
                if !self.form_dirty && !self.saving {
                    self.form = ScheduleForm::from_schedule(&schedule);
                    self.save_errors = ScheduleErrors::default();
                }
                self.schedule = Some(schedule);
            }
            Err(error) => self.load_error = Some(error),
        }
    }

    pub fn abort_schedule_load(&mut self, generation: u64) {
        if generation == self.schedule_generation {
            self.loading = false;
        }
    }

    /// A save invalidates earlier schedule reads; the returned generation
    /// guards its own answer.
    pub fn start_save(&mut self) -> u64 {
        self.schedule_generation = self.schedule_generation.wrapping_add(1);
        self.loading = false;
        self.save_generation = self.save_generation.wrapping_add(1);
        self.saving = true;
        self.save_message = None;
        self.save_generation
    }

    pub fn is_save_current(&self, generation: u64) -> bool {
        generation == self.save_generation
    }

    pub fn finish_save(
        &mut self,
        generation: u64,
        result: Result<api::BackupSchedule, String>,
    ) {
        if generation != self.save_generation {
            return;
        }
        self.saving = false;
        match result {
            Ok(schedule) => {
                self.form = ScheduleForm::from_schedule(&schedule);
                self.form_dirty = false;
                self.save_errors = ScheduleErrors::default();
                self.load_error = None;
                self.schedule = Some(schedule);
                self.save_message = Some(BackupMessage {
                    ok: true,
                    text: saved_message(),
                });
            }
            Err(error) => {
                self.save_message = Some(BackupMessage {
                    ok: false,
                    text: save_failed_message(&error),
                });
            }
        }
    }

    pub fn start_backups_load(&mut self) -> u64 {
        self.backups_generation = self.backups_generation.wrapping_add(1);
        self.backups_loading = true;
        self.backups_error = None;
        self.backups_generation
    }

    pub fn is_backups_current(&self, generation: u64) -> bool {
        generation == self.backups_generation
    }

    pub fn finish_backups_load(
        &mut self,
        generation: u64,
        result: Result<api::BackupList, String>,
    ) {
        if generation != self.backups_generation {
            return;
        }
        self.backups_loading = false;
        match result {
            Ok(list) => {
                self.backups = Some(list);
                self.backups_error = None;
            }
            Err(error) => self.backups_error = Some(error),
        }
    }

    pub fn abort_backups_load(&mut self, generation: u64) {
        if generation == self.backups_generation {
            self.backups_loading = false;
        }
    }

    pub fn start_run(&mut self) -> Option<u64> {
        if self.running {
            return None;
        }
        self.running = true;
        self.run_message = None;
        self.run_generation = self.run_generation.wrapping_add(1);
        Some(self.run_generation)
    }

    pub fn is_run_current(&self, generation: u64) -> bool {
        generation == self.run_generation
    }

    pub fn finish_run(
        &mut self,
        generation: u64,
        result: Result<api::BackupEntry, String>,
    ) -> bool {
        if generation != self.run_generation {
            return false;
        }
        self.running = false;
        self.run_message = Some(match result {
            Ok(entry) => BackupMessage {
                ok: true,
                text: run_success_message(&entry),
            },
            Err(error) => BackupMessage {
                ok: false,
                text: run_error_message(&error),
            },
        });
        true
    }

    pub fn edited(&mut self, slot: usize) {
        self.form_dirty = true;
        self.save_message = None;
        match slot {
            TIME_FIELD => self.save_errors.time_of_day = None,
            DESTINATION_FIELD => self.save_errors.destination = None,
            RETENTION_FIELD => self.save_errors.retention_count = None,
            _ => {}
        }
    }

    pub fn toggle_enabled(&mut self) {
        self.form.enabled = !self.form.enabled;
        self.form_dirty = true;
        self.save_message = None;
    }

    pub fn set_cadence(&mut self, cadence: &str) {
        if !CADENCES.contains(&cadence) {
            return;
        }
        self.form.cadence = cadence.to_string();
        self.form_dirty = true;
        self.save_message = None;
        self.save_errors.cadence = None;
        self.save_errors.weekday = None;
    }

    pub fn set_weekday(&mut self, weekday: i64) {
        if !(0..=6).contains(&weekday) {
            return;
        }
        self.form.weekday = weekday;
        self.form_dirty = true;
        self.save_message = None;
        self.save_errors.weekday = None;
    }

    pub fn apply_errors(&mut self, errors: ScheduleErrors) {
        self.save_errors = errors;
        self.save_message = None;
    }

    pub fn focus_field(&mut self, slot: Option<usize>) {
        self.focused_field = slot.filter(|slot| *slot < FIELD_COUNT);
    }

    pub fn blur(&mut self) {
        self.focused_field = None;
    }

    /// Leaving Ajustes drops transient focus/notices but keeps the cached
    /// schedule/list and an in-flight save.
    pub fn leave(&mut self) {
        self.blur();
        self.save_message = None;
        self.run_message = None;
        self.loading = false;
        self.backups_loading = false;
        self.running = false;
        self.schedule_generation = self.schedule_generation.wrapping_add(1);
        self.backups_generation = self.backups_generation.wrapping_add(1);
        self.run_generation = self.run_generation.wrapping_add(1);
    }

    /// Logout or session loss: drop everything, including edits.
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{BackupEntry, BackupList, BackupSchedule};
    use crate::format;
    use serde_json::json;

    fn schedule() -> BackupSchedule {
        BackupSchedule {
            enabled: true,
            cadence: "weekly".into(),
            weekday: Some(3),
            time_of_day: "22:15".into(),
            destination: "C:\\Copias".into(),
            retention_count: 14,
            passphrase_configured: true,
            timezone: "America/Tegucigalpa".into(),
            last_run_at: Some("2026-05-01T08:00:00Z".into()),
            last_status: "ok".into(),
            last_error: String::new(),
            last_file: "sqlaudit-backup-20260501.sqlbackup".into(),
        }
    }

    fn valid_form() -> ScheduleForm {
        let mut form = ScheduleForm::new();
        form.enabled = true;
        form.cadence = "weekly".into();
        form.weekday = 2;
        form.time_of_day = "09:30".into();
        form.destination = "C:\\Copias".into();
        form.retention_count = "10".into();
        form
    }

    fn entry(name: &str, size_bytes: i64, created_at: &str) -> BackupEntry {
        BackupEntry {
            name: name.into(),
            size_bytes,
            created_at: created_at.into(),
        }
    }

    #[test]
    fn form_defaults_and_server_prefill_cover_valid_and_odd_values() {
        let blank = ScheduleForm::new();
        assert!(!blank.enabled);
        assert_eq!(blank.cadence, "daily");
        assert_eq!(blank.weekday, 0);
        assert_eq!(blank.time_of_day, "02:00");
        assert_eq!(blank.destination, "");
        assert_eq!(blank.retention_count, "7");
        assert_eq!(blank, ScheduleForm::default());

        let stored = schedule();
        let form = ScheduleForm::from_schedule(&stored);
        assert!(form.enabled);
        assert_eq!(form.cadence, "weekly");
        assert_eq!(form.weekday, 3);
        assert_eq!(form.time_of_day, "22:15");
        assert_eq!(form.destination, "C:\\Copias");
        assert_eq!(form.retention_count, "14");

        let odd = BackupSchedule {
            enabled: false,
            cadence: "monthly".into(),
            weekday: Some(9),
            time_of_day: "".into(),
            destination: " /var/backups ".into(),
            retention_count: 0,
            ..BackupSchedule::default()
        };
        let form = ScheduleForm::from_schedule(&odd);
        assert_eq!(form.cadence, "daily");
        assert_eq!(form.weekday, 0);
        assert_eq!(form.time_of_day, "02:00");
        assert_eq!(form.destination, "/var/backups");
        assert_eq!(form.retention_count, "7");
    }

    #[test]
    fn validation_mirrors_server_rules() {
        let form = valid_form();
        assert!(validate(&form).is_empty());

        let mut cadence = valid_form();
        cadence.cadence = "monthly".into();
        assert_eq!(validate(&cadence).cadence, Some("backup.err.cadence"));

        let mut weekly = valid_form();
        for bad in [-1, 7, 99] {
            weekly.weekday = bad;
            assert_eq!(validate(&weekly).weekday, Some("backup.err.weekdayRequired"));
        }
        for good in 0..=6 {
            weekly.weekday = good;
            assert_eq!(validate(&weekly).weekday, None);
        }
        weekly.cadence = "daily".into();
        weekly.weekday = 99;
        assert_eq!(validate(&weekly).weekday, None);

        let mut timed = valid_form();
        for good in ["00:00", "08:00", "23:59", " 09:30 "] {
            timed.time_of_day = good.into();
            assert_eq!(validate(&timed).time_of_day, None, "{good:?}");
        }
        for bad in ["", "8:00", "24:00", "09:60", "09-30", "09:30:00", "ab:cd"] {
            timed.time_of_day = bad.into();
            assert_eq!(
                validate(&timed).time_of_day,
                Some("backup.err.time"),
                "{bad:?}"
            );
        }

        let mut destination = valid_form();
        for good in [
            "C:\\Backups",
            "C:/Backups",
            "/var/backups",
            "\\\\server\\share\\backups",
            "  D:\\Copias  ",
        ] {
            destination.destination = good.into();
            assert_eq!(validate(&destination).destination, None, "{good:?}");
        }
        for bad in ["", "   "] {
            destination.destination = bad.into();
            assert_eq!(
                validate(&destination).destination,
                Some("backup.err.destinationRequired"),
                "{bad:?}"
            );
        }
        for bad in ["backups", "C:relative", "relative/path", "~/backup"] {
            destination.destination = bad.into();
            assert_eq!(
                validate(&destination).destination,
                Some("backup.err.destinationAbsolute"),
                "{bad:?}"
            );
        }

        let mut retention = valid_form();
        for good in ["1", "7", "50", " 25 "] {
            retention.retention_count = good.into();
            assert_eq!(validate(&retention).retention_count, None, "{good:?}");
        }
        for bad in ["", "0", "51", "-1", "abc", "1.5"] {
            retention.retention_count = bad.into();
            assert_eq!(
                validate(&retention).retention_count,
                Some("backup.err.retention"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn payload_trims_fields_and_sends_weekday_only_when_weekly() {
        let mut form = valid_form();
        form.time_of_day = " 09:30 ".into();
        form.destination = "  C:\\Copias  ".into();
        form.retention_count = " 10 ".into();
        form.weekday = 2;
        let payload = schedule_payload(&form);
        assert!(payload.ok, "{:?}", payload.errors);
        assert_eq!(
            payload.body,
            json!({
                "enabled": true,
                "cadence": "weekly",
                "weekday": 2,
                "time_of_day": "09:30",
                "destination": "C:\\Copias",
                "retention_count": 10,
            })
        );

        form.cadence = "daily".into();
        form.enabled = false;
        form.weekday = 6;
        let payload = schedule_payload(&form);
        assert!(payload.ok);
        assert_eq!(payload.body["cadence"], "daily");
        assert_eq!(payload.body["weekday"], serde_json::Value::Null);
        assert_eq!(payload.body["enabled"], false);

        let mut invalid = valid_form();
        invalid.destination = "relative".into();
        invalid.retention_count = "0".into();
        let payload = schedule_payload(&invalid);
        assert!(!payload.ok);
        assert_eq!(payload.errors.destination, Some("backup.err.destinationAbsolute"));
        assert_eq!(payload.errors.retention_count, Some("backup.err.retention"));
    }

    #[test]
    fn labels_status_and_rows_localize_in_spanish() {
        assert_eq!(cadence_label("daily"), "diaria");
        assert_eq!(cadence_label("weekly"), "semanal");
        assert_eq!(cadence_label("other"), "other");
        assert_eq!(weekday_label(0), "domingo");
        assert_eq!(weekday_label(1), "lunes");
        assert_eq!(weekday_label(6), "sábado");
        assert_eq!(weekday_label(9), "9");

        assert_eq!(status_text("ok"), "correcta");
        assert_eq!(status_text("error"), "error");
        assert_eq!(status_text(""), "sin ejecutar");
        assert_eq!(status_text("other"), "other");
        assert_eq!(status_level("ok"), Level::Ok);
        assert_eq!(status_level("error"), Level::Bad);
        assert_eq!(status_level(""), Level::Muted);
        assert_eq!(status_level("other"), Level::Muted);

        let mut stored = schedule();
        assert_eq!(last_run_text(&stored), Some(format::format_exact("2026-05-01T08:00:00Z")));
        assert!(last_run_text(&stored).unwrap().contains("2026-05-01"));
        stored.last_run_at = Some("  ".into());
        assert_eq!(last_run_text(&stored), None);
        assert_eq!(last_run_value(&stored), "sin ejecutar");
        stored.last_run_at = None;
        assert_eq!(last_run_value(&stored), "sin ejecutar");
        stored.last_run_at = Some("2026-05-01T08:00:00Z".into());
        assert_eq!(last_run_value(&stored), format::format_exact("2026-05-01T08:00:00Z"));

        stored.last_error = " disco lleno ".into();
        assert_eq!(last_error_text(&stored).as_deref(), Some("disco lleno"));
        stored.last_error = " ".into();
        assert_eq!(last_error_text(&stored), None);
        stored.last_file = " a.sqlbackup ".into();
        assert_eq!(last_file_text(&stored).as_deref(), Some("a.sqlbackup"));
        stored.last_file = String::new();
        assert_eq!(last_file_text(&stored), None);

        assert_eq!(timezone_text(&stored), "America/Tegucigalpa");
        stored.timezone = " ".into();
        assert_eq!(timezone_text(&stored), format::zone_label());

        let (configured, level) = passphrase_line(true);
        assert_eq!(
            configured,
            "Frase de contraseña configurada en el servidor; las copias se cifran."
        );
        assert_eq!(level, Level::Ok);
        let (missing, level) = passphrase_line(false);
        assert_eq!(
            missing,
            "Frase de contraseña no configurada: define la variable de entorno CONTROLD_BACKUP_PASSPHRASE en el servidor y reinicia controld. Hasta entonces no se pueden crear copias."
        );
        assert_eq!(level, Level::Warn);

        let row = backup_row(&entry(
            "sqlaudit-backup.sqlbackup",
            2 * 1024 * 1024,
            "2026-05-01T08:00:00Z",
        ));
        assert_eq!(row.name, "sqlaudit-backup.sqlbackup");
        assert_eq!(row.size, "2.0 MB");
        assert_eq!(row.created, format::format_exact("2026-05-01T08:00:00Z"));
        let sparse = backup_row(&entry("", 0, ""));
        assert_eq!(sparse.size, "0 MB");
        assert_eq!(sparse.created, "—");

        assert_eq!(
            run_success_message(&entry("a.sqlbackup", 1024 * 1024, "")),
            "Copia creada: a.sqlbackup"
        );
        assert_eq!(saved_message(), "Configuración de copias guardada.");
        assert_eq!(
            save_failed_message("boom"),
            "No se pudo guardar la configuración de copias: boom"
        );
        assert_eq!(
            run_failed_message("boom"),
            "No se pudo crear la copia: boom"
        );
        assert_eq!(
            run_error_message("El plano de control devolvió HTTP 409 para /api/backups/run: running"),
            "Ya hay una copia en curso"
        );
    }

    #[test]
    fn state_load_save_run_and_generation_guards() {
        let mut state = BackupState::new();
        assert!(state.form_dirty == false);
        assert!(state.schedule.is_none());
        assert!(state.backups.is_none());
        assert!(!state.loading);
        assert!(!state.saving);
        assert!(!state.running);

        let first = state.start_schedule_load();
        assert!(state.loading);
        let second = state.start_schedule_load();
        assert_ne!(first, second);
        state.finish_schedule_load(first, Ok(schedule()));
        assert!(state.loading, "stale load ignored");
        assert!(state.schedule.is_none());
        let stored = schedule();
        state.finish_schedule_load(second, Ok(stored.clone()));
        assert!(!state.loading);
        assert_eq!(state.schedule.as_ref(), Some(&stored));
        assert_eq!(state.form.cadence, "weekly");
        assert_eq!(state.form.destination, "C:\\Copias");
        assert_eq!(state.load_error, None);

        // A dirty form survives a reload of the saved schedule.
        state.edited(TIME_FIELD);
        state.form.time_of_day = "23:45".into();
        assert!(state.form_dirty);
        let reload = state.start_schedule_load();
        let mut changed = stored.clone();
        changed.retention_count = 20;
        state.finish_schedule_load(reload, Ok(changed.clone()));
        assert_eq!(state.form.time_of_day, "23:45");
        assert_eq!(state.schedule.as_ref(), Some(&changed));
        let failed = state.start_schedule_load();
        state.finish_schedule_load(failed, Err("boom".into()));
        assert_eq!(state.load_error.as_deref(), Some("boom"));
        assert_eq!(state.schedule.as_ref(), Some(&changed), "failed reload keeps schedule");
        let aborted = state.start_schedule_load();
        state.abort_schedule_load(aborted);
        assert!(!state.loading);

        // Saving ignores an earlier load and a stale save result.
        let mut errors = ScheduleErrors::default();
        errors.destination = Some("backup.err.destinationAbsolute");
        state.apply_errors(errors.clone());
        assert_eq!(state.save_errors, errors);
        let save = state.start_save();
        assert!(state.saving);
        assert!(!state.loading);
        let stale_load = second;
        state.finish_schedule_load(stale_load, Ok(schedule()));
        let stale_save = state.start_save();
        assert_ne!(stale_save, save);
        state.finish_save(save, Ok(schedule()));
        assert!(state.saving, "stale save ignored");
        let mut saved = schedule();
        saved.retention_count = 30;
        state.finish_save(stale_save, Ok(saved.clone()));
        assert!(!state.saving);
        assert_eq!(state.schedule.as_ref(), Some(&saved));
        assert_eq!(state.form.retention_count, "30");
        assert!(!state.form_dirty);
        assert!(state.save_errors.is_empty());
        assert_eq!(
            state.save_message,
            Some(BackupMessage {
                ok: true,
                text: "Configuración de copias guardada.".into()
            })
        );
        let failed_save = state.start_save();
        state.finish_save(failed_save, Err("denied".into()));
        assert!(!state.saving);
        assert!(state.form_dirty == false);
        assert_eq!(
            state.save_message,
            Some(BackupMessage {
                ok: false,
                text: "No se pudo guardar la configuración de copias: denied".into()
            })
        );

        // Form helpers mark dirty and clear their field error.
        let mut errors = ScheduleErrors::default();
        errors.time_of_day = Some("backup.err.time");
        errors.weekday = Some("backup.err.weekdayRequired");
        state.apply_errors(errors);
        state.set_cadence("weekly");
        assert!(state.save_errors.weekday.is_none());
        state.set_weekday(5);
        assert!(state.save_errors.weekday.is_none());
        assert_eq!(state.form.weekday, 5);
        state.set_weekday(99);
        assert_eq!(state.form.weekday, 5);
        state.set_cadence("bogus");
        assert_eq!(state.form.cadence, "weekly");
        state.toggle_enabled();
        assert!(!state.form.enabled);
        state.edited(TIME_FIELD);
        assert!(state.save_errors.time_of_day.is_none());
        assert_eq!(state.save_message, None);

        // Backups list load/refresh guards.
        let first_list = state.start_backups_load();
        let second_list = state.start_backups_load();
        assert_ne!(first_list, second_list);
        let list = BackupList {
            directory: "C:\\Copias".into(),
            backups: vec![entry("a.sqlbackup", 1024 * 1024, "2026-05-01T08:00:00Z")],
        };
        state.finish_backups_load(first_list, Ok(list.clone()));
        assert!(state.backups_loading);
        assert!(state.backups.is_none());
        state.finish_backups_load(second_list, Ok(list.clone()));
        assert!(!state.backups_loading);
        assert_eq!(state.backups.as_ref(), Some(&list));
        let third_list = state.start_backups_load();
        state.finish_backups_load(third_list, Err("list failed".into()));
        assert_eq!(state.backups_error.as_deref(), Some("list failed"));
        assert_eq!(state.backups.as_ref(), Some(&list), "failed reload keeps list");
        let aborted_list = state.start_backups_load();
        state.abort_backups_load(aborted_list);
        assert!(!state.backups_loading);

        // Manual run guard and result messages.
        let run = state.start_run().expect("first run starts");
        assert!(state.running);
        assert_eq!(state.start_run(), None);
        let created = entry("new.sqlbackup", 1024 * 1024, "2026-05-01T09:00:00Z");
        assert!(!state.finish_run(run + 1, Ok(created.clone())));
        assert!(state.running, "stale run ignored");
        assert!(state.finish_run(run, Ok(created)));
        assert!(!state.running);
        assert_eq!(
            state.run_message,
            Some(BackupMessage {
                ok: true,
                text: "Copia creada: new.sqlbackup".into()
            })
        );
        let run = state.start_run().unwrap();
        assert!(state.finish_run(run, Err("already running".into())));
        assert_eq!(
            state.run_message,
            Some(BackupMessage {
                ok: false,
                text: "No se pudo crear la copia: already running".into()
            })
        );

        // Focus, leave and reset.
        state.focus_field(Some(DESTINATION_FIELD));
        assert_eq!(state.focused_field, Some(DESTINATION_FIELD));
        state.focus_field(Some(99));
        assert_eq!(state.focused_field, None);
        state.focus_field(Some(RETENTION_FIELD));
        state.leave();
        assert_eq!(state.focused_field, None);
        assert_eq!(state.save_message, None);
        assert_eq!(state.run_message, None);
        assert!(!state.running);
        assert_eq!(state.schedule.as_ref(), Some(&saved));
        assert_eq!(state.backups.as_ref(), Some(&list));
        state.reset();
        assert!(state.schedule.is_none());
        assert!(state.backups.is_none());
        assert_eq!(state.form, ScheduleForm::new());
        assert!(!state.form_dirty);
    }
}
