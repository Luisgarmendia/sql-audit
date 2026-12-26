//! Agentes screen (S7): the agent table and a detail with its health reasons,
//! every audit path (status, lag, disk, last error), drift findings and the
//! followed coverage. `l` opens the agent log lines of the selected instance.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Row, Table, Wrap};
use ratatui::Frame;

use sql_audit_desktop::api::{Agent, AuditHealth, Instance};
use sql_audit_desktop::format;
use sql_audit_desktop::i18n;

use super::{
    hints, kv, muted, section, state_lines, Load, Pane, ScreenEffect, ScreenOutcome, Selection,
    WIDE_WIDTH,
};
use crate::app::Action;
use crate::ui::UiTheme;

#[derive(Debug, Clone, Default)]
pub struct AgentsData {
    pub agents: Vec<Agent>,
    pub instances: Vec<Instance>,
}

#[derive(Debug, Clone, Default)]
pub struct AgentsState {
    pub load: Load<AgentsData>,
    pub selection: Selection,
    pub pane: Pane,
    pub detail_open: bool,
    pub detail_scroll: u16,
    pub filter_instance: Option<String>,
    /// `f` in the detail: only the followed tables without a matching spec.
    pub coverage_uncovered_only: bool,
}

impl AgentsState {
    pub fn agents(&self) -> &[Agent] {
        self.load
            .ready()
            .map(|data| data.agents.as_slice())
            .unwrap_or(&[])
    }

    pub fn instances(&self) -> &[Instance] {
        self.load
            .ready()
            .map(|data| data.instances.as_slice())
            .unwrap_or(&[])
    }

    pub fn instance_name(&self, instance_id: &str) -> String {
        self.instances()
            .iter()
            .find(|instance| instance.id == instance_id)
            .map(|instance| instance.name.clone())
            .unwrap_or_else(|| instance_id.to_string())
    }

    /// Agents matching the instance filter and the free-text filter.
    pub fn filtered(&self, text: &str) -> Vec<&Agent> {
        let needle = text.trim().to_lowercase();
        self.agents()
            .iter()
            .filter(|agent| match &self.filter_instance {
                Some(instance) => &agent.instance_id == instance,
                None => true,
            })
            .filter(|agent| {
                needle.is_empty()
                    || agent.instance_id.to_lowercase().contains(&needle)
                    || agent.version.to_lowercase().contains(&needle)
                    || self
                        .instance_name(&agent.instance_id)
                        .to_lowercase()
                        .contains(&needle)
            })
            .collect()
    }

    pub fn selected_agent(&self, text: &str) -> Option<&Agent> {
        self.filtered(text).get(self.selection.index()).copied()
    }

    pub fn set_data(&mut self, result: Result<AgentsData, String>) {
        self.load = match result {
            Ok(data) => Load::Ready(data),
            Err(message) => Load::Error(message),
        };
        let text = String::new();
        self.selection.clamp(self.filtered(&text).len());
    }

    pub fn clear_instance_filter(&mut self) {
        self.filter_instance = None;
        self.selection.reset();
    }

    pub fn apply(&mut self, action: Action, text: &str) -> ScreenOutcome {
        match action {
            Action::NextFocus | Action::PrevFocus => {
                let panes: Vec<Pane> = if self.detail_open {
                    vec![Pane::Filters, Pane::Table, Pane::Detail]
                } else {
                    vec![Pane::Filters, Pane::Table]
                };
                self.pane = if action == Action::NextFocus {
                    super::next_pane(self.pane, &panes)
                } else {
                    super::prev_pane(self.pane, &panes)
                };
                ScreenOutcome::handled()
            }
            Action::MoveDown => {
                match self.pane {
                    Pane::Table => self.selection.down(self.filtered(text).len()),
                    Pane::Detail => self.detail_scroll = self.detail_scroll.saturating_add(1),
                    Pane::Filters | Pane::Tabs => {}
                }
                ScreenOutcome::handled()
            }
            Action::MoveUp => {
                match self.pane {
                    Pane::Table => self.selection.up(self.filtered(text).len()),
                    Pane::Detail => self.detail_scroll = self.detail_scroll.saturating_sub(1),
                    Pane::Filters | Pane::Tabs => {}
                }
                ScreenOutcome::handled()
            }
            Action::Filter => {
                self.pane = Pane::Filters;
                ScreenOutcome::handled()
            }
            Action::Open => {
                if self.selected_agent(text).is_some() {
                    self.detail_open = !self.detail_open;
                    self.pane = if self.detail_open {
                        Pane::Detail
                    } else {
                        Pane::Table
                    };
                }
                ScreenOutcome::handled()
            }
            Action::Close => {
                if self.detail_open {
                    self.detail_open = false;
                    self.detail_scroll = 0;
                    self.pane = Pane::Table;
                    return ScreenOutcome::handled();
                }
                if self.filter_instance.is_some() {
                    self.clear_instance_filter();
                    return ScreenOutcome::handled();
                }
                ScreenOutcome::none()
            }
            Action::Char('l') => match self.selected_agent(text) {
                Some(agent) => ScreenOutcome::effect(ScreenEffect::LoadAgentLogs {
                    instance: Some(agent.instance_id.clone()),
                    before: None,
                }),
                None => ScreenOutcome::handled(),
            },
            Action::Char('f') => {
                self.coverage_uncovered_only = !self.coverage_uncovered_only;
                ScreenOutcome::handled()
            }
            _ => ScreenOutcome::none(),
        }
    }
}

fn agent_status(agent: &Agent) -> String {
    if agent.revoked {
        i18n::t("tui.agents.status_revoked").to_string()
    } else if !agent.online {
        i18n::t("tui.agents.status_offline").to_string()
    } else {
        i18n::t("tui.agents.status_online").to_string()
    }
}

fn audit_lines(audits: &[AuditHealth]) -> Vec<Line<'static>> {
    let mut lines = vec![section(i18n::t("tui.agents.section_paths"))];
    if audits.is_empty() {
        lines.push(muted(format!(
            "  {}",
            i18n::t("tui.agents.no_paths")
        )));
        return lines;
    }
    for audit in audits {
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(
                audit.audit_name.clone(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!(" · {}", audit.path)),
        ]));
        let state_label = audit
            .status_desc
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| match audit.enabled {
                Some(true) => i18n::t("tui.agents.audit_enabled").to_string(),
                Some(false) => i18n::t("tui.agents.audit_disabled").to_string(),
                None => i18n::t("tui.health.no_data").to_string(),
            });
        let lag = audit
            .lag_seconds
            .map(format::format_duration)
            .unwrap_or_else(|| "—".to_string());
        let disk = audit
            .disk_free_bytes
            .map(format::format_size)
            .unwrap_or_else(|| "—".to_string());
        lines.push(Line::from(i18n::t_fmt(
            "tui.agents.path_status_line",
            &[("state", &state_label), ("lag", &lag), ("disk", &disk)],
        )));
        if let Some(error) = &audit.last_error {
            let prefix = error
                .code
                .map(|code| format!("[{code}]"))
                .unwrap_or_default();
            let message = error.message.clone().unwrap_or_default();
            lines.push(Line::from(Span::styled(
                i18n::t_fmt(
                    "tui.agents.last_error_line",
                    &[("prefix", &prefix), ("message", &message)],
                ),
                Style::default(),
            )));
        }
    }
    lines
}

fn coverage_lines(agent: &Agent, uncovered_only: bool) -> Vec<Line<'static>> {
    let mut lines = vec![section(i18n::t("tui.agents.section_coverage"))];
    let coverage: Vec<_> = agent
        .health
        .as_ref()
        .map(|health| health.followed_coverage.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|row| !uncovered_only || !row.covered_by_spec)
        .collect();
    let filter = if uncovered_only {
        i18n::t("tui.agents.coverage_filter_uncovered")
    } else {
        i18n::t("tui.agents.coverage_filter_all")
    };
    lines.push(muted(i18n::t_fmt(
        "tui.agents.coverage_filter_line",
        &[("filter", filter)],
    )));
    if coverage.is_empty() {
        let message = if uncovered_only {
            i18n::t("tui.agents.coverage_all_covered")
        } else {
            i18n::t("tui.agents.coverage_none_reported")
        };
        lines.push(muted(format!("  {message}")));
        return lines;
    }
    for row in coverage {
        let status = if row.covered_by_spec {
            i18n::t("tui.agents.coverage_covered")
        } else {
            i18n::t("tui.agents.coverage_uncovered")
        };
        lines.push(Line::from(format!(
            "  {}.{}.{} · {}",
            row.database, row.schema, row.table, status
        )));
    }
    lines
}

fn detail_lines(state: &AgentsState, agent: &Agent) -> Vec<Line<'static>> {
    let health = agent.health.as_ref();
    let mut lines = vec![
        Line::from(Span::styled(
            state.instance_name(&agent.instance_id),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        kv(i18n::t("tui.agents.detail_instance"), &agent.instance_id),
        kv(i18n::t("tui.agents.detail_status"), agent_status(agent)),
        kv(
            i18n::t("tui.agents.detail_version"),
            sql_audit_desktop::api::version_label(&agent.version),
        ),
        kv(
            i18n::t("tui.agents.detail_last_report"),
            agent
                .last_seen_at
                .as_deref()
                .map(format::format_exact)
                .unwrap_or_else(|| "—".to_string()),
        ),
        section(i18n::t("tui.agents.section_reasons")),
    ];
    match health {
        Some(health) if !health.reasons.is_empty() => {
            for reason in &health.reasons {
                let message = if reason.message.trim().is_empty() {
                    sql_audit_desktop::api::health_reason_fallback(&reason.code)
                } else {
                    reason.message.as_str()
                };
                lines.push(Line::from(format!("  [{}] {message}", reason.code)));
            }
        }
        _ => lines.push(muted(format!(
            "  {}",
            i18n::t("tui.agents.no_reasons")
        ))),
    }
    lines.extend(audit_lines(
        health.map(|health| health.audits.as_slice()).unwrap_or(&[]),
    ));
    lines.push(section(i18n::t("tui.agents.section_drift")));
    let drift: Vec<_> = health
        .map(|health| health.followed_coverage.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|row| !row.covered_by_spec)
        .collect();
    if drift.is_empty() {
        lines.push(muted(format!(
            "  {}",
            i18n::t("tui.agents.no_drift")
        )));
    } else {
        for row in drift {
            lines.push(Line::from(i18n::t_fmt(
                "tui.agents.drift_line",
                &[
                    ("database", &row.database),
                    ("schema", &row.schema),
                    ("table", &row.table),
                ],
            )));
        }
    }
    lines.extend(coverage_lines(agent, state.coverage_uncovered_only));
    lines.push(hints(&[
        ("l", i18n::t("tui.agents.hint_logs")),
        ("f", i18n::t("tui.agents.hint_coverage")),
        ("Esc", i18n::t("tui.agents.hint_close")),
    ]));
    lines
}

pub fn render(
    frame: &mut Frame,
    area: Rect,
    state: &AgentsState,
    theme: UiTheme,
    text_filter: &str,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(
            format!(" {} ", i18n::t("tui.agents.title")),
            theme.title(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let mut filter_spans = vec![
        Span::raw(i18n::t("tui.agents.filter_instance_label")),
        Span::styled(
            state
                .filter_instance
                .clone()
                .unwrap_or_else(|| i18n::t("tui.agents.all_instances").to_string()),
            if state.filter_instance.is_some() {
                theme.focus()
            } else {
                Style::default()
            },
        ),
        Span::raw(i18n::t("tui.agents.filter_text_label")),
        Span::raw(if text_filter.is_empty() {
            "—".to_string()
        } else {
            text_filter.to_string()
        }),
        Span::raw("  "),
    ];
    filter_spans.extend(
        hints(&[
            ("/", i18n::t("tui.agents.hint_filter")),
            ("l", i18n::t("tui.agents.hint_logs")),
            ("Enter", i18n::t("tui.agents.hint_detail")),
        ])
        .spans,
    );
    let filter_line = Line::from(filter_spans);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(inner);
    frame.render_widget(Paragraph::new(filter_line), rows[0]);

    let agents = state.filtered(text_filter);
    let empty = state.load.ready().is_some() && agents.is_empty();
    if let Some(lines) = state_lines(
        &state.load,
        |_| empty,
        super::empty_lines(
            i18n::t("tui.agents.empty"),
            i18n::t("tui.agents.empty_hint"),
        ),
    ) {
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: true })
                .block(Block::default().borders(Borders::ALL).title(format!(
                    " {} ",
                    i18n::t("tui.agents.block_title")
                ))),
            rows[1],
        );
        return;
    }

    let body = if state.detail_open {
        if rows[1].width >= WIDE_WIDTH {
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(rows[1])
        } else {
            Layout::vertical([Constraint::Min(5), Constraint::Min(8)]).split(rows[1])
        }
    } else {
        Layout::vertical([Constraint::Min(3), Constraint::Length(0)]).split(rows[1])
    };

    let header = Row::new(vec![
        i18n::t("tui.agents.col_instance"),
        i18n::t("tui.agents.col_status"),
        i18n::t("tui.agents.col_health"),
        i18n::t("tui.agents.col_version"),
        i18n::t("tui.agents.col_last_report"),
    ])
    .style(Style::default().add_modifier(Modifier::BOLD));
    let table_rows: Vec<Row> = agents
        .iter()
        .enumerate()
        .map(|(index, agent)| {
            let style = if index == state.selection.index() {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            Row::new(vec![
                state.instance_name(&agent.instance_id),
                agent_status(agent),
                agent
                    .health
                    .as_ref()
                    .map(|health| super::health_label(&health.status))
                    .unwrap_or_else(|| i18n::t("tui.health.no_data").to_string()),
                sql_audit_desktop::api::version_label(&agent.version),
                agent
                    .last_seen_at
                    .as_deref()
                    .map(format::format_exact)
                    .unwrap_or_else(|| "—".to_string()),
            ])
            .style(style)
        })
        .collect();
    frame.render_widget(
        Table::new(
            table_rows,
            [
                Constraint::Min(12),
                Constraint::Length(12),
                Constraint::Length(9),
                Constraint::Length(8),
                Constraint::Min(10),
            ],
        )
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if state.pane == Pane::Table {
                    theme.focus()
                } else {
                    Style::default()
                })
                .title(format!(
                    " {} ",
                    i18n::t_fmt(
                        "tui.agents.table_title",
                        &[("count", &agents.len().to_string())],
                    )
                )),
        ),
        body[0],
    );

    if state.detail_open {
        let lines = match state.selected_agent(text_filter) {
            Some(agent) => detail_lines(state, agent),
            None => vec![muted(i18n::t("tui.agents.no_selection"))],
        };
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .scroll((state.detail_scroll, 0))
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(if state.pane == Pane::Detail {
                            theme.focus()
                        } else {
                            Style::default()
                        })
                        .title(format!(
                            " {} ",
                            i18n::t("tui.agents.detail_title")
                        )),
                ),
            body[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::ui::UiTheme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use sql_audit_desktop::api::{AgentHealth, FollowedCoverage, HealthReason};

    fn agent(instance: &str, online: bool) -> Agent {
        Agent {
            id: format!("agent-{instance}"),
            instance_id: instance.into(),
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
                status: "warn".into(),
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
                    lag_seconds: Some(125),
                    disk_free_bytes: Some(2 * 1024 * 1024 * 1024),
                    disk_total_bytes: None,
                    last_error: Some(sql_audit_desktop::api::AuditError {
                        code: Some(5),
                        message: Some("acceso denegado".into()),
                    }),
                    reading_mode: String::new(),
                    notice: String::new(),
                }],
                reported_at: Some("2024-03-04T09:59:00Z".into()),
                followed_coverage: vec![
                    FollowedCoverage {
                        instance: instance.into(),
                        database: "Billing".into(),
                        schema: "dbo".into(),
                        table: "Clientes".into(),
                        covered_by_spec: true,
                    },
                    FollowedCoverage {
                        instance: instance.into(),
                        database: "Billing".into(),
                        schema: "dbo".into(),
                        table: "Pagos".into(),
                        covered_by_spec: false,
                    },
                ],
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
            event_count: 0,
            last_event_at: None,
            agent_status: Some("ok".into()),
            agent_last_seen_at: None,
            revoked: false,
            revoked_at: None,
        }
    }

    fn loaded() -> AgentsState {
        let mut state = AgentsState::default();
        state.set_data(Ok(AgentsData {
            agents: vec![agent("sql-01", true), agent("sql-02", false)],
            instances: vec![
                instance("sql-01", "SQL Producción"),
                instance("sql-02", "SQL Réplica"),
            ],
        }));
        state
    }

    fn screen_text(state: &AgentsState, width: u16, height: u16, text: &str) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| super::render(frame, frame.area(), state, UiTheme { color: true }, text))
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

    #[test]
    fn loading_error_and_empty_states_are_plain_spanish() {
        let state = AgentsState::default();
        assert!(screen_text(&state, 80, 24, "").contains("Cargando…"));

        let mut state = AgentsState::default();
        state.set_data(Err("sin conexión".into()));
        assert!(screen_text(&state, 80, 24, "")
            .contains("No se pudieron cargar los datos: sin conexión"));

        let mut state = AgentsState::default();
        state.set_data(Ok(AgentsData::default()));
        let text = screen_text(&state, 80, 24, "");
        assert!(text.contains("Sin agentes registrados."));
    }

    #[test]
    fn table_shows_instance_state_health_version_and_last_report() {
        let state = loaded();
        let text = screen_text(&state, 80, 24, "");
        for expected in [
            "SQL Producción",
            "SQL Réplica",
            "aviso",
            "v0.1.0",
            "sin conexión",
            "Instancia: todas",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
    }

    #[test]
    fn instance_filter_and_text_filter_narrow_the_table() {
        let mut state = loaded();
        state.filter_instance = Some("sql-02".into());
        let rows = state.filtered("");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].instance_id, "sql-02");
        assert!(state.filtered("producción").is_empty());
        state.filter_instance = None;
        assert_eq!(state.filtered("producción").len(), 1);
        assert_eq!(state.filtered("0.1.0").len(), 2);
    }

    #[test]
    fn enter_toggles_the_detail_and_escape_closes_it_then_clears_the_filter() {
        let mut state = loaded();
        state.apply(Action::Open, "");
        assert!(state.detail_open);
        state.apply(Action::Close, "");
        assert!(!state.detail_open);
        state.filter_instance = Some("sql-01".into());
        state.apply(Action::Close, "");
        assert_eq!(state.filter_instance, None);
        assert_eq!(state.apply(Action::Close, "").handled, false);
    }

    #[test]
    fn detail_lists_reasons_paths_drift_and_coverage() {
        let mut state = loaded();
        state.apply(Action::Open, "");
        let text = screen_text(&state, 160, 50, "");
        for expected in [
            "MOTIVOS",
            "la auditoría va retrasada",
            "RUTAS DE AUDITORÍA",
            "SQL Audit",
            "lag: 2 min",
            "disco libre: 2.00 GB",
            "último error: [5] acceso denegado",
            "HALLAZGOS DE DESVIACIÓN",
            "dbo.Pagos no coincide",
            "COBERTURA DE TABLAS SEGUIDAS",
            "dbo.Clientes · cubierta",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
    }

    #[test]
    fn f_filters_the_coverage_to_uncovered_tables() {
        let mut state = loaded();
        state.apply(Action::Open, "");
        state.apply(Action::Char('f'), "");
        assert!(state.coverage_uncovered_only);
        let text = screen_text(&state, 160, 50, "");
        assert!(text.contains("filtro: solo sin cubrir"));
        assert!(text.contains("dbo.Pagos · sin especificación"));
        assert!(!text.contains("dbo.Clientes · cubierta"));
    }

    #[test]
    fn tab_cycles_between_filters_table_and_detail() {
        let mut state = loaded();
        assert_eq!(state.pane, Pane::Table);
        state.apply(Action::NextFocus, "");
        assert_eq!(state.pane, Pane::Filters);
        state.apply(Action::NextFocus, "");
        assert_eq!(state.pane, Pane::Table);
        state.apply(Action::Open, "");
        assert_eq!(state.pane, Pane::Detail);
        state.apply(Action::NextFocus, "");
        assert_eq!(state.pane, Pane::Filters);
        state.apply(Action::PrevFocus, "");
        assert_eq!(state.pane, Pane::Detail);
    }

    #[test]
    fn l_opens_the_logs_of_the_selected_instance() {
        let mut state = loaded();
        let outcome = state.apply(Action::Char('l'), "");
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::LoadAgentLogs {
                instance: Some("sql-01".into()),
                before: None
            })
        );
    }

    #[test]
    fn wide_agents_show_the_detail_beside_the_table() {
        let mut state = loaded();
        state.apply(Action::Open, "");
        let text = screen_text(&state, 160, 50, "");
        assert!(text.contains("detalle"));
        assert!(text.contains("COBERTURA DE TABLAS SEGUIDAS"));
        assert!(text.contains("HALLAZGOS DE DESVIACIÓN"));
    }
}
