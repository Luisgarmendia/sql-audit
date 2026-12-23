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

pub(super) const PRINCIPAL_PLACEHOLDER: &str = "ej. User_Dev_02 o User_Dev_*";
pub(super) const PRINCIPAL_HELP: &str = "Coincidencia exacta o con comodines * y ?";
pub(super) const PRINCIPAL_EMPTY_TITLE: &str = "Escribí un usuario y presioná Enter";

/// Trimmed principal filter; empty input means no filter at all.
pub(super) fn normalize_principal(text: &str) -> Option<String> {
    let principal = text.trim();
    (!principal.is_empty()).then(|| principal.to_string())
}

/// Text of the chip that shows the principal currently applied.
pub(super) fn principal_chip_text(principal: &str) -> String {
    format!("usuario: {principal}")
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
            ReportRange::Today => "hoy",
            ReportRange::Last7d => "7 d",
            ReportRange::Last30d => "30 d",
            ReportRange::Custom => "personalizado",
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

/// `from`/`to` of the range bar, as the API accepts them (`YYYY-MM-DD`).
/// Custom bounds are validated dates.
pub(super) fn range_bounds(
    range: ReportRange,
    now: DateTime<Utc>,
    custom_from: &str,
    custom_to: &str,
) -> Result<(String, String), String> {
    let today = now.date_naive();
    match range {
        ReportRange::Today => Ok((date_text(today), date_text(today))),
        ReportRange::Last7d => Ok((
            date_text(today - chrono::Duration::days(6)),
            date_text(today),
        )),
        ReportRange::Last30d => Ok((
            date_text(today - chrono::Duration::days(29)),
            date_text(today),
        )),
        ReportRange::Custom => {
            let from = parse_custom_date(custom_from)
                .ok_or_else(|| "Rango personalizado: «desde» debe ser AAAA-MM-DD".to_string())?;
            let to = parse_custom_date(custom_to)
                .ok_or_else(|| "Rango personalizado: «hasta» debe ser AAAA-MM-DD".to_string())?;
            if to < from {
                return Err("El rango termina antes de empezar".to_string());
            }
            Ok((date_text(from), date_text(to)))
        }
    }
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
            ReportTab::User => "Usuario",
            ReportTab::Instance => "Instancia",
            ReportTab::Risk => "Actividad para revisar",
            ReportTab::Trends => "Tendencias",
            ReportTab::Decisions => "Decisiones",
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
            RiskPreset::BruteForceSuccess => "Fuerza bruta con éxito",
            RiskPreset::OffHoursPermissionChange => "Permisos fuera de horario",
            RiskPreset::DdlByNonDba => "DDL de no DBA",
            RiskPreset::FirstAccessSensitive => "Primer acceso a tabla sensible",
            RiskPreset::XpCmdshellUse => "Uso de xp_cmdshell",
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
            DecisionStatus::Revisado => "Revisado",
            DecisionStatus::Justificado => "Justificado",
            DecisionStatus::RequiereAccion => "Requiere acción",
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
        return Err(format!(
            "El comentario no puede superar los {COMMENT_MAX_CHARS} caracteres"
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
        return Err("La decisión necesita un sujeto".to_string());
    }
    if !matches!(scope, "principal" | "instance" | "risk") {
        return Err("Ámbito de decisión no válido".to_string());
    }
    if DecisionStatus::from_key(status).is_none() {
        return Err("Estado de decisión no válido".to_string());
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
    format!(
        "{} eventos · {} fallidos · accesos {} ok / {} fallidos · ddl {} · permisos {} · admin {}",
        format::format_count(summary.total),
        format::format_count(summary.failed),
        format::format_count(summary.successful_logins),
        format::format_count(summary.failed_logins),
        format::format_count(summary.ddl),
        format::format_count(summary.permission),
        format::format_count(summary.admin),
    )
}

/// Percent change of the previous period: `None` means it had no events.
pub(super) fn change_label(change: Option<f64>) -> String {
    match change {
        None => "nuevo".to_string(),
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
    format!(
        "informe-{}-{}-{}.{}",
        kind.key(),
        day_part(from),
        day_part(to),
        format.extension()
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
        "sin-fecha".to_string()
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
}

impl ReportsState {
    pub(super) fn new() -> Self {
        let today = Utc::now().date_naive();
        Self {
            tab: ReportTab::default(),
            range: ReportRange::default(),
            custom_from: date_text(today - chrono::Duration::days(6)),
            custom_from_edit: EditState::default(),
            custom_to: date_text(today),
            custom_to_edit: EditState::default(),
            instance: None,
            principal: String::new(),
            principal_draft: String::new(),
            principal_draft_edit: EditState::default(),
            focused: None,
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
        }
    }

    /// Query of the active tab; errors are the custom range validation.
    pub(super) fn query(&self, now: DateTime<Utc>) -> Result<api::ReportQuery, String> {
        let (from, to) = range_bounds(self.range, now, &self.custom_from, &self.custom_to)?;
        let principal = self.principal.trim();
        Ok(api::ReportQuery {
            from,
            to,
            instance: self.instance.clone(),
            principal: (!principal.is_empty()).then(|| principal.to_string()),
            preset: Some(self.risk_preset.key().to_string()),
            timezone: None,
            dba: None,
        })
    }

    pub(super) fn decision_filter_path(&self) -> String {
        api::report_decisions_path(
            self.decision_scope,
            None,
            self.decision_status.map(|status| status.key()),
            self.decision_pending,
            DECISIONS_LIMIT,
            0,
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
        None => chip("sin decisión", theme().faint).into_any_element(),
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
        "principal" => "Usuario",
        "instance" => "Instancia",
        "risk" => "Riesgo",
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
        (Some(first), Some(last)) => Some(format!(
            "primera vez {} · última {}",
            format::format_exact(first),
            format::format_exact(last)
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
    for row in rows.iter().take(8) {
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

fn series_chart(title: &str, points: &[api::ReportSeriesPoint], height: f32) -> Div {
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
                    .child("sin datos en el rango"),
            );
    }
    let heights = bar_heights(points, height);
    let max = points.iter().map(|point| point.total).max().unwrap_or(0);
    let mut bars = div()
        .flex()
        .items_end()
        .gap(px(1.0))
        .h(px(height))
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
        .map(|point| point.t.chars().take(10).collect::<String>())
        .unwrap_or_default();
    let last = points
        .last()
        .map(|point| point.t.chars().take(10).collect::<String>())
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
                .child(format!("máx {}", format::format_count(max))),
        )
        .child(bars)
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
        format!(
            "vista: informes · pestaña: {} · rango: {}",
            self.tab.label().to_lowercase(),
            self.range.label()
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
        let query = match self.reports.query(Utc::now()) {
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
                let job: ReportJob<api::DecisionsPage> =
                    Box::new(move || api::fetch_report_decisions(&api_base, &token, &tls, &path));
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

    fn report_query_or_notice(&mut self, cx: &mut Context<Self>) -> Option<api::ReportQuery> {
        match self.reports.query(Utc::now()) {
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
        if let (Some(from), Some(to)) = (&decision.range_from, &decision.range_to) {
            self.reports.range = ReportRange::Custom;
            self.reports.custom_from = from.chars().take(10).collect();
            self.reports.custom_to = to.chars().take(10).collect();
        }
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
                "Elige un usuario, instancia o preset antes de decidir",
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
                        this.set_notice("Decisión guardada", theme().success, cx);
                        this.refresh_reports(cx);
                    }
                    Err(message) if message == api::UNAUTHORIZED_MESSAGE => {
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
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::delete_report_decision(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.set_notice("Decisión eliminada", theme().success, cx);
                        this.refresh_reports(cx);
                    }
                    Err(message) if message == api::UNAUTHORIZED_MESSAGE => {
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
        let Some(kind) = self.reports.tab.export_kind() else {
            return;
        };
        let Some(query) = self.report_query_or_notice(cx) else {
            return;
        };
        if kind == api::ReportKind::Principal && query.principal.is_none() {
            self.transient_notice("Busca un usuario antes de exportar", theme().warn, cx);
            return;
        }
        let filename = export_filename(kind, format, &query.from, &query.to);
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
            self.set_notice(api::UNAUTHORIZED_MESSAGE, theme().danger, cx);
            return;
        };
        self.set_notice("Descargando informe…", theme().accent, cx);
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
                        format!("Informe guardado: {}", path.display()),
                        theme().success,
                        cx,
                    ),
                    Err(message) if message == api::UNAUTHORIZED_MESSAGE => this.on_unauthorized(),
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
        if self.reports.decision_form.is_some() {
            return self.decision_form_key(pressed, cx);
        }
        if self.reports.focused.is_some() {
            match pressed {
                "escape" => {
                    if self.reports.focused == Some(FIELD_PRINCIPAL) {
                        self.reports.clear_principal();
                        self.reports.focused = None;
                        self.refresh_reports(cx);
                    } else {
                        self.reports.focused = None;
                        cx.notify();
                    }
                }
                "enter" if !event.is_held => {
                    if self.reports.focused == Some(FIELD_PRINCIPAL) {
                        self.reports.apply_principal();
                    }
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
            "tab" => self.set_report_tab(self.reports.tab.next(), cx),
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
            "r" => self.refresh_reports(cx),
            "c" => self.export_report(api::ReportFormat::Csv, cx),
            "p" => self.export_report(api::ReportFormat::Pdf, cx),
            "n" if self.reports.tab == ReportTab::Decisions => self.open_decision_form(cx),
            "d" if self.reports.tab == ReportTab::Decisions => self.delete_selected_decision(cx),
            "x" if self.reports.tab == ReportTab::Decisions => {
                self.reports.decision_pending = !self.reports.decision_pending;
                self.reports.decision_status = None;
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
                self.refresh_reports(cx);
            }
            "o" if self.reports.tab == ReportTab::Decisions => {
                self.reports.decision_scope = match self.reports.decision_scope {
                    None => Some("principal"),
                    Some("principal") => Some("instance"),
                    Some("instance") => Some("risk"),
                    Some(_) => None,
                };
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
        let range = match self.reports.query(Utc::now()) {
            Ok(query) => format!("{} → {}", query.from, query.to),
            Err(message) => message,
        };
        let header = view_header(
            "INFORMES",
            format!(
                "{} · instancia {} · {}",
                range,
                self.reports.instance.as_deref().unwrap_or("todas"),
                self.reports.tab.label()
            ),
            "Tab pestaña · t rango · i instancia · j/k fila · Enter abrir · n decisión · c CSV · p PDF · r actualizar",
        );
        let content = match self.reports.tab {
            ReportTab::User => self.render_principal_tab(cx),
            ReportTab::Instance => self.render_instance_tab(cx),
            ReportTab::Risk => self.render_risk_tab(cx),
            ReportTab::Trends => self.render_trends_tab(),
            ReportTab::Decisions => self.render_decisions_tab(cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header)
            .child(self.render_range_bar(cx))
            .child(self.render_report_tabs(cx))
            .children(self.render_export_row(cx))
            .children(self.reports.error.as_ref().map(|error| {
                div()
                    .py(px(4.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .child(error.clone())
            }))
            .child(content)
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
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        self.text_field(FieldId::Report(FIELD_FROM), "desde AAAA-MM-DD", cx)
                            .w(px(130.0))
                            .id("report-from")
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.reports.focused = Some(FIELD_FROM);
                                cx.notify();
                            })),
                    )
                    .child(
                        self.text_field(FieldId::Report(FIELD_TO), "hasta AAAA-MM-DD", cx)
                            .w(px(130.0))
                            .id("report-to")
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.reports.focused = Some(FIELD_TO);
                                cx.notify();
                            })),
                    ),
            );
        }
        row.child(
            self.render_filter_control(
                "report-instance",
                "instancia",
                self.reports
                    .instance
                    .clone()
                    .unwrap_or_else(|| "todas las instancias".to_string()),
                Picker::ReportInstance,
                self.reports.instance.is_some(),
                cx,
            ),
        )
        .child(
            action_button("report-refresh", "Actualizar", theme().text)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_reports(cx))),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(if self.reports.loading {
                    "cargando…"
                } else {
                    ""
                }),
        )
    }

    fn render_report_tabs(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .border_b_1()
            .border_color(rgb(theme().line));
        for tab in ReportTab::ALL {
            let active = self.reports.tab == tab;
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
        row
    }

    fn render_export_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let kind = self.reports.tab.export_kind()?;
        let mut row = div().flex().items_center().gap(px(6.0)).py(px(4.0));
        for format in api::ReportFormat::ALL {
            row = row.child(
                action_button(
                    SharedString::from(format!("report-export-{}", format.key())),
                    format!("Exportar {}", format.label()),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.export_report(format, cx))),
            );
        }
        row = row.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(format!(
                    "exporta el informe de {}",
                    kind.label().to_lowercase()
                )),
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
                action_button("report-decide", "Decidir (n)", theme().text).on_click(cx.listener(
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
                    .child(PRINCIPAL_HELP),
            )
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child("Enter aplica · Esc limpia"),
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
                        div()
                            .flex_none()
                            .w(px(64.0))
                            .text_size(px(10.5))
                            .text_color(rgb(theme().text))
                            .child("Usuario"),
                    )
                    .child(
                        self.text_field(
                            FieldId::Report(FIELD_PRINCIPAL),
                            PRINCIPAL_PLACEHOLDER,
                            cx,
                        )
                        .id("report-principal")
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.reports.focused = Some(FIELD_PRINCIPAL);
                            cx.notify();
                        })),
                    )
                    .child(
                        action_button("report-principal-run", "Buscar", theme().text).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.reports.apply_principal();
                                this.refresh_reports(cx);
                            }),
                        ),
                    )
                    .child(
                        action_button("report-principal-audit", "Ver en registro", theme().muted)
                            .on_click(cx.listener(|this, _, _, cx| this.activate_report_row(cx))),
                    ),
            )
            .child(help);
        let mut column = div().flex().flex_col().gap(px(6.0)).child(search);
        if applied.is_none() {
            return column.child(empty_state(PRINCIPAL_EMPTY_TITLE, PRINCIPAL_HELP));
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
                .child(summary_block("RESUMEN DEL USUARIO", &report.summary))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(top_list(
                            "ACCIONES",
                            &report.top_actions,
                            theme().login,
                            "sin acciones",
                        ))
                        .child(top_list(
                            "OBJETOS",
                            &report.top_objects,
                            theme().ddl,
                            "sin objetos",
                        ))
                        .child(top_list(
                            "BASES",
                            &report.top_databases,
                            theme().dml,
                            "sin bases",
                        ))
                        .child(top_list(
                            "HOSTS",
                            &report.top_client_hosts,
                            theme().permission,
                            "sin hosts",
                        )),
                )
                .child(series_chart("EVOLUCIÓN POR DÍA", &report.trends.day, 90.0));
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
                            .child(div().flex_1().text_color(rgb(theme().muted)).child(format!(
                                "{} eventos · {} fallidos",
                                format::format_count(instance.events),
                                format::format_count(instance.failed)
                            ))),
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
                                .child("POR INSTANCIA"),
                        )
                        .child(rows),
                );
            }
        } else if self.reports.loading {
            column = column.child(empty_state(
                "Cargando informe…",
                "Consultando el plano de control.",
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
                .child(summary_block("RESUMEN DE LA INSTANCIA", &report.summary))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(top_list(
                            "PRINCIPALES",
                            &report.top_principals,
                            theme().login,
                            "sin datos",
                        ))
                        .child(top_list(
                            "OBJETOS",
                            &report.top_objects,
                            theme().ddl,
                            "sin datos",
                        ))
                        .child(top_list(
                            "PRINCIPALES CON FALLOS",
                            &report.top_failed_principals,
                            theme().danger,
                            "sin fallos",
                        ))
                        .child(top_list(
                            "ACCIONES FALLIDAS",
                            &report.top_failed_actions,
                            theme().danger,
                            "sin fallos",
                        )),
                )
                .child(series_chart("EVOLUCIÓN POR DÍA", &report.trends.day, 90.0));
        } else if self.reports.loading {
            column = column.child(empty_state(
                "Cargando informe…",
                "Consultando el plano de control.",
            ));
        } else {
            column = column.child(empty_state(
                "Sin informe",
                "Pulsa r o Actualizar para consultar.",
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
                        .child(format!(
                            "{} coincidencias · {} mostradas (límite {})",
                            format::format_count(report.total),
                            report.rows.len(),
                            report.limit
                        )),
                )
                .child(table_head(&[
                    ("HORA", Some(92.0)),
                    ("INSTANCIA", Some(110.0)),
                    ("PRINCIPAL", None),
                    ("ACCIÓN", Some(90.0)),
                    ("MOTIVO", None),
                ]));
            if report.rows.is_empty() {
                column = column.child(empty_state(
                    "Sin coincidencias",
                    "Ningún evento cumple este preset en el rango.",
                ));
            } else {
                let mut rows = div().flex().flex_col().flex_1().min_h_0();
                for (index, row) in report.rows.iter().enumerate() {
                    rows = rows.child(self.render_risk_row(index, row, cx));
                }
                column = column.child(rows);
            }
        } else if self.reports.loading {
            column = column.child(empty_state(
                "Cargando…",
                "Ejecutando el preset en el rango.",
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
        let tooltip_text = format!(
            "{} · {} · {} · {}",
            row.principal, row.client_host, row.object_name, row.reason
        );
        div()
            .id(SharedString::from(format!("risk-row-{index}")))
            .flex()
            .items_center()
            .h(px(24.0))
            .gap(px(8.0))
            .px(px(4.0))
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
                div()
                    .flex_none()
                    .w(px(92.0))
                    .truncate()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(row.occurred_at.chars().take(19).collect::<String>()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.0))
                    .truncate()
                    .text_size(px(10.5))
                    .child(row.instance_id.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .child(row.principal.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(90.0))
                    .truncate()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(row.action.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(80.0))
                    .truncate()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(tooltip_text),
            )
            .into_any_element()
    }

    fn render_trends_tab(&self) -> Div {
        let trends = if !self.reports.principal.trim().is_empty() {
            self.reports
                .principal_report
                .as_ref()
                .map(|report| &report.trends)
        } else {
            self.reports
                .instance_report
                .as_ref()
                .map(|report| &report.trends)
        };
        match trends {
            Some(trends) => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .py(px(6.0))
                .child(series_chart("POR DÍA", &trends.day, 90.0))
                .child(series_chart("POR HORA", &trends.hour, 70.0))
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
                                .child(format!(
                                    "COMPARACIÓN CON EL PERIODO ANTERIOR · {} eventos",
                                    format::format_count(trends.previous.total)
                                )),
                        )
                        .child(trend_comparison(&trends.previous)),
                ),
            None => empty_state(
                "Sin tendencias",
                "Carga el informe de instancia (o busca un usuario) para ver la evolución.",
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
            .unwrap_or("todos");
        filters = filters.child(
            action_button("decision-scope", format!("ámbito: {scope}"), theme().text).on_click(
                cx.listener(|this, _, _, cx| {
                    this.reports.decision_scope = match this.reports.decision_scope {
                        None => Some("principal"),
                        Some("principal") => Some("instance"),
                        Some("instance") => Some("risk"),
                        Some(_) => None,
                    };
                    this.refresh_reports(cx);
                }),
            ),
        );
        let status = self
            .reports
            .decision_status
            .map(DecisionStatus::label)
            .unwrap_or("todos");
        filters = filters.child(
            action_button("decision-status", format!("estado: {status}"), theme().text).on_click(
                cx.listener(|this, _, _, cx| {
                    this.reports.decision_status = match this.reports.decision_status {
                        None => Some(DecisionStatus::Revisado),
                        Some(status) => {
                            let next = status.next();
                            (next != DecisionStatus::Revisado).then_some(next)
                        }
                    };
                    this.reports.decision_pending = false;
                    this.refresh_reports(cx);
                }),
            ),
        );
        filters = filters.child(
            action_button(
                "decision-pending",
                if self.reports.decision_pending {
                    "solo pendientes"
                } else {
                    "todas"
                },
                theme().text,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.reports.decision_pending = !this.reports.decision_pending;
                this.reports.decision_status = None;
                this.refresh_reports(cx);
            })),
        );
        if self.active_admin() {
            filters = filters.child(
                action_button("decision-new", "Nueva decisión (n)", theme().accent)
                    .on_click(cx.listener(|this, _, _, cx| this.open_decision_form(cx))),
            );
            if self.reports.decisions.is_some() {
                filters = filters.child(
                    action_button("decision-delete", "Eliminar (d)", theme().danger)
                        .on_click(cx.listener(|this, _, _, cx| this.delete_selected_decision(cx))),
                );
            }
        }
        let mut column = div().flex().flex_col().gap(px(4.0)).child(filters);
        if let Some(form) = &self.reports.decision_form {
            column = column.child(self.render_decision_form(form, cx));
        }
        if let Some(page) = &self.reports.decisions {
            column = column.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(format!(
                        "{} decisiones · mostrando {}",
                        format::format_count(page.total),
                        page.items.len()
                    )),
            );
            if page.items.is_empty() {
                column = column.child(empty_state(
                    "Sin decisiones guardadas",
                    "Cambia los filtros o crea una decisión desde un informe.",
                ));
            } else {
                let mut rows = div().flex().flex_col().gap(px(1.0));
                for (index, decision) in page.items.iter().enumerate() {
                    rows = rows.child(self.render_decision_row(index, decision, cx));
                }
                column = column.child(rows);
            }
        } else if self.reports.loading {
            column = column.child(empty_state(
                "Cargando decisiones…",
                "Consultando el plano de control.",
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
                    .child(format::format_exact(&decision.created_at)),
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
                            .child(format!(
                                "Decisión · {} · {}",
                                scope_label(&form.scope),
                                form.subject
                            )),
                    )
                    .child(
                        action_button("decision-cancel", "Cancelar (Esc)", theme().muted).on_click(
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
                            .child("estado"),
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
                            .child("comentario"),
                    )
                    .child(
                        self.text_field_lines(
                            FieldId::ReportComment,
                            "comentario opcional (máx. 2000)…",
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
                        "Guardando…"
                    } else {
                        "Guardar (Enter)"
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

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-05-20T15:30:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn range_presets_are_inclusive_days_and_custom_is_validated() {
        let n = now();
        assert_eq!(
            range_bounds(ReportRange::Today, n, "", "").unwrap(),
            ("2026-05-20".to_string(), "2026-05-20".to_string())
        );
        assert_eq!(
            range_bounds(ReportRange::Last7d, n, "", "").unwrap(),
            ("2026-05-14".to_string(), "2026-05-20".to_string())
        );
        assert_eq!(
            range_bounds(ReportRange::Last30d, n, "", "").unwrap(),
            ("2026-04-21".to_string(), "2026-05-20".to_string())
        );
        assert_eq!(
            range_bounds(ReportRange::Custom, n, " 2026-01-01 ", "2026-01-31").unwrap(),
            ("2026-01-01".to_string(), "2026-01-31".to_string())
        );
        assert!(range_bounds(ReportRange::Custom, n, "", "2026-01-31").is_err());
        assert!(range_bounds(ReportRange::Custom, n, "2026-02-01", "2026-01-31").is_err());
        assert!(range_bounds(ReportRange::Custom, n, "ayer", "hoy").is_err());
        assert_eq!(ReportRange::Last30d.next(), ReportRange::Custom);
        assert_eq!(ReportRange::Custom.next(), ReportRange::Today);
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
            from: "2026-05-01".to_string(),
            to: "2026-05-02".to_string(),
            instance: Some("sql 01".to_string()),
            principal: Some("sa".to_string()),
            preset: Some("xp_cmdshell_use".to_string()),
            timezone: Some("America/Mexico_City".to_string()),
            dba: Some("sa,dba".to_string()),
        };
        assert_eq!(
            query.principal_path(),
            "/api/reports/principal?principal=sa&from=2026-05-01&to=2026-05-02&instance=sql%2001"
        );
        assert_eq!(
            query.instance_path(),
            "/api/reports/instance?from=2026-05-01&to=2026-05-02&instance=sql%2001"
        );
        assert_eq!(
            query.risk_path(),
            "/api/reports/risk?preset=xp_cmdshell_use&from=2026-05-01&to=2026-05-02&instance=sql%2001&timezone=America%2FMexico_City&dba=sa%2Cdba"
        );
        assert_eq!(
            query.export_path(api::ReportKind::Principal, api::ReportFormat::Csv),
            "/api/reports/export?kind=principal&format=csv&principal=sa&from=2026-05-01&to=2026-05-02&instance=sql%2001"
        );
        let risk_pdf = query.export_path(api::ReportKind::Risk, api::ReportFormat::Pdf);
        assert!(
            risk_pdf.starts_with("/api/reports/export?kind=risk&format=pdf&preset=xp_cmdshell_use")
        );
        assert!(risk_pdf.contains("timezone=America%2FMexico_City"));
        // The instance filter is optional and omitted when empty.
        let bare = api::ReportQuery {
            from: "2026-05-01".to_string(),
            to: "2026-05-02".to_string(),
            ..api::ReportQuery::default()
        };
        assert_eq!(
            bare.instance_path(),
            "/api/reports/instance?from=2026-05-01&to=2026-05-02"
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
        state.range = ReportRange::Today;
        state.instance = Some("sql-01".to_string());
        state.principal = " sa ".to_string();
        state.risk_preset = RiskPreset::DdlByNonDba;
        let query = state.query(now()).unwrap();
        assert_eq!(query.from, "2026-05-20");
        assert_eq!(query.to, "2026-05-20");
        assert_eq!(query.instance.as_deref(), Some("sql-01"));
        assert_eq!(query.principal.as_deref(), Some("sa"));
        assert_eq!(query.preset.as_deref(), Some("ddl_by_non_dba"));
        state.principal = "   ".to_string();
        assert!(state.query(now()).unwrap().principal.is_none());
        state.range = ReportRange::Custom;
        state.custom_from = "nope".to_string();
        assert!(state.query(now()).is_err());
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
        assert_eq!(PRINCIPAL_EMPTY_TITLE, "Escribí un usuario y presioná Enter");
        assert_eq!(PRINCIPAL_HELP, "Coincidencia exacta o con comodines * y ?");
        assert_eq!(PRINCIPAL_PLACEHOLDER, "ej. User_Dev_02 o User_Dev_*");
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
