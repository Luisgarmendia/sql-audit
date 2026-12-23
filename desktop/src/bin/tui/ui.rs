//! Rendering only. Every function takes plain state and draws it, so the
//! screens can be exercised with ratatui's `TestBackend`.

use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{self, MainState, Screen, MIN_HEIGHT, MIN_WIDTH};
use crate::connection::{ConnectionForm, Field, ProbeStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiTheme {
    pub color: bool,
}

impl UiTheme {
    pub fn from_no_color(no_color: Option<&str>) -> Self {
        Self {
            color: no_color.map(|value| value.is_empty()).unwrap_or(true),
        }
    }

    fn style(self, style: Style) -> Style {
        if self.color {
            style
        } else {
            style
                .fg(Color::Reset)
                .bg(Color::Reset)
                .remove_modifier(Modifier::all())
        }
    }

    pub(crate) fn title(self) -> Style {
        self.style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    }

    pub(crate) fn focus(self) -> Style {
        self.style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
    }

    pub(crate) fn error(self) -> Style {
        self.style(Style::default().fg(Color::Red))
    }

    pub(crate) fn warn(self) -> Style {
        self.style(Style::default().fg(Color::Yellow))
    }

    pub(crate) fn muted(self) -> Style {
        self.style(Style::default().fg(Color::DarkGray))
    }

    pub(crate) fn ok(self) -> Style {
        self.style(Style::default().fg(Color::Green))
    }
}

pub enum View<'a> {
    Connection(&'a ConnectionForm),
    Main(&'a MainState),
}

pub fn draw(frame: &mut Frame, view: View<'_>, theme: UiTheme) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        draw_too_small(frame, area, theme);
        return;
    }
    match view {
        View::Connection(form) => draw_connection(frame, area, form, theme),
        View::Main(state) => draw_main(frame, area, state, theme),
    }
}

fn draw_too_small(frame: &mut Frame, area: Rect, theme: UiTheme) {
    let text = vec![
        Line::from(Span::styled(
            "La terminal es demasiado pequeña",
            theme.title(),
        )),
        Line::from(format!("Mínimo: {MIN_WIDTH}x{MIN_HEIGHT}")),
        Line::from(format!("Actual: {}x{}", area.width, area.height)),
    ];
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL)),
        area,
    );
}

fn field_line(theme: UiTheme, label: &str, value: &str, focused: bool) -> Line<'static> {
    let style = if focused {
        theme.focus()
    } else {
        Style::default()
    };
    Line::from(vec![
        Span::styled(
            format!("{label:<7}"),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {value:<50}"), style),
    ])
}

fn draw_connection(frame: &mut Frame, area: Rect, form: &ConnectionForm, theme: UiTheme) {
    let outer = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(16),
        Constraint::Min(1),
    ])
    .split(area);
    let middle = Layout::horizontal([
        Constraint::Min(1),
        Constraint::Length(70.min(area.width.saturating_sub(2))),
        Constraint::Min(1),
    ])
    .split(outer[1]);
    let area = middle[1];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(" SQL Audit TUI ", theme.title()));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);

    frame.render_widget(
        Paragraph::new(Span::styled("Conéctate al plano de control", theme.title())),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new(field_line(
            theme,
            "URL",
            &form.url,
            form.field() == Field::Url,
        )),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(field_line(
            theme,
            "Token",
            &form.token_display(),
            form.field() == Field::Token,
        )),
        rows[2],
    );
    let save = format!("[{}] guardar perfil", if form.save { "x" } else { " " });
    frame.render_widget(
        Paragraph::new(save).style(if form.field() == Field::Save {
            theme.focus()
        } else {
            Style::default()
        }),
        rows[3],
    );
    frame.render_widget(
        Paragraph::new("[ Probar ]").style(if form.field() == Field::Probe {
            theme.focus()
        } else {
            Style::default()
        }),
        rows[4],
    );
    frame.render_widget(
        Paragraph::new("Tab siguiente · Enter elegir · Esc salir").style(Style::default()),
        rows[5],
    );
    let (status, style) = match &form.status {
        Some(ProbeStatus::Loading) => ("Probando…".to_string(), theme.warn()),
        Some(ProbeStatus::Ok { version, events }) => (
            format!("Conectado · {version} · {events} eventos"),
            theme.ok(),
        ),
        Some(ProbeStatus::Error(error)) => (error.clone(), theme.error()),
        None => ("Sin probar todavía".to_string(), Style::default()),
    };
    frame.render_widget(
        Paragraph::new(status)
            .style(style)
            .wrap(Wrap { trim: true }),
        rows[6],
    );
    frame.render_widget(
        Paragraph::new(format!(
            "Perfil: {}",
            crate::profile::profile_path_from_env()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(sin carpeta de configuración)".to_string())
        ))
        .style(Style::default()),
        rows[8],
    );
}

fn nav_item(screen: Screen, counts: &app::NavCounts) -> String {
    let count = counts
        .for_screen(screen)
        .map(|count| format!(" [{count}]"))
        .unwrap_or_default();
    format!("{} {}{count}", screen.number(), screen.label())
}

fn draw_main(frame: &mut Frame, area: Rect, state: &MainState, theme: UiTheme) {
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).split(area);

    if let Some(logs) = &state.logs {
        crate::screens::logs::render(frame, rows[0], logs, theme);
    } else {
        let columns =
            Layout::horizontal([Constraint::Length(24), Constraint::Min(10)]).split(rows[0]);

        let items: Vec<ListItem> = Screen::ALL
            .iter()
            .map(|screen| {
                let text = nav_item(*screen, &state.counts);
                let style = if *screen == state.screen {
                    theme.focus()
                } else {
                    Style::default()
                };
                ListItem::new(Line::from(Span::styled(text, style)))
            })
            .collect();
        let nav = List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.title())
                .title(Span::styled(" Navegación ", theme.title()))
                // The zone of every time on screen.
                .title_bottom(format!(" {} ", sql_audit_desktop::format::zone_label())),
        );
        frame.render_widget(nav, columns[0]);

        let now = chrono::Utc::now();
        match state.screen {
            Screen::Panel => crate::screens::panel::render(
                frame,
                columns[1],
                &state.screens.panel,
                theme,
                &state.filter,
                now,
            ),
            Screen::AuditLog => {
                crate::screens::audit::render(frame, columns[1], &state.screens.audit, theme, now)
            }
            Screen::Alarms => {
                crate::screens::alarms::render(frame, columns[1], &state.screens.alarms, theme, now)
            }
            Screen::Agents => crate::screens::agents::render(
                frame,
                columns[1],
                &state.screens.agents,
                theme,
                &state.filter,
            ),
        }
    }

    let freshness = if state.loading {
        "cargando…".to_string()
    } else {
        state.freshness(chrono::Utc::now())
    };
    let hints = "? ayuda · r actualizar · q salir";
    let status = app::status_line(&state.connection, &freshness, hints, rows[1].width as usize);
    frame.render_widget(
        Paragraph::new(status)
            .style(theme.style(Style::default().bg(Color::DarkGray).fg(Color::White))),
        rows[1],
    );

    if state.help_open {
        draw_help(frame, area, theme);
    }
    if state.confirm_quit {
        draw_confirm_quit(frame, area, theme);
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width: width.min(area.width),
        height: height.min(area.height),
    }
}

fn draw_help(frame: &mut Frame, area: Rect, theme: UiTheme) {
    let area = centered(area, 60, 14);
    frame.render_widget(Clear, area);
    let lines = vec![
        Line::from(Span::styled("Ayuda", theme.title())),
        Line::from("1-4  cambiar de pantalla"),
        Line::from("Tab  cambiar el foco"),
        Line::from("j/k  mover · Enter abrir/cerrar detalle"),
        Line::from("/    filtrar · Esc cerrar"),
        Line::from("n/p  página · e relacionados (desde incidencia)"),
        Line::from("c    copiar evento (OSC52) · o URL del navegador"),
        Line::from("a/x/s/n/e  acciones de alarma (próxima versión)"),
        Line::from("l    registros del agente · t pestañas de alarmas"),
        Line::from("r    actualizar ahora"),
        Line::from("?    esta ayuda"),
        Line::from("q    salir (pide confirmación si hay texto)"),
        Line::from(""),
        Line::from("Esc o ? para cerrar"),
    ];
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.title())
                .title(" ayuda "),
        ),
        area,
    );
}

fn draw_confirm_quit(frame: &mut Frame, area: Rect, theme: UiTheme) {
    let area = centered(area, 52, 5);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from("¿Salir? Se perderá el texto del filtro."),
            Line::from(""),
            Line::from(Span::styled(
                "y = salir · n = seguir editando",
                theme.title(),
            )),
        ])
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.title())
                .title(" confirmar "),
        ),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Focus, MainState, NavCounts};
    use crate::connection::ConnectionForm;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn render(view: View<'_>, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| draw(frame, view, UiTheme { color: true }))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn main_state() -> MainState {
        let counts = NavCounts {
            events: 120,
            alarms: 3,
            agents_warn: 2,
            agents_critical: 1,
        };
        MainState::new("conectado a http://cp:8080", counts)
    }

    #[test]
    fn main_layout_fits_80x24_with_nav_counts_and_status_bar() {
        let state = main_state();
        let text = render(View::Main(&state), 80, 24);
        assert!(text.contains("Navegación"));
        assert!(text.contains("1 Panel"));
        assert!(text.contains("2 Audit log [120]"));
        assert!(text.contains("3 Alarmas [3]"));
        assert!(text.contains("4 Agentes [2/1]"));
        assert!(text.contains("Cargando…"));
        assert!(text.contains("? ayuda"));
        assert!(text.contains("q salir"));
    }

    #[test]
    fn main_layout_uses_extra_width_at_160x50() {
        let state = main_state();
        let text = render(View::Main(&state), 160, 50);
        let status_row = text.lines().last().unwrap_or_default();
        assert!(status_row.contains("r actualizar"));
        assert!(text.contains("conectado a http://cp:8080"));
    }

    #[test]
    fn too_small_terminal_shows_the_minimum_warning() {
        let state = main_state();
        let text = render(View::Main(&state), 79, 23);
        assert!(text.contains("demasiado pequeña"));
        assert!(text.contains("Mínimo: 80x24"));
        let text = render(View::Main(&state), 80, 24);
        assert!(!text.contains("demasiado pequeña"));
    }

    #[test]
    fn connection_screen_masks_the_token() {
        let mut form = ConnectionForm::new(None);
        form.url = "http://cp:8080".into();
        form.token = "secreto-que-no-se-ve".into();
        form.save = true;
        let text = render(View::Connection(&form), 80, 24);
        assert!(text.contains("http://cp:8080"));
        assert!(!text.contains("secreto-que-no-se-ve"));
        assert!(text.contains("••"));
        assert!(text.contains("[x] guardar perfil"));
        assert!(text.contains("Probar"));
    }

    #[test]
    fn connection_screen_shows_probe_result_and_error() {
        let mut form = ConnectionForm::new(None);
        form.status = Some(ProbeStatus::Ok {
            version: "plano de control v1.2.3".into(),
            events: 42,
        });
        let text = render(View::Connection(&form), 80, 24);
        assert!(text.contains("plano de control v1.2.3"));
        assert!(text.contains("42 eventos"));

        let mut form = ConnectionForm::new(None);
        form.status = Some(ProbeStatus::Error(
            "No se pudo conectar con el plano de control".into(),
        ));
        let text = render(View::Connection(&form), 80, 24);
        assert!(text.contains("No se pudo conectar"));
    }

    #[test]
    fn connection_screen_shows_the_probe_in_flight() {
        let mut form = ConnectionForm::new(None);
        form.status = Some(ProbeStatus::Loading);
        let text = render(View::Connection(&form), 80, 24);
        assert!(text.contains("Probando…"), "{text}");
    }

    #[test]
    fn status_bar_shows_the_request_in_flight() {
        let mut state = main_state();
        state.loading = true;
        let text = render(View::Main(&state), 80, 24);
        assert!(text.contains("cargando…"), "{text}");
    }

    #[test]
    fn help_overlay_lists_the_keys() {
        let mut state = main_state();
        state.apply(crate::app::Action::Help, chrono::Utc::now());
        let text = render(View::Main(&state), 80, 24);
        assert!(text.contains("Ayuda"));
        assert!(text.contains("1-4  cambiar de pantalla"));
        assert!(text.contains("q    salir"));
    }

    #[test]
    fn quit_confirmation_is_drawn_only_while_editing_text() {
        let mut state = main_state();
        state.apply(crate::app::Action::Filter, chrono::Utc::now());
        state.apply(crate::app::Action::Insert('x'), chrono::Utc::now());
        state.apply(crate::app::Action::Quit, chrono::Utc::now());
        let text = render(View::Main(&state), 80, 24);
        assert!(text.contains("¿Salir? Se perderá el texto del filtro."));
        assert!(text.contains("y = salir"));

        let mut state = main_state();
        state.focus = Focus::Content;
        let text = render(View::Main(&state), 80, 24);
        assert!(!text.contains("¿Salir?"));
    }

    #[test]
    fn no_color_disables_every_style() {
        assert!(UiTheme::from_no_color(None).color);
        assert!(UiTheme::from_no_color(Some("")).color);
        assert!(!UiTheme::from_no_color(Some("1")).color);
        let theme = UiTheme::from_no_color(Some("1"));
        assert_eq!(theme.title().fg, Some(Color::Reset));
        assert!(!theme.title().add_modifier.contains(Modifier::BOLD));
    }
}
