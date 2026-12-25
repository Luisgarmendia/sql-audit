//! Shared building blocks of the TUI screens: loadable data, list selection,
//! pane focus, the effects a screen can ask the event loop for, and small
//! render helpers. Screens keep their rules here so they are unit-testable
//! without a terminal.

pub mod agents;
pub mod alarms;
pub mod audit;
pub mod logs;
pub mod panel;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use sql_audit_desktop::api::{Filters, IncidentStatus};
use sql_audit_desktop::i18n;

use crate::ui::UiTheme;

/// Minimum width at which a screen shows its detail beside the table.
pub const WIDE_WIDTH: u16 = 120;

/// Data of one screen: not asked yet, in flight, loaded, or failed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Load<T> {
    #[default]
    Loading,
    Ready(T),
    Error(String),
}

impl<T> Load<T> {
    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        match self {
            Load::Error(message) => Some(message),
            _ => None,
        }
    }
}

/// One row selection, clamped to the length of the data it points into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    index: usize,
}

impl Selection {
    pub fn index(&self) -> usize {
        self.index
    }

    pub fn reset(&mut self) {
        self.index = 0;
    }

    /// Keeps the selection inside `len` rows; empty data selects nothing.
    pub fn clamp(&mut self, len: usize) {
        if len == 0 {
            self.index = 0;
        } else {
            self.index = self.index.min(len - 1);
        }
    }

    pub fn down(&mut self, len: usize) {
        if len > 0 {
            self.index = (self.index + 1).min(len - 1);
        }
    }

    pub fn up(&mut self, len: usize) {
        if len == 0 {
            self.index = 0;
            return;
        }
        self.index = self.index.min(len - 1).saturating_sub(1);
    }
}

/// Where the keyboard goes inside a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    Filters,
    Tabs,
    #[default]
    Table,
    Detail,
}

/// Next pane of a screen, wrapping around its own list.
pub fn next_pane(current: Pane, panes: &[Pane]) -> Pane {
    cycle_pane(current, panes, 1)
}

pub fn prev_pane(current: Pane, panes: &[Pane]) -> Pane {
    cycle_pane(current, panes, panes.len().saturating_sub(1))
}

fn cycle_pane(current: Pane, panes: &[Pane], step: usize) -> Pane {
    if panes.is_empty() {
        return current;
    }
    let index = panes
        .iter()
        .position(|pane| *pane == current)
        .unwrap_or_default();
    panes[(index + step) % panes.len()]
}

/// Something a screen needs the event loop to do after a key. The variants
/// carry whole filter structs, so the size difference is expected.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenEffect {
    LoadAudit {
        filters: Filters,
        offset: usize,
    },
    LoadAuditRelated {
        incident_id: String,
        offset: usize,
    },
    LoadAlarms {
        rule_id: Option<String>,
        status: IncidentStatus,
    },
    LoadAlarmDetail {
        incident_id: String,
    },
    LoadAlarmEvents {
        incident_id: String,
        offset: usize,
    },
    LoadAgentLogs {
        instance: Option<String>,
        before: Option<String>,
    },
    OpenAgents {
        instance_id: String,
    },
    CloseLogs,
    CopyOsc52(String),
    ShowUrl(String),
}

/// Result of handing one action to a screen: whether the screen consumed it
/// and, when it did, what the event loop must do next.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScreenOutcome {
    pub handled: bool,
    pub effect: Option<ScreenEffect>,
}

impl ScreenOutcome {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn handled() -> Self {
        Self {
            handled: true,
            effect: None,
        }
    }

    pub fn effect(effect: ScreenEffect) -> Self {
        Self {
            handled: true,
            effect: Some(effect),
        }
    }
}

/// Next page of a server-paged list of `limit` rows, if any.
pub fn next_page_offset(offset: usize, total: i64, limit: usize) -> Option<usize> {
    if total <= 0 || limit == 0 {
        return None;
    }
    let next = offset.checked_add(limit)?;
    (next < total as usize).then_some(next)
}

/// Previous page of a server-paged list of `limit` rows, if any.
pub fn prev_page_offset(offset: usize, limit: usize) -> Option<usize> {
    (offset > 0).then(|| offset.saturating_sub(limit))
}

/// Plain Spanish placeholder of a screen that has nothing to show.
pub fn empty_lines(message: &str, hint: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(message.to_string()),
        Line::from(hint.to_string()),
    ]
}

/// Lines for the loading, error and empty states of a screen. `None` when the
/// data is ready and not empty, so the caller draws its content.
pub fn state_lines<T>(
    load: &Load<T>,
    is_empty: impl FnOnce(&T) -> bool,
    empty: Vec<Line<'static>>,
) -> Option<Vec<Line<'static>>> {
    match load {
        Load::Loading => Some(vec![Line::from(i18n::t("tui.common.loading"))]),
        Load::Error(message) => Some(vec![
            Line::from(i18n::t_fmt(
                "tui.common.load_error",
                &[("message", message)],
            )),
            Line::from(i18n::t("tui.common.retry_hint")),
        ]),
        Load::Ready(data) if is_empty(data) => Some(empty),
        Load::Ready(_) => None,
    }
}

/// Bold `label: value` line of a detail pane.
pub fn kv(label: &str, value: impl Into<String>) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{label}: "),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::raw(value.into()),
    ])
}

/// Section heading of a detail pane.
pub fn section(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        title.to_string(),
        Style::default().add_modifier(Modifier::BOLD),
    ))
}

pub fn muted(text: impl Into<String>) -> Line<'static> {
    Line::from(text.into())
}

/// `clave acción · clave acción` hint line.
pub fn hints(parts: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, label)) in parts.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw(" · "));
        }
        spans.push(Span::styled(
            (*key).to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(format!(" {label}")));
    }
    Line::from(spans)
}

/// Localized label of an audit-health status.
pub fn health_label(status: &str) -> String {
    match status.trim().to_ascii_lowercase().as_str() {
        "" => i18n::t("tui.health.no_data").to_string(),
        "ok" => i18n::t("tui.health.ok").to_string(),
        "warn" | "warning" => i18n::t("tui.health.warn").to_string(),
        "critical" => i18n::t("tui.health.critical").to_string(),
        "offline" => i18n::t("tui.health.offline").to_string(),
        other => other.to_string(),
    }
}

/// Style of an audit-health status chip.
pub fn health_style(theme: UiTheme, status: &str) -> Style {
    match status.trim().to_ascii_lowercase().as_str() {
        "ok" => theme.ok(),
        "warn" | "warning" => theme.warn(),
        "critical" => theme.error(),
        _ => theme.muted(),
    }
}

/// `[estado]` chip.
pub fn health_chip(theme: UiTheme, status: &str) -> Span<'static> {
    Span::styled(
        format!("[{}]", health_label(status)),
        health_style(theme, status),
    )
}

/// `n/p` paging hint for a detail pane with its own event page.
pub fn related_page_line(offset: usize, limit: usize, total: i64) -> String {
    sql_audit_desktop::format::format_event_page(offset, limit, total)
        .unwrap_or_else(|| i18n::t("tui.related.no_events").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines_text(lines: &[Line<'static>]) -> String {
        lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn selection_is_clamped_to_the_data() {
        let mut selection = Selection::default();
        selection.clamp(0);
        assert_eq!(selection.index(), 0);
        selection.down(3);
        assert_eq!(selection.index(), 1);
        selection.down(3);
        selection.down(3);
        assert_eq!(selection.index(), 2);
        selection.clamp(1);
        assert_eq!(selection.index(), 0);
        selection.up(1);
        assert_eq!(selection.index(), 0);
        selection.reset();
        assert_eq!(selection.index(), 0);
    }

    #[test]
    fn panes_cycle_forward_and_backwards() {
        let panes = [Pane::Filters, Pane::Table, Pane::Detail];
        assert_eq!(next_pane(Pane::Filters, &panes), Pane::Table);
        assert_eq!(next_pane(Pane::Detail, &panes), Pane::Filters);
        assert_eq!(prev_pane(Pane::Filters, &panes), Pane::Detail);
        assert_eq!(prev_pane(Pane::Table, &panes), Pane::Filters);
        assert_eq!(next_pane(Pane::Table, &[]), Pane::Table);
    }

    #[test]
    fn loadable_state_draws_loading_error_and_empty() {
        let loading: Load<Vec<u8>> = Load::Loading;
        assert_eq!(
            lines_text(&state_lines(&loading, |rows| rows.is_empty(), vec![]).unwrap()),
            "Cargando…"
        );

        let error: Load<Vec<u8>> = Load::Error("sin conexión".into());
        let text = lines_text(&state_lines(&error, |rows| rows.is_empty(), vec![]).unwrap());
        assert!(text.contains("No se pudieron cargar los datos: sin conexión"));
        assert!(text.contains("Pulsa r para reintentar."));

        let empty: Load<Vec<u8>> = Load::Ready(Vec::new());
        let text = lines_text(
            &state_lines(
                &empty,
                |rows| rows.is_empty(),
                empty_lines("Sin datos", "otra cosa"),
            )
            .unwrap(),
        );
        assert!(text.contains("Sin datos"));

        let ready: Load<Vec<u8>> = Load::Ready(vec![1]);
        assert!(state_lines(&ready, |rows| rows.is_empty(), vec![]).is_none());
        assert!(ready.ready().is_some());
        assert_eq!(loading.error(), None);
    }

    #[test]
    fn health_labels_are_plain_spanish() {
        assert_eq!(health_label(""), "sin datos");
        assert_eq!(health_label("ok"), "correcto");
        assert_eq!(health_label("WARN"), "aviso");
        assert_eq!(health_label("critical"), "crítico");
        assert_eq!(health_label("offline"), "sin conexión");
        assert_eq!(health_label("weird"), "weird");
    }

    #[test]
    fn kv_section_and_hints_render_their_parts() {
        assert_eq!(kv("Principal", "ana").to_string(), "Principal: ana");
        assert_eq!(section("DESGLOSE").to_string(), "DESGLOSE");
        assert_eq!(
            hints(&[("n", "siguiente"), ("p", "anterior")]).to_string(),
            "n siguiente · p anterior"
        );
        assert_eq!(related_page_line(0, 50, 0), "sin eventos relacionados");
        assert_eq!(related_page_line(0, 50, 120), "1–50 de 120 · página 1/3");
    }
}
