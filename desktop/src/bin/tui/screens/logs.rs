//! Agent logs screen, opened with `l` from Agentes and filtered by that
//! instance: paginated log lines, a text filter and Esc back.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use sql_audit_desktop::api::{self, AgentLogEntry, LogsResponse};
use sql_audit_desktop::format;
use sql_audit_desktop::i18n;

use super::{hints, state_lines, Load, ScreenEffect, ScreenOutcome, Selection};
use crate::app::Action;
use crate::ui::UiTheme;

pub const LOG_PAGE_LIMIT: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogsFilter {
    pub instance: Option<String>,
    pub text: String,
}

/// `GET /api/logs` query; `before` is the opaque id of the last loaded line
/// and is only sent when asking for an older page.
pub fn logs_path(filter: &LogsFilter, before: Option<&str>) -> String {
    let mut query = Vec::new();
    if let Some(instance) = filter
        .instance
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        query.push(format!("instance_id={}", api::encode_query_value(instance)));
    }
    query.push(format!("limit={LOG_PAGE_LIMIT}"));
    if let Some(before) = before.map(str::trim).filter(|value| !value.is_empty()) {
        query.push(format!("before={}", api::encode_query_value(before)));
    }
    format!("/api/logs?{}", query.join("&"))
}

/// Timestamp of a line: the numeric millis when present, the RFC 3339 text
/// otherwise, and a dash when the API sent neither.
pub fn entry_time_label(entry: &AgentLogEntry) -> String {
    format::format_log_time(entry.timestamp_unix_ms, &entry.timestamp)
}

#[derive(Debug, Clone)]
pub struct LogsState {
    pub filter: LogsFilter,
    pub load: Load<LogsResponse>,
    pub selection: Selection,
    /// `before` cursor of each visited page; page 0 is the newest.
    pub cursors: Vec<Option<String>>,
    pub page: usize,
    pub editing: bool,
}

impl Default for LogsState {
    fn default() -> Self {
        Self {
            filter: LogsFilter::default(),
            load: Load::Loading,
            selection: Selection::default(),
            cursors: vec![None],
            page: 0,
            editing: false,
        }
    }
}

impl LogsState {
    pub fn new(instance: Option<String>) -> Self {
        Self {
            filter: LogsFilter {
                instance,
                text: String::new(),
            },
            ..Self::default()
        }
    }

    pub fn entries(&self) -> &[AgentLogEntry] {
        self.load
            .ready()
            .map(|response| response.items.as_slice())
            .unwrap_or(&[])
    }

    pub fn filtered_entries(&self) -> Vec<&AgentLogEntry> {
        let needle = self.filter.text.trim().to_lowercase();
        self.entries()
            .iter()
            .filter(|entry| {
                needle.is_empty()
                    || entry.message.to_lowercase().contains(&needle)
                    || entry.target.to_lowercase().contains(&needle)
                    || entry.level.to_lowercase().contains(&needle)
            })
            .collect()
    }

    pub fn set_page(&mut self, result: Result<LogsResponse, String>) {
        self.load = match result {
            Ok(response) => Load::Ready(response),
            Err(message) => Load::Error(message),
        };
        self.selection.clamp(self.filtered_entries().len());
    }

    fn reload(&self) -> ScreenOutcome {
        ScreenOutcome::effect(ScreenEffect::LoadAgentLogs {
            instance: self.filter.instance.clone(),
            before: self.cursors.get(self.page).cloned().flatten(),
        })
    }

    fn reset_pages(&mut self) {
        self.page = 0;
        self.cursors = vec![None];
        self.selection.reset();
    }

    pub fn apply(&mut self, action: Action) -> ScreenOutcome {
        match action {
            Action::MoveDown => {
                self.selection.down(self.filtered_entries().len());
                ScreenOutcome::handled()
            }
            Action::MoveUp => {
                self.selection.up(self.filtered_entries().len());
                ScreenOutcome::handled()
            }
            Action::Filter => {
                self.editing = true;
                ScreenOutcome::handled()
            }
            Action::Insert(character) => {
                if self.editing {
                    self.filter.text.push(character);
                    self.selection.reset();
                }
                ScreenOutcome::handled()
            }
            Action::Delete => {
                if self.editing {
                    self.filter.text.pop();
                    self.selection.reset();
                }
                ScreenOutcome::handled()
            }
            Action::Submit => {
                self.editing = false;
                self.reset_pages();
                self.reload()
            }
            Action::Close => {
                if self.editing {
                    self.editing = false;
                    return ScreenOutcome::handled();
                }
                ScreenOutcome::effect(ScreenEffect::CloseLogs)
            }
            Action::Char('n') => {
                let Some(last_id) = self
                    .entries()
                    .last()
                    .map(|last| last.id.clone())
                    .filter(|id| !id.is_empty())
                else {
                    return ScreenOutcome::handled();
                };
                self.cursors.truncate(self.page + 1);
                self.cursors.push(Some(last_id));
                self.page += 1;
                self.selection.reset();
                self.reload()
            }
            Action::Char('p') => {
                if self.page == 0 {
                    return ScreenOutcome::handled();
                }
                self.page -= 1;
                self.selection.reset();
                self.reload()
            }
            Action::Refresh => self.reload(),
            _ => ScreenOutcome::none(),
        }
    }
}

pub fn render(frame: &mut Frame, area: Rect, state: &LogsState, theme: UiTheme) {
    let instance = state
        .filter
        .instance
        .clone()
        .unwrap_or_else(|| i18n::t("tui.logs.all_instances").to_string());
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.title())
        .title(Span::styled(
            format!(
                " {} ",
                i18n::t_fmt(
                    "tui.logs.title",
                    &[
                        ("instance", &instance),
                        ("zone", &format::zone_label()),
                    ],
                )
            ),
            theme.title(),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }

    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .split(inner);

    let mut filter_spans = vec![
        Span::raw(i18n::t("tui.logs.search_label")),
        Span::styled(
            format!(
                "{}{}",
                state.filter.text,
                if state.editing { "█" } else { "" }
            ),
            if state.editing {
                theme.focus()
            } else {
                Style::default()
            },
        ),
        Span::raw("  "),
    ];
    filter_spans.extend(
        hints(&[
            ("/", i18n::t("tui.logs.hint_filter")),
            ("n/p", i18n::t("tui.logs.hint_page")),
            ("Esc", i18n::t("tui.logs.hint_back")),
        ])
        .spans,
    );
    let filter = Line::from(filter_spans);
    frame.render_widget(
        Paragraph::new(vec![
            filter,
            Line::from(i18n::t_fmt(
                "tui.logs.page_line",
                &[
                    ("page", &(state.page + 1).to_string()),
                    (
                        "lines",
                        &state
                            .load
                            .ready()
                            .map(|response| response.total)
                            .unwrap_or(0)
                            .to_string(),
                    ),
                ],
            )),
        ]),
        rows[0],
    );

    let entries = state.filtered_entries();
    let empty = state.load.ready().is_some() && entries.is_empty();
    if let Some(lines) = state_lines(
        &state.load,
        |_| empty,
        super::empty_lines(
            i18n::t("tui.logs.empty"),
            i18n::t("tui.logs.empty_hint"),
        ),
    ) {
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: true })
                .block(Block::default().borders(Borders::ALL).title(format!(
                    " {} ",
                    i18n::t("tui.logs.block_title")
                ))),
            rows[1],
        );
        return;
    }

    let items: Vec<ListItem> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let style = if index == state.selection.index() {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            let level_style = match entry.level.to_ascii_lowercase().as_str() {
                "error" => theme.error(),
                "warn" | "warning" => theme.warn(),
                _ => Style::default(),
            };
            ListItem::new(Line::from(vec![
                Span::raw(format!("{}  ", entry_time_label(entry))),
                Span::styled(format!("{:<5} ", entry.level.to_uppercase()), level_style),
                Span::raw(format!("{:<10} ", entry.instance_id)),
                Span::styled(
                    format!("{:<12} ", entry.target),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(entry.message.clone()),
            ]))
            .style(style)
        })
        .collect();
    frame.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(theme.focus())
                .title(format!(
                    " {} ",
                    i18n::t("tui.logs.block_title")
                )),
        ),
        rows[1],
    );

    frame.render_widget(
        Paragraph::new(hints(&[("Esc", i18n::t("tui.logs.hint_back_agents"))]))
            .style(theme.muted()),
        rows[2],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Action;
    use crate::ui::UiTheme;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn entry(id: &str, level: &str, message: &str) -> AgentLogEntry {
        AgentLogEntry {
            id: id.into(),
            instance_id: "sql-01".into(),
            timestamp: "2024-03-04T09:58:00Z".into(),
            timestamp_unix_ms: 0,
            level: level.into(),
            target: "audit".into(),
            message: message.into(),
        }
    }

    fn page(items: Vec<AgentLogEntry>, total: i64) -> LogsResponse {
        LogsResponse {
            items,
            total,
            q: None,
        }
    }

    fn loaded() -> LogsState {
        let mut state = LogsState::new(Some("sql-01".into()));
        state.set_page(Ok(page(
            vec![entry("l1", "info", "inicio"), entry("l2", "error", "fallo")],
            40,
        )));
        state
    }

    fn screen_text(state: &LogsState, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| super::render(frame, frame.area(), state, UiTheme { color: true }))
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
    fn path_carries_the_instance_and_the_before_cursor() {
        let filter = LogsFilter {
            instance: Some("sql 01".into()),
            text: String::new(),
        };
        assert_eq!(
            logs_path(&filter, None),
            "/api/logs?instance_id=sql%2001&limit=100"
        );
        assert_eq!(
            logs_path(&filter, Some("l2")),
            "/api/logs?instance_id=sql%2001&limit=100&before=l2"
        );
    }

    #[test]
    fn loading_error_and_empty_states_are_plain_spanish() {
        let state = LogsState::default();
        assert!(screen_text(&state, 80, 24).contains("Cargando…"));

        let mut state = LogsState::default();
        state.set_page(Err("sin conexión".into()));
        assert!(
            screen_text(&state, 80, 24).contains("No se pudieron cargar los datos: sin conexión")
        );

        let mut state = LogsState::new(Some("sql-01".into()));
        state.set_page(Ok(page(vec![], 0)));
        assert!(screen_text(&state, 80, 24).contains("Sin registros de agentes."));
    }

    #[test]
    fn loaded_lines_show_time_level_instance_target_and_message() {
        let state = loaded();
        let text = screen_text(&state, 80, 24);
        for expected in [
            "2024-03-04 09:58:00 UTC",
            "INFO",
            "ERROR",
            "sql-01",
            "audit",
            "fallo",
        ] {
            assert!(text.contains(expected), "falta {expected} en:\n{text}");
        }
        assert!(text.contains("página 1 · 40 líneas"));
        assert!(text.contains("Esc volver"));
    }

    #[test]
    fn filter_edit_resets_the_selection_and_submit_reloads_the_first_page() {
        let mut state = loaded();
        state.selection.down(2);
        state.apply(Action::Filter);
        state.apply(Action::Insert('f'));
        state.apply(Action::Insert('a'));
        state.apply(Action::Insert('l'));
        state.apply(Action::Insert('l'));
        state.apply(Action::Insert('o'));
        assert!(state.editing);
        assert_eq!(state.filter.text, "fallo");
        assert_eq!(state.selection.index(), 0);
        assert_eq!(state.filtered_entries().len(), 1);
        let outcome = state.apply(Action::Submit);
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::LoadAgentLogs {
                instance: Some("sql-01".into()),
                before: None
            })
        );
        assert_eq!(state.page, 0);
    }

    #[test]
    fn n_loads_the_older_page_with_the_last_entry_as_cursor_and_p_returns() {
        let mut state = loaded();
        let outcome = state.apply(Action::Char('n'));
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::LoadAgentLogs {
                instance: Some("sql-01".into()),
                before: Some("l2".into())
            })
        );
        assert_eq!(state.page, 1);
        let outcome = state.apply(Action::Char('p'));
        assert_eq!(
            outcome.effect,
            Some(ScreenEffect::LoadAgentLogs {
                instance: Some("sql-01".into()),
                before: None
            })
        );
        assert_eq!(state.page, 0);
        assert_eq!(state.apply(Action::Char('p')).effect, None);
    }

    #[test]
    fn escape_leaves_the_logs_screen_unless_it_is_editing() {
        let mut state = loaded();
        state.apply(Action::Filter);
        assert_eq!(state.apply(Action::Close).effect, None);
        assert!(!state.editing);
        assert_eq!(
            state.apply(Action::Close).effect,
            Some(ScreenEffect::CloseLogs)
        );
    }

    #[test]
    fn text_filter_matches_message_target_or_level() {
        let mut state = loaded();
        state.filter.text = "fallo".into();
        assert_eq!(state.filtered_entries().len(), 1);
        state.filter.text = "audit".into();
        assert_eq!(state.filtered_entries().len(), 2);
        state.filter.text = "error".into();
        assert_eq!(state.filtered_entries().len(), 1);
    }
}
