//! Panel screen (S4): totals for the range, per-database, top objects and
//! applications, and one audit-health card per instance. Enter on a card
//! opens Agentes filtered by that instance.

use chrono::{DateTime, Utc};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;

use sql_audit_desktop::api::{Agent, Dashboard, Instance, Overview};
use sql_audit_desktop::format;
use sql_audit_desktop::i18n;

use super::{
    health_chip, hints, kv, muted, state_lines, Load, ScreenEffect, ScreenOutcome, Selection,
    WIDE_WIDTH,
};
use crate::app::Action;
use crate::ui::UiTheme;

/// Everything the Panel draws, fetched in one refresh.
#[derive(Debug, Clone, Default)]
pub struct PanelData {
    pub overview: Overview,
    pub dashboard: Dashboard,
    pub agents: Vec<Agent>,
    pub instances: Vec<Instance>,
}

/// One audit-health card: an instance and the health of its agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCard {
    pub instance_id: String,
    pub name: String,
    pub status: String,
    pub reason: String,
    pub last_report: Option<String>,
}

impl HealthCard {
    pub fn status_label(&self) -> String {
        super::health_label(&self.status)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PanelState {
    pub load: Load<PanelData>,
    pub selection: Selection,
}

impl PanelState {
    pub fn set_data(&mut self, result: Result<PanelData, String>) {
        self.load = match result {
            Ok(data) => Load::Ready(data),
            Err(message) => Load::Error(message),
        };
        self.selection.clamp(self.cards("").len());
    }

    /// Health cards, ordered by instance, optionally filtered by text.
    pub fn cards(&self, filter: &str) -> Vec<HealthCard> {
        let Some(data) = self.load.ready() else {
            return Vec::new();
        };
        let mut cards: Vec<HealthCard> = data
            .instances
            .iter()
            .map(|instance| card_for_instance(instance, &data.agents))
            .collect();
        for agent in &data.agents {
            if !data
                .instances
                .iter()
                .any(|instance| instance.id == agent.instance_id)
            {
                cards.push(card_for_agent(agent));
            }
        }
        cards.sort_by(|a, b| a.name.cmp(&b.name));
        let needle = filter.trim().to_lowercase();
        if !needle.is_empty() {
            cards.retain(|card| {
                card.name.to_lowercase().contains(&needle)
                    || card.instance_id.to_lowercase().contains(&needle)
                    || card.status_label().contains(&needle)
            });
        }
        cards
    }

    pub fn selected_card(&self, filter: &str) -> Option<HealthCard> {
        self.cards(filter).get(self.selection.index()).cloned()
    }

    pub fn apply(&mut self, action: Action, filter: &str) -> ScreenOutcome {
        match action {
            Action::MoveDown => {
                self.selection.down(self.cards(filter).len());
                ScreenOutcome::handled()
            }
            Action::MoveUp => {
                self.selection.up(self.cards(filter).len());
                ScreenOutcome::handled()
            }
            Action::Open => match self.selected_card(filter) {
                Some(card) => ScreenOutcome::effect(ScreenEffect::OpenAgents {
                    instance_id: card.instance_id,
                }),
                None => ScreenOutcome::handled(),
            },
            _ => ScreenOutcome::none(),
        }
    }
}

fn card_for_instance(instance: &Instance, agents: &[Agent]) -> HealthCard {
    match agents.iter().find(|agent| agent.instance_id == instance.id) {
        Some(agent) => {
            let mut card = card_for_agent(agent);
            if !instance.name.trim().is_empty() {
                card.name = instance.name.clone();
            }
            card
        }
        None => HealthCard {
            instance_id: instance.id.clone(),
            name: instance.name.clone(),
            status: "offline".to_string(),
            reason: i18n::t("tui.panel.no_registered_agent").to_string(),
            last_report: instance.agent_last_seen_at.clone(),
        },
    }
}

fn card_for_agent(agent: &Agent) -> HealthCard {
    let health = agent.health.as_ref();
    let status = if agent.online {
        health
            .map(|health| health.status.clone())
            .unwrap_or_default()
    } else {
        "offline".to_string()
    };
    let reason = health
        .and_then(|health| health.reasons.first())
        .map(|reason| {
            if reason.message.trim().is_empty() {
                sql_audit_desktop::api::health_reason_fallback(&reason.code).to_string()
            } else {
                reason.message.clone()
            }
        })
        .filter(|message| !message.trim().is_empty())
        .unwrap_or_else(|| {
            if agent.online {
                i18n::t("tui.panel.no_reasons").to_string()
            } else {
                i18n::t("tui.panel.agent_offline").to_string()
            }
        });
    HealthCard {
        instance_id: agent.instance_id.clone(),
        name: agent.instance_id.clone(),
        status,
        reason,
        last_report: health
            .and_then(|health| health.reported_at.clone())
            .or_else(|| agent.last_seen_at.clone()),
    }
}

/// `nombre [estado] · último reporte` plus the reason, as rendered lines.
fn card_lines(
    card: &HealthCard,
    theme: UiTheme,
    now: DateTime<Utc>,
    selected: bool,
) -> Vec<Line<'static>> {
    let marker = if selected { "› " } else { "  " };
    let marker_style = if selected {
        theme.focus()
    } else {
        Style::default()
    };
    let last_report = card
        .last_report
        .as_deref()
        .map(|at| format::format_relative(at, now))
        .unwrap_or_else(|| i18n::t("tui.panel.no_report").to_string());
    vec![
        Line::from(vec![
            Span::styled(marker.to_string(), marker_style),
            Span::styled(
                card.name.clone(),
                Style::default().add_modifier(ratatui::style::Modifier::BOLD),
            ),
            Span::raw(" "),
            health_chip(theme, &card.status),
            Span::raw(format!(" · {last_report}")),
        ]),
        Line::from(vec![Span::raw("  "), Span::raw(card.reason.clone())]),
    ]
}

fn count_items(items: impl Iterator<Item = (String, i64)>, limit: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = items
        .take(limit)
        .map(|(name, count)| Line::from(format!("  {}  {}", name, format::format_count(count))))
        .collect();
    if out.is_empty() {
        out.push(muted(format!("  {}", i18n::t("tui.panel.no_data"))));
    }
    out
}

/// Totals for the dashboard range, compact enough for 80x24.
pub fn totals_lines(dashboard: &Dashboard) -> Vec<Line<'static>> {
    let totals = &dashboard.totals;
    vec![
        Line::from(i18n::t_fmt(
            "tui.panel.totals_line",
            &[
                ("events", &format::format_count(totals.events)),
                ("failed", &format::format_count(totals.failed)),
                ("logins", &format::format_count(totals.failed_logins)),
            ],
        )),
        Line::from(i18n::t_fmt(
            "tui.panel.ddl_line",
            &[
                ("ddl", &format::format_count(totals.ddl)),
                ("permissions", &format::format_count(totals.permission)),
            ],
        )),
    ]
}

fn database_lines(dashboard: &Dashboard) -> Vec<Line<'static>> {
    count_items(
        dashboard
            .by_database
            .iter()
            .map(|row| (row.database_name.clone(), row.count)),
        8,
    )
}

fn object_lines(dashboard: &Dashboard) -> Vec<Line<'static>> {
    count_items(
        dashboard
            .top_objects
            .iter()
            .map(|row| (row.object_name.clone(), row.count)),
        8,
    )
}

fn application_lines(dashboard: &Dashboard) -> Vec<Line<'static>> {
    count_items(
        dashboard.top_applications.iter().map(|row| {
            let name = if row.application_name.trim().is_empty() {
                i18n::t("tui.panel.no_application").to_string()
            } else {
                row.application_name.clone()
            };
            (name, row.count)
        }),
        8,
    )
}

fn section_block<'a>(title: &'a str, lines: Vec<Line<'static>>) -> Paragraph<'a> {
    Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .title(Span::raw(format!(" {title} "))),
    )
}

pub fn render(
    frame: &mut Frame,
    area: Rect,
    state: &PanelState,
    theme: UiTheme,
    filter: &str,
    now: DateTime<Utc>,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(
            format!(" {} ", i18n::t("tui.panel.title")),
            theme.title(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let cards = state.cards(filter);
    let empty = match &state.load {
        Load::Ready(data) => {
            data.overview.event_count == 0 && data.dashboard.totals.events == 0 && cards.is_empty()
        }
        _ => false,
    };
    if let Some(lines) = state_lines(
        &state.load,
        |_| empty,
        super::empty_lines(
            i18n::t("tui.panel.empty_message"),
            i18n::t("tui.panel.empty_hint"),
        ),
    ) {
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
        return;
    }
    let data = match state.load.ready() {
        Some(data) => data,
        None => return,
    };

    let wide = inner.width >= WIDE_WIDTH;
    let mut health_lines = vec![kv(
        i18n::t("tui.panel.agents_online"),
        format::format_count(data.overview.agents_online),
    )];
    if cards.is_empty() {
        health_lines.push(muted(format!(
            "  {}",
            i18n::t("tui.panel.no_instances")
        )));
    }
    for (index, card) in cards.iter().enumerate() {
        health_lines.extend(card_lines(
            card,
            theme,
            now,
            index == state.selection.index(),
        ));
        health_lines.push(Line::from(""));
    }
    health_lines.push(hints(&[(
        "Enter",
        i18n::t("tui.panel.hint_open_agents"),
    )]));

    if wide {
        let columns = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(inner);
        let left = Layout::vertical([Constraint::Length(8), Constraint::Min(5)]).split(columns[0]);
        let right = Layout::vertical([
            Constraint::Length(11),
            Constraint::Length(11),
            Constraint::Min(6),
        ])
        .split(columns[1]);
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_totals"),
                totals_lines(&data.dashboard),
            ),
            left[0],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_databases"),
                database_lines(&data.dashboard),
            ),
            left[1],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_top_objects"),
                object_lines(&data.dashboard),
            ),
            right[0],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_applications"),
                application_lines(&data.dashboard),
            ),
            right[1],
        );
        frame.render_widget(
            section_block(i18n::t("tui.panel.section_health"), health_lines),
            right[2],
        );
    } else {
        let rows = Layout::vertical([
            Constraint::Length(4),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(7),
        ])
        .split(inner);
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_totals"),
                totals_lines(&data.dashboard),
            ),
            rows[0],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_databases"),
                database_lines(&data.dashboard),
            ),
            rows[1],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_objects"),
                object_lines(&data.dashboard),
            ),
            rows[2],
        );
        frame.render_widget(
            section_block(
                i18n::t("tui.panel.section_applications"),
                application_lines(&data.dashboard),
            ),
            rows[3],
        );
        frame.render_widget(
            section_block(i18n::t("tui.panel.section_health"), health_lines),
            rows[4],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{MainState, NavCounts};
    use crate::ui::UiTheme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use sql_audit_desktop::api::{
        AgentHealth, AuditHealth, DashboardApplicationCount, DashboardDatabaseCount,
        DashboardObjectCount, DashboardTotals, HealthReason,
    };

    fn screen_text(state: &PanelState, width: u16, height: u16, filter: &str) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                super::render(
                    frame,
                    frame.area(),
                    state,
                    UiTheme { color: true },
                    filter,
                    Utc::now(),
                )
            })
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

    fn agent(instance: &str, online: bool, status: &str) -> Agent {
        Agent {
            id: format!("agent-{instance}"),
            instance_id: instance.to_string(),
            version: "0.1.0".into(),
            latest_version: None,
            update_available: false,
            status: "ok".into(),
            online,
            last_seen_at: Some("2024-03-04T09:59:30Z".into()),
            revoked: false,
            revoked_at: None,
            update_target: String::new(),
            update_blocked: String::new(),
            health: Some(AgentHealth {
                status: status.into(),
                reasons: vec![HealthReason {
                    code: "lag".into(),
                    message: "la auditoría va retrasada".into(),
                    path: "C:/audit".into(),
                }],
                audits: vec![AuditHealth {
                    path: "C:/audit".into(),
                    audit_name: "SQL Audit".into(),
                    enabled: Some(true),
                    status_desc: Some("started".into()),
                    newest_event_at: None,
                    lag_seconds: Some(90),
                    disk_free_bytes: Some(1024 * 1024 * 1024),
                    disk_total_bytes: None,
                    last_error: None,
                    reading_mode: String::new(),
                    notice: String::new(),
                }],
                reported_at: Some("2024-03-04T09:59:00Z".into()),
                followed_coverage: vec![],
            }),
        }
    }

    fn instance(id: &str, name: &str) -> Instance {
        Instance {
            id: id.into(),
            name: name.into(),
            engine: "sqlserver".into(),
            host: "db".into(),
            port: 1433,
            environment: "prod".into(),
            sql_username: "sa".into(),
            audit_path: "C:/audit".into(),
            sql_auth: "windows".into(),
            categories: vec![],
            event_count: 10,
            last_event_at: None,
            agent_status: Some("ok".into()),
            agent_last_seen_at: None,
            revoked: false,
            revoked_at: None,
        }
    }

    fn loaded() -> PanelState {
        let mut state = PanelState::default();
        state.set_data(Ok(PanelData {
            overview: Overview {
                event_count: 120,
                agents_online: 1,
                ..Overview::default()
            },
            dashboard: Dashboard {
                totals: DashboardTotals {
                    events: 120,
                    failed: 3,
                    failed_logins: 2,
                    ddl: 1,
                    permission: 1,
                },
                by_database: vec![DashboardDatabaseCount {
                    instance_id: "sql-01".into(),
                    database_name: "Billing".into(),
                    count: 80,
                }],
                top_objects: vec![DashboardObjectCount {
                    object_name: "dbo.Clientes".into(),
                    count: 40,
                }],
                top_applications: vec![DashboardApplicationCount {
                    application_name: "ERP".into(),
                    count: 30,
                }],
                ..Dashboard::default()
            },
            agents: vec![agent("sql-01", true, "warn")],
            instances: vec![instance("sql-01", "SQL Producción")],
        }));
        state
    }

    #[test]
    fn loading_error_and_empty_states_are_plain_spanish() {
        let mut state = PanelState::default();
        assert!(screen_text(&state, 80, 24, "").contains("Cargando…"));

        state.set_data(Err("sin conexión".into()));
        let text = screen_text(&state, 80, 24, "");
        assert!(text.contains("No se pudieron cargar los datos: sin conexión"));
        assert!(text.contains("Pulsa r para reintentar."));

        let mut empty = PanelState::default();
        empty.set_data(Ok(PanelData::default()));
        let text = screen_text(&empty, 80, 24, "");
        assert!(text.contains("Sin actividad en el rango."));
        assert!(text.contains("Ajusta el rango"));
    }

    #[test]
    fn loaded_panel_shows_totals_databases_objects_apps_and_health() {
        let state = loaded();
        let text = screen_text(&state, 80, 24, "");
        assert!(text.contains("Eventos: 120"));
        assert!(text.contains("Fallidos: 3"));
        assert!(text.contains("Billing"));
        assert!(text.contains("dbo.Clientes"));
        assert!(text.contains("ERP"));
        assert!(text.contains("SQL Producción"));
        assert!(text.contains("[aviso]"));
        assert!(text.contains("la auditoría va retrasada"));
        assert!(text.contains("Enter abrir Agentes"));
    }

    #[test]
    fn wide_panel_keeps_every_section_side_by_side() {
        let state = loaded();
        let text = screen_text(&state, 160, 50, "");
        for expected in [
            "Totales del rango",
            "Bases de datos",
            "Objetos más auditados",
            "Aplicaciones",
            "Salud de auditoría",
            "SQL Producción",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
    }

    #[test]
    fn selection_follows_the_cards_and_enter_opens_agents() {
        let mut state = loaded();
        assert_eq!(
            state.apply(Action::Open, "").effect,
            Some(ScreenEffect::OpenAgents {
                instance_id: "sql-01".into()
            })
        );
        state.set_data(Ok(PanelData::default()));
        assert_eq!(state.apply(Action::Open, "").effect, None);
        state.selection.down(0);
        assert_eq!(state.selection.index(), 0);
    }

    #[test]
    fn filter_narrows_the_cards_and_the_selection_clamps() {
        let mut state = loaded();
        state.selection.down(1);
        assert_eq!(state.cards("producción").len(), 1);
        assert!(state.cards("nada").is_empty());
        state.set_data(Ok(PanelData::default()));
        assert_eq!(state.selection.index(), 0);
    }

    #[test]
    fn offline_agents_and_missing_agents_are_reported() {
        let mut state = PanelState::default();
        state.set_data(Ok(PanelData {
            agents: vec![agent("sql-01", false, "critical")],
            instances: vec![
                instance("sql-01", "SQL Producción"),
                instance("sql-02", "SQL Réplica"),
            ],
            ..PanelData::default()
        }));
        let cards = state.cards("");
        assert_eq!(cards[0].status, "offline");
        assert_eq!(cards[0].status_label(), "sin conexión");
        assert_eq!(cards[1].status, "offline");
        assert!(cards[1].reason.contains("sin agente registrado"));
    }

    #[test]
    fn agent_without_instance_is_still_listed() {
        let mut state = PanelState::default();
        state.set_data(Ok(PanelData {
            agents: vec![agent("solo-agent", true, "ok")],
            ..PanelData::default()
        }));
        let cards = state.cards("");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].instance_id, "solo-agent");
    }

    #[test]
    fn main_state_routes_panel_keys_and_keeps_the_filter() {
        let mut main = MainState::new("conectado", NavCounts::default());
        main.focus = crate::app::Focus::Content;
        main.screens.panel = loaded();
        main.apply(Action::MoveDown, Utc::now());
        assert_eq!(main.screens.panel.selection.index(), 0);
        let effect = main.apply(Action::Open, Utc::now());
        assert_eq!(main.screen, crate::app::Screen::Agents);
        assert!(effect.tasks.iter().any(|task| matches!(
            task,
            crate::app::MainTask::Load(crate::app::LoadRequest::Agents)
        )));
        assert_eq!(
            main.screens.agents.filter_instance.as_deref(),
            Some("sql-01")
        );
    }
}
