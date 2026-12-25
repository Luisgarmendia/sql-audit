//! Rendering of the console state (no input handling). Layout for 80x24: a menu on the left,
//! the screen on the right, a one-line notice and an always visible help bar.

use super::app::{Action, App, Level, PathsState, Screen, ServiceState, StatusInfo, TaskLog};
use crate::i18n::{t, t_fmt};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

/// Colors on or off (`NO_COLOR`); without color the meaning is carried by text and
/// by bold/reverse.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub color: bool,
}

impl Theme {
    /// `NO_COLOR` (any non-empty value) turns color off, per <https://no-color.org>.
    pub fn from_no_color(no_color: Option<&str>) -> Self {
        Self {
            color: no_color.map_or(true, str::is_empty),
        }
    }

    fn colored(self, color: Color) -> Style {
        if self.color {
            Style::default().fg(color)
        } else {
            Style::default()
        }
    }

    fn selected(self) -> Style {
        if self.color {
            Style::default().fg(Color::Black).bg(Color::Cyan)
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        }
    }

    fn ok(self) -> Style {
        self.colored(Color::Green)
    }

    fn warn(self) -> Style {
        self.colored(Color::Yellow).add_modifier(Modifier::BOLD)
    }

    fn fail(self) -> Style {
        self.colored(Color::Red).add_modifier(Modifier::BOLD)
    }

    fn dim(self) -> Style {
        if self.color {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default()
        }
    }

    fn title(self) -> Style {
        self.colored(Color::Cyan).add_modifier(Modifier::BOLD)
    }

    fn level(self, level: Level) -> (Style, &'static str) {
        match level {
            Level::Ok => (self.ok(), t("level.ok")),
            Level::Warn => (self.warn(), t("level.warn")),
            Level::Fail => (self.fail(), t("level.fail")),
        }
    }
}

fn help(app: &App) -> String {
    let screen = if app.service.confirm.is_some() {
        return t("help.confirm").to_string();
    } else if app.cfg.edit.is_some() {
        return t("help.edit").to_string();
    } else if app.logs.filtering {
        return t("help.filter").to_string();
    } else {
        match app.screen {
            Screen::Estado => t("help.status"),
            Screen::Configuracion => t("help.config"),
            Screen::Conexion => t("help.connection"),
            Screen::Rutas => t("help.paths"),
            Screen::Servicio => t("help.service"),
            Screen::Logs => t("help.logs"),
        }
    };
    format!("{screen}  {}", t("help.tail"))
}

pub fn render(frame: &mut Frame, app: &App, theme: Theme) {
    let rows = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(frame.area());
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(28), Constraint::Min(30)])
        .split(rows[0]);
    menu(frame, cols[0], app, theme);
    let block = Block::bordered().title(format!(
        " {}{} ",
        app.screen.title(),
        if app.screen == Screen::Configuracion && app.cfg.dirty() {
            " *"
        } else {
            ""
        }
    ));
    let inner = block.inner(cols[1]);
    frame.render_widget(block, cols[1]);
    match app.screen {
        Screen::Estado => estado(frame, inner, app, theme),
        Screen::Configuracion => configuracion(frame, inner, app, theme),
        Screen::Conexion => conexion(frame, inner, &app.check, theme),
        Screen::Rutas => rutas(frame, inner, &app.paths, theme),
        Screen::Servicio => servicio(frame, inner, app, theme),
        Screen::Logs => logs(frame, inner, app, theme),
    }
    if let Some(notice) = &app.notice {
        let style = if notice.starts_with(t("notice.error_prefix"))
            || notice == t("notice.needs_privileges")
        {
            theme.warn()
        } else {
            theme.ok()
        };
        frame.render_widget(Paragraph::new(notice.as_str()).style(style), rows[1]);
    }
    frame.render_widget(Paragraph::new(help(app)).style(theme.selected()), rows[2]);
}

fn menu(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let items: Vec<ListItem> = Screen::ALL
        .iter()
        .enumerate()
        .map(|(i, s)| ListItem::new(format!("{} {}", i + 1, s.title())))
        .collect();
    let mut state = ListState::default().with_selected(Some(app.screen.index()));
    let list = List::new(items)
        .block(Block::bordered().title(" SQL Audit "))
        .highlight_style(theme.selected())
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn estado(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let mut lines: Vec<Line> = Vec::new();
    match &app.status {
        None => lines.push(Line::from(t("status.loading"))),
        Some(Err(e)) => {
            lines.push(Line::from(Span::styled(
                t("status.load_failed"),
                theme.fail(),
            )));
            lines.push(Line::from(e.as_str()));
        }
        Some(Ok(s)) => lines.extend(status_lines(s, app.privileged, theme)),
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn status_lines(s: &StatusInfo, privileged: bool, theme: Theme) -> Vec<Line<'static>> {
    let state_style = if s.running { theme.ok() } else { theme.warn() };
    let mut lines = vec![
        Line::from(format!("{}{}", t("status.service_label"), s.service)),
        Line::from(vec![
            Span::raw(t("status.state_label")),
            Span::styled(s.state.clone(), state_style),
        ]),
        Line::from(format!("{}{}", t("status.version_label"), s.version)),
        Line::from(format!(
            "{}{}",
            t("status.heartbeat_label"),
            s.heartbeat
                .as_deref()
                .unwrap_or_else(|| t("status.heartbeat_none"))
        )),
        Line::from(format!(
            "{}{}",
            t("status.privileges_label"),
            if privileged {
                t("status.privileges_admin")
            } else {
                t("status.privileges_readonly")
            }
        )),
        Line::from(""),
        Line::from(Span::styled(t("status.health_title"), theme.title())),
    ];
    for h in &s.health {
        let (style, tag) = theme.level(h.level);
        lines.push(Line::from(vec![
            Span::styled(tag, style),
            Span::raw(format!(" {}", h.text)),
        ]));
    }
    lines
}

fn configuracion(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let cfg = &app.cfg;
    if let Some(e) = &cfg.load_error {
        let text = vec![
            Line::from(Span::styled(t("config.load_failed"), theme.fail())),
            Line::from(e.as_str()),
        ];
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
        return;
    }
    let parts = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    let items: Vec<ListItem> = cfg
        .fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let editing = cfg.edit.as_ref().filter(|_| i == cfg.selected);
            let value = match editing {
                Some(edit) => format!("{}_", edit.shown(f.kind == super::app::Kind::Secret)),
                None => f.shown(cfg),
            };
            let changed = f.value != f.original;
            let mark = if changed { "*" } else { " " };
            ListItem::new(format!("{mark}{:<23}{value}", t(f.label_key)))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(cfg.selected));
    let list = List::new(items)
        .highlight_style(theme.selected())
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, parts[0], &mut state);
    if let Some(e) = &cfg.error {
        frame.render_widget(Paragraph::new(e.as_str()).style(theme.fail()), parts[1]);
    }
}

fn task_lines<'a>(log: &'a TaskLog, height: usize, theme: Theme) -> Vec<Line<'a>> {
    let end = log.lines.len().saturating_sub(log.scroll);
    let start = end.saturating_sub(height);
    log.lines[start..end]
        .iter()
        .map(|l| {
            let style = if l.starts_with("[FAIL]") {
                theme.fail()
            } else if l.starts_with("[WARN]") {
                theme.warn()
            } else if l.starts_with("[OK]") {
                theme.ok()
            } else {
                Style::default()
            };
            Line::from(Span::styled(l.as_str(), style))
        })
        .collect()
}

fn result_line(log_running: bool, result: Option<bool>, theme: Theme) -> Line<'static> {
    match (log_running, result) {
        (true, _) => Line::from(Span::styled(t("task.running"), theme.warn())),
        (false, Some(true)) => Line::from(Span::styled(t("task.result_ok"), theme.ok())),
        (false, Some(false)) => Line::from(Span::styled(t("task.result_failed"), theme.fail())),
        (false, None) => Line::from(""),
    }
}

fn conexion(frame: &mut Frame, area: Rect, check: &TaskLog, theme: Theme) {
    let parts = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    frame.render_widget(
        Paragraph::new(t("connection.intro")).style(theme.dim()),
        parts[0],
    );
    frame.render_widget(
        Paragraph::new(task_lines(check, usize::from(parts[1].height), theme)),
        parts[1],
    );
    frame.render_widget(
        Paragraph::new(result_line(check.running, check.result, theme)),
        parts[2],
    );
}

fn rutas(frame: &mut Frame, area: Rect, paths: &PathsState, theme: Theme) {
    if paths.running {
        frame.render_widget(Paragraph::new(t("paths.discovering")), area);
        return;
    }
    if let Some(e) = &paths.error {
        let text = vec![
            Line::from(Span::styled(t("paths.failed"), theme.fail())),
            Line::from(e.as_str()),
            Line::from(""),
            Line::from(t("paths.retry")),
        ];
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
        return;
    }
    if paths.entries.is_empty() {
        frame.render_widget(Paragraph::new(t("paths.empty")).style(theme.dim()), area);
        return;
    }
    let items: Vec<ListItem> = paths
        .entries
        .iter()
        .zip(&paths.chosen)
        .map(|(e, on)| {
            if PathsState::selectable(e) {
                let mark = if *on { "[x]" } else { "[ ]" };
                let off = if e.enabled {
                    String::new()
                } else {
                    format!(" {}", t("paths.disabled_suffix"))
                };
                ListItem::new(format!("{mark} {} {}{off}", e.audit_name, e.path))
            } else {
                ListItem::new(t_fmt("paths.not_file", &[("name", &e.audit_name)]))
                    .style(theme.dim())
            }
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(paths.cursor));
    let list = List::new(items)
        .highlight_style(theme.selected())
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn servicio(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let svc: &ServiceState = &app.service;
    let parts = Layout::vertical([
        Constraint::Length(Action::ALL.len() as u16 + 1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    let items: Vec<ListItem> = Action::ALL
        .iter()
        .map(|a| ListItem::new(a.label()))
        .collect();
    let mut state = ListState::default().with_selected(Some(svc.selected));
    let list = List::new(items)
        .highlight_style(theme.selected())
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, parts[0], &mut state);
    let tail_log = TaskLog {
        lines: svc.lines.clone(),
        scroll: svc.scroll,
        ..TaskLog::default()
    };
    frame.render_widget(
        Paragraph::new(task_lines(&tail_log, usize::from(parts[1].height), theme)),
        parts[1],
    );
    frame.render_widget(
        Paragraph::new(result_line(svc.running, svc.result, theme)),
        parts[2],
    );
    if let Some(confirm) = &svc.confirm {
        let installed = matches!(&app.status, Some(Ok(s)) if s.installed);
        let popup = centered(area, 48, 7);
        frame.render_widget(Clear, popup);
        let block = Block::bordered().title(t("service.confirm_title"));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(inner);
        frame.render_widget(
            Paragraph::new(confirm.action.question(installed)).wrap(Wrap { trim: true }),
            rows[0],
        );
        let (yes, no) = if confirm.yes {
            (theme.selected(), Style::default())
        } else {
            (Style::default(), theme.selected())
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(t("service.yes"), yes),
                Span::raw("   "),
                Span::styled(t("service.no"), no),
            ]))
            .alignment(Alignment::Center),
            rows[1],
        );
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn logs(frame: &mut Frame, area: Rect, app: &App, theme: Theme) {
    let logs = &app.logs;
    let parts = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    let cursor = if logs.filtering { "_" } else { "" };
    let filter = if logs.filter.is_empty() && !logs.filtering {
        t("logs.filter_none").to_string()
    } else {
        format!("{}{}{cursor}", t("logs.filter_prefix"), logs.filter)
    };
    frame.render_widget(Paragraph::new(filter).style(theme.dim()), parts[0]);
    if let Some(e) = &logs.error {
        frame.render_widget(
            Paragraph::new(t_fmt("logs.read_failed", &[("error", e)])).style(theme.fail()),
            parts[1],
        );
        return;
    }
    let visible = logs.visible();
    let height = usize::from(parts[1].height);
    let end = visible.len().saturating_sub(logs.scroll);
    let start = end.saturating_sub(height);
    let lines: Vec<Line> = visible[start..end]
        .iter()
        .map(|l| {
            let style = if l.contains("ERROR") {
                theme.fail()
            } else if l.contains("WARN") {
                theme.warn()
            } else {
                Style::default()
            };
            Line::from(Span::styled(*l, style))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), parts[1]);
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;
