//! Rendering of the console state (no input handling). Layout for 80x24: a menu on the left,
//! the screen on the right, a one-line notice and an always visible help bar.

use super::app::{
    Action, App, Level, PathsState, Screen, ServiceState, StatusInfo, TaskLog, NEEDS_PRIVILEGES,
};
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
            Level::Ok => (self.ok(), "[OK]   "),
            Level::Warn => (self.warn(), "[AVISO]"),
            Level::Fail => (self.fail(), "[FALLO]"),
        }
    }
}

const TAIL: &str = "Tab/←→ pantalla  q salir";

fn help(app: &App) -> String {
    let screen = if app.service.confirm.is_some() {
        return "←→ elegir  Enter aceptar  s Sí  n/Esc No".to_string();
    } else if app.cfg.edit.is_some() {
        return "Escriba el valor  Enter aceptar  Esc cancelar".to_string();
    } else if app.logs.filtering {
        return "Escriba el filtro  Enter aplicar  Esc borrar".to_string();
    } else {
        match app.screen {
            Screen::Estado => "r actualizar",
            Screen::Configuracion => "↑↓ campo  Enter editar  s guardar  r recargar",
            Screen::Conexion => "Enter ejecutar  ↑↓ desplazar",
            Screen::Rutas => "d descubrir  Espacio marcar  g guardar  ↑↓ mover",
            Screen::Servicio => "↑↓ elegir  Enter ejecutar  PgUp/PgDn salida",
            Screen::Logs => "/ filtrar  r recargar  ↑↓ PgUp/PgDn  End final",
        }
    };
    format!("{screen}  {TAIL}")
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
        let style = if notice.starts_with("No se pudo") || notice == NEEDS_PRIVILEGES {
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
        None => lines.push(Line::from("Cargando el estado…")),
        Some(Err(e)) => {
            lines.push(Line::from(Span::styled(
                "No se pudo leer el estado del servicio:",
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
        Line::from(format!("Servicio:       {}", s.service)),
        Line::from(vec![
            Span::raw("Estado:         "),
            Span::styled(s.state.clone(), state_style),
        ]),
        Line::from(format!("Versión:        {}", s.version)),
        Line::from(format!(
            "Último latido:  {}",
            s.heartbeat.as_deref().unwrap_or("ninguno registrado")
        )),
        Line::from(format!(
            "Privilegios:    {}",
            if privileged {
                "administrador/root"
            } else {
                "solo lectura (sin administrador/root)"
            }
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Salud (comprobaciones locales)",
            theme.title(),
        )),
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
            Line::from(Span::styled("No se pudo leer agent.conf:", theme.fail())),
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
            ListItem::new(format!("{mark}{:<23}{value}", f.label))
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
        (true, _) => Line::from(Span::styled("Ejecutando…", theme.warn())),
        (false, Some(true)) => Line::from(Span::styled("Resultado: CORRECTO", theme.ok())),
        (false, Some(false)) => Line::from(Span::styled("Resultado: FALLÓ", theme.fail())),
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
        Paragraph::new("Comprueba SQL Server, la ruta de auditoría y controld (mTLS).\nEnter para ejecutar la comprobación.")
            .style(theme.dim()),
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
        frame.render_widget(
            Paragraph::new("Descubriendo las auditorías de SQL Server…"),
            area,
        );
        return;
    }
    if let Some(e) = &paths.error {
        let text = vec![
            Line::from(Span::styled("Falló el descubrimiento:", theme.fail())),
            Line::from(e.as_str()),
            Line::from(""),
            Line::from("Pulse d para reintentar."),
        ];
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
        return;
    }
    if paths.entries.is_empty() {
        frame.render_widget(
            Paragraph::new("Pulse d (o Enter) para descubrir las auditorías de SQL Server.\nLas rutas marcadas se guardan en AUDIT_PATH.")
                .style(theme.dim()),
            area,
        );
        return;
    }
    let items: Vec<ListItem> = paths
        .entries
        .iter()
        .zip(&paths.chosen)
        .map(|(e, on)| {
            if PathsState::selectable(e) {
                let mark = if *on { "[x]" } else { "[ ]" };
                let off = if e.enabled { "" } else { " (deshabilitada)" };
                ListItem::new(format!("{mark} {} {}{off}", e.audit_name, e.path))
            } else {
                ListItem::new(format!("    {} (no es de archivo)", e.audit_name)).style(theme.dim())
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
        let block = Block::bordered().title(" Confirmar ");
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
                Span::styled(" Sí ", yes),
                Span::raw("   "),
                Span::styled(" No ", no),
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
        "Filtro: (ninguno; / para filtrar)".to_string()
    } else {
        format!("Filtro: {}{cursor}", logs.filter)
    };
    frame.render_widget(Paragraph::new(filter).style(theme.dim()), parts[0]);
    if let Some(e) = &logs.error {
        frame.render_widget(
            Paragraph::new(format!("No se pudo leer el log: {e}")).style(theme.fail()),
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
