//! Agentes / registros view: the agent's own log lines, newest first, with
//! search, instance, level and page-size filters, `before` cursor paging,
//! keyboard navigation and a 15 s auto-refresh.

use super::*;
use crate::api::{AgentLogEntry, LogsResponse};
use crate::text_edit::EditState;
use crate::text_input::FieldId;
use gpui::{HighlightStyle, StyledText};
use std::collections::HashSet;
use std::ops::Range;

pub(super) const DEFAULT_LIMIT: usize = 100;
pub(super) const LIMIT_OPTIONS: [usize; 4] = [50, 100, 200, 500];
const AUTO_REFRESH: Duration = Duration::from_secs(15);
const PAGE_STEP: usize = 10;
/// Longest search `GET /api/logs` accepts.
pub(super) const MAX_SEARCH_CHARS: usize = 200;

const W_LOG_TIME: f32 = 100.0;
const W_LOG_LEVEL: f32 = 66.0;
const W_LOG_INSTANCE: f32 = 130.0;
const W_LOG_TARGET: f32 = 150.0;

/// Level filter of the Logs view. `All` sends no `level` parameter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LogLevelFilter {
    #[default]
    All,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevelFilter {
    pub(super) const ALL: [LogLevelFilter; 6] = [
        LogLevelFilter::All,
        LogLevelFilter::Error,
        LogLevelFilter::Warn,
        LogLevelFilter::Info,
        LogLevelFilter::Debug,
        LogLevelFilter::Trace,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            LogLevelFilter::All => i18n::t("logs_view.level_all"),
            LogLevelFilter::Error => "error",
            LogLevelFilter::Warn => "warn",
            LogLevelFilter::Info => "info",
            LogLevelFilter::Debug => "debug",
            LogLevelFilter::Trace => "trace",
        }
    }

    /// Value of the API's `level` parameter, or None for every level.
    pub(super) fn api_key(self) -> Option<&'static str> {
        match self {
            LogLevelFilter::All => None,
            LogLevelFilter::Error => Some("error"),
            LogLevelFilter::Warn => Some("warn"),
            LogLevelFilter::Info => Some("info"),
            LogLevelFilter::Debug => Some("debug"),
            LogLevelFilter::Trace => Some("trace"),
        }
    }
}

/// Filters of the Logs view. The cursor is not part of it: it comes from the
/// last loaded entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LogsFilter {
    /// Applied search text, trimmed; empty sends no `q` parameter.
    pub(super) search: String,
    pub(super) instance: Option<String>,
    pub(super) level: LogLevelFilter,
    pub(super) limit: usize,
}

impl Default for LogsFilter {
    fn default() -> Self {
        Self {
            search: String::new(),
            instance: None,
            level: LogLevelFilter::All,
            limit: DEFAULT_LIMIT,
        }
    }
}

impl LogsFilter {
    pub(super) fn is_active(&self) -> bool {
        !self.search.is_empty()
            || self.instance.is_some()
            || self.level != LogLevelFilter::All
            || self.limit != DEFAULT_LIMIT
    }
}

/// Query of `GET /api/logs`; `before` is the opaque id of the last loaded
/// entry and is only sent when asking for an older page.
pub(super) fn logs_path(filter: &LogsFilter, before: Option<&str>) -> String {
    let mut query = Vec::new();
    if let Some(instance) = filter
        .instance
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        query.push(format!("instance_id={}", api::encode_query_value(instance)));
    }
    if let Some(level) = filter.level.api_key() {
        query.push(format!("level={level}"));
    }
    let search = filter.search.trim();
    if !search.is_empty() {
        query.push(format!("q={}", api::encode_query_value(search)));
    }
    query.push(format!("limit={}", filter.limit));
    if let Some(before) = before.map(str::trim).filter(|value| !value.is_empty()) {
        query.push(format!("before={}", api::encode_query_value(before)));
    }
    format!("/api/logs?{}", query.join("&"))
}

pub(super) fn level_picker_options() -> Vec<PickerOption> {
    LogLevelFilter::ALL
        .iter()
        .map(|level| PickerOption {
            value: PickerValue::LogLevel(*level),
            label: level.label().to_string(),
        })
        .collect()
}

pub(super) fn limit_picker_options() -> Vec<PickerOption> {
    LIMIT_OPTIONS
        .iter()
        .map(|limit| PickerOption {
            value: PickerValue::LogLimit(*limit),
            label: limit.to_string(),
        })
        .collect()
}

/// Stable identity of a log line. The API id is the real key; a line that
/// arrived without one falls back to its visible fields so it is not merged
/// away by another empty id.
fn entry_key(entry: &AgentLogEntry) -> String {
    if !entry.id.is_empty() {
        return format!("id:{}", entry.id);
    }
    format!(
        "raw:{}|{}|{}|{}|{}",
        entry.instance_id, entry.timestamp_unix_ms, entry.level, entry.target, entry.message
    )
}

/// Appends an older page, dropping entries already loaded.
pub(super) fn merge_page(items: &mut Vec<AgentLogEntry>, page: Vec<AgentLogEntry>) -> usize {
    let mut seen: HashSet<String> = items.iter().map(entry_key).collect();
    let mut added = 0;
    for entry in page {
        if seen.insert(entry_key(&entry)) {
            items.push(entry);
            added += 1;
        }
    }
    added
}

/// Prepends a fresh first page over the loaded history, dropping duplicates.
pub(super) fn prepend_latest(items: &mut Vec<AgentLogEntry>, latest: Vec<AgentLogEntry>) -> usize {
    let mut seen: HashSet<String> = items.iter().map(entry_key).collect();
    let mut fresh = Vec::new();
    for entry in latest {
        if seen.insert(entry_key(&entry)) {
            fresh.push(entry);
        }
    }
    let added = fresh.len();
    fresh.append(items);
    *items = fresh;
    added
}

/// The `before` cursor of the next page: the last loaded entry's id.
pub(super) fn last_cursor(items: &[AgentLogEntry]) -> Option<&str> {
    items
        .last()
        .map(|entry| entry.id.as_str())
        .filter(|id| !id.is_empty())
}

/// What navigation keys do in the Logs list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LogsNav {
    Next,
    Previous,
    First,
    Last,
    PageUp,
    PageDown,
}

/// Target row of a navigation key, clamped to the loaded entries.
pub(super) fn navigation_target(nav: LogsNav, current: usize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let current = current.min(last);
    Some(match nav {
        LogsNav::Next => (current + 1).min(last),
        LogsNav::Previous => current.saturating_sub(1),
        LogsNav::First => 0,
        LogsNav::Last => last,
        LogsNav::PageUp => current.saturating_sub(PAGE_STEP),
        LogsNav::PageDown => (current + PAGE_STEP).min(last),
    })
}

pub(super) fn level_label(level: &str) -> String {
    let level = level.trim();
    if level.is_empty() {
        "?".to_string()
    } else {
        level.to_uppercase()
    }
}

pub(super) fn level_color(level: &str) -> u32 {
    match level.trim().to_ascii_lowercase().as_str() {
        "error" => theme().danger,
        "warn" | "warning" => theme().warn,
        "info" => theme().accent,
        "debug" => theme().muted,
        "trace" => theme().faint,
        _ => theme().muted,
    }
}

/// Timestamp of a line: the numeric millis when present, the RFC 3339 text
/// otherwise, and a dash when the API sent neither.
pub(super) fn entry_time_label(entry: &AgentLogEntry) -> String {
    format::format_log_time(entry.timestamp_unix_ms, &entry.timestamp)
}

/// Lower case one character at a time, as the server does.
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Byte ranges of every literal, case-insensitive match of `search` in `text`.
pub(super) fn match_ranges(text: &str, search: &str) -> Vec<Range<usize>> {
    let needle: String = search.trim().chars().map(fold_char).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    // Folding may change lengths, so keep the source offset of every byte.
    let mut folded = String::new();
    let mut offsets = Vec::new();
    for (offset, c) in text.char_indices() {
        let lower = fold_char(c);
        offsets.extend(std::iter::repeat_n(offset, lower.len_utf8()));
        folded.push(lower);
    }
    offsets.push(text.len());
    folded
        .match_indices(&needle)
        .map(|(at, found)| offsets[at]..offsets[at + found.len()])
        .collect()
}

/// Text with the matches of the search marked.
fn highlighted(text: String, search: &str) -> StyledText {
    let style = HighlightStyle {
        background_color: Some(gpui::rgba((theme().warn << 8) | 0x55).into()),
        ..HighlightStyle::default()
    };
    let ranges = match_ranges(&text, search);
    StyledText::new(text).with_highlights(ranges.into_iter().map(|range| (range, style)))
}

pub(super) fn logs_empty_state(filter: &LogsFilter) -> (&'static str, &'static str) {
    if !filter.search.is_empty() {
        (
            i18n::t("logs_view.empty_no_search_title"),
            i18n::t("logs_view.empty_no_search_detail"),
        )
    } else if filter.is_active() {
        (
            i18n::t("logs_view.empty_no_match_title"),
            i18n::t("logs_view.empty_no_match_detail"),
        )
    } else {
        (
            i18n::t("logs_view.empty_no_data_title"),
            i18n::t("logs_view.empty_no_data_detail"),
        )
    }
}

/// Which page a fetch loads: the first one, an older one, or a fresh first
/// page merged over the loaded history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LogsFetch {
    First,
    More,
    Latest,
}

pub(super) struct LogsState {
    pub(super) filter: LogsFilter,
    /// Text of the search box; Enter applies it to the filter.
    pub(super) search_draft: String,
    pub(super) search_edit: EditState,
    pub(super) search_focused: bool,
    items: Vec<AgentLogEntry>,
    total: i64,
    loading: bool,
    loading_more: bool,
    refreshing: bool,
    error: Option<String>,
    new_count: usize,
    generation: u64,
    auto_generation: u64,
}

impl LogsState {
    pub(super) fn new() -> Self {
        Self {
            filter: LogsFilter::default(),
            search_draft: String::new(),
            search_edit: EditState::default(),
            search_focused: false,
            items: Vec::new(),
            total: 0,
            loading: false,
            loading_more: false,
            refreshing: false,
            error: None,
            new_count: 0,
            generation: 0,
            auto_generation: 0,
        }
    }

    /// Applies the typed search; `true` when the query changed.
    pub(super) fn apply_search(&mut self) -> bool {
        let search = self.search_draft.trim().to_string();
        if search == self.filter.search {
            return false;
        }
        self.filter.search = search;
        true
    }

    /// Empties the box and the applied search; `true` when the query changed.
    pub(super) fn clear_search(&mut self) -> bool {
        self.search_draft.clear();
        self.apply_search()
    }

    /// Drops the loaded lines, which belong to the previous filters.
    fn reset_page(&mut self) {
        self.items.clear();
        self.total = 0;
        self.new_count = 0;
    }

    pub(super) fn items(&self) -> &[AgentLogEntry] {
        &self.items
    }

    pub(super) fn total(&self) -> i64 {
        self.total
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub(super) fn loading(&self) -> bool {
        self.loading
    }

    pub(super) fn loading_more(&self) -> bool {
        self.loading_more
    }

    pub(super) fn refreshing(&self) -> bool {
        self.refreshing
    }

    pub(super) fn new_count(&self) -> usize {
        self.new_count
    }

    pub(super) fn cursor(&self) -> Option<&str> {
        last_cursor(&self.items)
    }

    pub(super) fn can_load_more(&self) -> bool {
        !self.items.is_empty() && (self.items.len() as i64) < self.total && self.cursor().is_some()
    }

    pub(super) fn set_loading(&mut self, mode: LogsFetch) {
        match mode {
            LogsFetch::First => self.loading = true,
            LogsFetch::More => self.loading_more = true,
            LogsFetch::Latest => self.refreshing = true,
        }
    }

    pub(super) fn clear_loading(&mut self) {
        self.loading = false;
        self.loading_more = false;
        self.refreshing = false;
    }

    /// Applies a page and returns the selected row after the change. `Latest`
    /// keeps the selected entry selected even when new lines shift it down.
    pub(super) fn apply_page(
        &mut self,
        mode: LogsFetch,
        page: LogsResponse,
        selected: usize,
    ) -> usize {
        // An older server ignores `q` and would answer with every line.
        if !self.filter.search.is_empty() && page.q.is_none() {
            self.reset_page();
            self.error = Some(i18n::t("logs_view.unsupported_search").to_string());
            return 0;
        }
        let mut selected = selected;
        match mode {
            LogsFetch::First => {
                self.items = page.items;
                self.new_count = 0;
            }
            LogsFetch::More => {
                merge_page(&mut self.items, page.items);
            }
            LogsFetch::Latest => {
                if self.items.is_empty() {
                    self.items = page.items;
                    self.new_count = 0;
                } else {
                    let selected_key = self
                        .items
                        .get(selected.min(self.items.len() - 1))
                        .map(entry_key);
                    self.new_count = prepend_latest(&mut self.items, page.items);
                    if let Some(key) = selected_key {
                        if let Some(position) =
                            self.items.iter().position(|entry| entry_key(entry) == key)
                        {
                            selected = position;
                        }
                    }
                }
            }
        }
        self.total = page.total.max(0);
        selected.min(self.items.len().saturating_sub(1))
    }

    pub(super) fn status_line(&self) -> String {
        let instance = self
            .filter
            .instance
            .as_deref()
            .unwrap_or_else(|| i18n::t("logs_view.instance_all"));
        i18n::t_fmt(
            "logs_view.status_line",
            &[
                ("loaded", &self.items.len().to_string()),
                ("total", &format::format_count(self.total)),
                ("level", self.filter.level.label()),
                ("instance", instance),
                ("limit", &self.filter.limit.to_string()),
            ],
        )
    }
}

/// Whether the Logs view's 15 s timer should reload data: the same auto-refresh
/// switch as the root timer, and only while the Logs view is open.
pub(super) fn logs_auto_refresh(auto_refresh: bool, view: View) -> bool {
    auto_refresh && view == View::Logs
}

impl ControlPlane {
    /// Opens the Logs view: first load when empty, otherwise a fresh first
    /// page merged over what was already loaded.
    pub(super) fn open_logs(&mut self, cx: &mut Context<Self>) {
        let mode = if self.logs.items().is_empty() {
            LogsFetch::First
        } else {
            LogsFetch::Latest
        };
        self.fetch_logs(mode, cx);
    }

    pub(super) fn fetch_logs(&mut self, mode: LogsFetch, cx: &mut Context<Self>) {
        if mode == LogsFetch::More && !self.logs.can_load_more() {
            return;
        }
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let before = if mode == LogsFetch::More {
            self.logs.cursor().map(str::to_string)
        } else {
            None
        };
        let path = logs_path(&self.logs.filter, before.as_deref());
        self.logs.generation = self.logs.generation.wrapping_add(1);
        let generation = self.logs.generation;
        self.logs.set_error(None);
        self.logs.set_loading(mode);
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_agent_logs(&api_base, &token, &tls, &path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.logs.generation != generation {
                    return;
                }
                this.logs.clear_loading();
                match result {
                    Ok(page) => {
                        let selected = this.selected[View::Logs.index()];
                        let next = this.logs.apply_page(mode, page, selected);
                        this.selected[View::Logs.index()] = next;
                    }
                    Err(api::FetchError::Unauthorized) => {
                        this.on_unauthorized();
                        return;
                    }
                    Err(api::FetchError::Other(message)) => this.logs.set_error(Some(message)),
                }
                if logs_auto_refresh(this.auto_refresh, this.view) {
                    this.schedule_logs_auto_refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One-shot 15 s timer. Every new timer invalidates the previous one, so
    /// leaving and re-entering the view never stacks refreshes.
    pub(super) fn schedule_logs_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.logs.auto_generation = self.logs.auto_generation.wrapping_add(1);
        let generation = self.logs.auto_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_REFRESH).await;
            let _ = this.update(cx, |this, cx| {
                if this.logs.auto_generation != generation
                    || !logs_auto_refresh(this.auto_refresh, this.view)
                {
                    return;
                }
                if this.logs.loading() || this.logs.loading_more() || this.logs.refreshing() {
                    this.schedule_logs_auto_refresh(cx);
                    return;
                }
                this.fetch_logs(LogsFetch::Latest, cx);
            });
        })
        .detach();
    }

    pub(super) fn cancel_logs_auto_refresh(&mut self) {
        self.logs.auto_generation = self.logs.auto_generation.wrapping_add(1);
    }

    /// Any filter change starts a new first page and drops the old cursor.
    pub(super) fn logs_filter_changed(&mut self, cx: &mut Context<Self>) {
        self.cancel_logs_auto_refresh();
        self.logs.reset_page();
        self.selected[View::Logs.index()] = 0;
        self.scroll[View::Logs.index()].set_offset(point(px(0.0), px(0.0)));
        self.fetch_logs(LogsFetch::First, cx);
        cx.notify();
    }

    fn clear_logs_filters(&mut self, cx: &mut Context<Self>) {
        if self.logs.filter.is_active() {
            self.logs.filter = LogsFilter::default();
            self.logs.search_draft.clear();
            self.logs_filter_changed(cx);
        } else {
            cx.notify();
        }
    }

    fn move_logs_selection(&mut self, nav: LogsNav, cx: &mut Context<Self>) {
        let len = self.logs.items().len();
        let current = self.selected[View::Logs.index()];
        let Some(target) = navigation_target(nav, current, len) else {
            return;
        };
        self.selected[View::Logs.index()] = target;
        self.scroll[View::Logs.index()].scroll_to_item(target);
        cx.notify();
    }

    /// Keys of the focused search box: Enter applies, Esc clears. Everything
    /// else is typing, so no shortcut acts on it.
    fn logs_search_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let changed = match event.keystroke.key.as_str() {
            "enter" if !event.is_held => self.logs.apply_search(),
            "escape" => {
                self.logs.search_focused = false;
                cx.notify();
                self.logs.clear_search()
            }
            _ => false,
        };
        if changed {
            self.logs_filter_changed(cx);
        }
    }

    /// Keys owned by the Logs view. It consumes navigation, refresh, filter
    /// clearing and `/` (focus the search box), so no global shortcut acts
    /// behind the view.
    pub(super) fn logs_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.logs.search_focused {
            self.logs_search_key(event, cx);
            return true;
        }
        let pressed = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let key_char = event.keystroke.key_char.as_deref();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return false;
        }
        let nav = match pressed {
            "j" | "down" => Some(LogsNav::Next),
            "k" | "up" => Some(LogsNav::Previous),
            "g" | "G" if shift || key_char == Some("G") => Some(LogsNav::Last),
            "g" | "G" => Some(LogsNav::First),
            "home" => Some(LogsNav::First),
            "end" => Some(LogsNav::Last),
            "pageup" | "page_up" | "<" => Some(LogsNav::PageUp),
            "pagedown" | "page_down" | ">" => Some(LogsNav::PageDown),
            _ => None,
        };
        if let Some(nav) = nav {
            self.move_logs_selection(nav, cx);
            return true;
        }
        match pressed {
            "r" if !event.is_held => {
                self.fetch_logs(LogsFetch::Latest, cx);
                true
            }
            "/" => {
                self.logs.search_focused = true;
                cx.notify();
                true
            }
            "escape" => {
                self.clear_logs_filters(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn render_logs(&self, _now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let items = self.logs.items();
        let instance_label = self
            .logs
            .filter
            .instance
            .as_deref()
            .unwrap_or_else(|| i18n::t("logs_view.instance_all_plural"))
            .to_string();
        let subtitle_key = if self.auto_refresh {
            "logs_view.subtitle"
        } else {
            "app.logs.subtitle_paused"
        };
        let header = view_header(
            i18n::t("logs_view.title"),
            i18n::t_fmt(
                subtitle_key,
                &[
                    ("loaded", &items.len().to_string()),
                    ("total", &format::format_count(self.logs.total())),
                ],
            ),
            i18n::t("logs_view.hint"),
        );
        let search_field = self.text_field(
            FieldId::LogSearch,
            i18n::t("logs_view.search_placeholder"),
            cx,
        );
        let search_box = input_box("logs-search", "/", self.logs.search_focused, search_field)
            .w(px(280.0))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.logs.search_focused = true;
                this.dropdown.close();
                cx.notify();
            }));
        let filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .child(search_box)
            .child(self.render_filter_control(
                "log-instance",
                i18n::t("logs_view.filter_instance"),
                instance_label,
                Picker::LogInstance,
                self.logs.filter.instance.is_some(),
                cx,
            ))
            .child(self.render_filter_control(
                "log-level",
                i18n::t("logs_view.filter_level"),
                self.logs.filter.level.label().to_string(),
                Picker::LogLevel,
                self.logs.filter.level != LogLevelFilter::All,
                cx,
            ))
            .child(self.render_filter_control(
                "log-limit",
                i18n::t("logs_view.filter_limit"),
                self.logs.filter.limit.to_string(),
                Picker::LogLimit,
                self.logs.filter.limit != DEFAULT_LIMIT,
                cx,
            ))
            .child(self.logs_load_more_button(cx))
            .child(self.logs_refresh_note());

        let selection_hint = match items.get(self.selected_index()) {
            Some(entry) if !items.is_empty() => i18n::t_fmt(
                "logs_view.selected",
                &[
                    ("pos", &(self.selected_index() + 1).to_string()),
                    ("total", &items.len().to_string()),
                    ("target", non_empty(&entry.target)),
                ],
            ),
            _ => String::new(),
        };
        let list_head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("logs_view.list_title")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .truncate()
                    .child(selection_hint),
            );

        let table_head = table_head(&[
            (i18n::t("logs_view.head_time"), Some(W_LOG_TIME)),
            (i18n::t("logs_view.head_level"), Some(W_LOG_LEVEL)),
            (i18n::t("logs_view.head_instance"), Some(W_LOG_INSTANCE)),
            (i18n::t("logs_view.head_target"), Some(W_LOG_TARGET)),
            (i18n::t("logs_view.head_message"), None),
        ]);

        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, entry) in items.iter().enumerate() {
            rows.push(self.render_log_row(index, entry, index == self.selected_index(), cx));
        }
        let mut scroll = div()
            .id("logs-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Logs.index()]);
        if items.is_empty() {
            scroll = match self.logs.error() {
                Some(error) => scroll.child(render_error_state(error)),
                None if self.logs.loading() => scroll.child(empty_state(
                    i18n::t("logs_view.loading_title"),
                    i18n::t("logs_view.loading_detail"),
                )),
                None => {
                    let (title, detail) = logs_empty_state(&self.logs.filter);
                    scroll.child(empty_state(title, detail))
                }
            };
        } else {
            scroll = scroll.children(rows);
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(filter_row)
            .children(self.logs_error_banner(cx))
            .child(list_head)
            .child(table_head)
            .child(scroll)
    }

    fn logs_load_more_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.logs.can_load_more() && !self.logs.loading_more();
        let button = pager_button("logs-load-more", i18n::t("logs_view.load_more"), enabled);
        if enabled {
            button
                .on_click(cx.listener(|this, _, _, cx| this.fetch_logs(LogsFetch::More, cx)))
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }

    fn logs_refresh_note(&self) -> Div {
        let (text, color) = if self.logs.loading_more() {
            (i18n::t("logs_view.loading_more").to_string(), theme().accent)
        } else if self.logs.refreshing() {
            (i18n::t("logs_view.refreshing").to_string(), theme().accent)
        } else if self.logs.new_count() > 0 {
            (
                i18n::t_fmt(
                    "logs_view.new_count",
                    &[("count", &self.logs.new_count().to_string())],
                ),
                theme().success,
            )
        } else if self.logs.error().is_some() {
            (
                i18n::t("logs_view.refresh_error").to_string(),
                theme().danger,
            )
        } else if self.auto_refresh {
            ("auto 15 s".to_string(), theme().faint)
        } else {
            (i18n::t("app.logs.auto_paused").to_string(), theme().faint)
        };
        div()
            .flex_none()
            .text_size(px(10.5))
            .text_color(rgb(color))
            .child(text)
    }

    fn logs_error_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.logs.items().is_empty() {
            return None;
        }
        let message = self.logs.error()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().danger))
                        .child(message.to_string()),
                )
                .child(
                    action_button("logs-retry", i18n::t("logs_view.retry"), theme().text).on_click(
                        cx.listener(|this, _, _, cx| this.fetch_logs(LogsFetch::Latest, cx)),
                    ),
                )
                .into_any_element(),
        )
    }

    fn render_log_row(
        &self,
        index: usize,
        entry: &AgentLogEntry,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div()
            .id(SharedString::from(format!("log-row-{index}")))
            .flex()
            .items_start()
            .py(px(3.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.click_row(View::Logs, index, cx);
            }));
        row = if selected {
            row.bg(rgb(theme().selection))
        } else {
            row.hover(|style| style.bg(rgb(theme().hover)))
        };
        let message = if entry.message.trim().is_empty() {
            "—".to_string()
        } else {
            entry.message.clone()
        };
        row.child(row_bar(selected))
            .child(row_gutter(selected))
            .child(cell_text(
                &entry_time_label(entry),
                theme().muted,
                Some(W_LOG_TIME),
                false,
                11.0,
            ))
            .child(self.level_badge(&entry.level))
            .child(cell_text(
                non_empty(&entry.instance_id),
                theme().muted,
                Some(W_LOG_INSTANCE),
                false,
                11.0,
            ))
            .child(
                div()
                    .flex_none()
                    .w(px(W_LOG_TARGET))
                    .px(px(6.0))
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(highlighted(
                        non_empty(&entry.target).to_string(),
                        &self.logs.filter.search,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.0))
                    .whitespace_normal()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().text))
                    .child(highlighted(message, &self.logs.filter.search)),
            )
            .into_any_element()
    }

    fn level_badge(&self, level: &str) -> Div {
        let color = level_color(level);
        div()
            .flex_none()
            .w(px(W_LOG_LEVEL))
            .px(px(6.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(color))
            .child(level_label(level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, timestamp_unix_ms: i64) -> AgentLogEntry {
        AgentLogEntry {
            id: id.to_string(),
            timestamp_unix_ms,
            ..AgentLogEntry::default()
        }
    }

    fn page(items: Vec<AgentLogEntry>, total: i64) -> LogsResponse {
        LogsResponse {
            items,
            total,
            q: None,
        }
    }

    #[test]
    fn logs_auto_refresh_requires_auto_refresh_on_and_the_logs_view() {
        assert!(logs_auto_refresh(true, View::Logs));
        assert!(!logs_auto_refresh(false, View::Logs));
        assert!(!logs_auto_refresh(true, View::Dashboard));
        assert!(!logs_auto_refresh(false, View::Dashboard));
    }

    #[test]
    fn logs_path_carries_only_active_filters_and_the_cursor() {
        let filter = LogsFilter::default();
        assert_eq!(logs_path(&filter, None), "/api/logs?limit=100");

        let filter = LogsFilter {
            search: String::new(),
            instance: Some("sql 01&x".to_string()),
            level: LogLevelFilter::Error,
            limit: 200,
        };
        assert_eq!(
            logs_path(&filter, Some("0000000000001-abcdef")),
            "/api/logs?instance_id=sql%2001%26x&level=error&limit=200&before=0000000000001-abcdef"
        );
        assert_eq!(
            logs_path(&filter, Some("  ")),
            "/api/logs?instance_id=sql%2001%26x&level=error&limit=200"
        );
        let blank = LogsFilter {
            instance: Some("  ".to_string()),
            ..LogsFilter::default()
        };
        assert_eq!(logs_path(&blank, None), "/api/logs?limit=100");
    }

    #[test]
    fn level_filter_covers_every_level_and_maps_all_to_no_parameter() {
        let labels: Vec<&str> = LogLevelFilter::ALL
            .iter()
            .map(|level| level.label())
            .collect();
        assert_eq!(labels, ["todos", "error", "warn", "info", "debug", "trace"]);
        assert_eq!(LogLevelFilter::All.api_key(), None);
        assert_eq!(LogLevelFilter::Error.api_key(), Some("error"));
        assert_eq!(LogLevelFilter::Warn.api_key(), Some("warn"));
        assert_eq!(LogLevelFilter::Info.api_key(), Some("info"));
        assert_eq!(LogLevelFilter::Debug.api_key(), Some("debug"));
        assert_eq!(LogLevelFilter::Trace.api_key(), Some("trace"));
        assert_eq!(LogLevelFilter::default(), LogLevelFilter::All);
    }

    #[test]
    fn merge_page_appends_older_pages_without_duplicate_ids() {
        let mut items = vec![entry("a", 30), entry("b", 20)];
        let added = merge_page(&mut items, vec![entry("b", 20), entry("c", 10)]);
        assert_eq!(added, 1);
        let ids: Vec<&str> = items.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn entries_without_id_are_merged_by_their_visible_fields() {
        let mut first = AgentLogEntry {
            message: "same".into(),
            ..AgentLogEntry::default()
        };
        let mut items = vec![first.clone()];
        first.message = "other".into();
        let added = merge_page(&mut items, vec![first.clone(), first]);
        assert_eq!(added, 1);
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn prepend_latest_counts_only_new_entries_and_keeps_history() {
        let mut items = vec![entry("b", 20), entry("c", 10)];
        let added = prepend_latest(&mut items, vec![entry("a", 30), entry("b", 20)]);
        assert_eq!(added, 1);
        let ids: Vec<&str> = items.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(prepend_latest(&mut items, vec![entry("a", 30)]), 0);
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn last_cursor_is_the_last_entry_id_and_requires_one() {
        let mut items = vec![entry("a", 20), entry("b", 10)];
        assert_eq!(last_cursor(&items), Some("b"));
        items.push(AgentLogEntry::default());
        assert_eq!(last_cursor(&items), None);
        assert_eq!(last_cursor(&[]), None);
    }

    #[test]
    fn parsing_tolerates_missing_null_and_empty_fields() {
        let missing: LogsResponse = serde_json::from_str("{}").unwrap();
        assert!(missing.items.is_empty());
        assert_eq!(missing.total, 0);

        let nulls: LogsResponse = serde_json::from_str(r#"{"items":null,"total":null}"#).unwrap();
        assert!(nulls.items.is_empty());
        assert_eq!(nulls.total, 0);

        let empty: LogsResponse = serde_json::from_str(r#"{"items":[],"total":0}"#).unwrap();
        assert!(empty.items.is_empty());

        let mixed: LogsResponse = serde_json::from_str(
            r#"{"items":[null,{"id":"a","instance_id":null,"timestamp":null,"timestamp_unix_ms":null,"level":null,"target":null,"message":null}],"total":7}"#,
        )
        .unwrap();
        assert_eq!(mixed.items.len(), 1);
        assert_eq!(mixed.items[0].id, "a");
        assert_eq!(mixed.items[0].instance_id, "");
        assert_eq!(mixed.items[0].timestamp_unix_ms, 0);
        assert_eq!(mixed.items[0].message, "");
        assert_eq!(mixed.total, 7);
    }

    #[test]
    fn navigation_clamps_to_the_loaded_rows() {
        assert_eq!(navigation_target(LogsNav::Next, 0, 0), None);
        assert_eq!(navigation_target(LogsNav::Next, 0, 3), Some(1));
        assert_eq!(navigation_target(LogsNav::Next, 2, 3), Some(2));
        assert_eq!(navigation_target(LogsNav::Previous, 0, 3), Some(0));
        assert_eq!(navigation_target(LogsNav::First, 2, 3), Some(0));
        assert_eq!(navigation_target(LogsNav::Last, 0, 3), Some(2));
        assert_eq!(navigation_target(LogsNav::PageDown, 0, 30), Some(10));
        assert_eq!(navigation_target(LogsNav::PageDown, 25, 30), Some(29));
        assert_eq!(navigation_target(LogsNav::PageUp, 25, 30), Some(15));
        assert_eq!(navigation_target(LogsNav::PageUp, 3, 30), Some(0));
        assert_eq!(navigation_target(LogsNav::Next, 99, 3), Some(2));
    }

    #[test]
    fn empty_state_distinguishes_no_data_from_no_matches() {
        let (title, _) = logs_empty_state(&LogsFilter::default());
        assert_eq!(title, "Aún no hay registros de agentes");
        let (title, detail) = logs_empty_state(&LogsFilter {
            level: LogLevelFilter::Warn,
            ..LogsFilter::default()
        });
        assert_eq!(title, "Ningún registro coincide con los filtros");
        assert!(detail.contains("Esc"));
    }

    #[test]
    fn search_is_part_of_the_query_and_of_the_active_filters() {
        let filter = LogsFilter {
            search: " 100% á ".to_string(),
            ..LogsFilter::default()
        };
        assert!(filter.is_active());
        assert_eq!(
            logs_path(&filter, Some("c")),
            "/api/logs?q=100%25%20%C3%A1&limit=100&before=c"
        );
        let (title, detail) = logs_empty_state(&filter);
        assert_eq!(title, "Ningún registro coincide con la búsqueda");
        assert!(detail.contains("Esc"));
    }

    #[test]
    fn enter_applies_the_draft_and_escape_clears_it() {
        let mut state = LogsState::new();
        state.search_draft = "  boom ".to_string();
        assert!(state.apply_search());
        assert_eq!(state.filter.search, "boom");
        assert!(!state.apply_search(), "an unchanged search does not reload");
        assert!(state.clear_search());
        assert_eq!(
            (state.search_draft.as_str(), state.filter.search.as_str()),
            ("", "")
        );
        assert!(!state.clear_search());
    }

    #[test]
    fn a_server_that_ignores_the_search_shows_a_message_and_no_lines() {
        let mut state = LogsState::new();
        state.filter.search = "boom".to_string();
        state.apply_page(LogsFetch::First, page(vec![entry("a", 10)], 1), 0);
        assert!(state.items().is_empty());
        assert_eq!(state.total(), 0);
        assert!(state.error().unwrap().contains("no admite la búsqueda"));

        let mut echoed = page(vec![entry("a", 10)], 1);
        echoed.q = Some("boom".to_string());
        state.set_error(None);
        state.apply_page(LogsFetch::First, echoed, 0);
        assert_eq!(state.items().len(), 1);
        assert_eq!(state.error(), None);
    }

    #[test]
    fn highlights_cover_every_literal_match_ignoring_case() {
        assert_eq!(match_ranges("Boom then BOOM", "boom"), [0..4, 10..14]);
        assert_eq!(match_ranges("CONEXIÓN", "conexión"), [0..9]);
        assert_eq!(match_ranges("İx 100%", "x 100%"), [2..8]);
        assert!(match_ranges("plain", "").is_empty());
        assert!(match_ranges("plain", "zzz").is_empty());
    }

    #[test]
    fn apply_page_loads_more_merges_latest_and_reports_deltas() {
        let mut state = LogsState::new();
        assert_eq!(
            state.apply_page(
                LogsFetch::First,
                page(vec![entry("b", 20), entry("a", 10)], 2),
                0
            ),
            0
        );
        assert_eq!(state.items().len(), 2);
        assert_eq!(state.new_count(), 0);
        assert_eq!(state.cursor(), Some("a"));
        assert!(!state.can_load_more());

        let selected = state.apply_page(
            LogsFetch::Latest,
            page(vec![entry("c", 30), entry("b", 20)], 3),
            1,
        );
        assert_eq!(
            selected, 2,
            "the selected entry stays selected after a prepend"
        );
        assert_eq!(state.new_count(), 1);
        let ids: Vec<&str> = state
            .items()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, ["c", "b", "a"]);

        let selected = state.apply_page(
            LogsFetch::More,
            page(vec![entry("a", 10), entry("z", 5)], 5),
            2,
        );
        assert_eq!(selected, 2);
        let ids: Vec<&str> = state
            .items()
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, ["c", "b", "a", "z"]);
        assert_eq!(state.total(), 5);
        assert!(state.can_load_more());
    }
}
