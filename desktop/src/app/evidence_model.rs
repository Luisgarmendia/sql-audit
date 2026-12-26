//! Signed evidence downloads: pure state, range prefill and validation for
//! the Audit view dialog (web `EvidenceDialog` parity). No GPUI types live
//! here.

use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};

use crate::api::{self, Filters, RangePreset};
use crate::format;
use crate::i18n;
use crate::text_edit::EditState;

/// Text field slots of `FieldId::Evidence`.
pub const FROM_FIELD: usize = 0;
pub const TO_FIELD: usize = 1;

/// Range bounds of the current audit filters, as RFC 3339 strings: an
/// explicit custom window wins; a named range uses `now - duration` as from
/// and now as to; all time uses none.
pub fn range_bounds(filters: &Filters, now: DateTime<Utc>) -> (String, String) {
    if let Some((from, to)) = &filters.window {
        return (from.clone(), to.clone());
    }
    if filters.range != RangePreset::All {
        if let Some(from) = filters.range.lower_bound_rfc3339(now) {
            return (from, String::new());
        }
    }
    (String::new(), String::new())
}

/// `(from, to)` datetime-local inputs prefilled from the audit filters in the
/// platform zone, following the web dialog's rules.
pub fn initial_inputs(filters: &Filters, now: DateTime<Utc>) -> (String, String) {
    let (from, to) = range_bounds(filters, now);
    let from_local = if from.is_empty() {
        String::new()
    } else {
        format::rfc3339_to_local_input(&from).unwrap_or_default()
    };
    let to_local = if from.is_empty() && to.is_empty() {
        String::new()
    } else {
        let end = if to.is_empty() {
            now.to_rfc3339_opts(SecondsFormat::Secs, true)
        } else {
            to
        };
        format::rfc3339_to_local_input(&end).unwrap_or_default()
    };
    (from_local, to_local)
}

/// Converts the dialog's datetime-local bounds in the platform zone to RFC 3339
/// UTC and requires a complete, increasing range.
pub fn range_from_inputs(
    from_local: &str,
    to_local: &str,
) -> Result<(String, String), &'static str> {
    let from = format::local_input_to_rfc3339(from_local);
    let to = format::local_input_to_rfc3339(to_local);
    let (Some(from), Some(to)) = (from, to) else {
        return Err("evidence.err.range");
    };
    let (Some(from_time), Some(to_time)) = (format::parse_time(&from), format::parse_time(&to))
    else {
        return Err("evidence.err.range");
    };
    if to_time <= from_time {
        return Err("evidence.err.order");
    }
    Ok((from, to))
}

/// Name shown in the completion notice; the chosen file name, else the
/// fallback attachment name.
pub fn saved_filename(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| api::EVIDENCE_DEFAULT_FILENAME.to_string())
}

/// Open signed evidence dialog of the Audit view.
#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceState {
    pub(super) open: bool,
    pub(super) from_local: String,
    pub(super) to_local: String,
    pub(super) from_edit: EditState,
    pub(super) to_edit: EditState,
    pub(super) active: usize,
    pub(super) focused: bool,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
    pub(super) notice: Option<String>,
    pub(super) generation: u64,
}

impl Default for EvidenceState {
    fn default() -> Self {
        Self {
            open: false,
            from_local: String::new(),
            to_local: String::new(),
            from_edit: EditState::default(),
            to_edit: EditState::default(),
            active: FROM_FIELD,
            focused: false,
            busy: false,
            error: None,
            notice: None,
            generation: 0,
        }
    }
}

impl EvidenceState {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Opens the dialog prefilled from the current filters.
    pub fn open(&mut self, filters: &Filters, now: DateTime<Utc>) {
        self.generation = self.generation.wrapping_add(1);
        let (from_local, to_local) = initial_inputs(filters, now);
        self.open = true;
        self.from_local = from_local;
        self.to_local = to_local;
        self.from_edit = EditState::default();
        self.to_edit = EditState::default();
        self.active = FROM_FIELD;
        self.focused = true;
        self.busy = false;
        self.error = None;
        self.notice = None;
    }

    /// Closes the dialog and drops any in-flight result.
    pub fn close(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.open = false;
        self.focused = false;
        self.busy = false;
        self.error = None;
        self.notice = None;
    }

    /// Focuses an already open dialog without resetting what was typed.
    pub fn focus(&mut self) {
        if self.open {
            self.focused = true;
        }
    }

    /// True while the open dialog is still the owner of `generation`.
    pub fn is_current(&self, generation: u64) -> bool {
        self.open && self.generation == generation
    }

    /// Moves the active text field (`backwards` for Shift+Tab/Up).
    pub fn move_field(&mut self, _backwards: bool) {
        self.active = if self.active == FROM_FIELD {
            TO_FIELD
        } else {
            FROM_FIELD
        };
        self.focused = true;
    }

    /// Click on a field: focus the dialog and make `index` active.
    pub fn set_active(&mut self, index: usize) {
        if index <= TO_FIELD {
            self.active = index;
        }
        self.focused = true;
    }

    /// Typing in a field clears the previous validation/server error.
    pub fn edited(&mut self) {
        self.error = None;
    }

    /// Starts a download if idle; returns the generation to match the answer.
    pub fn begin_download(&mut self) -> Option<u64> {
        if !self.open || self.busy {
            return None;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        Some(self.generation)
    }

    /// Cancel of the save dialog or a request interrupted by the user.
    pub fn cancel_download(&mut self, generation: u64) {
        if self.open && self.generation == generation {
            self.busy = false;
        }
    }

    /// A successful download: busy ends and the saved file is announced.
    pub fn finish_download(&mut self, generation: u64, file: &str) {
        if !self.open || self.generation != generation {
            return;
        }
        self.busy = false;
        self.error = None;
        self.notice = Some(i18n::t_fmt(
            "evidence.done",
            &[("file", file)],
        ));
    }

    /// A failed download: busy ends and the localized error is shown.
    pub fn fail_download(&mut self, generation: u64, message: &str) {
        if !self.open || self.generation != generation {
            return;
        }
        self.busy = false;
        self.notice = None;
        self.error = Some(format!(
            "{}: {message}",
            i18n::t("evidence.failed")
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str) -> DateTime<Utc> {
        format::parse_time(value).unwrap()
    }

    fn tegucigalpa() -> format::Zone {
        format::Zone::new(
            "America/Tegucigalpa",
            vec![(at("2000-01-01T00:00:00Z"), -21600)],
        )
        .unwrap()
    }

    fn entry(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
        table
            .iter()
            .find(|(entry_key, _)| *entry_key == key)
            .map(|(_, value)| *value)
    }

    #[test]
    fn range_bounds_follow_custom_window_then_named_range_then_all() {
        let now = at("2026-05-01T12:00:00Z");
        let blank = Filters::cleared();
        assert_eq!(
            range_bounds(&blank, now),
            (String::new(), String::new())
        );

        let mut named = Filters::cleared();
        named.range = RangePreset::Last15m;
        assert_eq!(
            range_bounds(&named, now),
            ("2026-05-01T11:45:00Z".to_string(), String::new())
        );
        named.range = RangePreset::Last24h;
        assert_eq!(
            range_bounds(&named, now),
            ("2026-04-30T12:00:00Z".to_string(), String::new())
        );

        let mut custom = named.clone();
        custom.window = Some((
            "2026-05-01T16:00:00Z".to_string(),
            "2026-05-01T18:00:00Z".to_string(),
        ));
        assert_eq!(
            range_bounds(&custom, now),
            (
                "2026-05-01T16:00:00Z".to_string(),
                "2026-05-01T18:00:00Z".to_string()
            )
        );
    }

    #[test]
    fn initial_inputs_prefill_in_the_platform_zone_like_the_web_dialog() {
        format::set_zone(Some(tegucigalpa()));
        let now = at("2026-05-01T12:00:00Z");

        assert_eq!(
            initial_inputs(&Filters::cleared(), now),
            (String::new(), String::new())
        );

        let mut named = Filters::cleared();
        named.range = RangePreset::Last15m;
        assert_eq!(
            initial_inputs(&named, now),
            (
                "2026-05-01T05:45".to_string(),
                "2026-05-01T06:00".to_string()
            )
        );

        let mut custom = Filters::cleared();
        custom.window = Some((
            "2026-05-01T16:00:00Z".to_string(),
            "2026-05-01T18:00:00Z".to_string(),
        ));
        assert_eq!(
            initial_inputs(&custom, now),
            (
                "2026-05-01T10:00".to_string(),
                "2026-05-01T12:00".to_string()
            )
        );

        // A custom range missing `to` ends at now, as the web dialog does.
        let mut from_only = Filters::cleared();
        from_only.window = Some(("2026-05-01T16:00:00Z".to_string(), String::new()));
        assert_eq!(
            initial_inputs(&from_only, now),
            (
                "2026-05-01T10:00".to_string(),
                "2026-05-01T06:00".to_string()
            )
        );

        // Both custom bounds missing leaves both inputs blank.
        let mut empty_custom = Filters::cleared();
        empty_custom.window = Some((String::new(), String::new()));
        assert_eq!(
            initial_inputs(&empty_custom, now),
            (String::new(), String::new())
        );

        format::set_zone(None);
    }

    #[test]
    fn range_from_inputs_converts_zone_bounds_and_validates_range_and_order() {
        format::set_zone(Some(tegucigalpa()));
        assert_eq!(
            range_from_inputs("2026-05-01T18:00", "2026-05-01T19:00"),
            Ok((
                "2026-05-02T00:00:00Z".to_string(),
                "2026-05-02T01:00:00Z".to_string()
            ))
        );
        assert_eq!(
            range_from_inputs("", "2026-05-01T19:00"),
            Err("evidence.err.range")
        );
        assert_eq!(
            range_from_inputs("2026-05-01T18:00", ""),
            Err("evidence.err.range")
        );
        assert_eq!(
            range_from_inputs("junk", "2026-05-01T19:00"),
            Err("evidence.err.range")
        );
        assert_eq!(
            range_from_inputs("2026-05-01T19:00", "2026-05-01T19:00"),
            Err("evidence.err.order")
        );
        assert_eq!(
            range_from_inputs("2026-05-01T20:00", "2026-05-01T19:00"),
            Err("evidence.err.order")
        );
        format::set_zone(None);
    }

    #[test]
    fn state_prefills_validates_downloads_cancels_and_ignores_stale_answers() {
        format::set_zone(Some(tegucigalpa()));
        let now = at("2026-05-01T12:00:00Z");
        let mut filters = Filters::cleared();
        filters.range = RangePreset::Last15m;
        let mut state = EvidenceState::default();
        assert!(!state.is_open());

        state.open(&filters, now);
        assert!(state.is_open());
        assert!(state.focused);
        assert_eq!(state.active, FROM_FIELD);
        assert_eq!(state.from_local, "2026-05-01T05:45");
        assert_eq!(state.to_local, "2026-05-01T06:00");
        assert!(!state.is_busy());
        assert_eq!(state.error, None);
        assert_eq!(state.notice, None);

        state.move_field(false);
        assert_eq!(state.active, TO_FIELD);
        state.move_field(false);
        assert_eq!(state.active, FROM_FIELD);
        state.move_field(true);
        assert_eq!(state.active, TO_FIELD);
        state.set_active(FROM_FIELD);
        assert_eq!(state.active, FROM_FIELD);
        assert!(state.focused);

        let generation = state.begin_download().expect("first download");
        assert!(state.is_busy());
        assert_eq!(state.begin_download(), None);
        state.finish_download(generation, "evidence-2026-05-01-2026-05-02.zip");
        assert!(!state.is_busy());
        assert_eq!(
            state.notice.as_deref(),
            Some("Evidencia descargada: evidence-2026-05-01-2026-05-02.zip")
        );
        assert_eq!(state.error, None);

        let second = state.begin_download().expect("second download");
        assert_eq!(state.notice, None);
        state.fail_download(second, "HTTP 400: boom");
        assert!(!state.is_busy());
        assert_eq!(
            state.error.as_deref(),
            Some("No se pudo descargar la evidencia: HTTP 400: boom")
        );
        assert_eq!(state.notice, None);
        state.edited();
        assert_eq!(state.error, None);

        let third = state.begin_download().expect("third download");
        state.cancel_download(third);
        assert!(!state.is_busy());
        assert_eq!(state.error, None);
        assert_eq!(state.notice, None);

        // Closing drops in-flight answers and reopening resets the dialog.
        let fourth = state.begin_download().expect("fourth download");
        state.close();
        assert!(!state.is_open());
        assert!(!state.is_busy());
        state.finish_download(fourth, "late.zip");
        assert_eq!(state.notice, None);

        state.open(&filters, now);
        assert!(state.notice.is_none());
        assert!(state.error.is_none());
        assert!(!state.is_busy());
        let old = state.begin_download().expect("old download");
        state.close();
        state.open(&filters, now);
        state.finish_download(old, "old.zip");
        assert_eq!(state.notice, None);
        state.focus();
        assert!(state.focused);
        format::set_zone(None);
    }

    #[test]
    fn saved_filename_uses_the_chosen_name_or_the_fallback() {
        assert_eq!(
            saved_filename(Path::new("/tmp/evidence-2026-05-01.zip")),
            "evidence-2026-05-01.zip"
        );
        assert_eq!(saved_filename(Path::new("")), "evidence.zip");
    }

    #[test]
    fn evidence_copy_matches_the_web_wording() {
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.action"),
            Some("Evidencia firmada")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.title"),
            Some("Evidencia firmada")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.download"),
            Some("Descargar ZIP")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.done"),
            Some("Evidencia descargada: {file}")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.err.range"),
            Some("Indica desde y hasta para la evidencia.")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::ES, "evidence.err.order"),
            Some("Hasta debe ser posterior a Desde.")
        );
        assert_eq!(
            entry(
                crate::i18n::tables::evidence::ES,
                "evidence.incident_action"
            ),
            Some("Descargar evidencia firmada")
        );
        assert_eq!(
            entry(
                crate::i18n::tables::evidence::ES,
                "evidence.incident_failed"
            ),
            Some("No se pudo descargar la evidencia firmada")
        );

        assert_eq!(
            entry(crate::i18n::tables::evidence::EN, "evidence.action"),
            Some("Signed evidence")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::EN, "evidence.err.range"),
            Some("Choose both the from and to bounds of the evidence.")
        );
        assert_eq!(
            entry(crate::i18n::tables::evidence::EN, "evidence.err.order"),
            Some("To must be after From.")
        );
        assert_eq!(
            entry(
                crate::i18n::tables::evidence::EN,
                "evidence.incident_action"
            ),
            Some("Download signed evidence")
        );
    }
}
