//! Informes view: range bar, instance filter, the five report tabs
//! (Usuario, Instancia, Actividad para revisar, Tendencias, Decisiones), the
//! saved-decision form and CSV/PDF export through the native save dialog.

use super::*;
use std::collections::BTreeMap;

use chrono::NaiveDate;

pub(super) const COMMENT_MAX_CHARS: usize = api::MAX_REPORT_DECISION_COMMENT_CHARS;
pub(super) const DECISIONS_LIMIT: usize = 50;

/// Field ids of `FieldId::Report`: the principal search and the custom range.
pub(super) const FIELD_PRINCIPAL: usize = 0;
pub(super) const FIELD_FROM: usize = 1;
pub(super) const FIELD_TO: usize = 2;
pub(super) const FIELD_TIMEZONE: usize = 3;
pub(super) const FIELD_DBA: usize = 4;
pub(super) const FIELD_SUBJECT: usize = 5;

/// Zone of report requests with a server without the platform setting.
pub(super) const DEFAULT_TIMEZONE: &str = "America/Tegucigalpa";

pub(super) fn principal_placeholder() -> &'static str {
    i18n::t("reports_view.principal_placeholder")
}
pub(super) fn principal_help() -> &'static str {
    i18n::t("reports_view.principal_help")
}
pub(super) fn principal_empty_title() -> &'static str {
    i18n::t("reports_view.principal_empty_title")
}

/// Trimmed principal filter; empty input means no filter at all.
pub(super) fn normalize_principal(text: &str) -> Option<String> {
    let principal = text.trim();
    (!principal.is_empty()).then(|| principal.to_string())
}

/// Text of the chip that shows the principal currently applied.
pub(super) fn principal_chip_text(principal: &str) -> String {
    i18n::t_fmt("reports_view.principal_chip", &[("principal", principal)])
}

// ---- range bar -----------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ReportRange {
    #[default]
    Today,
    Last7d,
    Last30d,
    Custom,
}

impl ReportRange {
    pub(super) const ALL: [ReportRange; 4] = [
        ReportRange::Today,
        ReportRange::Last7d,
        ReportRange::Last30d,
        ReportRange::Custom,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            ReportRange::Today => "today",
            ReportRange::Last7d => "7d",
            ReportRange::Last30d => "30d",
            ReportRange::Custom => "custom",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            ReportRange::Today => i18n::t("reports_view.range_today"),
            ReportRange::Last7d => i18n::t("reports_view.range_last7d"),
            ReportRange::Last30d => i18n::t("reports_view.range_last30d"),
            ReportRange::Custom => i18n::t("reports_view.range_custom"),
        }
    }

    pub(super) fn next(self) -> ReportRange {
        match self {
            ReportRange::Today => ReportRange::Last7d,
            ReportRange::Last7d => ReportRange::Last30d,
            ReportRange::Last30d => ReportRange::Custom,
            ReportRange::Custom => ReportRange::Today,
        }
    }
}

/// Days of a custom range: validated `YYYY-MM-DD` local days of the report
/// zone. Named ranges are resolved by the server.
pub(super) fn custom_bounds(from: &str, to: &str) -> Result<(String, String), String> {
    let from = parse_custom_date(from)
        .ok_or_else(|| i18n::t("reports_view.custom_from_invalid").to_string())?;
    let to = parse_custom_date(to)
        .ok_or_else(|| i18n::t("reports_view.custom_to_invalid").to_string())?;
    if to < from {
        return Err(i18n::t("reports_view.custom_order").to_string());
    }
    Ok((date_text(from), date_text(to)))
}

fn parse_custom_date(text: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok()
}

fn date_text(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

// ---- tabs ----------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ReportTab {
    #[default]
    User,
    Instance,
    Risk,
    Trends,
    Decisions,
}

impl ReportTab {
    pub(super) const ALL: [ReportTab; 5] = [
        ReportTab::User,
        ReportTab::Instance,
        ReportTab::Risk,
        ReportTab::Trends,
        ReportTab::Decisions,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            ReportTab::User => i18n::t("reports_view.tab_user"),
            ReportTab::Instance => i18n::t("reports_view.tab_instance"),
            ReportTab::Risk => i18n::t("reports_view.tab_risk"),
            ReportTab::Trends => i18n::t("reports_view.tab_trends"),
            ReportTab::Decisions => i18n::t("reports_view.tab_decisions"),
        }
    }

    pub(super) fn export_kind(self) -> Option<api::ReportKind> {
        match self {
            ReportTab::User => Some(api::ReportKind::Principal),
            ReportTab::Instance => Some(api::ReportKind::Instance),
            ReportTab::Risk => Some(api::ReportKind::Risk),
            ReportTab::Trends => Some(api::ReportKind::Trends),
            ReportTab::Decisions => None,
        }
    }

    pub(super) fn next(self) -> ReportTab {
        let position = ReportTab::ALL
            .iter()
            .position(|tab| *tab == self)
            .unwrap_or(0);
        ReportTab::ALL[(position + 1) % ReportTab::ALL.len()]
    }
}

// ---- risk presets --------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum RiskPreset {
    #[default]
    BruteForceSuccess,
    OffHoursPermissionChange,
    DdlByNonDba,
    FirstAccessSensitive,
    XpCmdshellUse,
}

impl RiskPreset {
    pub(super) const ALL: [RiskPreset; 5] = [
        RiskPreset::BruteForceSuccess,
        RiskPreset::OffHoursPermissionChange,
        RiskPreset::DdlByNonDba,
        RiskPreset::FirstAccessSensitive,
        RiskPreset::XpCmdshellUse,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            RiskPreset::BruteForceSuccess => "brute_force_success",
            RiskPreset::OffHoursPermissionChange => "off_hours_permission_change",
            RiskPreset::DdlByNonDba => "ddl_by_non_dba",
            RiskPreset::FirstAccessSensitive => "first_access_sensitive",
            RiskPreset::XpCmdshellUse => "xp_cmdshell_use",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            RiskPreset::BruteForceSuccess => i18n::t("reports_view.preset_bruteforce"),
            RiskPreset::OffHoursPermissionChange => i18n::t("reports_view.preset_offhours"),
            RiskPreset::DdlByNonDba => i18n::t("reports_view.preset_ddl_non_dba"),
            RiskPreset::FirstAccessSensitive => i18n::t("reports_view.preset_first_sensitive"),
            RiskPreset::XpCmdshellUse => i18n::t("reports_view.preset_xp_cmdshell"),
        }
    }

    pub(super) fn from_key(key: &str) -> RiskPreset {
        RiskPreset::ALL
            .into_iter()
            .find(|preset| preset.key() == key)
            .unwrap_or_default()
    }
}

// ---- decisions -----------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DecisionStatus {
    #[default]
    Revisado,
    Justificado,
    RequiereAccion,
}

impl DecisionStatus {
    pub(super) const ALL: [DecisionStatus; 3] = [
        DecisionStatus::Revisado,
        DecisionStatus::Justificado,
        DecisionStatus::RequiereAccion,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            DecisionStatus::Revisado => "revisado",
            DecisionStatus::Justificado => "justificado",
            DecisionStatus::RequiereAccion => "requiere_accion",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            DecisionStatus::Revisado => i18n::t("reports_view.status_reviewed"),
            DecisionStatus::Justificado => i18n::t("reports_view.status_justified"),
            DecisionStatus::RequiereAccion => i18n::t("reports_view.status_action_required"),
        }
    }

    pub(super) fn from_key(key: &str) -> Option<DecisionStatus> {
        DecisionStatus::ALL
            .into_iter()
            .find(|status| status.key() == key)
    }

    pub(super) fn next(self) -> DecisionStatus {
        let position = DecisionStatus::ALL
            .iter()
            .position(|status| *status == self)
            .unwrap_or(0);
        DecisionStatus::ALL[(position + 1) % DecisionStatus::ALL.len()]
    }
}

/// Human label of a decision status coming from the API.
pub(super) fn status_label(status: &str) -> &str {
    match DecisionStatus::from_key(status) {
        Some(status) => status.label(),
        None => status,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DecisionTone {
    Ok,
    Warn,
    Danger,
    Muted,
}

pub(super) fn status_tone(status: &str) -> DecisionTone {
    match status {
        "revisado" => DecisionTone::Ok,
        "justificado" => DecisionTone::Warn,
        "requiere_accion" => DecisionTone::Danger,
        _ => DecisionTone::Muted,
    }
}

/// Trimmed comment, validated against the API limit (in characters).
pub(super) fn validate_comment(text: &str) -> Result<String, String> {
    let comment = text.trim();
    if comment.chars().count() > COMMENT_MAX_CHARS {
        return Err(i18n::t_fmt(
            "reports_view.comment_too_long",
            &[("max", &COMMENT_MAX_CHARS.to_string())],
        ));
    }
    Ok(comment.to_string())
}

/// Body of `POST /api/reports/decisions`, validated before sending.
pub(super) fn decision_body(
    scope: &str,
    subject: &str,
    status: &str,
    comment: &str,
    range: Option<(&str, &str)>,
) -> Result<Value, String> {
    let subject = subject.trim();
    if subject.is_empty() {
        return Err(i18n::t("reports_view.decision_needs_subject").to_string());
    }
    if !matches!(scope, "principal" | "instance" | "risk") {
        return Err(i18n::t("reports_view.decision_bad_scope").to_string());
    }
    if DecisionStatus::from_key(status).is_none() {
        return Err(i18n::t("reports_view.decision_bad_status").to_string());
    }
    let comment = validate_comment(comment)?;
    let mut body = serde_json::json!({
        "scope": scope,
        "subject": subject,
        "status": status,
        "comment": comment,
    });
    if let Some((from, to)) = range {
        body["range_from"] = Value::String(from.to_string());
        body["range_to"] = Value::String(to.to_string());
    }
    Ok(body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DecisionField {
    Status,
    Comment,
}

pub(super) struct DecisionForm {
    pub(super) scope: String,
    pub(super) subject: String,
    pub(super) range_from: Option<String>,
    pub(super) range_to: Option<String>,
    pub(super) status: DecisionStatus,
    pub(super) comment: String,
    pub(super) comment_edit: EditState,
    pub(super) active: DecisionField,
    pub(super) submitting: bool,
    pub(super) error: Option<String>,
}

impl DecisionForm {
    pub(super) fn new(
        scope: &str,
        subject: &str,
        range: Option<(&str, &str)>,
        latest: Option<&api::ReportDecision>,
    ) -> Self {
        let status = latest
            .and_then(|decision| DecisionStatus::from_key(&decision.status))
            .unwrap_or_default();
        let (range_from, range_to) = match range {
            Some((from, to)) => (Some(from.to_string()), Some(to.to_string())),
            None => (
                latest.and_then(|decision| decision.range_from.clone()),
                latest.and_then(|decision| decision.range_to.clone()),
            ),
        };
        Self {
            scope: scope.to_string(),
            subject: subject.to_string(),
            range_from,
            range_to,
            status,
            comment: latest
                .map(|decision| decision.comment.clone())
                .unwrap_or_default(),
            comment_edit: EditState::default(),
            active: DecisionField::Status,
            submitting: false,
            error: None,
        }
    }

    pub(super) fn body(&self) -> Result<Value, String> {
        let range = match (&self.range_from, &self.range_to) {
            (Some(from), Some(to)) => Some((from.as_str(), to.as_str())),
            _ => None,
        };
        decision_body(
            &self.scope,
            &self.subject,
            self.status.key(),
            &self.comment,
            range,
        )
    }

    pub(super) fn toggle_active(&mut self) {
        self.active = match self.active {
            DecisionField::Status => DecisionField::Comment,
            DecisionField::Comment => DecisionField::Status,
        };
    }
}

// ---- formatting ----------------------------------------------------------

pub(super) fn category_rows(
    by_category: &BTreeMap<String, i64>,
) -> Vec<(&'static str, &'static str, i64)> {
    CATEGORIES
        .iter()
        .map(|(key, label)| (*key, *label, by_category.get(*key).copied().unwrap_or(0)))
        .collect()
}

pub(super) fn summary_line(summary: &api::ReportSummary) -> String {
    i18n::t_fmt(
        "reports_view.summary_line",
        &[
            ("total", &format::format_count(summary.total)),
            ("failed", &format::format_count(summary.failed)),
            (
                "ok_logins",
                &format::format_count(summary.successful_logins),
            ),
            (
                "failed_logins",
                &format::format_count(summary.failed_logins),
            ),
            ("ddl", &format::format_count(summary.ddl)),
            ("permission", &format::format_count(summary.permission)),
            ("admin", &format::format_count(summary.admin)),
        ],
    )
}

/// Percent change of the previous period: `None` means it had no events.
pub(super) fn change_label(change: Option<f64>) -> String {
    match change {
        None => i18n::t("reports_view.change_new").to_string(),
        Some(value) => format!("{value:+.1}%"),
    }
}

/// Heights of the bars of a series, scaled to `height` (at least 1 px for a
/// non-zero bucket, 0 for an empty one).
pub(super) fn bar_heights(points: &[api::ReportSeriesPoint], height: f32) -> Vec<f32> {
    let max = points.iter().map(|point| point.total).max().unwrap_or(0);
    if max <= 0 {
        return points.iter().map(|_| 0.0).collect();
    }
    points
        .iter()
        .map(|point| {
            if point.total <= 0 {
                0.0
            } else {
                ((point.total as f32 / max as f32) * height).max(1.0)
            }
        })
        .collect()
}

/// Suggested export file name: report kind plus the range's UTC days.
pub(super) fn export_filename(
    kind: api::ReportKind,
    format: api::ReportFormat,
    from: &str,
    to: &str,
) -> String {
    i18n::t_fmt(
        "reports_view.export_filename",
        &[
            ("kind", kind.key()),
            ("from", &day_part(from)),
            ("to", &day_part(to)),
            ("ext", format.extension()),
        ],
    )
}

fn day_part(value: &str) -> String {
    let day: String = value
        .trim()
        .chars()
        .take(10)
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    if day.is_empty() {
        i18n::t("reports_view.no_date").to_string()
    } else {
        day
    }
}

// ---- state ---------------------------------------------------------------

pub(super) struct ReportsState {
    pub(super) tab: ReportTab,
    pub(super) range: ReportRange,
    pub(super) custom_from: String,
    pub(super) custom_from_edit: EditState,
    pub(super) custom_to: String,
    pub(super) custom_to_edit: EditState,
    pub(super) instance: Option<String>,
    /// Principal applied to the queries (the chip), not the typed draft.
    pub(super) principal: String,
    pub(super) principal_draft: String,
    pub(super) principal_draft_edit: EditState,
    /// Focused `FieldId::Report` slot, if any.
    pub(super) focused: Option<usize>,
    /// The platform zone, and the default custom days computed with it.
    pub(super) platform_zone: String,
    default_days: (String, String),
    /// Zone applied to the queries, and its typed draft.
    pub(super) timezone: String,
    pub(super) timezone_draft: String,
    pub(super) timezone_edit: EditState,
    /// Comma-separated DBA principals of the "DDL de no DBA" preset.
    pub(super) dba: String,
    pub(super) dba_draft: String,
    pub(super) dba_edit: EditState,
    /// Subject filter of the decisions list and the page shown.
    pub(super) subject: String,
    pub(super) subject_draft: String,
    pub(super) subject_edit: EditState,
    pub(super) decision_offset: usize,
    pub(super) risk_preset: RiskPreset,
    pub(super) risk_counts: HashMap<&'static str, i64>,
    pub(super) risk_selected: usize,
    pub(super) principal_report: Option<api::PrincipalReport>,
    pub(super) instance_report: Option<api::InstanceReport>,
    pub(super) risk_report: Option<api::RiskReport>,
    pub(super) decisions: Option<api::DecisionsPage>,
    pub(super) decision_scope: Option<&'static str>,
    pub(super) decision_status: Option<DecisionStatus>,
    pub(super) decision_pending: bool,
    pub(super) decision_selected: usize,
    pub(super) decision_form: Option<DecisionForm>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) generation: u64,
    /// Whether the "Programados" panel replaces the report tabs' content.
    pub(super) show_schedules: bool,
    pub(super) schedules: super::report_schedules_model::ReportSchedulesState,
}

impl ReportsState {
    pub(super) fn new() -> Self {
        let (custom_from, custom_to) = default_custom_days(Utc::now());
        Self {
            tab: ReportTab::default(),
            range: ReportRange::default(),
            platform_zone: DEFAULT_TIMEZONE.to_string(),
            default_days: (custom_from.clone(), custom_to.clone()),
            custom_from,
            custom_from_edit: EditState::default(),
            custom_to,
            custom_to_edit: EditState::default(),
            instance: None,
            principal: String::new(),
            principal_draft: String::new(),
            principal_draft_edit: EditState::default(),
            focused: None,
            timezone: DEFAULT_TIMEZONE.to_string(),
            timezone_draft: DEFAULT_TIMEZONE.to_string(),
            timezone_edit: EditState::default(),
            dba: String::new(),
            dba_draft: String::new(),
            dba_edit: EditState::default(),
            subject: String::new(),
            subject_draft: String::new(),
            subject_edit: EditState::default(),
            decision_offset: 0,
            risk_preset: RiskPreset::default(),
            risk_counts: HashMap::new(),
            risk_selected: 0,
            principal_report: None,
            instance_report: None,
            risk_report: None,
            decisions: None,
            decision_scope: None,
            decision_status: None,
            decision_pending: false,
            decision_selected: 0,
            decision_form: None,
            loading: false,
            error: None,
            generation: 0,
            show_schedules: false,
            schedules: super::report_schedules_model::ReportSchedulesState::default(),
        }
    }

    /// Takes the platform zone as the default. A zone typed here and custom
    /// days the user changed stay. True when the reports must be read again.
    pub(super) fn follow_zone(&mut self, zone: &str, now: DateTime<Utc>) -> bool {
        let previous = std::mem::replace(&mut self.platform_zone, zone.to_string());
        let days = default_custom_days(now);
        if (&self.custom_from, &self.custom_to) == (&self.default_days.0, &self.default_days.1) {
            (self.custom_from, self.custom_to) = days.clone();
        }
        self.default_days = days;
        if self.timezone != previous || previous == zone {
            return false;
        }
        if self.timezone_draft == previous {
            self.timezone_draft = zone.to_string();
        }
        self.timezone = zone.to_string();
        self.invalidate();
        true
    }

    /// Query of the active tab; errors are the custom range validation.
    pub(super) fn query(&self) -> Result<api::ReportQuery, String> {
        let (range, (from_day, to_day)) = match self.range {
            ReportRange::Custom => (None, custom_bounds(&self.custom_from, &self.custom_to)?),
            preset => (Some(preset.key().to_string()), Default::default()),
        };
        let principal = self.principal.trim();
        Ok(api::ReportQuery {
            from_day,
            to_day,
            range,
            instance: self.instance.clone(),
            principal: (!principal.is_empty()).then(|| principal.to_string()),
            preset: Some(self.risk_preset.key().to_string()),
            timezone: Some(self.timezone.clone()),
            dba: (!self.dba.is_empty()).then(|| self.dba.clone()),
        })
    }

    pub(super) fn decision_filter_path(&self) -> String {
        api::report_decisions_path(
            self.decision_scope,
            Some(self.subject.as_str()),
            self.decision_status.map(|status| status.key()),
            self.decision_pending,
            DECISIONS_LIMIT,
            self.decision_offset,
        )
    }

    /// Rows of the active tab for j/k navigation.
    pub(super) fn row_count(&self) -> usize {
        match self.tab {
            ReportTab::Risk => self
                .risk_report
                .as_ref()
                .map_or(0, |report| report.rows.len()),
            ReportTab::Decisions => self.decisions.as_ref().map_or(0, |page| page.items.len()),
            _ => 0,
        }
    }

    pub(super) fn selected(&self) -> usize {
        match self.tab {
            ReportTab::Risk => self.risk_selected,
            ReportTab::Decisions => self.decision_selected,
            _ => 0,
        }
    }

    pub(super) fn set_selected(&mut self, index: usize) {
        match self.tab {
            ReportTab::Risk => self.risk_selected = index,
            ReportTab::Decisions => self.decision_selected = index,
            _ => {}
        }
    }

    /// Drops loaded data when the shared filters change.
    pub(super) fn invalidate(&mut self) {
        self.principal_report = None;
        self.instance_report = None;
        self.risk_report = None;
        self.decisions = None;
        self.risk_counts.clear();
        self.error = None;
        self.risk_selected = 0;
        self.decision_selected = 0;
    }

    /// Applies the typed principal (trimmed; empty means no filter).
    pub(super) fn apply_principal(&mut self) {
        let applied = normalize_principal(&self.principal_draft).unwrap_or_default();
        self.principal_draft = applied.clone();
        self.principal_draft_edit = EditState::default();
        if self.principal != applied {
            self.principal = applied;
            self.invalidate();
        }
    }

    /// Clears both the typed and the applied principal filter.
    pub(super) fn clear_principal(&mut self) {
        self.principal_draft.clear();
        self.principal_draft_edit = EditState::default();
        if !self.principal.is_empty() {
            self.principal.clear();
            self.invalidate();
        }
    }
}

impl ReportsState {
    /// Enter on a text field: applies its trimmed draft.
    pub(super) fn apply_field(&mut self, slot: usize) {
        match slot {
            FIELD_PRINCIPAL => self.apply_principal(),
            FIELD_FROM | FIELD_TO => self.invalidate(),
            FIELD_TIMEZONE => {
                let applied = normalize_principal(&self.timezone_draft)
                    .unwrap_or_else(|| self.platform_zone.clone());
                self.timezone_draft = applied.clone();
                self.timezone_edit = EditState::default();
                if self.timezone != applied {
                    self.timezone = applied;
                    self.invalidate();
                }
            }
            FIELD_DBA => {
                let applied = normalize_principal(&self.dba_draft).unwrap_or_default();
                self.dba_draft = applied.clone();
                self.dba_edit = EditState::default();
                if self.dba != applied {
                    self.dba = applied;
                    self.invalidate();
                }
            }
            FIELD_SUBJECT => {
                let applied = normalize_principal(&self.subject_draft).unwrap_or_default();
                self.subject_draft = applied.clone();
                self.subject_edit = EditState::default();
                if self.subject != applied {
                    self.subject = applied;
                    self.filter_decisions_changed();
                }
            }
            _ => {}
        }
    }

    /// Esc on a text field: clears it (the zone goes back to the default). The
    /// custom range dates are only left.
    pub(super) fn clear_field(&mut self, slot: usize) {
        match slot {
            FIELD_PRINCIPAL => return self.clear_principal(),
            FIELD_TIMEZONE => self.timezone_draft.clear(),
            FIELD_DBA => self.dba_draft.clear(),
            FIELD_SUBJECT => self.subject_draft.clear(),
            _ => return,
        }
        self.apply_field(slot);
    }

    /// Back to the first page when a decisions filter changes.
    pub(super) fn filter_decisions_changed(&mut self) {
        self.decision_offset = 0;
        self.decision_selected = 0;
        self.decisions = None;
    }

    /// Moves one page of decisions; false when there is none that way.
    pub(super) fn page_decisions(&mut self, forward: bool) -> bool {
        let Some(total) = self.decisions.as_ref().map(|page| page.total) else {
            return false;
        };
        let offset = if forward {
            let next = self.decision_offset + DECISIONS_LIMIT;
            if next as i64 >= total {
                return false;
            }
            next
        } else {
            if self.decision_offset == 0 {
                return false;
            }
            self.decision_offset.saturating_sub(DECISIONS_LIMIT)
        };
        self.filter_decisions_changed();
        self.decision_offset = offset;
        true
    }

    /// Trends shows the applied principal's series when there is one.
    fn trends_of_principal(&self) -> bool {
        !self.principal.trim().is_empty()
    }

    /// Report behind the Export buttons. The API has no principal trends
    /// export, so that tab exports the principal report, which includes them.
    pub(super) fn export_kind(&self) -> Option<api::ReportKind> {
        if self.tab == ReportTab::Trends && self.trends_of_principal() {
            return Some(api::ReportKind::Principal);
        }
        self.tab.export_kind()
    }

    /// Period the server resolved for the report on screen.
    pub(super) fn shown_range(&self) -> Option<&api::ReportRange> {
        let principal = || self.principal_report.as_ref().map(|report| &report.range);
        let instance = || self.instance_report.as_ref().map(|report| &report.range);
        match self.tab {
            ReportTab::User => principal(),
            ReportTab::Instance => instance(),
            ReportTab::Trends if self.trends_of_principal() => principal(),
            ReportTab::Trends => instance(),
            ReportTab::Risk => self.risk_report.as_ref().map(|report| &report.range),
            ReportTab::Decisions => None,
        }
    }

    /// Series of the report on screen; risk and decisions have none.
    pub(super) fn shown_trends(&self) -> Option<&api::ReportTrends> {
        let principal = || self.principal_report.as_ref().map(|report| &report.trends);
        let instance = || self.instance_report.as_ref().map(|report| &report.trends);
        match self.tab {
            ReportTab::User => principal(),
            ReportTab::Instance => instance(),
            ReportTab::Trends if self.trends_of_principal() => principal(),
            ReportTab::Trends => instance(),
            ReportTab::Risk | ReportTab::Decisions => None,
        }
    }

    /// Suggested export file name, with the days the server uses: the local
    /// days of a named range, the UTC days of a custom one.
    pub(super) fn export_name(&self, kind: api::ReportKind, format: api::ReportFormat) -> String {
        let days = match self.range {
            ReportRange::Custom => {
                return export_filename(kind, format, &self.custom_from, &self.custom_to)
            }
            ReportRange::Today => 1,
            ReportRange::Last7d => 7,
            ReportRange::Last30d => 30,
        };
        // A named range starts at local midnight, so half a day later is on
        // the local date in every zone from UTC-12 to UTC+12.
        let first = self
            .shown_range()
            .and_then(|range| DateTime::parse_from_rfc3339(&range.from).ok())
            .map(|from| (from.with_timezone(&Utc) + chrono::Duration::hours(12)).date_naive());
        match first {
            Some(first) => export_filename(
                kind,
                format,
                &date_text(first),
                &date_text(first + chrono::Duration::days(days - 1)),
            ),
            None => i18n::t_fmt(
                "reports_view.export_filename_range",
                &[
                    ("kind", kind.key()),
                    ("range", self.range.key()),
                    ("ext", format.extension()),
                ],
            ),
        }
    }
}

/// A time of an API answer on the clock of the report zone: the server's
/// `_local` value without offset or fraction. A server that sends none leaves
/// `value` in UTC, and says so.
pub(super) fn time_text(value: &str, local: &str) -> String {
    match DateTime::parse_from_rfc3339(local) {
        Ok(time) => time.format("%Y-%m-%d %H:%M:%S").to_string(),
        Err(_) => format::format_exact(value),
    }
}

/// Notice of a per-instance breakdown the server cut.
pub(super) fn truncation_notice(report: &api::PrincipalReport) -> Option<String> {
    report.by_instance_truncated.then(|| {
        i18n::t_fmt(
            "reports_view.truncation_notice",
            &[
                ("shown", &report.by_instance.len().to_string()),
                (
                    "total",
                    &format::format_count(report.by_instance_total),
                ),
            ],
        )
    })
}

/// The last seven days of the platform zone, to start a custom range with.
/// Before it is known, those of Tegucigalpa, which is always UTC-6.
pub(super) fn default_custom_days(now: DateTime<Utc>) -> (String, String) {
    let today = match format::zone_name() {
        Some(_) => format::local_time(now).date(),
        None => (now - chrono::Duration::hours(6)).date_naive(),
    };
    (
        date_text(today - chrono::Duration::days(6)),
        date_text(today),
    )
}

/// Days of a saved decision's range, to reopen it as a custom range. The end
/// bound is exclusive, so one at local midnight stops the day before. A server
/// without local times leaves the UTC days.
pub(super) fn decision_days(decision: &api::ReportDecision) -> Option<(String, String)> {
    let (from, to) = (decision.range_from.as_ref()?, decision.range_to.as_ref()?);
    let day = |text: &str| text.chars().take(10).collect::<String>();
    let from = day(decision.range_from_local.as_ref().unwrap_or(from));
    let to = decision
        .range_to_local
        .as_ref()
        .and_then(|local| DateTime::parse_from_rfc3339(local).ok())
        .map(|end| date_text((end - chrono::Duration::seconds(1)).date_naive()))
        .unwrap_or_else(|| day(to));
    Some((from, to))
}

/// Reason of a risk row for the given locale; an older server only sends
/// `reason`, and an empty English reason falls back to the Spanish one.
pub(super) fn reason_for_locale<'a>(
    reason: &'a str,
    reason_es: &'a str,
    lang: i18n::Lang,
) -> &'a str {
    match lang {
        i18n::Lang::Es => {
            if reason_es.is_empty() {
                reason
            } else {
                reason_es
            }
        }
        i18n::Lang::En => {
            if reason.is_empty() {
                reason_es
            } else {
                reason
            }
        }
    }
}

/// Reason of a risk row in the current desktop language.
pub(super) fn reason_text(row: &api::RiskRow) -> &str {
    reason_for_locale(&row.reason, &row.reason_es, i18n::current())
}

pub(super) fn risk_count_text(total: i64, shown: usize, limit: i64) -> String {
    let matches = if total == 1 {
        i18n::t("reports_view.match_one")
    } else {
        i18n::t("reports_view.match_many")
    };
    let rows = if shown == 1 {
        i18n::t("reports_view.row_one")
    } else {
        i18n::t("reports_view.row_many")
    };
    i18n::t_fmt(
        "reports_view.risk_count",
        &[
            ("total", &format::format_count(total)),
            ("matches", matches),
            ("shown", &shown.to_string()),
            ("rows", rows),
            ("limit", &limit.to_string()),
        ],
    )
}

impl ReportsState {
    /// The decision Delete acts on, if the list has one.
    pub(super) fn selected_decision(&self) -> Option<&api::ReportDecision> {
        self.decisions
            .as_ref()
            .and_then(|page| page.items.get(self.decision_selected))
    }

    /// Presets whose count neither is known nor comes with the selected
    /// report.
    pub(super) fn missing_risk_presets(&self) -> Vec<RiskPreset> {
        RiskPreset::ALL
            .into_iter()
            .filter(|preset| {
                *preset != self.risk_preset && !self.risk_counts.contains_key(preset.key())
            })
            .collect()
    }
}

// ---- small UI helpers ----------------------------------------------------

fn chip(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_none()
        .px(px(6.0))
        .py(px(1.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(color))
        .bg(rgb(theme().bg3))
        .text_size(px(9.5))
        .text_color(rgb(color))
        .child(text.into())
}

fn tone_color(tone: DecisionTone) -> u32 {
    match tone {
        DecisionTone::Ok => theme().success,
        DecisionTone::Warn => theme().accent,
        DecisionTone::Danger => theme().danger,
        DecisionTone::Muted => theme().muted,
    }
}

fn decision_chip(decision: Option<&api::ReportDecision>) -> AnyElement {
    match decision {
        None => chip(i18n::t("reports_view.no_decision"), theme().faint).into_any_element(),
        Some(decision) => {
            let mut text = format!(
                "{} · {}",
                status_label(&decision.status),
                non_empty(&decision.author)
            );
            if !decision.comment.is_empty() {
                text.push_str(" · ");
                text.push_str(&decision.comment);
            }
            chip(text, tone_color(status_tone(&decision.status)))
                .max_w(px(440.0))
                .truncate()
                .into_any_element()
        }
    }
}

fn scope_label(scope: &str) -> &str {
    match scope {
        "principal" => i18n::t("reports_view.scope_principal"),
        "instance" => i18n::t("reports_view.scope_instance"),
        "risk" => i18n::t("reports_view.scope_risk"),
        other => other,
    }
}

fn summary_block(title: &str, summary: &api::ReportSummary) -> Div {
    let mut categories = div().flex().flex_wrap().items_center().gap(px(10.0));
    for (key, label, count) in category_rows(&summary.by_category) {
        categories = categories.child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .child(div().flex_none().size(px(7.0)).bg(rgb(category_color(key))))
                .child(format!("{label} {}", format::format_count(count))),
        );
    }
    let seen = match (&summary.first_seen, &summary.last_seen) {
        (Some(first), Some(last)) => Some(i18n::t_fmt(
            "reports_view.seen_range",
            &[
                (
                    "first",
                    &time_text(
                        first,
                        summary.first_seen_local.as_deref().unwrap_or_default(),
                    ),
                ),
                (
                    "last",
                    &time_text(last, summary.last_seen_local.as_deref().unwrap_or_default()),
                ),
            ],
        )),
        _ => None,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(8.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(theme().line))
        .bg(rgb(theme().bg2))
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().faint))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().text))
                .child(summary_line(summary)),
        )
        .child(categories)
        .children(seen.map(|seen| {
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(seen)
        }))
}

fn top_list(title: &str, rows: &[api::ReportTop], color: u32, empty: &str) -> Div {
    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .min_w(px(170.0))
        .flex_1();
    column = column.child(
        div()
            .text_size(px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme().faint))
            .child(title.to_string()),
    );
    if rows.is_empty() {
        column = column.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .child(empty.to_string()),
        );
    }
    for row in rows.iter().take(10) {
        column = column.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .text_size(px(11.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme().text))
                        .child(row.value.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(color))
                        .child(format::format_count(row.count)),
                ),
        );
    }
    column
}

/// Axis label of a bucket as the server sent it, in the report zone: the day,
/// or the hour with its offset.
fn bucket_label(t: &str, hourly: bool) -> String {
    if !hourly {
        return t.chars().take(10).collect();
    }
    let clock: String = t.chars().take(16).collect();
    let offset: String = t.chars().skip(19).collect();
    format!("{} {offset}", clock.replace('T', " "))
}

fn series_chart(
    title: &'static str,
    points: &[api::ReportSeriesPoint],
    height: f32,
    hourly: bool,
) -> Div {
    if points.is_empty() {
        return div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(title.to_string()),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("reports_view.no_series_data")),
            );
    }
    let heights = bar_heights(points, height);
    let max = points.iter().map(|point| point.total).max().unwrap_or(0);
    let mut bars = div()
        .flex()
        .items_end()
        .gap(px(1.0))
        .h(px(height))
        // Two pixels per bucket; a long hourly series scrolls sideways.
        .min_w(px(points.len() as f32 * 2.0))
        .border_b_1()
        .border_color(rgb(theme().line2));
    for bar_height in heights {
        bars = bars.child(
            div()
                .flex_1()
                .min_w(px(1.0))
                .h(px(bar_height))
                .bg(rgb(theme().accent)),
        );
    }
    let first = points
        .first()
        .map(|point| bucket_label(&point.t, hourly))
        .unwrap_or_default();
    let last = points
        .last()
        .map(|point| bucket_label(&point.t, hourly))
        .unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(title.to_string())
                .child(i18n::t_fmt(
                    "reports_view.series_max",
                    &[("count", &format::format_count(max))],
                )),
        )
        .child(
            div()
                .id(title)
                .flex()
                .flex_col()
                .overflow_x_scroll()
                .child(bars),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .child(first)
                .child(last),
        )
}

fn trend_comparison(previous: &api::ReportPrevious) -> Div {
    let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
    row = row.child(chip(
        format!(
            "total {} · {}",
            format::format_count(previous.total),
            change_label(previous.change_percent.get("total").copied().flatten())
        ),
        theme().text,
    ));
    for (key, label) in CATEGORIES {
        let count = previous.by_category.get(key).copied().unwrap_or(0);
        let change = previous.change_percent.get(key).copied().flatten();
        let color = match change {
            Some(value) if value > 0.0 => theme().warn,
            Some(value) if value < 0.0 => theme().success,
            _ => theme().muted,
        };
        row = row.child(chip(
            format!(
                "{label} {} · {}",
                format::format_count(count),
                change_label(change)
            ),
            color,
        ));
    }
    row
}

fn preset_chip(
    preset: RiskPreset,
    active: bool,
    count: Option<i64>,
    cx: &mut Context<ControlPlane>,
) -> AnyElement {
    let label = match count {
        Some(count) => format!("{} · {}", preset.label(), format::format_count(count)),
        None => preset.label().to_string(),
    };
    let mut button = action_button(
        SharedString::from(format!("risk-preset-{}", preset.key())),
        label,
        if active {
            theme().accent
        } else {
            theme().muted
        },
    );
    if active {
        button = button
            .border_color(rgb(theme().sel_bar))
            .bg(rgb(theme().accent_soft));
    }
    button
        .on_click(cx.listener(move |this, _, _, cx| this.select_risk_preset(preset, cx)))
        .into_any_element()
}

// ---- control plane integration ------------------------------------------

type ReportJob<T> = Box<dyn FnOnce() -> Result<T, api::FetchError> + Send>;

impl ReportsState {
    pub(super) fn status_line(&self) -> String {
        i18n::t_fmt(
            "reports_view.status_line",
            &[
                ("tab", &self.tab.label().to_lowercase()),
                ("range", self.range.label()),
            ],
        )
    }
}

impl ControlPlane {
    fn report_error(error: api::FetchError) -> Option<String> {
        match error {
            api::FetchError::Unauthorized => None,
            api::FetchError::Other(message) => Some(message),
        }
    }

    /// Runs one blocking report request and applies its answer unless a newer
    /// refresh (or leaving the view) invalidated it.
    fn spawn_report_fetch<T, A>(
        &mut self,
        generation: u64,
        cx: &mut Context<Self>,
        job: ReportJob<T>,
        apply: A,
    ) where
        T: Send + 'static,
        A: FnOnce(&mut ControlPlane, Result<T, api::FetchError>) + 'static,
    {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor.spawn(async move { job() }).await;
            let _ = this.update(cx, |this, cx| {
                if this.reports.generation != generation {
                    return;
                }
                this.reports.loading = false;
                if matches!(&result, Err(api::FetchError::Unauthorized)) {
                    this.on_unauthorized();
                    return;
                }
                apply(this, result);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_reports(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let query = match self.reports.query() {
            Ok(query) => query,
            Err(message) => {
                self.reports.error = Some(message);
                cx.notify();
                return;
            }
        };
        self.reports.generation = self.reports.generation.wrapping_add(1);
        let generation = self.reports.generation;
        self.reports.loading = true;
        self.reports.error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        match self.reports.tab {
            ReportTab::User => {
                if query.principal.is_none() {
                    self.reports.loading = false;
                    self.reports.principal_report = None;
                    cx.notify();
                    return;
                }
                let job: ReportJob<api::PrincipalReport> =
                    Box::new(move || api::fetch_principal_report(&api_base, &token, &tls, &query));
                self.spawn_report_fetch(generation, cx, job, |this, result| match result {
                    Ok(report) => this.reports.principal_report = Some(report),
                    Err(error) => this.reports.error = Self::report_error(error),
                });
            }
            ReportTab::Instance => {
                let job: ReportJob<api::InstanceReport> =
                    Box::new(move || api::fetch_instance_report(&api_base, &token, &tls, &query));
                self.spawn_report_fetch(generation, cx, job, |this, result| match result {
                    Ok(report) => this.reports.instance_report = Some(report),
                    Err(error) => this.reports.error = Self::report_error(error),
                });
            }
            ReportTab::Trends => {
                if query.principal.is_some() {
                    let job: ReportJob<api::PrincipalReport> = Box::new(move || {
                        api::fetch_principal_report(&api_base, &token, &tls, &query)
                    });
                    self.spawn_report_fetch(generation, cx, job, |this, result| match result {
                        Ok(report) => this.reports.principal_report = Some(report),
                        Err(error) => this.reports.error = Self::report_error(error),
                    });
                } else {
                    let job: ReportJob<api::InstanceReport> = Box::new(move || {
                        api::fetch_instance_report(&api_base, &token, &tls, &query)
                    });
                    self.spawn_report_fetch(generation, cx, job, |this, result| match result {
                        Ok(report) => this.reports.instance_report = Some(report),
                        Err(error) => this.reports.error = Self::report_error(error),
                    });
                }
            }
            ReportTab::Risk => {
                let preset = self.reports.risk_preset;
                // One request per missing count, apart from the selected
                // report so that it never waits for them.
                for other in self.reports.missing_risk_presets() {
                    let (api_base, token, tls) = (api_base.clone(), token.clone(), tls.clone());
                    let mut query = query.clone();
                    query.preset = Some(other.key().to_string());
                    cx.spawn(async move |this, cx| {
                        let executor = cx.background_executor().clone();
                        let result = executor
                            .spawn(async move {
                                api::fetch_risk_report(&api_base, &token, &tls, &query)
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.reports.generation != generation {
                                return;
                            }
                            if let Ok(report) = result {
                                this.reports.risk_counts.insert(other.key(), report.total);
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                let job: ReportJob<api::RiskReport> =
                    Box::new(move || api::fetch_risk_report(&api_base, &token, &tls, &query));
                self.spawn_report_fetch(generation, cx, job, move |this, result| match result {
                    Ok(report) => {
                        this.reports.risk_counts.insert(preset.key(), report.total);
                        this.reports.risk_selected = 0;
                        this.reports.risk_report = Some(report);
                    }
                    Err(error) => this.reports.error = Self::report_error(error),
                });
            }
            ReportTab::Decisions => {
                let path = self.reports.decision_filter_path();
                let zone = self.reports.timezone.clone();
                let job: ReportJob<api::DecisionsPage> = Box::new(move || {
                    api::fetch_report_decisions(&api_base, &token, &tls, &path, &zone)
                });
                self.spawn_report_fetch(generation, cx, job, |this, result| match result {
                    Ok(page) => {
                        this.reports.decision_selected = 0;
                        this.reports.decisions = Some(page);
                    }
                    Err(error) => this.reports.error = Self::report_error(error),
                });
            }
        }
    }

    /// Refresh asked by the user: the preset counts are read again too.
    fn reload_reports(&mut self, cx: &mut Context<Self>) {
        self.reports.risk_counts.clear();
        self.refresh_reports(cx);
    }

    fn report_query_or_notice(&mut self, cx: &mut Context<Self>) -> Option<api::ReportQuery> {
        match self.reports.query() {
            Ok(query) => Some(query),
            Err(message) => {
                self.transient_notice(message, theme().danger, cx);
                None
            }
        }
    }

    fn set_report_range(&mut self, range: ReportRange, cx: &mut Context<Self>) {
        if self.reports.range == range {
            cx.notify();
            return;
        }
        self.reports.range = range;
        self.reports.focused = None;
        self.reports.invalidate();
        self.refresh_reports(cx);
    }

    pub(super) fn set_report_instance(&mut self, instance: Option<String>, cx: &mut Context<Self>) {
        if self.reports.instance == instance {
            cx.notify();
            return;
        }
        self.reports.instance = instance;
        self.reports.invalidate();
        self.refresh_reports(cx);
    }

    fn set_report_tab(&mut self, tab: ReportTab, cx: &mut Context<Self>) {
        if self.reports.show_schedules {
            self.reports.show_schedules = false;
            self.reports.schedules.leave();
            self.dropdown.close();
        }
        if self.reports.tab == tab {
            cx.notify();
            return;
        }
        self.reports.tab = tab;
        self.reports.focused = None;
        self.reports.risk_selected = 0;
        self.reports.decision_selected = 0;
        self.refresh_reports(cx);
    }

    fn select_risk_preset(&mut self, preset: RiskPreset, cx: &mut Context<Self>) {
        self.reports.focused = None;
        if self.reports.risk_preset != preset {
            self.reports.risk_preset = preset;
            self.reports.risk_report = None;
            self.reports.risk_selected = 0;
        }
        self.refresh_reports(cx);
    }

    fn reports_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.reports.row_count();
        if len == 0 {
            return;
        }
        let current = self.reports.selected().min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        self.reports.set_selected(next);
        self.scroll[View::Reports.index()].scroll_to_item(next);
        cx.notify();
    }

    fn open_report_audit(
        &mut self,
        principal: Option<&str>,
        instance: Option<&str>,
        range: Option<&api::ReportRange>,
        cx: &mut Context<Self>,
    ) {
        let mut filters = Filters::cleared();
        filters.principal = principal
            .map(str::trim)
            .filter(|value| !value.is_empty() && !value.contains('*') && !value.contains('?'))
            .map(str::to_string);
        filters.instance = instance
            .map(str::to_string)
            .filter(|value| !value.is_empty());
        filters.window = range.map(|range| (range.from.clone(), range.to.clone()));
        self.open_audit(filters, None, cx);
    }

    pub(super) fn activate_report_row(&mut self, cx: &mut Context<Self>) {
        match self.reports.tab {
            ReportTab::User => {
                let principal = self.reports.principal.trim().to_string();
                let instance = self.reports.instance.clone();
                let range = self
                    .reports
                    .principal_report
                    .as_ref()
                    .map(|report| report.range.clone());
                self.open_report_audit(
                    (!principal.is_empty()).then_some(principal.as_str()),
                    instance.as_deref(),
                    range.as_ref(),
                    cx,
                );
            }
            ReportTab::Instance | ReportTab::Trends => {
                let instance = self.reports.instance.clone();
                let range = self
                    .reports
                    .instance_report
                    .as_ref()
                    .map(|report| report.range.clone());
                self.open_report_audit(None, instance.as_deref(), range.as_ref(), cx);
            }
            ReportTab::Risk => {
                let row = self
                    .reports
                    .risk_report
                    .as_ref()
                    .and_then(|report| report.rows.get(self.reports.risk_selected))
                    .cloned();
                let Some(row) = row else {
                    return;
                };
                let range = self
                    .reports
                    .risk_report
                    .as_ref()
                    .map(|report| report.range.clone());
                self.open_report_audit(
                    Some(&row.principal),
                    Some(&row.instance_id),
                    range.as_ref(),
                    cx,
                );
            }
            ReportTab::Decisions => {
                let decision = self
                    .reports
                    .decisions
                    .as_ref()
                    .and_then(|page| page.items.get(self.reports.decision_selected))
                    .cloned();
                if let Some(decision) = decision {
                    self.jump_to_decision_report(&decision, cx);
                }
            }
        }
    }

    fn jump_to_decision_report(&mut self, decision: &api::ReportDecision, cx: &mut Context<Self>) {
        match decision.scope.as_str() {
            "principal" => {
                self.reports.tab = ReportTab::User;
                self.reports.principal = decision.subject.clone();
                self.reports.principal_draft = decision.subject.clone();
                self.reports.principal_draft_edit = EditState::default();
            }
            "instance" => {
                self.reports.tab = ReportTab::Instance;
                self.reports.instance = (decision.subject != "*").then(|| decision.subject.clone());
            }
            "risk" => {
                self.reports.tab = ReportTab::Risk;
                self.reports.risk_preset = RiskPreset::from_key(&decision.subject);
            }
            _ => {}
        }
        if let Some((from, to)) = decision_days(decision) {
            self.reports.range = ReportRange::Custom;
            self.reports.custom_from = from;
            self.reports.custom_to = to;
        }
        self.reports.invalidate();
        self.refresh_reports(cx);
    }

    fn open_decision_form_for(
        &mut self,
        scope: &str,
        subject: &str,
        range: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        if subject.trim().is_empty() {
            self.transient_notice(
                i18n::t("reports_view.choose_subject"),
                theme().warn,
                cx,
            );
            return;
        }
        let latest = match scope {
            "principal" => self
                .reports
                .principal_report
                .as_ref()
                .and_then(|report| report.latest_decision.clone()),
            "instance" => self
                .reports
                .instance_report
                .as_ref()
                .and_then(|report| report.latest_decision.clone()),
            "risk" => self
                .reports
                .risk_report
                .as_ref()
                .and_then(|report| report.latest_decision.clone()),
            _ => None,
        };
        let range = range
            .as_ref()
            .map(|(from, to)| (from.as_str(), to.as_str()));
        self.reports.decision_form =
            Some(DecisionForm::new(scope, subject, range, latest.as_ref()));
        cx.notify();
    }

    fn open_decision_form(&mut self, cx: &mut Context<Self>) {
        let (scope, subject, range) = match self.reports.tab {
            ReportTab::User => {
                let range = self
                    .reports
                    .principal_report
                    .as_ref()
                    .map(|report| (report.range.from.clone(), report.range.to.clone()));
                (
                    "principal".to_string(),
                    self.reports.principal.trim().to_string(),
                    range,
                )
            }
            ReportTab::Instance | ReportTab::Trends => {
                let range = self
                    .reports
                    .instance_report
                    .as_ref()
                    .map(|report| (report.range.from.clone(), report.range.to.clone()));
                (
                    "instance".to_string(),
                    self.reports
                        .instance
                        .clone()
                        .unwrap_or_else(|| "*".to_string()),
                    range,
                )
            }
            ReportTab::Risk => {
                let range = self
                    .reports
                    .risk_report
                    .as_ref()
                    .map(|report| (report.range.from.clone(), report.range.to.clone()));
                (
                    "risk".to_string(),
                    self.reports.risk_preset.key().to_string(),
                    range,
                )
            }
            ReportTab::Decisions => match self
                .reports
                .decisions
                .as_ref()
                .and_then(|page| page.items.get(self.reports.decision_selected))
            {
                Some(decision) => (
                    decision.scope.clone(),
                    decision.subject.clone(),
                    match (&decision.range_from, &decision.range_to) {
                        (Some(from), Some(to)) => Some((from.clone(), to.clone())),
                        _ => None,
                    },
                ),
                None => ("principal".to_string(), String::new(), None),
            },
        };
        self.open_decision_form_for(&scope, &subject, range, cx);
    }

    fn set_decision_status(&mut self, status: DecisionStatus, cx: &mut Context<Self>) {
        if let Some(form) = self.reports.decision_form.as_mut() {
            form.status = status;
            form.error = None;
            cx.notify();
        }
    }

    fn submit_decision(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.reports.decision_form.as_ref() else {
            return;
        };
        if form.submitting {
            return;
        }
        let body = match form.body() {
            Ok(body) => body,
            Err(message) => {
                if let Some(form) = self.reports.decision_form.as_mut() {
                    form.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            return;
        };
        if let Some(form) = self.reports.decision_form.as_mut() {
            form.submitting = true;
            form.error = None;
        }
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::create_report_decision(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.reports.decision_form = None;
                        this.set_notice(i18n::t("reports_view.decision_saved"), theme().success, cx);
                        this.refresh_reports(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        if let Some(form) = this.reports.decision_form.as_mut() {
                            form.submitting = false;
                            form.error = Some(message);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_selected_decision(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let decision = self
            .reports
            .decisions
            .as_ref()
            .and_then(|page| page.items.get(self.reports.decision_selected))
            .cloned();
        let Some(decision) = decision else {
            return;
        };
        let Some(token) = self.token.clone() else {
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let id = decision.id.clone();
        // Deleting the only row of a later page goes back one page.
        let last_of_page = self
            .reports
            .decisions
            .as_ref()
            .is_some_and(|page| page.items.len() == 1);
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::delete_report_decision(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if last_of_page {
                            this.reports.decision_offset =
                                this.reports.decision_offset.saturating_sub(DECISIONS_LIMIT);
                        }
                        this.set_notice(i18n::t("reports_view.decision_deleted"), theme().success, cx);
                        this.refresh_reports(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => this.set_notice(message, theme().danger, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_report(&mut self, format: api::ReportFormat, cx: &mut Context<Self>) {
        let Some(kind) = self.reports.export_kind() else {
            return;
        };
        let Some(query) = self.report_query_or_notice(cx) else {
            return;
        };
        if kind == api::ReportKind::Principal && query.principal.is_none() {
            self.transient_notice(
                i18n::t("reports_view.search_before_export"),
                theme().warn,
                cx,
            );
            return;
        }
        let filename = self.reports.export_name(kind, format);
        let path = query.export_path(kind, format);
        self.open_save_chooser(filename, PendingSave::ReportExport { path }, cx);
    }

    pub(super) fn start_report_export(
        &mut self,
        report_path: String,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        self.set_notice(i18n::t("reports_view.downloading"), theme().accent, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let download = api::fetch_report_export(&api_base, &token, &tls, &report_path)?;
                    api::save_to_path(&path, &download.bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(path) => this.set_notice(
                        i18n::t_fmt(
                            "reports_view.report_saved",
                            &[("path", &path.display().to_string())],
                        ),
                        theme().success,
                        cx,
                    ),
                    Err(message) if message == api::unauthorized_message() => this.on_unauthorized(),
                    Err(message) => this.set_notice(message, theme().danger, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn reports_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let pressed = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return false;
        }
        if self.reports.show_schedules {
            return self.report_schedules_key(event, cx);
        }
        if self.reports.decision_form.is_some() {
            return self.decision_form_key(pressed, cx);
        }
        if let Some(slot) = self.reports.focused {
            match pressed {
                "escape" => {
                    self.reports.focused = None;
                    if matches!(slot, FIELD_FROM | FIELD_TO) {
                        cx.notify();
                    } else {
                        self.reports.clear_field(slot);
                        self.refresh_reports(cx);
                    }
                }
                "enter" if !event.is_held => {
                    self.reports.apply_field(slot);
                    self.reports.focused = None;
                    self.refresh_reports(cx);
                }
                "tab" => {
                    self.reports.focused = None;
                    self.set_report_tab(self.reports.tab.next(), cx);
                }
                _ => {}
            }
            // Typed text goes through the input handler; no global shortcut
            // acts behind a focused report field.
            return true;
        }
        match pressed {
            "tab" if self.reports.tab == ReportTab::User => {
                self.reports.focused = Some(FIELD_PRINCIPAL);
                cx.notify();
            }
            "tab" => {
                if self.reports.tab == ReportTab::Decisions {
                    self.show_report_schedules(cx);
                } else {
                    self.set_report_tab(self.reports.tab.next(), cx);
                }
            }
            "t" => self.set_report_range(self.reports.range.next(), cx),
            "i" => self.toggle_picker(Picker::ReportInstance, cx),
            "/" => {
                self.reports.tab = ReportTab::User;
                self.reports.focused = Some(FIELD_PRINCIPAL);
                cx.notify();
            }
            "j" | "down" => self.reports_move_selection(1, cx),
            "k" | "up" => self.reports_move_selection(-1, cx),
            "enter" if !event.is_held => self.activate_report_row(cx),
            "r" => self.reload_reports(cx),
            "c" => self.export_report(api::ReportFormat::Csv, cx),
            "p" => self.export_report(api::ReportFormat::Pdf, cx),
            "n" if self.reports.tab == ReportTab::Decisions => self.open_decision_form(cx),
            "d" if self.reports.tab == ReportTab::Decisions => self.delete_selected_decision(cx),
            "x" if self.reports.tab == ReportTab::Decisions => {
                self.reports.decision_pending = !self.reports.decision_pending;
                self.reports.decision_status = None;
                self.reports.filter_decisions_changed();
                self.refresh_reports(cx);
            }
            "s" if self.reports.tab == ReportTab::Decisions => {
                self.reports.decision_status = match self.reports.decision_status {
                    None => Some(DecisionStatus::Revisado),
                    Some(status) => {
                        let next = status.next();
                        (next != DecisionStatus::Revisado).then_some(next)
                    }
                };
                self.reports.decision_pending = false;
                self.reports.filter_decisions_changed();
                self.refresh_reports(cx);
            }
            "o" if self.reports.tab == ReportTab::Decisions => {
                self.reports.decision_scope = match self.reports.decision_scope {
                    None => Some("principal"),
                    Some("principal") => Some("instance"),
                    Some("instance") => Some("risk"),
                    Some(_) => None,
                };
                self.reports.filter_decisions_changed();
                self.refresh_reports(cx);
            }
            "escape" => {
                self.reports.focused = None;
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    fn decision_form_key(&mut self, pressed: &str, cx: &mut Context<Self>) -> bool {
        match pressed {
            "escape" => {
                self.reports.decision_form = None;
                cx.notify();
                true
            }
            "tab" => {
                if let Some(form) = self.reports.decision_form.as_mut() {
                    form.toggle_active();
                }
                cx.notify();
                true
            }
            "left" | "right" => {
                if let Some(form) = self.reports.decision_form.as_mut() {
                    if form.active == DecisionField::Status {
                        form.status = form.status.next();
                    }
                }
                cx.notify();
                true
            }
            "enter" => {
                self.submit_decision(cx);
                true
            }
            _ => {
                // Editing keys of the comment field were already handled by
                // `text_field_key`; swallow the rest so no global shortcut runs.
                true
            }
        }
    }
}

// ---- rendering -----------------------------------------------------------

impl ControlPlane {
    pub(super) fn render_reports(&self, _now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let show_schedules = self.reports.show_schedules;
        let header = if show_schedules {
            view_header(
                i18n::t("reports_view.title"),
                i18n::t_fmt(
                    "reports_view.header_subtitle_schedules",
                    &[("zone", &format::zone_label())],
                ),
                i18n::t("reports_view.hint_schedules"),
            )
        } else {
            view_header(
                i18n::t("reports_view.title"),
                i18n::t_fmt(
                    "reports_view.header_subtitle",
                    &[
                        ("range", self.reports.range.label()),
                        (
                            "instance",
                            self.reports
                                .instance
                                .as_deref()
                                .unwrap_or_else(|| i18n::t("reports_view.all_instances_short")),
                        ),
                        ("tab", self.reports.tab.label()),
                    ],
                ),
                i18n::t("reports_view.hint"),
            )
        };
        let content = if show_schedules {
            self.report_body(self.render_report_schedules_content(cx))
        } else {
            match self.reports.tab {
                ReportTab::User => self.render_principal_tab(cx),
                ReportTab::Instance => self.render_instance_tab(cx),
                ReportTab::Risk => self.render_risk_tab(cx),
                ReportTab::Trends => self.render_trends_tab(),
                ReportTab::Decisions => self.render_decisions_tab(cx),
            }
        };
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header);
        if !show_schedules {
            root = root.child(self.render_range_bar(cx));
        }
        root = root.child(self.render_report_tabs(cx));
        if !show_schedules {
            root = root
                .children(self.render_period())
                .children(self.render_export_row(cx))
                .children(self.reports.error.as_ref().map(|error| {
                    div()
                        .py(px(4.0))
                        .text_size(px(10.5))
                        .text_color(rgb(theme().danger))
                        .child(error.clone())
                }));
        }
        root.child(content)
    }

    /// A text field of the view in the console's input box; a click anywhere on
    /// it focuses it, Enter applies it and Esc clears it.
    fn report_field(
        &self,
        slot: usize,
        id: &'static str,
        label: &'static str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focused = self.reports.focused == Some(slot);
        let field = self.text_field(FieldId::Report(slot), placeholder, cx);
        input_box(id, label, focused, field)
            .cursor_text()
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.reports.focused = Some(slot);
                cx.notify();
            }))
    }

    fn field_with_help(field: Stateful<Div>, help: &'static str) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(field)
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child(help),
            )
    }

    /// Bounds the server resolved for the report on screen. This line names
    /// the zone of every time of the view, except in a custom range, whose day
    /// fields are already labelled with it.
    fn render_period(&self) -> Option<Div> {
        let custom = self.reports.range == ReportRange::Custom;
        let zone = &self.reports.timezone;
        let text = if self.reports.tab == ReportTab::Decisions {
            (!custom)
                .then(|| i18n::t_fmt("reports_view.hours_in_zone", &[("zone", zone)]))?
        } else {
            match (self.reports.query(), self.reports.shown_range()) {
                (Err(message), _) => message,
                (Ok(_), None) => (!custom)
                    .then(|| i18n::t_fmt("reports_view.zone_short", &[("zone", zone)]))?,
                (Ok(_), Some(range)) => {
                    let mut text = i18n::t_fmt(
                        "reports_view.period",
                        &[
                            (
                                "from",
                                &time_text(&range.from, &range.from_local),
                            ),
                            ("to", &time_text(&range.to, &range.to_local)),
                        ],
                    );
                    if !custom {
                        text.push_str(&i18n::t_fmt(
                            "reports_view.zone_suffix",
                            &[("zone", zone)],
                        ));
                    }
                    text
                }
            }
        };
        Some(
            div()
                .py(px(2.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .child(text),
        )
    }

    fn render_range_bar(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .py(px(6.0));
        for range in ReportRange::ALL {
            let active = self.reports.range == range;
            let mut button = action_button(
                SharedString::from(format!("report-range-{}", range.key())),
                range.label(),
                if active {
                    theme().accent
                } else {
                    theme().muted
                },
            );
            if active {
                button = button
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().accent_soft));
            }
            row = row.child(
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.set_report_range(range, cx))),
            );
        }
        if self.reports.range == ReportRange::Custom {
            row = row
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().text))
                        .child(i18n::t_fmt(
                            "reports_view.days_in_zone",
                            &[("zone", &self.reports.timezone)],
                        )),
                )
                .child(
                    self.report_field(
                        FIELD_FROM,
                        "report-from",
                        i18n::t("reports_view.field_from"),
                        i18n::t("reports_view.date_placeholder"),
                        cx,
                    )
                    .w(px(150.0)),
                )
                .child(
                    self.report_field(
                        FIELD_TO,
                        "report-to",
                        i18n::t("reports_view.field_to"),
                        i18n::t("reports_view.date_placeholder"),
                        cx,
                    )
                    .w(px(150.0)),
                );
        }
        row = row.child(Self::field_with_help(
            self.report_field(
                FIELD_TIMEZONE,
                "report-timezone",
                i18n::t("reports_view.field_timezone"),
                i18n::t("reports_view.timezone_placeholder"),
                cx,
            )
            .w(px(250.0)),
            i18n::t("reports_view.timezone_help"),
        ));
        row.child(
            self.render_filter_control(
                "report-instance",
                i18n::t("reports_view.field_instance"),
                self.reports
                    .instance
                    .clone()
                    .unwrap_or_else(|| i18n::t("reports_view.all_instances").to_string()),
                Picker::ReportInstance,
                self.reports.instance.is_some(),
                cx,
            ),
        )
        .child(
            action_button(
                "report-refresh",
                i18n::t("reports_view.refresh"),
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| this.reload_reports(cx))),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(if self.reports.loading {
                    i18n::t("reports_view.loading_short")
                } else {
                    ""
                }),
        )
    }

    fn render_report_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.0))
            .border_b_1()
            .border_color(rgb(theme().line));
        for tab in ReportTab::ALL {
            let active = !self.reports.show_schedules && self.reports.tab == tab;
            row = row.child(
                div()
                    .id(SharedString::from(format!("report-tab-{:?}", tab)))
                    .flex_none()
                    .px(px(8.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .border_b_2()
                    .border_color(if active {
                        rgb(theme().sel_bar)
                    } else {
                        rgb(theme().bg2)
                    })
                    .text_color(rgb(if active { theme().text } else { theme().muted }))
                    .hover(|style| style.text_color(rgb(theme().text)))
                    .child(tab.label())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_report_tab(tab, cx))),
            );
        }
        let active = self.reports.show_schedules;
        row.child(
            div()
                .id("report-tab-schedules")
                .flex_none()
                .px(px(8.0))
                .py(px(5.0))
                .cursor_pointer()
                .text_size(px(11.0))
                .border_b_2()
                .border_color(if active {
                    rgb(theme().sel_bar)
                } else {
                    rgb(theme().bg2)
                })
                .text_color(rgb(if active { theme().text } else { theme().muted }))
                .hover(|style| style.text_color(rgb(theme().text)))
                .child(i18n::t("reports_view.tab_schedules"))
                .on_click(cx.listener(|this, _, _, cx| this.show_report_schedules(cx))),
        )
    }

    fn render_export_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let kind = self.reports.export_kind()?;
        // Say so when the tab exports another report than its own.
        let replaced = self.reports.tab.export_kind() != Some(kind);
        let suffix = if replaced {
            i18n::t("reports_view.user_report_suffix")
        } else {
            ""
        };
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .py(px(4.0));
        for format in api::ReportFormat::ALL {
            row = row.child(
                action_button(
                    SharedString::from(format!("report-export-{}", format.key())),
                    i18n::t_fmt(
                        "reports_view.export",
                        &[("format", format.label()), ("suffix", suffix)],
                    ),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.export_report(format, cx))),
            );
        }
        let hint = if replaced {
            i18n::t("reports_view.export_user_trends").to_string()
        } else {
            i18n::t_fmt(
                "reports_view.export_kind",
                &[("kind", &kind.label().to_lowercase())],
            )
        };
        row = row.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(hint),
        );
        Some(row)
    }

    fn decision_strip(
        &self,
        decision: Option<&api::ReportDecision>,
        scope: &str,
        subject: &str,
        range: Option<(&str, &str)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().items_center().gap(px(8.0)).py(px(4.0));
        row = row.child(decision_chip(decision));
        if self.active_admin() {
            let scope = scope.to_string();
            let subject = subject.to_string();
            let range = range.map(|(from, to)| (from.to_string(), to.to_string()));
            row = row.child(
                action_button("report-decide", i18n::t("reports_view.decide"), theme().text).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_decision_form_for(&scope, &subject, range.clone(), cx);
                    },
                )),
            );
        }
        row
    }

    fn report_body(&self, content: Div) -> Div {
        div().flex().flex_col().flex_1().min_h_0().child(
            div()
                .id("report-body")
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll[View::Reports.index()])
                .child(content),
        )
    }

    fn render_principal_tab(&self, cx: &mut Context<Self>) -> Div {
        let applied = normalize_principal(&self.reports.principal);
        let mut help = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child(principal_help()),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("reports_view.enter_clears")),
            );
        if let Some(applied) = applied.as_deref() {
            help = help.child(chip(principal_chip_text(applied), theme().accent));
        }
        let search = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .py(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        self.report_field(
                            FIELD_PRINCIPAL,
                            "report-principal",
                            i18n::t("reports_view.field_user"),
                            principal_placeholder(),
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        action_button(
                            "report-principal-run",
                            i18n::t("reports_view.search"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                                this.reports.apply_principal();
                                this.refresh_reports(cx);
                            }),
                        ),
                    )
                    .child(
                        action_button(
                            "report-principal-audit",
                            i18n::t("reports_view.view_in_log"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.activate_report_row(cx))),
                    ),
            )
            .child(help);
        let mut column = div().flex().flex_col().gap(px(6.0)).child(search);
        if applied.is_none() {
            return column.child(empty_state(principal_empty_title(), principal_help()));
        }
        if let Some(report) = &self.reports.principal_report {
            let range = (report.range.from.as_str(), report.range.to.as_str());
            column = column
                .child(self.decision_strip(
                    report.latest_decision.as_ref(),
                    "principal",
                    &report.principal,
                    Some(range),
                    cx,
                ))
                .child(summary_block(
                    i18n::t("reports_view.summary_user"),
                    &report.summary,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(top_list(
                            i18n::t("reports_view.top_actions"),
                            &report.top_actions,
                            theme().login,
                            i18n::t("reports_view.no_actions"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_objects"),
                            &report.top_objects,
                            theme().ddl,
                            i18n::t("reports_view.no_objects"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_databases"),
                            &report.top_databases,
                            theme().dml,
                            i18n::t("reports_view.no_databases"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_client_hosts"),
                            &report.top_client_hosts,
                            theme().permission,
                            i18n::t("reports_view.no_hosts"),
                        )),
                )
                .child(series_chart(
                    i18n::t("reports_view.trend_by_day"),
                    &report.trends.day,
                    90.0,
                    false,
                ));
            if !report.by_instance.is_empty() {
                let mut rows = div().flex().flex_col().gap(px(1.0));
                for instance in &report.by_instance {
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .text_size(px(11.0))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(180.0))
                                    .truncate()
                                    .text_color(rgb(theme().text))
                                    .child(instance.instance_id.clone()),
                            )
                            .child(div().flex_1().text_color(rgb(theme().muted)).child(
                                i18n::t_fmt(
                                    "reports_view.instance_events_line",
                                    &[
                                        ("events", &format::format_count(instance.events)),
                                        ("failed", &format::format_count(instance.failed)),
                                    ],
                                ),
                            )),
                    );
                }
                column = column.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme().faint))
                                .child(i18n::t("reports_view.by_instance")),
                        )
                        .children(truncation_notice(report).map(|notice| {
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().warn))
                                .child(notice)
                        }))
                        .child(rows),
                );
            }
        } else if self.reports.loading {
            column = column.child(empty_state(
                i18n::t("reports_view.loading_report"),
                i18n::t("reports_view.querying_control_plane"),
            ));
        }
        self.report_body(column)
    }

    fn render_instance_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap(px(6.0));
        if let Some(report) = &self.reports.instance_report {
            let range = (report.range.from.as_str(), report.range.to.as_str());
            let subject = if report.instance.is_empty() {
                "*"
            } else {
                report.instance.as_str()
            };
            column = column
                .child(self.decision_strip(
                    report.latest_decision.as_ref(),
                    "instance",
                    subject,
                    Some(range),
                    cx,
                ))
                .child(summary_block(
                    i18n::t("reports_view.summary_instance"),
                    &report.summary,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(top_list(
                            i18n::t("reports_view.top_users"),
                            &report.top_principals,
                            theme().login,
                            i18n::t("reports_view.no_data"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_objects"),
                            &report.top_objects,
                            theme().ddl,
                            i18n::t("reports_view.no_data"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_failed_users"),
                            &report.top_failed_principals,
                            theme().danger,
                            i18n::t("reports_view.no_failures"),
                        ))
                        .child(top_list(
                            i18n::t("reports_view.top_failed_actions"),
                            &report.top_failed_actions,
                            theme().danger,
                            i18n::t("reports_view.no_failures"),
                        )),
                )
                .child(series_chart(
                    i18n::t("reports_view.trend_by_day"),
                    &report.trends.day,
                    90.0,
                    false,
                ));
        } else if self.reports.loading {
            column = column.child(empty_state(
                i18n::t("reports_view.loading_report"),
                i18n::t("reports_view.querying_control_plane"),
            ));
        } else {
            column = column.child(empty_state(
                i18n::t("reports_view.no_report"),
                i18n::t("reports_view.no_report_detail"),
            ));
        }
        self.report_body(column)
    }

    fn render_risk_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut presets = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .py(px(6.0));
        for preset in RiskPreset::ALL {
            presets = presets.child(preset_chip(
                preset,
                self.reports.risk_preset == preset,
                self.reports.risk_counts.get(preset.key()).copied(),
                cx,
            ));
        }
        let mut column = div().flex().flex_col().gap(px(4.0)).child(presets);
        if self.reports.risk_preset == RiskPreset::DdlByNonDba {
            column = column.child(Self::field_with_help(
                self.report_field(
                    FIELD_DBA,
                    "report-dba",
                    i18n::t("reports_view.field_dba_users"),
                    i18n::t("reports_view.dba_placeholder"),
                    cx,
                )
                .w(px(340.0)),
                i18n::t("reports_view.dba_help"),
            ));
        }
        if let Some(report) = &self.reports.risk_report {
            let range = (report.range.from.as_str(), report.range.to.as_str());
            column = column
                .child(self.decision_strip(
                    report.latest_decision.as_ref(),
                    "risk",
                    &report.preset,
                    Some(range),
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .child(risk_count_text(
                            report.total,
                            report.rows.len(),
                            report.limit,
                        )),
                );
            if report.rows.is_empty() {
                column = column.child(empty_state(
                    i18n::t("reports_view.no_matches"),
                    i18n::t("reports_view.no_matches_detail"),
                ));
            } else {
                let mut rows = div().flex().flex_col();
                for (index, row) in report.rows.iter().enumerate() {
                    rows = rows.child(self.render_risk_row(index, row, cx));
                }
                column = column.child(rows);
            }
        } else if self.reports.loading {
            column = column.child(empty_state(
                i18n::t("reports_view.loading_preset"),
                i18n::t("reports_view.loading_preset_detail"),
            ));
        }
        self.report_body(column)
    }

    fn render_risk_row(
        &self,
        index: usize,
        row: &api::RiskRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = index == self.reports.risk_selected;
        // Two wrapping lines, so nothing is cut in a narrow window.
        let line = || div().flex().flex_wrap().gap_x(px(10.0));
        let field = |label: &str, value: &str| {
            div()
                .min_w_0()
                .child(format!("{label}: {}", non_empty(value)))
        };
        div()
            .id(SharedString::from(format!("risk-row-{index}")))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(4.0))
            .py(px(3.0))
            .cursor_pointer()
            .bg(rgb(if selected {
                theme().selection
            } else {
                theme().bg
            }))
            .border_b_1()
            .border_color(rgb(theme().line))
            .hover(|style| style.bg(rgb(theme().hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.reports.risk_selected = index;
                this.scroll[View::Reports.index()].scroll_to_item(index);
                cx.notify();
            }))
            .child(
                line()
                    .text_size(px(11.0))
                    .child(
                        div()
                            .text_color(rgb(theme().muted))
                            .child(time_text(&row.occurred_at, &row.occurred_at_local)),
                    )
                    .child(field(i18n::t("reports_view.risk_field_instance"), &row.instance_id))
                    .child(field(i18n::t("reports_view.risk_field_user"), &row.principal))
                    .child(field(i18n::t("reports_view.risk_field_action"), &row.action)),
            )
            .child(
                line()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(field(i18n::t("reports_view.risk_field_host"), &row.client_host))
                    .child(field(i18n::t("reports_view.risk_field_object"), &row.object_name))
                    .child(field(i18n::t("reports_view.risk_field_reason"), reason_text(row))),
            )
            .into_any_element()
    }

    fn render_trends_tab(&self) -> Div {
        let previous = self.reports.shown_range().map(|range| {
            format!(
                "{} → {}",
                time_text(&range.previous_from, &range.previous_from_local),
                time_text(&range.previous_to, &range.previous_to_local)
            )
        });
        match self.reports.shown_trends() {
            Some(trends) => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .py(px(6.0))
                .child(series_chart(
                    i18n::t("reports_view.trend_day"),
                    &trends.day,
                    90.0,
                    false,
                ))
                .child(series_chart(
                    i18n::t("reports_view.trend_hour"),
                    &trends.hour,
                    70.0,
                    true,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme().faint))
                                .child(i18n::t_fmt(
                                    "reports_view.comparison_title",
                                    &[(
                                        "count",
                                        &format::format_count(trends.previous.total),
                                    )],
                                )),
                        )
                        .children(previous.map(|previous| {
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().faint))
                                .child(previous)
                        }))
                        .child(trend_comparison(&trends.previous)),
                ),
            None => empty_state(
                i18n::t("reports_view.no_trends"),
                i18n::t("reports_view.no_trends_detail"),
            ),
        }
    }

    fn render_decisions_tab(&self, cx: &mut Context<Self>) -> Div {
        let mut filters = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .py(px(6.0));
        let scope = self
            .reports
            .decision_scope
            .map(scope_label)
            .unwrap_or_else(|| i18n::t("reports_view.decisions_all"));
        filters = filters.child(
            action_button(
                "decision-scope",
                i18n::t_fmt("reports_view.decisions_scope", &[("scope", scope)]),
                theme().text,
            )
            .on_click(
                cx.listener(|this, _, _, cx| {
                    this.reports.decision_scope = match this.reports.decision_scope {
                        None => Some("principal"),
                        Some("principal") => Some("instance"),
                        Some("instance") => Some("risk"),
                        Some(_) => None,
                    };
                    this.reports.filter_decisions_changed();
                    this.refresh_reports(cx);
                }),
            ),
        );
        let status = self
            .reports
            .decision_status
            .map(DecisionStatus::label)
            .unwrap_or_else(|| i18n::t("reports_view.decisions_all"));
        filters = filters.child(
            action_button(
                "decision-status",
                i18n::t_fmt("reports_view.decisions_status", &[("status", status)]),
                theme().text,
            )
            .on_click(
                cx.listener(|this, _, _, cx| {
                    this.reports.decision_status = match this.reports.decision_status {
                        None => Some(DecisionStatus::Revisado),
                        Some(status) => {
                            let next = status.next();
                            (next != DecisionStatus::Revisado).then_some(next)
                        }
                    };
                    this.reports.decision_pending = false;
                    this.reports.filter_decisions_changed();
                    this.refresh_reports(cx);
                }),
            ),
        );
        filters = filters.child(
            action_button(
                "decision-pending",
                if self.reports.decision_pending {
                    i18n::t("reports_view.decisions_pending_only")
                } else {
                    i18n::t("reports_view.decisions_all_pending")
                },
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.reports.decision_pending = !this.reports.decision_pending;
                this.reports.decision_status = None;
                this.reports.filter_decisions_changed();
                this.refresh_reports(cx);
            })),
        );
        if self.active_admin() {
            filters = filters.child(
                action_button(
                    "decision-new",
                    i18n::t("reports_view.new_decision"),
                    theme().accent,
                )
                    .on_click(cx.listener(|this, _, _, cx| this.open_decision_form(cx))),
            );
            if self.reports.selected_decision().is_some() {
                filters = filters.child(
                    action_button(
                        "decision-delete",
                        i18n::t("reports_view.delete_decision"),
                        theme().danger,
                    )
                        .on_click(cx.listener(|this, _, _, cx| this.delete_selected_decision(cx))),
                );
            }
        }
        let subject = Self::field_with_help(
            self.report_field(
                FIELD_SUBJECT,
                "report-subject",
                i18n::t("reports_view.field_subject"),
                i18n::t("reports_view.subject_placeholder"),
                cx,
            )
            .w(px(300.0)),
            i18n::t("reports_view.enter_clears"),
        );
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(filters)
            .child(subject);
        if let Some(form) = &self.reports.decision_form {
            column = column.child(self.render_decision_form(form, cx));
        }
        if let Some(page) = &self.reports.decisions {
            column = column.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t_fmt(
                        "reports_view.decisions_count",
                        &[
                            ("total", &format::format_count(page.total)),
                            ("shown", &page.items.len().to_string()),
                        ],
                    )),
            );
            if page.items.is_empty() {
                column = column.child(empty_state(
                    i18n::t("reports_view.no_decisions"),
                    i18n::t("reports_view.no_decisions_detail"),
                ));
            } else {
                let mut rows = div().flex().flex_col().gap(px(1.0));
                for (index, decision) in page.items.iter().enumerate() {
                    rows = rows.child(self.render_decision_row(index, decision, cx));
                }
                column = column.child(rows);
            }
            let pages = (page.total.max(0) as usize)
                .div_ceil(DECISIONS_LIMIT)
                .max(1);
            let number = self.reports.decision_offset / DECISIONS_LIMIT + 1;
            let turn = |id: &'static str, label: &'static str, forward: bool, enabled: bool| {
                let color = if enabled { theme().text } else { theme().faint };
                action_button(id, label, color).on_click(cx.listener(move |this, _, _, cx| {
                    if this.reports.page_decisions(forward) {
                        this.refresh_reports(cx);
                    }
                }))
            };
            column = column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .py(px(4.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(i18n::t_fmt(
                                "reports_view.page_number",
                                &[
                                    ("number", &number.to_string()),
                                    ("pages", &pages.to_string()),
                                ],
                            )),
                    )
                    .child(turn(
                        "decision-prev",
                        i18n::t("reports_view.previous"),
                        false,
                        number > 1,
                    ))
                    .child(turn(
                        "decision-next",
                        i18n::t("reports_view.next"),
                        true,
                        number < pages,
                    )),
            );
        } else if self.reports.loading {
            column = column.child(empty_state(
                i18n::t("reports_view.loading_decisions"),
                i18n::t("reports_view.querying_control_plane"),
            ));
        }
        self.report_body(column)
    }

    fn render_decision_row(
        &self,
        index: usize,
        decision: &api::ReportDecision,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = index == self.reports.decision_selected;
        div()
            .id(SharedString::from(format!("decision-row-{index}")))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(px(4.0))
            .py(px(3.0))
            .cursor_pointer()
            .bg(rgb(if selected {
                theme().selection
            } else {
                theme().bg
            }))
            .border_b_1()
            .border_color(rgb(theme().line))
            .hover(|style| style.bg(rgb(theme().hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.reports.decision_selected = index;
                cx.notify();
            }))
            .child(decision_chip(Some(decision)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .child(format!(
                        "{} · {}",
                        scope_label(&decision.scope),
                        decision.subject
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(time_text(&decision.created_at, &decision.created_at_local)),
            )
            .into_any_element()
    }

    fn render_decision_form(&self, form: &DecisionForm, cx: &mut Context<Self>) -> Div {
        let mut status_row = div().flex().items_center().gap(px(4.0));
        for status in DecisionStatus::ALL {
            let active = form.status == status;
            let mut button = action_button(
                SharedString::from(format!("decision-status-{}", status.key())),
                status.label(),
                if active {
                    theme().accent
                } else {
                    theme().muted
                },
            );
            if active {
                button = button
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().accent_soft));
            }
            status_row = status_row.child(button.on_click(cx.listener(move |this, _, _, cx| {
                this.set_decision_status(status, cx);
            })));
        }
        let comment_active = form.active == DecisionField::Comment;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .p(px(8.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().sel_bar))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(i18n::t_fmt(
                                "reports_view.decision_title",
                                &[
                                    ("scope", scope_label(&form.scope)),
                                    ("subject", &form.subject),
                                ],
                            )),
                    )
                    .child(
                        action_button(
                            "decision-cancel",
                            i18n::t("reports_view.cancel"),
                            theme().muted,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| {
                                this.reports.decision_form = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(64.0))
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("reports_view.form_status")),
                    )
                    .child(status_row),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(64.0))
                            .pt(px(4.0))
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("reports_view.form_comment")),
                    )
                    .child(
                        self.text_field_lines(
                            FieldId::ReportComment,
                            i18n::t("reports_view.comment_placeholder"),
                            3,
                            cx,
                        )
                        .border_1()
                        .border_color(rgb(if comment_active {
                            theme().sel_bar
                        } else {
                            theme().line2
                        }))
                        .rounded_sm()
                        .px(px(4.0))
                        .id("report-comment")
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            if let Some(form) = this.reports.decision_form.as_mut() {
                                form.active = DecisionField::Comment;
                            }
                            cx.notify();
                        })),
                    ),
            );
        if let Some(error) = &form.error {
            panel = panel.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .child(error.clone()),
            );
        }
        panel.child(
            div().flex().justify_end().gap(px(6.0)).child(
                action_button(
                    "decision-submit",
                    if form.submitting {
                        i18n::t("reports_view.saving")
                    } else {
                        i18n::t("reports_view.save")
                    },
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.submit_decision(cx))),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_ranges_are_left_to_the_server_and_custom_is_validated() {
        let mut state = ReportsState::new();
        for (range, key) in [
            (ReportRange::Today, "today"),
            (ReportRange::Last7d, "7d"),
            (ReportRange::Last30d, "30d"),
        ] {
            state.range = range;
            let query = state.query().unwrap();
            assert_eq!(query.range.as_deref(), Some(key));
            assert_eq!((query.from_day.as_str(), query.to_day.as_str()), ("", ""));
            assert_eq!(
                query.instance_path(),
                format!("/api/reports/instance?range={key}&timezone=America%2FTegucigalpa")
            );
        }
        state.range = ReportRange::Custom;
        state.custom_from = " 2026-01-01 ".to_string();
        state.custom_to = "2026-01-31".to_string();
        assert_eq!(
            state.query().unwrap().instance_path(),
            "/api/reports/instance?from_day=2026-01-01&to_day=2026-01-31&timezone=America%2FTegucigalpa"
        );
        for (from, to) in [
            ("", "2026-01-31"),
            ("2026-02-01", "2026-01-31"),
            ("ayer", "hoy"),
        ] {
            state.custom_from = from.to_string();
            state.custom_to = to.to_string();
            assert!(state.query().is_err());
        }
        assert_eq!(ReportRange::Last30d.next(), ReportRange::Custom);
        assert_eq!(ReportRange::Custom.next(), ReportRange::Today);
    }

    #[test]
    fn zone_and_dba_apply_on_enter_and_clear_on_escape() {
        let mut state = ReportsState::new();
        state.risk_preset = RiskPreset::DdlByNonDba;
        state.risk_counts.insert("ddl_by_non_dba", 3);
        state.risk_report = Some(api::RiskReport::default());
        state.timezone_draft = " Europe/Madrid ".to_string();
        state.dba_draft = " sa, dbo ".to_string();
        // A typed draft is not sent until applied.
        assert_eq!(
            state.query().unwrap().timezone.as_deref(),
            Some(DEFAULT_TIMEZONE)
        );
        state.apply_field(FIELD_TIMEZONE);
        state.apply_field(FIELD_DBA);
        assert!(state.risk_report.is_none() && state.risk_counts.is_empty());
        assert_eq!(
            state.query().unwrap().risk_path(),
            "/api/reports/risk?preset=ddl_by_non_dba&range=today&timezone=Europe%2FMadrid&dba=sa%2C%20dbo"
        );
        state.clear_field(FIELD_TIMEZONE);
        state.clear_field(FIELD_DBA);
        assert_eq!(state.timezone_draft, DEFAULT_TIMEZONE);
        assert_eq!(state.dba_draft, "");
        assert_eq!(
            state.query().unwrap().risk_path(),
            "/api/reports/risk?preset=ddl_by_non_dba&range=today&timezone=America%2FTegucigalpa"
        );
        // A blank zone means the default.
        state.timezone_draft = "  ".to_string();
        state.apply_field(FIELD_TIMEZONE);
        assert_eq!(state.timezone, DEFAULT_TIMEZONE);
    }

    #[test]
    fn decisions_filter_by_subject_and_page() {
        let page = || api::DecisionsPage {
            total: 120,
            ..api::DecisionsPage::default()
        };
        let mut state = ReportsState::new();
        state.decisions = Some(page());
        assert!(!state.page_decisions(false));
        assert!(state.page_decisions(true));
        assert!(state.decision_filter_path().ends_with("limit=50&offset=50"));
        state.decisions = Some(page());
        assert!(state.page_decisions(true));
        state.decisions = Some(page());
        assert!(!state.page_decisions(true), "no page after the last one");
        state.subject_draft = " sa ".to_string();
        state.apply_field(FIELD_SUBJECT);
        assert_eq!(
            state.decision_filter_path(),
            "/api/reports/decisions?subject=sa&limit=50"
        );
        state.clear_field(FIELD_SUBJECT);
        assert_eq!(
            state.decision_filter_path(),
            "/api/reports/decisions?limit=50"
        );
        state.decision_offset = 50;
        state.filter_decisions_changed();
        assert_eq!(state.decision_offset, 0);
    }

    #[test]
    fn trends_export_the_report_they_show() {
        let mut state = ReportsState::new();
        state.tab = ReportTab::Trends;
        assert_eq!(state.export_kind(), Some(api::ReportKind::Trends));
        state.principal = "sa".to_string();
        assert_eq!(state.export_kind(), Some(api::ReportKind::Principal));
        assert!(state
            .query()
            .unwrap()
            .export_path(api::ReportKind::Principal, api::ReportFormat::Csv)
            .starts_with("/api/reports/export?kind=principal&format=csv&principal=sa&range=today"));
    }

    #[test]
    fn export_names_use_the_local_days_of_the_resolved_range() {
        let name = |range: ReportRange, from: &str| {
            let mut state = ReportsState::new();
            state.tab = ReportTab::Instance;
            state.range = range;
            state.instance_report = Some(api::InstanceReport {
                range: api::ReportRange {
                    from: from.to_string(),
                    ..api::ReportRange::default()
                },
                ..api::InstanceReport::default()
            });
            state.export_name(api::ReportKind::Instance, api::ReportFormat::Csv)
        };
        // Local midnight west and east of Greenwich.
        assert_eq!(
            name(ReportRange::Today, "2026-05-20T06:00:00Z"),
            "informe-instance-2026-05-20-2026-05-20.csv"
        );
        assert_eq!(
            name(ReportRange::Last7d, "2026-05-13T22:00:00Z"),
            "informe-instance-2026-05-14-2026-05-20.csv"
        );
        let mut state = ReportsState::new();
        assert_eq!(
            state.export_name(api::ReportKind::Risk, api::ReportFormat::Pdf),
            "informe-risk-today.pdf"
        );
        state.range = ReportRange::Custom;
        state.custom_from = "2026-05-01".to_string();
        state.custom_to = "2026-05-02".to_string();
        assert_eq!(
            state.export_name(api::ReportKind::Risk, api::ReportFormat::Pdf),
            "informe-risk-2026-05-01-2026-05-02.pdf"
        );
    }

    #[test]
    fn times_show_the_server_local_value_or_say_utc() {
        let report: api::RiskReport = serde_json::from_str(
            r#"{"range":{"from":"2026-03-09T04:00:00Z","from_local":"2026-03-09T00:00:00-04:00"},
                "rows":[{"occurred_at":"2026-03-09T14:00:00.5Z",
                         "occurred_at_local":"2026-03-09T10:00:00.5-04:00"}]}"#,
        )
        .unwrap();
        let row = &report.rows[0];
        assert_eq!(
            time_text(&row.occurred_at, &row.occurred_at_local),
            "2026-03-09 10:00:00"
        );
        assert_eq!(
            time_text(&report.range.from, &report.range.from_local),
            "2026-03-09 00:00:00"
        );
        // An older server sends no local value.
        assert_eq!(
            time_text("2026-03-09T14:00:00.5Z", ""),
            "2026-03-09 14:00:00 UTC"
        );
    }

    #[test]
    fn a_decision_reopens_the_local_days_of_its_range() {
        let decision = |from: &str, to: &str| api::ReportDecision {
            range_from: Some("2026-05-01T06:00:00Z".to_string()),
            range_to: Some("2026-05-03T02:00:00Z".to_string()),
            range_from_local: (!from.is_empty()).then(|| from.to_string()),
            range_to_local: (!to.is_empty()).then(|| to.to_string()),
            ..api::ReportDecision::default()
        };
        let days = |from: &str, to: &str| Some((from.to_string(), to.to_string()));
        // A range that ends at local midnight does not include that day.
        assert_eq!(
            decision_days(&decision(
                "2026-05-01T00:00:00-06:00",
                "2026-05-03T00:00:00-06:00"
            )),
            days("2026-05-01", "2026-05-02")
        );
        assert_eq!(
            decision_days(&decision(
                "2026-05-01T00:00:00-06:00",
                "2026-05-02T20:00:00-06:00"
            )),
            days("2026-05-01", "2026-05-02")
        );
        // Older server: the UTC days, as before.
        assert_eq!(
            decision_days(&decision("", "")),
            days("2026-05-01", "2026-05-03")
        );
        assert_eq!(decision_days(&api::ReportDecision::default()), None);
    }

    #[test]
    fn default_custom_days_are_those_of_the_default_zone() {
        // 20:00 on May 20 in Tegucigalpa.
        let now = DateTime::parse_from_rfc3339("2026-05-21T02:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            default_custom_days(now),
            ("2026-05-14".to_string(), "2026-05-20".to_string())
        );
    }

    #[test]
    fn reports_start_from_the_platform_zone_and_keep_a_typed_one() {
        // 03:00 on May 21 in Madrid.
        let now = format::parse_time("2026-05-21T01:00:00Z").unwrap();
        let periods = vec![(format::parse_time("2026-03-29T01:00:00Z").unwrap(), 7200)];
        format::set_zone(format::Zone::new("Europe/Madrid", periods));
        let mut state = ReportsState::new();
        assert!(state.follow_zone("Europe/Madrid", now));
        assert_eq!(state.timezone, "Europe/Madrid");
        assert_eq!(state.timezone_draft, "Europe/Madrid");
        assert_eq!(
            (state.custom_from.as_str(), state.custom_to.as_str()),
            ("2026-05-15", "2026-05-21")
        );
        assert!(!state.follow_zone("Europe/Madrid", now));
        // A typed zone and typed days outlive a change of the setting.
        state.timezone_draft = "UTC".to_string();
        state.apply_field(FIELD_TIMEZONE);
        state.custom_from = "2026-01-01".to_string();
        assert!(!state.follow_zone("America/New_York", now));
        assert_eq!(state.timezone, "UTC");
        assert_eq!(state.custom_from, "2026-01-01");
        // Clearing the field goes back to the setting.
        state.clear_field(FIELD_TIMEZONE);
        assert_eq!(state.timezone, "America/New_York");
        format::set_zone(None);
    }

    #[test]
    fn risk_reasons_follow_the_locale_with_fallbacks() {
        let row: api::RiskRow = serde_json::from_str(
            r#"{"reason":"xp_cmdshell action","reason_es":"Acción xp_cmdshell"}"#,
        )
        .unwrap();
        assert_eq!(
            reason_for_locale(&row.reason, &row.reason_es, i18n::Lang::Es),
            "Acción xp_cmdshell"
        );
        assert_eq!(
            reason_for_locale(&row.reason, &row.reason_es, i18n::Lang::En),
            "xp_cmdshell action"
        );
        let older: api::RiskRow =
            serde_json::from_str(r#"{"reason":"xp_cmdshell action"}"#).unwrap();
        assert_eq!(
            reason_for_locale(&older.reason, &older.reason_es, i18n::Lang::Es),
            "xp_cmdshell action"
        );
        assert_eq!(
            reason_for_locale(&older.reason, &older.reason_es, i18n::Lang::En),
            "xp_cmdshell action"
        );
        // Empty English reason falls back to the Spanish one.
        assert_eq!(
            reason_for_locale("", "Acción xp_cmdshell", i18n::Lang::En),
            "Acción xp_cmdshell"
        );
        assert_eq!(reason_for_locale("", "", i18n::Lang::En), "");
    }

    #[test]
    fn risk_counts_are_in_spanish_by_default() {
        assert_eq!(
            risk_count_text(1, 1, 500),
            "1 coincidencia · 1 mostrada (límite 500)"
        );
        assert_eq!(
            risk_count_text(0, 0, 500),
            "0 coincidencias · 0 mostradas (límite 500)"
        );
        assert_eq!(
            risk_count_text(600, 500, 500),
            "600 coincidencias · 500 mostradas (límite 500)"
        );
    }

    #[test]
    fn delete_needs_a_selected_decision() {
        let mut state = ReportsState::new();
        assert!(state.selected_decision().is_none());
        state.decisions = Some(api::DecisionsPage::default());
        assert!(state.selected_decision().is_none());
        state.decisions = Some(api::DecisionsPage {
            items: vec![api::ReportDecision {
                id: "d1".to_string(),
                ..api::ReportDecision::default()
            }],
            ..api::DecisionsPage::default()
        });
        assert_eq!(state.selected_decision().map(|d| d.id.as_str()), Some("d1"));
    }

    #[test]
    fn counts_of_the_other_presets_are_loaded_once() {
        let mut state = ReportsState::new();
        state.risk_preset = RiskPreset::DdlByNonDba;
        state.risk_counts.insert("xp_cmdshell_use", 2);
        assert_eq!(
            state.missing_risk_presets(),
            vec![
                RiskPreset::BruteForceSuccess,
                RiskPreset::OffHoursPermissionChange,
                RiskPreset::FirstAccessSensitive,
            ]
        );
    }

    #[test]
    fn truncated_instance_breakdown_says_so() {
        let report: api::PrincipalReport = serde_json::from_str(
            r#"{"range":{"timezone":"America/Tegucigalpa"},"principal":"x","summary":{"total":0},
                "by_instance":[{"instance_id":"a"}],"by_instance_total":130,"by_instance_truncated":true}"#,
        )
        .unwrap();
        assert_eq!(report.range.timezone, "America/Tegucigalpa");
        assert_eq!(
            truncation_notice(&report).as_deref(),
            Some("Se muestran 1 de 130 instancias.")
        );
        assert_eq!(truncation_notice(&api::PrincipalReport::default()), None);
    }

    #[test]
    fn tabs_cycle_and_map_to_export_kinds() {
        assert_eq!(ReportTab::User.next(), ReportTab::Instance);
        assert_eq!(ReportTab::Decisions.next(), ReportTab::User);
        assert_eq!(
            ReportTab::User.export_kind(),
            Some(api::ReportKind::Principal)
        );
        assert_eq!(
            ReportTab::Trends.export_kind(),
            Some(api::ReportKind::Trends)
        );
        assert_eq!(ReportTab::Decisions.export_kind(), None);
        assert_eq!(ReportTab::ALL.len(), 5);
    }

    #[test]
    fn risk_presets_round_trip_their_api_keys() {
        for preset in RiskPreset::ALL {
            assert_eq!(RiskPreset::from_key(preset.key()), preset);
        }
        assert_eq!(
            RiskPreset::from_key("xp_cmdshell_use"),
            RiskPreset::XpCmdshellUse
        );
        assert_eq!(RiskPreset::default(), RiskPreset::BruteForceSuccess);
        assert_eq!(RiskPreset::from_key("desconocido"), RiskPreset::default());
    }

    #[test]
    fn principal_report_response_parses_every_section() {
        let body = r#"{
          "range":{"from":"2026-05-01T00:00:00Z","to":"2026-05-02T00:00:00Z",
                   "previous_from":"2026-04-30T00:00:00Z","previous_to":"2026-05-01T00:00:00Z"},
          "principal":"sa",
          "instance":"sql-01",
          "summary":{"total":12,"by_category":{"login":5,"ddl":2},"failed":3,
                     "successful_logins":4,"failed_logins":2,"ddl":2,"permission":1,
                     "admin":0,"first_seen":"2026-05-01T01:00:00Z","last_seen":"2026-05-01T09:00:00Z"},
          "top_actions":[{"value":"SELECT","count":7}],
          "top_objects":[{"value":"dbo.t","count":3}],
          "top_databases":[{"value":"db","count":9}],
          "top_client_hosts":[{"value":"h1","count":4}],
          "by_instance":[{"instance_id":"sql-01","events":12,"failed":3,
                          "first_seen":"2026-05-01T01:00:00Z","last_seen":null}],
          "trends":{"day":[{"t":"2026-05-01T00:00:00Z","total":12,"by_category":{"login":5}}],
                    "hour":[],
                    "previous":{"total":6,"by_category":{"login":2},
                                "change_percent":{"total":100.0,"login":150.0,"ddl":null}}},
          "latest_decision":{"id":"d1","scope":"principal","subject":"sa","range_from":null,
                             "range_to":null,"status":"requiere_accion","comment":"revisar",
                             "author":"ana","created_at":"2026-05-01T10:00:00Z"}
        }"#;
        let report: api::PrincipalReport = serde_json::from_str(body).unwrap();
        assert_eq!(report.principal, "sa");
        assert_eq!(report.instance, "sql-01");
        assert_eq!(report.summary.total, 12);
        assert_eq!(report.summary.by_category.get("login"), Some(&5));
        assert_eq!(report.top_actions[0].value, "SELECT");
        assert_eq!(report.by_instance[0].failed, 3);
        assert_eq!(report.trends.day[0].total, 12);
        assert_eq!(
            report.trends.previous.change_percent.get("ddl"),
            Some(&None)
        );
        assert_eq!(
            report.latest_decision.as_ref().map(|d| d.status.as_str()),
            Some("requiere_accion")
        );
        assert!(report.range.previous_from.starts_with("2026-04-30"));
        // Missing optional sections default instead of failing the whole view.
        let minimal: api::PrincipalReport = serde_json::from_str(
            r#"{"range":{"from":"a","to":"b","previous_from":"c","previous_to":"d"},
                "principal":"x","summary":{"total":0}}"#,
        )
        .unwrap();
        assert!(minimal.top_actions.is_empty());
        assert!(minimal.latest_decision.is_none());
    }

    #[test]
    fn risk_and_decisions_responses_parse() {
        let risk: api::RiskReport = serde_json::from_str(
            r#"{"preset":"xp_cmdshell_use","range":{"from":"a","to":"b","previous_from":"c","previous_to":"d"},
                "rows":[{"event_id":"e1","occurred_at":"2026-05-01T01:00:00Z","instance_id":"i1",
                         "principal":"sa","client_host":"h","object_name":"o","action":"EXEC",
                         "reason":"xp_cmdshell"}],"total":600,"limit":500,"latest_decision":null}"#,
        )
        .unwrap();
        assert_eq!(risk.total, 600);
        assert_eq!(risk.rows[0].reason, "xp_cmdshell");
        assert!(risk.latest_decision.is_none());

        let decisions: api::DecisionsPage = serde_json::from_str(
            r#"{"items":[{"id":"d1","scope":"risk","subject":"xp_cmdshell_use",
                          "status":"justificado","comment":"ok","author":"ana",
                          "created_at":"2026-05-01T10:00:00Z"}],
                "total":1,"limit":50,"offset":0}"#,
        )
        .unwrap();
        assert_eq!(decisions.items[0].scope, "risk");
        assert_eq!(decisions.items[0].status, "justificado");
        assert!(decisions.items[0].range_from.is_none());
    }

    #[test]
    fn decision_body_validates_and_trims() {
        let body = decision_body(
            "principal",
            " sa ",
            "revisado",
            "  todo en orden  ",
            Some(("2026-05-01", "2026-05-02")),
        )
        .unwrap();
        assert_eq!(body["subject"], "sa");
        assert_eq!(body["comment"], "todo en orden");
        assert_eq!(body["range_from"], "2026-05-01");
        assert_eq!(body["status"], "revisado");

        assert!(decision_body("principal", "  ", "revisado", "", None).is_err());
        assert!(decision_body("nope", "sa", "revisado", "", None).is_err());
        assert!(decision_body("principal", "sa", "otro", "", None).is_err());
        assert!(decision_body("principal", "sa", "revisado", &"x".repeat(2001), None).is_err());
        // Exactly the limit is accepted and the comment is optional.
        assert!(decision_body("principal", "sa", "revisado", &"x".repeat(2000), None).is_ok());
        assert!(decision_body("principal", "sa", "revisado", "", None).is_ok());
    }

    #[test]
    fn decision_form_prefills_from_the_latest_decision() {
        let latest: api::ReportDecision = serde_json::from_str(
            r#"{"id":"d1","scope":"principal","subject":"sa","range_from":"2026-05-01T00:00:00Z",
                "range_to":"2026-05-02T00:00:00Z","status":"justificado","comment":"ok",
                "author":"ana","created_at":"2026-05-01T10:00:00Z"}"#,
        )
        .unwrap();
        let form = DecisionForm::new("principal", "sa", None, Some(&latest));
        assert_eq!(form.status, DecisionStatus::Justificado);
        assert_eq!(form.comment, "ok");
        assert_eq!(form.range_from.as_deref(), Some("2026-05-01T00:00:00Z"));
        let body = form.body().unwrap();
        assert_eq!(body["range_to"], "2026-05-02T00:00:00Z");
        assert_eq!(
            DecisionStatus::RequiereAccion.next(),
            DecisionStatus::Revisado
        );
        assert_eq!(status_label("requiere_accion"), "Requiere acción");
        assert_eq!(status_label("desconocido"), "desconocido");
        assert_eq!(status_tone("revisado"), DecisionTone::Ok);
        assert_eq!(status_tone("requiere_accion"), DecisionTone::Danger);
    }

    #[test]
    fn export_paths_carry_the_same_filters_as_their_report() {
        let query = api::ReportQuery {
            from_day: "2026-05-01".to_string(),
            to_day: "2026-05-02".to_string(),
            range: None,
            instance: Some("sql 01".to_string()),
            principal: Some("sa".to_string()),
            preset: Some("xp_cmdshell_use".to_string()),
            timezone: Some("America/Mexico_City".to_string()),
            dba: Some("sa,dba".to_string()),
        };
        assert_eq!(
            query.principal_path(),
            "/api/reports/principal?principal=sa&from_day=2026-05-01&to_day=2026-05-02&instance=sql%2001&timezone=America%2FMexico_City"
        );
        assert_eq!(
            query.instance_path(),
            "/api/reports/instance?from_day=2026-05-01&to_day=2026-05-02&instance=sql%2001&timezone=America%2FMexico_City"
        );
        assert_eq!(
            query.risk_path(),
            "/api/reports/risk?preset=xp_cmdshell_use&from_day=2026-05-01&to_day=2026-05-02&instance=sql%2001&timezone=America%2FMexico_City&dba=sa%2Cdba"
        );
        assert_eq!(
            query.export_path(api::ReportKind::Principal, api::ReportFormat::Csv),
            "/api/reports/export?kind=principal&format=csv&principal=sa&from_day=2026-05-01&to_day=2026-05-02&instance=sql%2001&timezone=America%2FMexico_City"
        );
        let risk_pdf = query.export_path(api::ReportKind::Risk, api::ReportFormat::Pdf);
        assert!(
            risk_pdf.starts_with("/api/reports/export?kind=risk&format=pdf&preset=xp_cmdshell_use")
        );
        assert!(risk_pdf.contains("timezone=America%2FMexico_City"));
        // The instance filter is optional and omitted when empty.
        let bare = api::ReportQuery {
            from_day: "2026-05-01".to_string(),
            to_day: "2026-05-02".to_string(),
            ..api::ReportQuery::default()
        };
        assert_eq!(
            bare.instance_path(),
            "/api/reports/instance?from_day=2026-05-01&to_day=2026-05-02"
        );
    }

    #[test]
    fn export_filename_uses_the_kind_range_and_format() {
        let kind = api::ReportKind::Principal;
        assert_eq!(
            export_filename(
                kind,
                api::ReportFormat::Csv,
                "2026-05-01T00:00:00Z",
                "2026-05-02"
            ),
            "informe-principal-2026-05-01-2026-05-02.csv"
        );
        assert_eq!(
            export_filename(
                api::ReportKind::Risk,
                api::ReportFormat::Pdf,
                "2026-05-01",
                "2026-05-31"
            ),
            "informe-risk-2026-05-01-2026-05-31.pdf"
        );
        assert_eq!(
            export_filename(api::ReportKind::Trends, api::ReportFormat::Csv, "", ""),
            "informe-trends-sin-fecha-sin-fecha.csv"
        );
    }

    #[test]
    fn summary_and_change_labels_are_stable() {
        let summary = api::ReportSummary {
            total: 12,
            failed: 3,
            successful_logins: 4,
            failed_logins: 2,
            ddl: 2,
            permission: 1,
            ..api::ReportSummary::default()
        };
        assert_eq!(
            summary_line(&summary),
            "12 eventos · 3 fallidos · accesos 4 ok / 2 fallidos · ddl 2 · permisos 1 · admin 0"
        );
        assert_eq!(change_label(None), "nuevo");
        assert_eq!(change_label(Some(12.5)), "+12.5%");
        assert_eq!(change_label(Some(-3.0)), "-3.0%");
        assert_eq!(change_label(Some(0.0)), "+0.0%");
    }

    #[test]
    fn category_rows_keep_the_display_order_and_zero_fill() {
        let mut by_category = BTreeMap::new();
        by_category.insert("ddl".to_string(), 2);
        by_category.insert("login".to_string(), 5);
        assert_eq!(
            category_rows(&by_category),
            vec![
                ("login", "Acceso", 5),
                ("ddl", "DDL", 2),
                ("dml", "DML", 0),
                ("permission", "Permisos", 0),
                ("admin", "Administración", 0),
            ]
        );
    }

    #[test]
    fn bar_heights_scale_to_the_tallest_bucket() {
        let point = |total: i64| api::ReportSeriesPoint {
            t: "t".to_string(),
            end: "u".to_string(),
            total,
            by_category: BTreeMap::new(),
        };
        let heights = bar_heights(&[point(0), point(5), point(10)], 100.0);
        assert_eq!(heights, vec![0.0, 50.0, 100.0]);
        assert_eq!(bar_heights(&[], 100.0), Vec::<f32>::new());
        assert_eq!(bar_heights(&[point(0)], 100.0), vec![0.0]);
        // A tiny non-zero bucket still paints one pixel.
        assert_eq!(
            bar_heights(&[point(1), point(1000)], 100.0),
            vec![1.0, 100.0]
        );
    }

    #[test]
    fn state_query_uses_the_range_tab_filters_and_principal() {
        let mut state = ReportsState::new();
        state.instance = Some("sql-01".to_string());
        state.principal = " sa ".to_string();
        state.risk_preset = RiskPreset::DdlByNonDba;
        let query = state.query().unwrap();
        assert_eq!(query.range.as_deref(), Some("today"));
        assert_eq!(query.instance.as_deref(), Some("sql-01"));
        assert_eq!(query.principal.as_deref(), Some("sa"));
        assert_eq!(query.preset.as_deref(), Some("ddl_by_non_dba"));
        state.principal = "   ".to_string();
        assert!(state.query().unwrap().principal.is_none());
        state.range = ReportRange::Custom;
        state.custom_from = "nope".to_string();
        assert!(state.query().is_err());
    }

    #[test]
    fn applying_principal_trims_and_empty_clears_the_filter() {
        let mut state = ReportsState::new();
        state.principal_draft = "  User_Dev_02 ".to_string();
        state.apply_principal();
        assert_eq!(state.principal, "User_Dev_02");
        assert_eq!(state.principal_draft, "User_Dev_02");
        state.principal_draft = "   ".to_string();
        state.apply_principal();
        assert_eq!(state.principal, "");
        state.principal = "sa".to_string();
        state.principal_draft = "sa".to_string();
        state.clear_principal();
        assert_eq!(state.principal, "");
        assert_eq!(state.principal_draft, "");
    }

    #[test]
    fn principal_filter_trims_and_treats_empty_as_no_filter() {
        assert_eq!(
            normalize_principal("  User_Dev_02  "),
            Some("User_Dev_02".to_string())
        );
        assert_eq!(
            normalize_principal("User_Dev_*"),
            Some("User_Dev_*".to_string())
        );
        assert_eq!(normalize_principal("   "), None);
        assert_eq!(normalize_principal(""), None);
    }

    #[test]
    fn principal_chip_and_empty_state_show_the_expected_text() {
        assert_eq!(principal_chip_text("User_Dev_*"), "usuario: User_Dev_*");
        assert_eq!(
            principal_empty_title(),
            "Escribí un usuario y presioná Enter"
        );
        assert_eq!(
            principal_help(),
            "Coincidencia exacta o con comodines * y ?"
        );
        assert_eq!(
            principal_placeholder(),
            "ej. User_Dev_02 o User_Dev_*"
        );
    }

    #[test]
    fn state_tracks_rows_of_the_active_tab_and_invalidates() {
        let mut state = ReportsState::new();
        state.tab = ReportTab::Decisions;
        state.decisions = Some(api::DecisionsPage {
            items: vec![api::ReportDecision::default(); 3],
            ..api::DecisionsPage::default()
        });
        assert_eq!(state.row_count(), 3);
        state.set_selected(2);
        assert_eq!(state.selected(), 2);
        state.principal_report = Some(api::PrincipalReport::default());
        state.invalidate();
        assert!(state.principal_report.is_none());
        assert!(state.decisions.is_none());
        assert_eq!(state.selected(), 0);
    }
}
