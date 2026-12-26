//! Audit health in the console: status chips, the short reason of an agent,
//! the Panel card rows, the sidebar / status-bar counts and the Agents detail.
//! The pure part is unit tested; the rendering is at the end of the file.

use super::health_detail;
use crate::api::{Agent, AuditHealth};
use crate::format;
use crate::i18n;

/// Rows the Panel card lists before summarising the rest.
pub const DASHBOARD_ROWS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthStatus {
    Ok,
    Warn,
    Critical,
    Unknown,
}

impl HealthStatus {
    fn severity(self) -> u8 {
        match self {
            HealthStatus::Critical => 3,
            HealthStatus::Warn => 2,
            HealthStatus::Unknown => 1,
            HealthStatus::Ok => 0,
        }
    }
}

pub fn status_of(agent: &Agent) -> HealthStatus {
    match agent.health.as_ref().map(|health| health.status.as_str()) {
        Some("ok") => HealthStatus::Ok,
        Some("warn") => HealthStatus::Warn,
        Some("critical") => HealthStatus::Critical,
        _ => HealthStatus::Unknown,
    }
}

pub fn chip_label(status: HealthStatus) -> &'static str {
    match status {
        HealthStatus::Ok => i18n::t("health_view.chip_ok"),
        HealthStatus::Warn => i18n::t("health_view.chip_warn"),
        HealthStatus::Critical => i18n::t("health_view.chip_critical"),
        HealthStatus::Unknown => i18n::t("health_view.chip_unknown"),
    }
}

pub fn format_lag(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "<1 min".to_string(),
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

fn format_disk(bytes: i64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes.max(0) as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else {
        format!("{:.0} MB", value / MB)
    }
}

/// Short main reason of an agent, e.g. "atraso 42 min"; empty when it is ok.
pub fn reason_text(agent: &Agent) -> String {
    let no_data = i18n::t("health_view.no_health_data").to_string();
    let Some(health) = &agent.health else {
        return no_data;
    };
    let Some(reason) = health.reasons.first() else {
        return if status_of(agent) == HealthStatus::Unknown {
            no_data
        } else {
            String::new()
        };
    };
    match reason.code.as_str() {
        "audit_disabled" => i18n::t("health_view.audit_disabled").to_string(),
        "audit_stopped" => i18n::t("health_view.audit_stopped").to_string(),
        "read_error" => i18n::t("health_view.read_error").to_string(),
        "audit_script_outdated" => i18n::t("health_view.script_outdated").to_string(),
        "lag" => match health.audits.iter().filter_map(|a| a.lag_seconds).max() {
            Some(lag) => i18n::t_fmt(
                "health_view.lag",
                &[("value", &format_lag(lag))],
            ),
            None => reason.message.clone(),
        },
        "disk_low" => match health.audits.iter().filter_map(|a| a.disk_free_bytes).min() {
            Some(free) => i18n::t_fmt(
                "health_view.disk_low",
                &[("value", &format_disk(free))],
            ),
            None => reason.message.clone(),
        },
        "exclusions_degraded" | "coverage_at_risk" | "coverage_exceeded" => {
            if reason.message.trim().is_empty() {
                crate::api::health_reason_fallback(&reason.code).to_string()
            } else {
                reason.message.clone()
            }
        }
        "no_data" => no_data,
        "reading_degraded" | "audit_notice" => {
            super::health_detail::reason_label(&reason.code, &reason.message).to_string()
        }
        code if super::health_detail::is_drift(code) => {
            let others = health
                .reasons
                .iter()
                .skip(1)
                .filter(|other| super::health_detail::is_drift(&other.code))
                .count();
            if others == 0 {
                reason.message.clone()
            } else {
                i18n::t_fmt(
                    "health_view.more_drift",
                    &[
                        ("message", &reason.message),
                        ("others", &others.to_string()),
                    ],
                )
            }
        }
        _ => reason.message.clone(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthRow {
    pub instance_id: String,
    pub status: HealthStatus,
    pub reason: String,
    pub reported_at: Option<String>,
}

/// One row per instance (its worst agent), worst first; revoked agents are
/// gone and not listed.
pub fn health_rows(agents: &[Agent], instance: Option<&str>) -> Vec<HealthRow> {
    let mut rows: Vec<HealthRow> = Vec::new();
    for agent in agents.iter().filter(|agent| !agent.revoked) {
        if instance.is_some_and(|wanted| wanted != agent.instance_id) {
            continue;
        }
        let status = status_of(agent);
        let row = HealthRow {
            instance_id: agent.instance_id.clone(),
            status,
            reason: reason_text(agent),
            reported_at: agent
                .health
                .as_ref()
                .and_then(|health| health.reported_at.clone()),
        };
        match rows.iter_mut().find(|r| r.instance_id == row.instance_id) {
            Some(existing) if status.severity() > existing.status.severity() => *existing = row,
            Some(_) => {}
            None => rows.push(row),
        }
    }
    rows.sort_by(|a, b| {
        b.status
            .severity()
            .cmp(&a.status.severity())
            .then_with(|| a.instance_id.cmp(&b.instance_id))
    });
    rows
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardSummary {
    Empty,
    AllOk(usize),
    Attention {
        critical: usize,
        warn: usize,
        unknown: usize,
        total: usize,
    },
}

pub fn card_summary(rows: &[HealthRow]) -> CardSummary {
    if rows.is_empty() {
        return CardSummary::Empty;
    }
    let count = |status| rows.iter().filter(|row| row.status == status).count();
    let (critical, warn, unknown) = (
        count(HealthStatus::Critical),
        count(HealthStatus::Warn),
        count(HealthStatus::Unknown),
    );
    if critical + warn + unknown == 0 {
        CardSummary::AllOk(rows.len())
    } else {
        CardSummary::Attention {
            critical,
            warn,
            unknown,
            total: rows.len(),
        }
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn join_counts(critical: usize, warn: usize, unknown: usize) -> String {
    let mut parts = Vec::new();
    if critical > 0 {
        parts.push(plural(
            critical,
            i18n::t("health_view.critical_one"),
            i18n::t("health_view.critical_many"),
        ));
    }
    if warn > 0 {
        parts.push(plural(
            warn,
            i18n::t("health_view.warning_one"),
            i18n::t("health_view.warning_many"),
        ));
    }
    if unknown > 0 {
        parts.push(i18n::t_fmt(
            "health_view.unknown_count",
            &[("count", &unknown.to_string())],
        ));
    }
    parts.join(" · ")
}

pub fn card_hint(summary: &CardSummary) -> String {
    match summary {
        CardSummary::Empty => i18n::t("health_view.no_agents").to_string(),
        CardSummary::AllOk(count) => {
            let instances = plural(
                *count,
                i18n::t("health_view.instance_one"),
                i18n::t("health_view.instance_many"),
            );
            i18n::t_fmt("health_view.all_ok", &[("instances", &instances)])
        }
        CardSummary::Attention {
            critical,
            warn,
            unknown,
            ..
        } => join_counts(*critical, *warn, *unknown),
    }
}

/// Rows the card lists: none while everything is ok (compact line).
pub fn visible_rows(rows: &[HealthRow]) -> &[HealthRow] {
    match card_summary(rows) {
        CardSummary::Attention { .. } => &rows[..rows.len().min(DASHBOARD_ROWS)],
        _ => &[],
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HealthCounts {
    pub warn: usize,
    pub critical: usize,
}

impl HealthCounts {
    pub fn total(&self) -> usize {
        self.warn + self.critical
    }

    pub fn summary(&self) -> String {
        join_counts(self.critical, self.warn, 0)
    }
}

/// Agents (not revoked) in warn or critical.
pub fn attention_counts(agents: &[Agent]) -> HealthCounts {
    let mut counts = HealthCounts::default();
    for agent in agents.iter().filter(|agent| !agent.revoked) {
        match status_of(agent) {
            HealthStatus::Warn => counts.warn += 1,
            HealthStatus::Critical => counts.critical += 1,
            _ => {}
        }
    }
    counts
}

/// Agents of one instance, or all of them.
pub fn filter_agents<'a>(agents: &'a [Agent], instance: Option<&str>) -> Vec<&'a Agent> {
    agents
        .iter()
        .filter(|agent| instance.is_none_or(|wanted| agent.instance_id == wanted))
        .collect()
}

/// Detail lines of one audit path for the Agents view.
pub fn audit_detail(audit: &AuditHealth) -> Vec<String> {
    let mut lines = Vec::new();
    let title = match (audit.path.is_empty(), audit.audit_name.is_empty()) {
        (false, false) => format!("{} · {}", audit.path, audit.audit_name),
        (false, true) => audit.path.clone(),
        (true, _) => audit.audit_name.clone(),
    };
    lines.push(title);
    let enabled = audit
        .enabled
        .map(|on| if on { i18n::t("health_view.audit_enabled") } else { i18n::t("health_view.audit_disabled_flag") });
    let status = audit.status_desc.as_deref().filter(|s| !s.is_empty());
    match (enabled, status) {
        (Some(enabled), Some(status)) => lines.push(i18n::t_fmt(
            "health_view.status_both",
            &[("enabled", enabled), ("status", status)],
        )),
        (Some(enabled), None) => lines.push(i18n::t_fmt(
            "health_view.status_enabled",
            &[("enabled", enabled)],
        )),
        (None, Some(status)) => lines.push(i18n::t_fmt(
            "health_view.status_desc",
            &[("status", status)],
        )),
        (None, None) => {}
    }
    if let Some(lag) = audit.lag_seconds {
        lines.push(i18n::t_fmt(
            "health_view.audit_lag",
            &[("value", &format_lag(lag))],
        ));
    }
    if let Some(free) = audit.disk_free_bytes {
        lines.push(i18n::t_fmt(
            "health_view.audit_disk",
            &[("value", &format_disk(free))],
        ));
    }
    if let Some(line) = health_detail::reading_mode_line(&audit.reading_mode) {
        lines.push(line);
    }
    if let Some(line) = health_detail::notice_line(&audit.notice) {
        lines.push(line);
    }
    if let Some(error) = &audit.last_error {
        let message = error.message.as_deref().filter(|m| !m.is_empty());
        match (error.code, message) {
            (Some(code), Some(message)) => lines.push(i18n::t_fmt(
                "health_view.last_error_code_msg",
                &[("code", &code.to_string()), ("message", message)],
            )),
            (Some(code), None) => lines.push(i18n::t_fmt(
                "health_view.last_error_code",
                &[("code", &code.to_string())],
            )),
            (None, Some(message)) => lines.push(i18n::t_fmt(
                "health_view.last_error_msg",
                &[("message", message)],
            )),
            (None, None) => {}
        }
    }
    lines
}

/// "Hace 3 min" or a dash for a missing report time.
pub fn reported_label(value: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> String {
    match value.filter(|value| !value.is_empty()) {
        Some(value) => format::format_relative(value, now),
        None => "—".to_string(),
    }
}

// ---- rendering ---------------------------------------------------------------

use super::*;

fn status_color(status: HealthStatus) -> u32 {
    match status {
        HealthStatus::Ok => theme().success,
        HealthStatus::Warn => theme().warn,
        HealthStatus::Critical => theme().danger,
        HealthStatus::Unknown => theme().faint,
    }
}

/// "SALUD" cell of an agent row: chip with the main reason on hover; a click
/// opens the detail.
pub(super) fn health_cell(agent: &Agent, cx: &mut Context<ControlPlane>) -> Stateful<Div> {
    let status = status_of(agent);
    let reason = reason_text(agent);
    let tip = if reason.is_empty() {
        i18n::t("health_view.no_problems").to_string()
    } else {
        reason
    };
    let id = agent.id.clone();
    let cell = fixed_cell(
        status_cell(chip_label(status), status_color(status), None),
        super::W_HEALTH,
    );
    with_tip(cell, format!("agent-health-{}", agent.id), &tip).on_click(cx.listener(
        move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_agent_detail(id.clone(), cx);
        },
    ))
}

fn detail_line(text: String, color: u32, bold: bool) -> Div {
    div()
        .text_size(px(10.5))
        .when(bold, |line| line.font_weight(FontWeight::SEMIBOLD))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text)
}

/// Audit health detail under an agent row: reasons, then every audit path
/// with its status, lag, free disk and last read error.
pub(super) fn render_agent_detail(
    agent: &Agent,
    now: DateTime<Utc>,
    uncovered_only: bool,
    cx: &mut Context<ControlPlane>,
) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(34.0))
        .py(px(6.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .bg(rgb(theme().bg2));
    let status = status_of(agent);
    let Some(health) = agent
        .health
        .as_ref()
        .filter(|_| health_detail::has_detail(agent))
    else {
        return block.child(detail_line(
            i18n::t("health_view.no_detail_data").to_string(),
            theme().faint,
            false,
        ));
    };
    block = block.child(detail_line(
        i18n::t_fmt(
            "health_view.health_line",
            &[
                ("status", chip_label(status)),
                ("reported", &reported_label(health.reported_at.as_deref(), now)),
            ],
        ),
        status_color(status),
        true,
    ));
    let (drift, other): (Vec<_>, Vec<_>) = health
        .reasons
        .iter()
        .partition(|reason| health_detail::is_drift(&reason.code));
    for reason in other {
        let color = match health_detail::reason_severity(&reason.code) {
            // Informative reasons are not painted as a result.
            HealthStatus::Ok => theme().muted,
            severity => status_color(severity),
        };
        block = block.child(detail_line(
            format!(
                "• {}",
                health_detail::reason_label(&reason.code, &reason.message)
            ),
            color,
            false,
        ));
    }
    if !drift.is_empty() {
        block = block.child(detail_line(
            i18n::t("health_view.sql_config_heading").to_string(),
            theme().text,
            true,
        ));
        for reason in drift {
            block = block.child(detail_line(
                format!("  • {}", reason.message),
                status_color(health_detail::reason_severity(&reason.code)),
                false,
            ));
        }
    }
    for audit in &health.audits {
        let mut lines = audit_detail(audit).into_iter();
        let mut item = div().flex().flex_col().pt(px(3.0));
        if let Some(title) = lines.next() {
            item = item.child(detail_line(title, theme().text, true));
        }
        for line in lines {
            item = item.child(detail_line(format!("  {line}"), theme().muted, false));
        }
        block = block.child(item);
    }
    if let Some(summary) = health_detail::coverage_summary(&health.followed_coverage) {
        let label = if uncovered_only {
            i18n::t("health_view.show_all")
        } else {
            i18n::t("health_view.show_uncovered_only")
        };
        block = block.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .pt(px(4.0))
                .child(detail_line(summary, theme().text, true))
                .child(
                    action_button(
                        SharedString::from(format!("coverage-filter-{}", agent.id)),
                        label,
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.coverage_uncovered_only = !this.coverage_uncovered_only;
                        cx.notify();
                    })),
                ),
        );
        let rows = health_detail::coverage_rows(&health.followed_coverage, uncovered_only);
        if rows.is_empty() {
            block = block.child(detail_line(
                i18n::t("health_view.all_covered").to_string(),
                theme().success,
                false,
            ));
        }
        for (text, covered) in rows {
            let color = if covered { theme().muted } else { theme().warn };
            block = block.child(detail_line(format!("  {text}"), color, false));
        }
    }
    block
}

impl ControlPlane {
    /// Panel card "Salud de la auditoría": one row per instance, or one
    /// compact line while everything is ok.
    pub(super) fn render_health_card(&self, cx: &mut Context<Self>) -> Div {
        let Some(snapshot) = &self.snapshot else {
            return div();
        };
        let rows = health_rows(&snapshot.agents, self.dashboard_instance.as_deref());
        let summary = card_summary(&rows);
        let focused = self.dashboard_pane == DashboardPane::Health;
        let listed = visible_rows(&rows);
        let mut hint = card_hint(&summary);
        if focused && !listed.is_empty() {
            hint = i18n::t_fmt("health_view.card_focused_hint", &[("hint", &hint)]);
        }
        let mut section = dash_section_focus(i18n::t("health_view.card_title"), hint, focused);
        match &summary {
            CardSummary::Empty => {
                return section.child(dash_empty(i18n::t("health_view.card_empty")))
            }
            CardSummary::AllOk(_) => {
                return section.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().success))
                        .child(i18n::t("health_view.card_all_ok")),
                )
            }
            CardSummary::Attention { .. } => {}
        }
        let now = Utc::now();
        let selected = self.dashboard_selected[DashboardPane::Health.index()];
        for (index, row) in listed.iter().enumerate() {
            let is_selected = focused && index == selected;
            let instance_id = row.instance_id.clone();
            section = section.child(
                dashboard_list_row(format!("dash-health-{index}"), is_selected, true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dashboard_row_action(
                            DashboardRowAction::Agents {
                                instance_id: instance_id.clone(),
                            },
                            cx,
                        );
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(
                        &row.instance_id,
                        theme().text,
                        Some(150.0),
                        true,
                        11.0,
                    ))
                    .child(status_cell(
                        chip_label(row.status),
                        status_color(row.status),
                        Some(104.0),
                    ))
                    .child(cell_text(&row.reason, theme().muted, None, false, 10.5))
                    .child(cell_text(
                        &reported_label(row.reported_at.as_deref(), now),
                        theme().faint,
                        Some(96.0),
                        false,
                        10.5,
                    )),
            );
        }
        if rows.len() > listed.len() {
            section = section.child(dash_empty(&i18n::t_fmt(
                "health_view.card_more_instances",
                &[("count", &(rows.len() - listed.len()).to_string())],
            )));
        }
        section
    }

    /// Status-bar warning dot while any agent is in warn / critical.
    pub(super) fn render_health_status(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let counts = self.health_counts();
        if counts.total() == 0 {
            return None;
        }
        let color = if counts.critical > 0 {
            theme().danger
        } else {
            theme().warn
        };
        Some(
            div()
                .id("status-health")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .cursor_pointer()
                .child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(rgb(color)),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(rgb(color))
                        .child(i18n::t_fmt(
                            "health_view.status_bar",
                            &[("summary", &counts.summary())],
                        )),
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_view(View::Agents, cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Agent;
    use serde_json::json;

    fn agent(id: &str, instance: &str, health: Option<serde_json::Value>) -> Agent {
        let mut value = json!({
            "id": id, "instance_id": instance, "version": "1.0", "status": "ok",
            "online": true, "last_seen_at": null
        });
        if let Some(health) = health {
            value["health"] = health;
        }
        serde_json::from_value(value).unwrap()
    }

    fn stopped() -> serde_json::Value {
        json!({"status":"critical","reasons":[
            {"code":"audit_stopped","message":"La auditoría «x» no está iniciada (estado STOPPED)","path":"D:/a"},
            {"code":"lag","message":"Sin eventos nuevos hace 42 min","path":"D:/a"}],
            "audits":[{"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STOPPED","lag_seconds":2520}],
            "reported_at":"2026-01-01T00:00:00Z"})
    }

    fn lagging() -> serde_json::Value {
        json!({"status":"warn","reasons":[{"code":"lag","message":"Sin eventos nuevos hace 42 min","path":"D:/a"}],
            "audits":[{"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STARTED","lag_seconds":2520}],
            "reported_at":"2026-01-01T00:00:00Z"})
    }

    fn low_disk() -> serde_json::Value {
        json!({"status":"warn","reasons":[{"code":"disk_low","message":"Poco espacio en disco: 1.2 GB","path":"D:/a"}],
            "audits":[{"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STARTED","disk_free_bytes":1288490188},
                      {"path":"E:/b","audit_name":"y","enabled":true,"status_desc":"STARTED","disk_free_bytes":9000000000i64}],
            "reported_at":"2026-01-01T00:00:00Z"})
    }

    fn ok() -> serde_json::Value {
        json!({"status":"ok","reasons":[],"audits":[{"path":"D:/a","enabled":true,"status_desc":"STARTED","lag_seconds":3}],"reported_at":"2026-01-01T00:00:00Z"})
    }

    fn no_data() -> serde_json::Value {
        json!({"status":"unknown","reasons":[{"code":"no_data","message":"sin datos de salud","path":""}],"audits":[],"reported_at":null})
    }

    #[test]
    fn chip_text_follows_the_status_and_a_missing_health_is_no_data() {
        assert_eq!(status_of(&agent("a", "i", Some(ok()))), HealthStatus::Ok);
        assert_eq!(
            status_of(&agent("a", "i", Some(lagging()))),
            HealthStatus::Warn
        );
        assert_eq!(
            status_of(&agent("a", "i", Some(stopped()))),
            HealthStatus::Critical
        );
        assert_eq!(
            status_of(&agent("a", "i", Some(no_data()))),
            HealthStatus::Unknown
        );
        assert_eq!(status_of(&agent("a", "i", None)), HealthStatus::Unknown);
        assert_eq!(
            status_of(&agent(
                "a",
                "i",
                Some(json!({"status":"weird","reasons":[],"audits":[]}))
            )),
            HealthStatus::Unknown
        );
        assert_eq!(chip_label(HealthStatus::Ok), "ok");
        assert_eq!(chip_label(HealthStatus::Warn), "advertencia");
        assert_eq!(chip_label(HealthStatus::Critical), "crítico");
        assert_eq!(chip_label(HealthStatus::Unknown), "sin datos");
    }

    #[test]
    fn lag_and_disk_are_formatted_for_a_glance() {
        assert_eq!(format_lag(0), "<1 min");
        assert_eq!(format_lag(59), "<1 min");
        assert_eq!(format_lag(2520), "42 min");
        assert_eq!(format_lag(3600), "1 h");
        assert_eq!(format_lag(7500), "2 h 5 min");
        assert_eq!(format_lag(-5), "<1 min");
    }

    #[test]
    fn main_reason_is_short_and_comes_from_the_worst_reason() {
        assert_eq!(
            reason_text(&agent("a", "i", Some(stopped()))),
            "auditoría detenida"
        );
        assert_eq!(
            reason_text(&agent("a", "i", Some(lagging()))),
            "atraso 42 min"
        );
        assert_eq!(
            reason_text(&agent("a", "i", Some(low_disk()))),
            "disco 1.2 GB libres"
        );
        assert_eq!(reason_text(&agent("a", "i", Some(ok()))), "");
        assert_eq!(
            reason_text(&agent("a", "i", Some(no_data()))),
            "sin datos de salud"
        );
        assert_eq!(reason_text(&agent("a", "i", None)), "sin datos de salud");
        let disabled = json!({"status":"critical","reasons":[{"code":"audit_disabled","message":"x","path":"p"}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(disabled))),
            "auditoría deshabilitada"
        );
        let read = json!({"status":"critical","reasons":[{"code":"read_error","message":"x","path":"p"}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(read))),
            "error de lectura"
        );
        // An unknown code falls back to the server's own message.
        let other = json!({"status":"warn","reasons":[{"code":"new_thing","message":"Algo nuevo","path":"p"}],"audits":[]});
        assert_eq!(reason_text(&agent("a", "i", Some(other))), "Algo nuevo");
    }

    #[test]
    fn evasion_reasons_show_their_message_and_count_the_other_drift_findings() {
        let offline = json!({"status":"critical","reasons":[
            {"code":"agent_offline","message":"Agente sin reportar desde hace 12 min","path":""}],
            "audits":[],"reported_at":"2026-01-01T00:00:00Z"});
        assert_eq!(
            reason_text(&agent("a", "i", Some(offline))),
            "Agente sin reportar desde hace 12 min"
        );
        let drift = json!({"status":"critical","reasons":[
            {"code":"audit_drift","message":"Falta el grupo AUDIT_CHANGE_GROUP en la especificación del servidor","path":""},
            {"code":"audit_drift","message":"La especificación SqlAuditPlatform_DB está deshabilitada en evodb","path":""},
            {"code":"audit_drift_extra","message":"Grupo adicional X en la especificación del servidor","path":""},
            {"code":"lag","message":"Sin eventos nuevos hace 42 min","path":"D:/a"}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(drift))),
            "Falta el grupo AUDIT_CHANGE_GROUP en la especificación del servidor (+2 más de configuración)"
        );
        let single = json!({"status":"critical","reasons":[
            {"code":"audit_drift","message":"Falta la especificación de xp_cmdshell en master","path":""}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(single))),
            "Falta la especificación de xp_cmdshell en master"
        );
        let unknown = json!({"status":"warn","reasons":[
            {"code":"drift_unknown","message":"Sin permiso para verificar la configuración","path":""}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(unknown))),
            "Sin permiso para verificar la configuración"
        );
    }

    #[test]
    fn coverage_and_degraded_reasons_use_the_server_message_or_a_descriptor() {
        for (code, message, fallback) in [
            (
                "exclusions_degraded",
                "Reglas de exclusión reducidas: 3 aplican; se reintentará el conjunto completo en 10 min",
                "reglas de exclusión reducidas; se reintentará aplicar el conjunto completo",
            ),
            (
                "coverage_at_risk",
                "Cobertura de auditoría: ~10.0 h; el agente está atrasado 6.0 h",
                "cobertura de auditoría en riesgo: el agente va retrasado",
            ),
            (
                "coverage_exceeded",
                "Cobertura de auditoría: ~10.0 h; el agente está atrasado 11.0 h",
                "cobertura de auditoría superada: el agente puede estar perdiendo eventos",
            ),
        ] {
            let with_message = json!({"status":"warn","reasons":[
                {"code":code,"message":message,"path":"D:/a"}],"audits":[]});
            assert_eq!(
                reason_text(&agent("a", "i", Some(with_message))),
                message,
                "{code}"
            );
            let without_message = json!({"status":"warn","reasons":[
                {"code":code,"message":"","path":"D:/a"}],"audits":[]});
            assert_eq!(
                reason_text(&agent("a", "i", Some(without_message))),
                fallback,
                "{code}"
            );
        }
        let multiple = json!({"status":"critical","reasons":[
            {"code":"coverage_exceeded","message":"Cobertura superada 11.0 h","path":"D:/a"},
            {"code":"exclusions_degraded","message":"Reglas reducidas 10 min","path":"D:/a"},
            {"code":"lag","message":"Atraso 42 min","path":"D:/a"}],
            "audits":[]});
        let agent = agent("a", "i", Some(multiple));
        assert_eq!(reason_text(&agent), "Cobertura superada 11.0 h");
        assert_eq!(agent.health.as_ref().unwrap().reasons.len(), 3);
        assert!(health_detail::has_detail(&agent));
    }

    #[test]
    fn rows_list_one_instance_each_worst_first_and_skip_revoked_agents() {
        let mut revoked = agent("r", "gone", Some(stopped()));
        revoked.revoked = true;
        let agents = vec![
            agent("a1", "sql-b", Some(ok())),
            agent("a2", "sql-a", Some(lagging())),
            agent("a3", "sql-c", Some(stopped())),
            agent("a4", "sql-d", None),
            revoked,
            agent("a5", "sql-a", Some(ok())),
        ];
        let rows = health_rows(&agents, None);
        let order: Vec<(&str, HealthStatus)> = rows
            .iter()
            .map(|row| (row.instance_id.as_str(), row.status))
            .collect();
        assert_eq!(
            order,
            vec![
                ("sql-c", HealthStatus::Critical),
                ("sql-a", HealthStatus::Warn),
                ("sql-d", HealthStatus::Unknown),
                ("sql-b", HealthStatus::Ok),
            ]
        );
        assert_eq!(rows[0].reason, "auditoría detenida");
        assert_eq!(rows[0].reported_at.as_deref(), Some("2026-01-01T00:00:00Z"));
        assert_eq!(rows[2].reported_at, None);
        let scoped = health_rows(&agents, Some("sql-b"));
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].instance_id, "sql-b");
    }

    #[test]
    fn card_is_compact_only_when_every_instance_is_ok() {
        let all_ok = health_rows(
            &[agent("a", "i1", Some(ok())), agent("b", "i2", Some(ok()))],
            None,
        );
        assert_eq!(card_summary(&all_ok), CardSummary::AllOk(2));
        assert_eq!(card_hint(&card_summary(&all_ok)), "todo ok · 2 instancias");
        let one = health_rows(&[agent("a", "i1", Some(ok()))], None);
        assert_eq!(card_hint(&card_summary(&one)), "todo ok · 1 instancia");
        assert_eq!(card_summary(&[]), CardSummary::Empty);
        assert_eq!(card_hint(&CardSummary::Empty), "sin agentes registrados");
        let mixed = health_rows(
            &[
                agent("a", "i1", Some(ok())),
                agent("b", "i2", Some(stopped())),
                agent("c", "i3", Some(lagging())),
                agent("d", "i4", Some(low_disk())),
                agent("e", "i5", None),
            ],
            None,
        );
        assert_eq!(
            card_summary(&mixed),
            CardSummary::Attention {
                critical: 1,
                warn: 2,
                unknown: 1,
                total: 5
            }
        );
        assert_eq!(
            card_hint(&card_summary(&mixed)),
            "1 crítico · 2 advertencias · 1 sin datos"
        );
        // The list shows at most DASHBOARD_ROWS rows; the rest is counted.
        assert_eq!(visible_rows(&mixed).len(), mixed.len().min(DASHBOARD_ROWS));
        assert_eq!(visible_rows(&all_ok).len(), 0, "compact card has no rows");
    }

    #[test]
    fn badge_counts_warn_and_critical_agents_and_ignores_the_rest() {
        let mut revoked = agent("r", "gone", Some(stopped()));
        revoked.revoked = true;
        let agents = vec![
            agent("a1", "i1", Some(ok())),
            agent("a2", "i2", Some(lagging())),
            agent("a3", "i3", Some(stopped())),
            agent("a4", "i4", None),
            revoked,
        ];
        assert_eq!(
            attention_counts(&agents),
            HealthCounts {
                warn: 1,
                critical: 1
            }
        );
        assert_eq!(attention_counts(&[]), HealthCounts::default());
        assert_eq!(attention_counts(&agents[..1]).total(), 0);
        assert_eq!(attention_counts(&agents).total(), 2);
        assert_eq!(
            attention_counts(&agents).summary(),
            "1 crítico · 1 advertencia"
        );
        assert_eq!(
            HealthCounts {
                warn: 2,
                critical: 0
            }
            .summary(),
            "2 advertencias"
        );
    }

    #[test]
    fn instance_filter_keeps_only_that_instances_agents() {
        let agents = vec![
            agent("a1", "i1", None),
            agent("a2", "i2", None),
            agent("a3", "i1", None),
        ];
        assert_eq!(filter_agents(&agents, None).len(), 3);
        let ids: Vec<&str> = filter_agents(&agents, Some("i1"))
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(ids, ["a1", "a3"]);
        assert!(filter_agents(&agents, Some("nope")).is_empty());
    }

    #[test]
    fn audit_detail_lists_status_lag_disk_and_last_error_per_path() {
        let h = agent(
            "a",
            "i",
            Some(json!({"status":"critical","reasons":[],"audits":[
            {"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STARTED","lag_seconds":2520,
             "disk_free_bytes":1288490188,"last_error":{"code":33224,"message":"missing files"}},
            {"path":"E:/b","audit_name":"y","enabled":false,"status_desc":null},
            {"path":"F:/c","enabled":null,"status_desc":null,"last_error":{"code":null,"message":"boom"}}]})),
        );
        let audits = &h.health.as_ref().unwrap().audits;
        assert_eq!(
            audit_detail(&audits[0]),
            vec![
                "D:/a · x".to_string(),
                "estado: habilitada · STARTED".to_string(),
                "atraso: 42 min".to_string(),
                "disco: 1.2 GB libres".to_string(),
                "último error: código 33224 — missing files".to_string(),
            ]
        );
        assert_eq!(
            audit_detail(&audits[1]),
            vec!["E:/b · y".to_string(), "estado: deshabilitada".to_string()]
        );
        assert_eq!(
            audit_detail(&audits[2]),
            vec!["F:/c".to_string(), "último error: boom".to_string()]
        );
    }

    #[test]
    fn reading_degraded_reason_is_said_with_the_message_or_a_descriptor() {
        let with_message = json!({"status":"warn","reasons":[
            {"code":"reading_degraded","message":"El agente lee la ruta con un solo cursor","path":"D:/a"}],
            "audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(with_message))),
            "El agente lee la ruta con un solo cursor"
        );
        let without_message = json!({"status":"warn","reasons":[
            {"code":"reading_degraded","message":"","path":"D:/a"}],"audits":[]});
        assert_eq!(
            reason_text(&agent("a", "i", Some(without_message))),
            "lectura degradada de auditoría"
        );
    }

    #[test]
    fn audit_detail_shows_the_reading_mode_only_when_reported() {
        let h = agent(
            "a",
            "i",
            Some(json!({"status":"warn","reasons":[],"audits":[
                {"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STARTED","reading_mode":"whole_pattern"},
                {"path":"E:/b","audit_name":"y","enabled":true,"status_desc":"STARTED","reading_mode":"full_scan_fallback"},
                {"path":"F:/c","audit_name":"z","enabled":true,"status_desc":"STARTED","reading_mode":"future_mode"},
                {"path":"G:/d","audit_name":"w","enabled":true,"status_desc":"STARTED","reading_mode":""},
                {"path":"H:/e","audit_name":"v","enabled":true,"status_desc":"STARTED"}]})),
        );
        let audits = &h.health.as_ref().unwrap().audits;
        assert_eq!(audits[0].reading_mode, "whole_pattern");
        assert!(audit_detail(&audits[0])
            .contains(&"modo de lectura: Patrón completo".to_string()));
        assert!(audit_detail(&audits[1])
            .contains(&"modo de lectura: Respaldo de lectura completa".to_string()));
        assert!(audit_detail(&audits[2])
            .contains(&"modo de lectura: future_mode".to_string()));
        for old in &audits[3..] {
            assert!(
                !audit_detail(old).iter().any(|line| line.contains("modo de lectura")),
                "old agents hide the reading mode"
            );
        }
    }

    #[test]
    fn audit_notice_reason_and_notice_line_are_localized_and_hidden_when_empty() {
        let with_message = json!({"status":"warn","reasons":[
            {"code":"audit_notice","message":"Algunos registros no se pudieron leer","path":"D:/a"}],
            "audits":[
                {"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STARTED",
                 "notice":"Registros ilegibles en audit_7"},
                {"path":"E:/b","audit_name":"y","enabled":true,"status_desc":"STARTED"}]});
        let with_notice_agent = agent("a", "i", Some(with_message));
        assert_eq!(
            reason_text(&with_notice_agent),
            "Algunos registros no se pudieron leer"
        );
        let audits = &with_notice_agent.health.as_ref().unwrap().audits;
        assert!(audit_detail(&audits[0])
            .contains(&"aviso: Registros ilegibles en audit_7".to_string()));
        assert!(!audit_detail(&audits[1])
            .iter()
            .any(|line| line.contains("aviso:")));

        let without_message = json!({"status":"warn","reasons":[
            {"code":"audit_notice","message":"","path":"D:/a"}],"audits":[]});
        assert!(reason_text(&agent("a", "i", Some(without_message))).contains("aviso"));
    }
}
