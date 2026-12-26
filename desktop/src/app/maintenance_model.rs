//! Maintenance windows administration: pure state, validation and payload
//! building for the Alarms view. No GPUI types live here.

use serde_json::Value;

use crate::api::{self, Instance, MaintenanceWindow};
use crate::format;
use crate::i18n;
use crate::text_edit::EditState;

pub const MAINTENANCE_NOTE_MAX: usize = api::MAINTENANCE_NOTE_MAX;

/// Text field slots of `FieldId::Maintenance`.
pub const STARTS_FIELD: usize = 0;
pub const ENDS_FIELD: usize = 1;
pub const NOTE_FIELD: usize = 2;

/// Half-open `[starts_at, ends_at)` state of one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    Active,
    Upcoming,
    Past,
}

impl WindowState {
    pub fn key(self) -> &'static str {
        match self {
            WindowState::Active => "maintenance.state.active",
            WindowState::Upcoming => "maintenance.state.upcoming",
            WindowState::Past => "maintenance.state.past",
        }
    }
}

/// Active, upcoming or past over `[starts_at, ends_at)`. An unreadable bound
/// falls back to the server-computed `active` flag (active, else past).
pub fn window_state(window: &MaintenanceWindow, now: chrono::DateTime<chrono::Utc>) -> WindowState {
    let (Some(start), Some(end)) = (
        format::parse_time(&window.starts_at),
        format::parse_time(&window.ends_at),
    ) else {
        return if window.active {
            WindowState::Active
        } else {
            WindowState::Past
        };
    };
    if now < start {
        WindowState::Upcoming
    } else if now < end {
        WindowState::Active
    } else {
        WindowState::Past
    }
}

fn instance_display(id: &str, name: &str) -> String {
    if name.trim().is_empty() || name == id {
        id.to_string()
    } else {
        format!("{name} ({id})")
    }
}

/// Label of a window's instance: all instances when missing/empty, the known
/// name and id, or the raw id when the instance list does not have it.
pub fn instance_label(id: Option<&str>, instances: &[Instance]) -> String {
    let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else {
        return i18n::t("maintenance.allInstances").to_string();
    };
    instances
        .iter()
        .find(|instance| instance.id == id)
        .map(|instance| instance_display(&instance.id, &instance.name))
        .unwrap_or_else(|| id.to_string())
}

/// Selector options: all instances first, then the known instances in order,
/// then the current id when it is unknown (so editing never loses it).
pub fn instance_choices(current: Option<&str>, instances: &[Instance]) -> Vec<(Option<String>, String)> {
    let mut choices = vec![(
        None,
        i18n::t("maintenance.allInstances").to_string(),
    )];
    for instance in instances {
        choices.push((
            Some(instance.id.clone()),
            instance_display(&instance.id, &instance.name),
        ));
    }
    let current = current.map(str::trim).filter(|id| !id.is_empty());
    if let Some(current) = current {
        if !choices
            .iter()
            .any(|(id, _)| id.as_deref() == Some(current))
        {
            choices.push((Some(current.to_string()), current.to_string()));
        }
    }
    choices
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormField {
    Instance,
    Starts,
    Ends,
    Note,
}

impl FormField {
    pub fn next(self) -> Self {
        match self {
            FormField::Instance => FormField::Starts,
            FormField::Starts => FormField::Ends,
            FormField::Ends => FormField::Note,
            FormField::Note => FormField::Instance,
        }
    }

    pub fn previous(self) -> Self {
        match self {
            FormField::Instance => FormField::Note,
            FormField::Starts => FormField::Instance,
            FormField::Ends => FormField::Starts,
            FormField::Note => FormField::Ends,
        }
    }

    pub fn text_index(self) -> Option<usize> {
        match self {
            FormField::Instance => None,
            FormField::Starts => Some(STARTS_FIELD),
            FormField::Ends => Some(ENDS_FIELD),
            FormField::Note => Some(NOTE_FIELD),
        }
    }

    pub fn from_text_index(index: usize) -> Option<Self> {
        match index {
            STARTS_FIELD => Some(FormField::Starts),
            ENDS_FIELD => Some(FormField::Ends),
            NOTE_FIELD => Some(FormField::Note),
            _ => None,
        }
    }
}

/// i18n keys of the field validations; empty when valid.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceErrors {
    pub starts_local: Option<&'static str>,
    pub ends_local: Option<&'static str>,
    pub note: Option<&'static str>,
}

impl MaintenanceErrors {
    pub fn is_empty(&self) -> bool {
        self.starts_local.is_none() && self.ends_local.is_none() && self.note.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaintenanceForm {
    /// Stored window being edited; `None` when creating.
    pub editing_id: Option<String>,
    /// `None` means all instances.
    pub instance_id: Option<String>,
    pub starts_local: String,
    pub ends_local: String,
    pub note: String,
    pub starts_edit: EditState,
    pub ends_edit: EditState,
    pub note_edit: EditState,
    pub active: FormField,
    pub errors: MaintenanceErrors,
    pub save_error: Option<String>,
    pub saving: bool,
}

impl Default for MaintenanceForm {
    fn default() -> Self {
        Self::new()
    }
}

impl MaintenanceForm {
    pub fn new() -> Self {
        Self {
            editing_id: None,
            instance_id: None,
            starts_local: String::new(),
            ends_local: String::new(),
            note: String::new(),
            starts_edit: EditState::default(),
            ends_edit: EditState::default(),
            note_edit: EditState::default(),
            active: FormField::Starts,
            errors: MaintenanceErrors::default(),
            save_error: None,
            saving: false,
        }
    }

    pub fn editing(&self) -> bool {
        self.editing_id.is_some()
    }

    pub fn move_active(&mut self, forward: bool) {
        self.active = if forward {
            self.active.next()
        } else {
            self.active.previous()
        };
    }

    pub fn clear_field_error(&mut self, index: usize) {
        match index {
            STARTS_FIELD => self.errors.starts_local = None,
            ENDS_FIELD => self.errors.ends_local = None,
            NOTE_FIELD => self.errors.note = None,
            _ => {}
        }
        self.save_error = None;
    }

    pub fn edited(&mut self) {
        self.save_error = None;
    }
}

fn form_from_window_with(
    window: &MaintenanceWindow,
    to_input: impl Fn(&str) -> String,
) -> MaintenanceForm {
    MaintenanceForm {
        editing_id: (!window.id.trim().is_empty()).then(|| window.id.clone()),
        instance_id: window
            .instance_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        starts_local: to_input(&window.starts_at),
        ends_local: to_input(&window.ends_at),
        note: window.note.clone(),
        active: FormField::Starts,
        ..MaintenanceForm::new()
    }
}

/// Editable form of a stored window in `zone`, or an empty new form.
#[cfg(test)]
pub fn window_form_from(
    window: Option<&MaintenanceWindow>,
    zone: &format::Zone,
) -> MaintenanceForm {
    window
        .map(|window| {
            form_from_window_with(window, |value| {
                format::zone_rfc3339_to_input(value, zone).unwrap_or_default()
            })
        })
        .unwrap_or_default()
}

/// Editable form of a stored window in the platform zone.
pub fn form_from(window: Option<&MaintenanceWindow>) -> MaintenanceForm {
    window
        .map(|window| {
            form_from_window_with(window, |value| {
                format::rfc3339_to_local_input(value).unwrap_or_default()
            })
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct MaintenancePayload {
    pub ok: bool,
    pub errors: MaintenanceErrors,
    pub body: Value,
}

fn payload_with(
    form: &MaintenanceForm,
    convert: impl Fn(&str) -> Option<String>,
) -> MaintenancePayload {
    let starts_raw = form.starts_local.trim();
    let ends_raw = form.ends_local.trim();
    let starts = (!starts_raw.is_empty())
        .then(|| convert(starts_raw))
        .flatten();
    let ends = (!ends_raw.is_empty())
        .then(|| convert(ends_raw))
        .flatten();

    let mut errors = MaintenanceErrors::default();
    if starts_raw.is_empty() {
        errors.starts_local = Some("maintenance.err.startRequired");
    } else if starts.is_none() {
        errors.starts_local = Some("maintenance.err.startInvalid");
    }
    if ends_raw.is_empty() {
        errors.ends_local = Some("maintenance.err.endRequired");
    } else if ends.is_none() {
        errors.ends_local = Some("maintenance.err.endInvalid");
    }
    if errors.starts_local.is_none() && errors.ends_local.is_none() {
        let start = starts.as_deref().and_then(format::parse_time);
        let end = ends.as_deref().and_then(format::parse_time);
        match (start, end) {
            (Some(start), Some(end)) if end <= start => {
                errors.ends_local = Some("maintenance.err.order");
            }
            (Some(_), Some(_)) => {}
            _ => errors.ends_local = Some("maintenance.err.endInvalid"),
        }
    }

    let note = form.note.trim();
    if note.chars().count() > MAINTENANCE_NOTE_MAX {
        errors.note = Some("maintenance.err.noteLong");
    }
    finish_payload(form, starts, ends, errors)
}

fn finish_payload(
    form: &MaintenanceForm,
    starts: Option<String>,
    ends: Option<String>,
    errors: MaintenanceErrors,
) -> MaintenancePayload {
    let instance = form
        .instance_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    let body = api::maintenance_window_body_value(
        instance,
        starts.as_deref().unwrap_or(""),
        ends.as_deref().unwrap_or(""),
        form.note.trim(),
    );
    MaintenancePayload {
        ok: errors.is_empty(),
        errors,
        body,
    }
}

/// Validates the form and builds the POST/PUT body using `zone`.
#[cfg(test)]
pub fn maintenance_window_payload_with_zone(
    form: &MaintenanceForm,
    zone: &format::Zone,
) -> MaintenancePayload {
    payload_with(form, |value| format::zone_input_to_rfc3339(value, zone))
}

/// Validates the form and builds the POST/PUT body in the platform zone.
pub fn maintenance_window_payload(form: &MaintenanceForm) -> MaintenancePayload {
    payload_with(form, format::local_input_to_rfc3339)
}

/// State of the maintenance windows section of the Alarms view.
pub struct MaintenanceState {
    pub windows: Option<Vec<MaintenanceWindow>>,
    pub loading: bool,
    pub error: Option<String>,
    pub action_error: Option<String>,
    pub notice: Option<String>,
    pub form: Option<MaintenanceForm>,
    /// Keyboard currently belongs to the open form.
    pub focused: bool,
    pub confirm_delete: Option<String>,
    pub busy_id: Option<String>,
    generation: u64,
}

impl Default for MaintenanceState {
    fn default() -> Self {
        Self {
            windows: None,
            loading: false,
            error: None,
            action_error: None,
            notice: None,
            form: None,
            focused: false,
            confirm_delete: None,
            busy_id: None,
            generation: 0,
        }
    }
}

impl MaintenanceState {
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
        result: Result<Vec<MaintenanceWindow>, String>,
    ) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok(rows) => {
                self.windows = Some(rows);
                self.error = None;
            }
            // A failed reload keeps the last list on screen.
            Err(error) => self.error = Some(error),
        }
    }

    pub fn windows(&self) -> &[MaintenanceWindow] {
        self.windows.as_deref().unwrap_or(&[])
    }

    pub fn open_form(&mut self, window: Option<&MaintenanceWindow>) {
        self.form = Some(form_from(window));
        self.focused = true;
        self.confirm_delete = None;
        self.action_error = None;
        self.notice = None;
    }

    pub fn close_form(&mut self) {
        self.form = None;
        self.focused = false;
    }

    /// Leaving the view drops transient state but keeps the cached list.
    pub fn leave(&mut self) {
        self.close_form();
        self.confirm_delete = None;
        self.action_error = None;
        self.notice = None;
    }

    /// First call asks for confirmation; the second on the same id deletes it.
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
    use crate::format::Zone;
    use chrono::{DateTime, Utc};
    use serde_json::json;

    fn at(value: &str) -> DateTime<Utc> {
        format::parse_time(value).unwrap()
    }

    fn zone(name: &str, periods: &[(&str, i64)]) -> Zone {
        Zone::new(
            name,
            periods
                .iter()
                .map(|(from, offset)| (at(from), *offset))
                .collect(),
        )
        .unwrap()
    }

    fn tegucigalpa() -> Zone {
        zone(
            "America/Tegucigalpa",
            &[("2000-01-01T00:00:00Z", -21600)],
        )
    }

    fn new_york() -> Zone {
        zone(
            "America/New_York",
            &[
                ("2025-11-02T06:00:00Z", -18000),
                ("2026-03-08T07:00:00Z", -14400),
                ("2026-11-01T06:00:00Z", -18000),
            ],
        )
    }

    fn window(
        id: &str,
        instance_id: Option<&str>,
        starts_at: &str,
        ends_at: &str,
        active: bool,
    ) -> MaintenanceWindow {
        MaintenanceWindow {
            id: id.into(),
            instance_id: instance_id.map(str::to_string),
            starts_at: starts_at.into(),
            ends_at: ends_at.into(),
            note: "nota".into(),
            created_by: "ana".into(),
            created_at: "2026-04-01T00:00:00Z".into(),
            active,
        }
    }

    fn instance(id: &str, name: &str) -> Instance {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "engine": "sqlserver",
            "host": "h",
            "port": 1433,
            "environment": "prod",
            "event_count": 0,
            "last_event_at": null,
            "agent_last_seen_at": null,
        }))
        .unwrap()
    }

    fn valid_form(zone: &Zone) -> MaintenanceForm {
        let mut form = MaintenanceForm::new();
        form.starts_local = format::zone_rfc3339_to_input("2026-05-01T16:00:00Z", zone).unwrap();
        form.ends_local = format::zone_rfc3339_to_input("2026-05-01T17:30:00Z", zone).unwrap();
        form
    }

    #[test]
    fn window_state_is_half_open_and_uses_active_for_invalid_bounds() {
        let win = window(
            "w1",
            None,
            "2026-05-01T10:00:00Z",
            "2026-05-01T12:00:00Z",
            false,
        );
        assert_eq!(window_state(&win, at("2026-05-01T09:59:59Z")), WindowState::Upcoming);
        assert_eq!(window_state(&win, at("2026-05-01T10:00:00Z")), WindowState::Active);
        assert_eq!(window_state(&win, at("2026-05-01T11:59:59Z")), WindowState::Active);
        assert_eq!(window_state(&win, at("2026-05-01T12:00:00Z")), WindowState::Past);
        let invalid = window("w2", None, "bad", "bad", true);
        assert_eq!(window_state(&invalid, at("2026-05-01T09:00:00Z")), WindowState::Active);
        let invalid_past = window("w3", None, "bad", "bad", false);
        assert_eq!(window_state(&invalid_past, at("2026-05-01T09:00:00Z")), WindowState::Past);
        assert_eq!(WindowState::Active.key(), "maintenance.state.active");
        assert_eq!(WindowState::Upcoming.key(), "maintenance.state.upcoming");
        assert_eq!(WindowState::Past.key(), "maintenance.state.past");
    }

    #[test]
    fn form_defaults_and_edit_prefill_round_trip_in_the_zone() {
        let blank = MaintenanceForm::new();
        assert_eq!(blank.editing_id, None);
        assert_eq!(blank.instance_id, None);
        assert_eq!(blank.starts_local, "");
        assert_eq!(blank.ends_local, "");
        assert_eq!(blank.note, "");
        assert_eq!(blank.active, FormField::Starts);
        assert!(!blank.editing());
        assert!(!blank.saving);
        assert!(blank.errors.is_empty());

        let stored = window(
            "w1",
            Some("i1"),
            "2026-05-01T16:00:00Z",
            "2026-05-01T17:30:00Z",
            false,
        );
        let form = window_form_from(Some(&stored), &tegucigalpa());
        assert_eq!(form.editing_id.as_deref(), Some("w1"));
        assert_eq!(form.instance_id.as_deref(), Some("i1"));
        assert_eq!(form.starts_local, "2026-05-01T10:00");
        assert_eq!(form.ends_local, "2026-05-01T11:30");
        assert_eq!(form.note, "nota");
        assert!(form.editing());

        let global = window(
            "w2",
            None,
            "2026-03-08T06:30:00Z",
            "2026-03-08T07:30:00Z",
            false,
        );
        let dst = window_form_from(Some(&global), &new_york());
        assert_eq!(dst.instance_id, None);
        assert_eq!(dst.starts_local, "2026-03-08T01:30");
        assert_eq!(dst.ends_local, "2026-03-08T03:30");
        assert_eq!(dst.note, "nota");
        // An unreadable timestamp leaves the field empty for validation.
        let broken = window("w3", None, "bad", "bad", false);
        assert_eq!(
            window_form_from(Some(&broken), &tegucigalpa()).starts_local,
            ""
        );
    }

    #[test]
    fn payload_converts_in_the_zone_and_handles_dst_like_the_web() {
        let hn = tegucigalpa();
        let mut form = valid_form(&hn);
        form.instance_id = Some("  ".into());
        form.note = " Ventana ".into();
        let payload = maintenance_window_payload_with_zone(&form, &hn);
        assert!(payload.ok);
        assert!(payload.errors.is_empty());
        assert_eq!(
            payload.body,
            json!({
                "instance_id": null,
                "starts_at": "2026-05-01T16:00:00Z",
                "ends_at": "2026-05-01T17:30:00Z",
                "note": "Ventana",
            })
        );

        let ny = new_york();
        let mut dst = MaintenanceForm::new();
        dst.instance_id = Some("i1".into());
        dst.starts_local = "2026-03-08T01:30".into();
        dst.ends_local = "2026-03-08T03:30".into();
        let payload = maintenance_window_payload_with_zone(&dst, &ny);
        assert!(payload.ok, "{:?}", payload.errors);
        assert_eq!(payload.body["instance_id"], "i1");
        assert_eq!(payload.body["starts_at"], "2026-03-08T06:30:00Z");
        assert_eq!(payload.body["ends_at"], "2026-03-08T07:30:00Z");

        let mut fall_back = MaintenanceForm::new();
        fall_back.starts_local = "2026-11-01T01:30".into();
        fall_back.ends_local = "2026-11-01T02:30".into();
        assert_eq!(
            maintenance_window_payload_with_zone(&fall_back, &ny).body["starts_at"],
            "2026-11-01T05:30:00Z"
        );

        // Editing never sends the id in the body (it travels in the path).
        let mut editing = valid_form(&hn);
        editing.editing_id = Some("w/1".into());
        assert!(maintenance_window_payload_with_zone(&editing, &hn)
            .body
            .get("id")
            .is_none());
    }

    #[test]
    fn production_payload_uses_the_platform_zone() {
        let hn = tegucigalpa();
        format::set_zone(Some(hn.clone()));
        let payload = maintenance_window_payload(&valid_form(&hn));
        format::set_zone(None);
        assert!(payload.ok, "{:?}", payload.errors);
        assert_eq!(
            payload.body["starts_at"],
            json!("2026-05-01T16:00:00Z")
        );
        assert_eq!(payload.body["ends_at"], json!("2026-05-01T17:30:00Z"));
    }

    #[test]
    fn payload_validates_required_bounds_order_and_note_length() {
        let hn = tegucigalpa();
        let base = valid_form(&hn);

        let mut form = base.clone();
        form.starts_local = "  ".into();
        let payload = maintenance_window_payload_with_zone(&form, &hn);
        assert!(!payload.ok);
        assert_eq!(payload.errors.starts_local, Some("maintenance.err.startRequired"));

        let mut form = base.clone();
        form.ends_local = "".into();
        assert_eq!(
            maintenance_window_payload_with_zone(&form, &hn)
                .errors
                .ends_local,
            Some("maintenance.err.endRequired")
        );

        let mut form = base.clone();
        form.starts_local = "junk".into();
        assert_eq!(
            maintenance_window_payload_with_zone(&form, &hn)
                .errors
                .starts_local,
            Some("maintenance.err.startInvalid")
        );

        let mut form = base.clone();
        form.ends_local = "junk".into();
        assert_eq!(
            maintenance_window_payload_with_zone(&form, &hn)
                .errors
                .ends_local,
            Some("maintenance.err.endInvalid")
        );

        for (start, end) in [
            ("2026-05-01T10:00", "2026-05-01T10:00"),
            ("2026-05-01T12:00", "2026-05-01T11:00"),
        ] {
            let mut form = base.clone();
            form.starts_local = start.into();
            form.ends_local = end.into();
            let payload = maintenance_window_payload_with_zone(&form, &hn);
            assert!(!payload.ok);
            assert_eq!(payload.errors.ends_local, Some("maintenance.err.order"));
        }

        let mut form = base.clone();
        form.note = "x".repeat(MAINTENANCE_NOTE_MAX + 1);
        assert_eq!(
            maintenance_window_payload_with_zone(&form, &hn)
                .errors
                .note,
            Some("maintenance.err.noteLong")
        );
        form.note = "x".repeat(MAINTENANCE_NOTE_MAX);
        assert!(maintenance_window_payload_with_zone(&form, &hn).ok);

        let mut form = base.clone();
        form.instance_id = Some(" i1 ".into());
        assert_eq!(
            maintenance_window_payload_with_zone(&form, &hn).body["instance_id"],
            "i1"
        );
    }

    #[test]
    fn instance_labels_and_choices_preserve_unknown_current_ids() {
        let instances = [
            instance("i1", "SQL 01"),
            instance("i2", "i2"),
            instance("i3", ""),
        ];
        assert_eq!(instance_label(None, &instances), "Todas las instancias");
        assert_eq!(instance_label(Some("  "), &instances), "Todas las instancias");
        assert_eq!(instance_label(Some("i1"), &instances), "SQL 01 (i1)");
        assert_eq!(instance_label(Some("i2"), &instances), "i2");
        assert_eq!(instance_label(Some("i3"), &instances), "i3");
        assert_eq!(instance_label(Some("gone"), &instances), "gone");

        let choices = instance_choices(Some("gone"), &instances);
        assert_eq!(
            choices,
            vec![
                (None, "Todas las instancias".to_string()),
                (Some("i1".to_string()), "SQL 01 (i1)".to_string()),
                (Some("i2".to_string()), "i2".to_string()),
                (Some("i3".to_string()), "i3".to_string()),
                (Some("gone".to_string()), "gone".to_string()),
            ]
        );
        let known = instance_choices(Some("i1"), &instances);
        assert_eq!(known.len(), 4);
        assert_eq!(instance_choices(None, &instances).len(), 4);
    }

    #[test]
    fn state_loads_with_generation_guard_and_delete_asks_twice() {
        let mut state = MaintenanceState::default();
        let first = state.start_load();
        assert!(state.loading);
        let second = state.start_load();
        assert_ne!(first, second);
        // The superseded answer is ignored.
        state.finish_load(first, Ok(vec![window("old", None, "a", "b", false)]));
        assert!(state.loading);
        assert_eq!(state.windows, None);

        let rows = vec![window(
            "w1",
            None,
            "2026-05-01T10:00:00Z",
            "2026-05-01T12:00:00Z",
            false,
        )];
        state.finish_load(second, Ok(rows.clone()));
        assert!(!state.loading);
        assert_eq!(state.windows(), rows.as_slice());

        let third = state.start_load();
        state.finish_load(third, Err("boom".into()));
        assert_eq!(state.error.as_deref(), Some("boom"));
        assert_eq!(state.windows(), rows.as_slice());

        assert_eq!(state.ask_delete("w1"), None);
        assert_eq!(state.confirm_delete.as_deref(), Some("w1"));
        assert_eq!(state.ask_delete("w2"), None);
        assert_eq!(state.confirm_delete.as_deref(), Some("w2"));
        assert_eq!(state.ask_delete("w2"), Some("w2".into()));
        assert_eq!(state.confirm_delete, None);
        state.ask_delete("w1");
        state.cancel_delete();
        assert_eq!(state.confirm_delete, None);
    }

    #[test]
    fn open_close_form_edits_and_clears_field_errors() {
        let mut state = MaintenanceState::default();
        state.action_error = Some("old".into());
        state.notice = Some("old".into());
        state.confirm_delete = Some("w1".into());
        let stored = window(
            "w1",
            Some("i1"),
            "2026-05-01T16:00:00Z",
            "2026-05-01T17:00:00Z",
            false,
        );
        state.open_form(Some(&stored));
        let form = state.form.as_ref().unwrap();
        assert!(form.editing());
        assert_eq!(form.editing_id.as_deref(), Some("w1"));
        assert!(state.focused);
        assert_eq!(state.action_error, None);
        assert_eq!(state.notice, None);
        assert_eq!(state.confirm_delete, None);

        let form = state.form.as_mut().unwrap();
        form.errors.starts_local = Some("maintenance.err.startRequired");
        form.errors.ends_local = Some("maintenance.err.order");
        form.errors.note = Some("maintenance.err.noteLong");
        form.save_error = Some("save failed".into());
        form.active = FormField::Instance;
        form.move_active(true);
        assert_eq!(form.active, FormField::Starts);
        form.move_active(false);
        assert_eq!(form.active, FormField::Instance);
        assert_eq!(FormField::Note.next(), FormField::Instance);
        assert_eq!(FormField::Instance.previous(), FormField::Note);

        form.clear_field_error(STARTS_FIELD);
        assert_eq!(form.errors.starts_local, None);
        assert_eq!(form.save_error, None);
        assert_eq!(form.errors.ends_local, Some("maintenance.err.order"));
        form.clear_field_error(ENDS_FIELD);
        form.clear_field_error(NOTE_FIELD);
        assert!(form.errors.is_empty());

        state.close_form();
        assert!(!state.focused);
        assert!(state.form.is_none());
    }
}
