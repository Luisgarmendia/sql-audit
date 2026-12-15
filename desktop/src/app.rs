//! GPUI view for the SQL Audit control plane desktop console.

use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent,
    Keystroke, MouseButton, Render, ScrollHandle, SharedString, Stateful, Window,
};

use crate::api::{self, Agent, Event, Filters, Instance, Snapshot};
use crate::format;

// Deck palette (design/audit-console/03-deck.html).
const BG: u32 = 0x050708;
const BG2: u32 = 0x080b0e;
const BG3: u32 = 0x0c1116;
const LINE: u32 = 0x1a222a;
const LINE2: u32 = 0x2a3540;
const TEXT: u32 = 0xdde3ea;
const MUTED: u32 = 0x9aa5b1;
const FAINT: u32 = 0x7d8895;
const ACCENT: u32 = 0x8cc4ff;
const SEL_BG: u32 = 0x0d1a25;
const SEL_BAR: u32 = 0x7fb6ff;
const LOGIN: u32 = 0x8cc4ff;
const DDL: u32 = 0xc9a7ff;
const DML: u32 = 0x74e0c8;
const PERMISSION: u32 = 0xe8b866;
const ADMIN: u32 = 0xff8a80;
const OK: u32 = 0x7fcf9b;
const FAIL: u32 = 0xff7b72;
const WARN: u32 = 0xe8b866;

#[cfg(target_os = "windows")]
const MONO: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO: &str = "DejaVu Sans Mono";

const CATEGORIES: [(&str, &str); 5] = [
    ("login", "Login"),
    ("ddl", "DDL"),
    ("dml", "DML"),
    ("permission", "Permission"),
    ("admin", "Admin"),
];

const W_BAR: f32 = 2.0;
const W_GUTTER: f32 = 16.0;
const W_TIME: f32 = 64.0;
const W_CAT: f32 = 84.0;
const W_ACTION: f32 = 120.0;
const W_OUTCOME: f32 = 76.0;
const W_HOST: f32 = 92.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Audit,
    Instances,
    Databases,
    Agents,
}

impl View {
    pub const ALL: [View; 4] = [View::Audit, View::Instances, View::Databases, View::Agents];

    pub fn index(self) -> usize {
        match self {
            View::Audit => 0,
            View::Instances => 1,
            View::Databases => 2,
            View::Agents => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Audit => "Audit log",
            View::Instances => "Instances",
            View::Databases => "Databases",
            View::Agents => "Agents",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            View::Audit => "1",
            View::Instances => "2",
            View::Databases => "3",
            View::Agents => "4",
        }
    }
}

pub struct ControlPlane {
    api_base: String,
    token: Option<String>,
    unauthorized: bool,
    view: View,
    filters: Filters,
    snapshot: Option<Snapshot>,
    loading: bool,
    error: Option<String>,
    last_updated: Option<SystemTime>,
    selected: [usize; 4],
    expanded_event: Option<String>,
    focus_handle: FocusHandle,
    scroll: [ScrollHandle; 4],
    fetch_generation: u64,
}

impl ControlPlane {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        api_base: String,
        token: Option<String>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut app = Self {
            api_base,
            token,
            unauthorized: false,
            view: View::Audit,
            filters: Filters::default(),
            snapshot: None,
            loading: false,
            error: None,
            last_updated: None,
            selected: [0; 4],
            expanded_event: None,
            focus_handle,
            scroll: [
                ScrollHandle::new(),
                ScrollHandle::new(),
                ScrollHandle::new(),
                ScrollHandle::new(),
            ],
            fetch_generation: 0,
        };
        app.spawn_timers(cx);
        app.refresh(cx);
        app
    }

    fn spawn_timers(&mut self, cx: &mut Context<Self>) {
        // Tick the "Updated Xs ago" freshness label once per second.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();

        // Auto-refresh the snapshot every 15 seconds.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(15))
                .await;
            // Once unauthorized, only a manual `r` retries.
            if this
                .update(cx, |this, cx| {
                    if !this.unauthorized {
                        this.refresh(cx)
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        self.error = None;
        let Some(token) = self.token.clone() else {
            self.loading = false;
            self.unauthorized = true;
            cx.notify();
            return;
        };
        self.loading = true;
        self.unauthorized = false;
        cx.notify();

        let api_base = self.api_base.clone();
        let filters = self.filters.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_snapshot(&api_base, &token, &filters) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.fetch_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(snapshot) => {
                        this.last_updated = Some(SystemTime::now());
                        this.snapshot = Some(snapshot);
                        this.error = None;
                        this.clamp_selections();
                        let expanded_missing = match (&this.expanded_event, this.snapshot.as_ref())
                        {
                            (Some(id), Some(snapshot)) => {
                                !snapshot.events.items.iter().any(|event| &event.id == id)
                            }
                            _ => false,
                        };
                        if expanded_missing {
                            this.expanded_event = None;
                        }
                    }
                    Err(api::FetchError::Unauthorized) => {
                        this.unauthorized = true;
                    }
                    Err(api::FetchError::Other(message)) => {
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clamp_selections(&mut self) {
        let counts = match &self.snapshot {
            Some(snapshot) => [
                snapshot.events.items.len(),
                snapshot.instances.len(),
                snapshot.databases.len(),
                snapshot.agents.len(),
            ],
            None => [0; 4],
        };
        for (slot, count) in self.selected.iter_mut().zip(counts) {
            *slot = (*slot).min(count.saturating_sub(1));
        }
    }

    fn current_len(&self) -> usize {
        let Some(snapshot) = &self.snapshot else {
            return 0;
        };
        match self.view {
            View::Audit => snapshot.events.items.len(),
            View::Instances => snapshot.instances.len(),
            View::Databases => snapshot.databases.len(),
            View::Agents => snapshot.agents.len(),
        }
    }

    fn selected_index(&self) -> usize {
        let len = self.current_len();
        if len == 0 {
            0
        } else {
            self.selected[self.view.index()].min(len - 1)
        }
    }

    fn event_child_index(&self, row_index: usize) -> usize {
        let Some(snapshot) = &self.snapshot else {
            return row_index;
        };
        let expanded_row = self.expanded_event.as_ref().and_then(|id| {
            snapshot
                .events
                .items
                .iter()
                .position(|event| &event.id == id)
        });
        match expanded_row {
            Some(expanded) if expanded < row_index => row_index + 1,
            _ => row_index,
        }
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.current_len();
        if len == 0 {
            return;
        }
        let view_index = self.view.index();
        let current = self.selected[view_index];
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next == current {
            return;
        }
        self.selected[view_index] = next;
        let child = if self.view == View::Audit {
            self.event_child_index(next)
        } else {
            next
        };
        self.scroll[view_index].scroll_to_item(child);
        cx.notify();
    }

    fn select_row(&mut self, view: View, index: usize, cx: &mut Context<Self>) {
        if self.view != view || index >= self.current_len() {
            return;
        }
        let view_index = view.index();
        if self.selected[view_index] == index {
            return;
        }
        self.selected[view_index] = index;
        let child = if view == View::Audit {
            self.event_child_index(index)
        } else {
            index
        };
        self.scroll[view_index].scroll_to_item(child);
        cx.notify();
    }

    fn activate_selection(&mut self, cx: &mut Context<Self>) {
        match self.view {
            View::Audit => {
                let Some(id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .events
                        .items
                        .get(self.selected_index())
                        .map(|event| event.id.clone())
                }) else {
                    return;
                };
                if self.expanded_event.as_deref() == Some(id.as_str()) {
                    self.expanded_event = None;
                } else {
                    self.expanded_event = Some(id);
                    let child = self.event_child_index(self.selected_index());
                    self.scroll[View::Audit.index()].scroll_to_item(child);
                }
                cx.notify();
            }
            View::Instances => {
                let Some(instance_id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .instances
                        .get(self.selected_index())
                        .map(|instance| instance.id.clone())
                }) else {
                    return;
                };
                self.filters = Filters {
                    instance: Some(instance_id),
                    database: None,
                    category: None,
                };
                self.expanded_event = None;
                self.selected[View::Audit.index()] = 0;
                self.view = View::Audit;
                self.refresh(cx);
            }
            View::Databases => {
                let Some((instance_id, database_name)) =
                    self.snapshot.as_ref().and_then(|snapshot| {
                        snapshot
                            .databases
                            .get(self.selected_index())
                            .map(|database| {
                                (database.instance_id.clone(), database.database_name.clone())
                            })
                    })
                else {
                    return;
                };
                self.filters = Filters {
                    instance: Some(instance_id),
                    database: Some(database_name),
                    category: None,
                };
                self.expanded_event = None;
                self.selected[View::Audit.index()] = 0;
                self.view = View::Audit;
                self.refresh(cx);
            }
            View::Agents => {}
        }
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.view == View::Audit && self.expanded_event.is_some() {
            self.expanded_event = None;
            cx.notify();
            return;
        }
        if !self.filters.is_empty() {
            self.filters = Filters::default();
            self.expanded_event = None;
            self.selected = [0; 4];
            self.refresh(cx);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.expanded_event = None;
            cx.notify();
        }
    }

    fn set_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        if self.filters.category == category {
            return;
        }
        self.filters.category = category;
        self.selected[View::Audit.index()] = 0;
        self.expanded_event = None;
        self.refresh(cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        let primary = modifiers.control || modifiers.platform;
        let pressed = key.as_str();
        if primary && pressed.eq_ignore_ascii_case("q") {
            cx.quit();
            return;
        }
        if primary || modifiers.alt {
            return;
        }
        if event.is_held && !matches!(pressed, "j" | "k" | "up" | "down") {
            return;
        }
        match pressed {
            "j" | "down" => self.move_selection(1, cx),
            "k" | "up" => self.move_selection(-1, cx),
            "enter" => self.activate_selection(cx),
            "escape" => self.escape(cx),
            "1" => self.set_view(View::Audit, cx),
            "2" => self.set_view(View::Instances, cx),
            "3" => self.set_view(View::Databases, cx),
            "4" => self.set_view(View::Agents, cx),
            "r" => self.refresh(cx),
            "q" => cx.quit(),
            _ => {}
        }
    }

    fn filters_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(instance) = &self.filters.instance {
            parts.push(format!("instance={instance}"));
        }
        if let Some(database) = &self.filters.database {
            parts.push(format!("database={database}"));
        }
        if let Some(category) = &self.filters.category {
            parts.push(format!("category={category}"));
        }
        if parts.is_empty() {
            "none".to_string()
        } else {
            parts.join(" · ")
        }
    }

    fn scope_summary(&self) -> String {
        match (&self.filters.instance, &self.filters.database) {
            (Some(instance), Some(database)) => {
                format!("instance {instance} · database {database}")
            }
            (Some(instance), None) => format!("instance {instance} · all databases"),
            (None, _) => "all instances · all databases".to_string(),
        }
    }

    fn render_sidebar(&self, now: SystemTime, cx: &mut Context<Self>) -> Div {
        let mut nav: Vec<AnyElement> = Vec::new();
        for view in View::ALL {
            let active = self.view == view;
            let label = view.label();
            let shortcut = view.shortcut();
            let mut item = div()
                .id(SharedString::from(format!("nav-{}", view.index())))
                .flex()
                .items_center()
                .justify_between()
                .h(px(34.0))
                .px(px(12.0))
                .border_l_2()
                .border_color(if active { rgb(SEL_BAR) } else { rgb(BG2) })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.set_view(view, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { rgb(TEXT) } else { rgb(MUTED) })
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(FAINT))
                        .child(shortcut),
                );
            if active {
                item = item.bg(rgb(SEL_BG));
            } else {
                item = item.hover(|style| style.bg(rgb(BG3)));
            }
            nav.push(item.into_any_element());
        }

        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(232.0))
            .h_full()
            .bg(rgb(BG2))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(5.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("SQL Audit"),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child("/ CONTROL PLANE"),
                    ),
            )
            .child(div().flex().flex_col().py(px(8.0)).children(nav))
            .child(div().flex_1())
            .child(self.render_sidebar_footer(now))
    }

    fn render_sidebar_footer(&self, now: SystemTime) -> Div {
        let (dot_color, status) = if self.unauthorized {
            (FAIL, "unauthorized".to_string())
        } else if self.error.is_some() {
            (FAIL, "unreachable".to_string())
        } else if self.snapshot.is_some() {
            if self.loading {
                (WARN, "refreshing…".to_string())
            } else {
                (OK, "connected".to_string())
            }
        } else if self.loading {
            (WARN, "connecting…".to_string())
        } else {
            (FAINT, "idle".to_string())
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT))
                            .child(status),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(MUTED))
                    .child(format::format_freshness(self.last_updated, now)),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(FAINT))
                    .truncate()
                    .child(self.api_base.clone()),
            )
    }

    fn render_main(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let mut container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px(px(16.0))
            .pt(px(10.0))
            .pb(px(4.0));
        if self.unauthorized {
            container = container.child(render_unauthorized_state());
        } else if let Some(error) = &self.error {
            container = container.child(render_error_state(error));
        } else if let Some(snapshot) = &self.snapshot {
            container = container.child(match self.view {
                View::Audit => self.render_audit(snapshot, now, cx),
                View::Instances => self.render_instances(snapshot, now, cx),
                View::Databases => self.render_databases(snapshot, now, cx),
                View::Agents => self.render_agents(snapshot, now, cx),
            });
        } else {
            container = container.child(render_loading_state(&self.api_base));
        }
        container
    }

    fn render_tab(
        &self,
        category_key: &'static str,
        label: &'static str,
        count: i64,
        active: bool,
        category: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let category_owned: Option<String> = category.map(str::to_string);
        let label = label.to_string();
        let count_text = format::format_count(count);
        let mut tab = div()
            .id(SharedString::from(format!("tab-{category_key}")))
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded_sm()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = if active { None } else { category_owned.clone() };
                this.set_category(next, cx);
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active { rgb(TEXT) } else { rgb(MUTED) })
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(if active { rgb(ACCENT) } else { rgb(FAINT) })
                    .child(count_text),
            );
        if active {
            tab = tab.bg(rgb(SEL_BG)).border_b_1().border_color(rgb(SEL_BAR));
        } else {
            tab = tab.hover(|style| style.bg(rgb(BG3)));
        }
        tab.into_any_element()
    }

    fn render_audit(&self, snapshot: &Snapshot, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let overview = &snapshot.overview;
        let events = &snapshot.events;
        let selected = self.selected_index();
        let expanded = self.expanded_event.as_deref();

        let header = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(12.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("AUDIT LOG"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(self.scope_summary()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED))
                    .child(format::format_showing(events.items.len(), events.total)),
            );

        let mut category_counts = div().flex().items_center().gap(px(8.0));
        for (category_key, _) in CATEGORIES {
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            category_counts = category_counts.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(category_color(category_key)))
                            .child(category_key),
                    )
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(format::format_count(count)),
                    ),
            );
        }
        let last_event = overview
            .last_event_at
            .as_deref()
            .map(|value| format::format_relative(value, now))
            .unwrap_or_else(|| "—".to_string());
        let overview_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .pb(px(6.0))
            .text_size(px(11.0))
            .child(div().text_color(rgb(TEXT)).child(format!(
                "{} events",
                format::format_count(overview.event_count)
            )))
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(category_counts)
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(
                div()
                    .text_color(rgb(if overview.agents_online > 0 {
                        OK
                    } else {
                        MUTED
                    }))
                    .child(format!("agents {} online", overview.agents_online)),
            )
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(format!("last event {last_event}")),
            );

        let mut tabs: Vec<AnyElement> = Vec::new();
        let all_active = self.filters.category.is_none();
        tabs.push(self.render_tab("all", "All", overview.event_count, all_active, None, cx));
        for (category_key, label) in CATEGORIES {
            let active = self.filters.category.as_deref() == Some(category_key);
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            tabs.push(self.render_tab(category_key, label, count, active, Some(category_key), cx));
        }
        let tabs_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(rgb(LINE))
            .children(tabs);

        let selection_hint = match events.items.get(selected) {
            Some(event) if !events.items.is_empty() => {
                let mut hint = format!(
                    "selected {}/{} · {}",
                    selected + 1,
                    events.items.len(),
                    event.action
                );
                if self.expanded_event.is_some() {
                    hint.push_str(" · Enter collapses details · Esc closes");
                } else {
                    hint.push_str(" · Enter opens details");
                    if !self.filters.is_empty() {
                        hint.push_str(" · Esc clears filter");
                    }
                }
                hint
            }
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
                    .text_color(rgb(FAINT))
                    .child("EVENTS"),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(selection_hint),
            );

        let table_head = div()
            .flex()
            .items_center()
            .h(px(28.0))
            .bg(rgb(BG2))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(header_bar())
            .child(header_gutter())
            .child(header_cell("TIME", Some(W_TIME)))
            .child(header_cell("INSTANCE", None))
            .child(header_cell("DATABASE", None))
            .child(header_cell("CATEGORY", Some(W_CAT)))
            .child(header_cell("ACTION", Some(W_ACTION)))
            .child(header_cell("PRINCIPAL", None))
            .child(header_cell("OUTCOME", Some(W_OUTCOME)))
            .child(header_cell("CLIENT HOST", Some(W_HOST)));

        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, event) in events.items.iter().enumerate() {
            let is_selected = index == selected;
            let is_expanded = expanded == Some(event.id.as_str());
            let row = selectable_row(format!("event-row-{}", event.id), is_selected)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_row(View::Audit, index, cx);
                }))
                .child(row_bar(is_selected))
                .child(row_gutter(is_selected))
                .child(cell_text(
                    &format::format_relative(&event.occurred_at, now),
                    MUTED,
                    Some(W_TIME),
                    false,
                    11.0,
                ))
                .child(cell_text(&event.instance_id, MUTED, None, false, 11.0))
                .child(match &event.database_name {
                    Some(database) => cell_text(database, MUTED, None, false, 11.0),
                    None => cell_text("server", FAINT, None, false, 11.0),
                })
                .child(category_cell(event, Some(W_CAT)))
                .child(cell_text(&event.action, TEXT, Some(W_ACTION), true, 11.0))
                .child(cell_text(&event.principal, TEXT, None, false, 11.0))
                .child(outcome_cell(event.success, Some(W_OUTCOME)))
                .child(cell_text(
                    event.client_host.as_deref().unwrap_or("—"),
                    FAINT,
                    Some(W_HOST),
                    false,
                    11.0,
                ));
            rows.push(row.into_any_element());
            if is_expanded {
                rows.push(render_event_detail(event, now).into_any_element());
            }
        }

        let mut scroll = div()
            .id("events-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Audit.index()]);
        if events.items.is_empty() {
            scroll = scroll.child(self.empty_events());
        } else {
            scroll = scroll.children(rows);
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(overview_row)
            .child(tabs_row)
            .child(list_head)
            .child(table_head)
            .child(scroll)
    }

    fn empty_events(&self) -> Div {
        if self.filters.is_empty() {
            empty_state(
                "No events yet",
                "Events appear here once an agent reports audit activity.",
            )
        } else {
            empty_state(
                "No events match the current filters",
                "Press Esc to clear filters or pick another category tab.",
            )
        }
    }

    fn render_instances(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let instances = &snapshot.instances;
        let subtitle = match &self.filters.instance {
            Some(instance) => format!("{} registered · audit filter: {instance}", instances.len()),
            None => format!("{} registered", instances.len()),
        };
        let header = view_header(
            "INSTANCES",
            subtitle,
            "Enter drills into audit log · Esc clears filter",
        );
        let table_head = table_head(&[
            ("INSTANCE", None),
            ("ENGINE", Some(78.0)),
            ("HOST:PORT", Some(136.0)),
            ("ENVIRONMENT", Some(90.0)),
            ("EVENTS", Some(64.0)),
            ("LAST EVENT", Some(98.0)),
            ("AGENT", Some(88.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if instances.is_empty() {
            rows.push(
                empty_state(
                    "No instances registered yet",
                    "Instances appear here once a factory or agent enrolls them.",
                )
                .into_any_element(),
            );
        } else {
            for (index, instance) in instances.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(
                    selectable_row(format!("instance-row-{}", instance.id), is_selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_row(View::Instances, index, cx);
                        }))
                        .child(row_bar(is_selected))
                        .child(row_gutter(is_selected))
                        .child(cell_text(&instance.id, TEXT, None, true, 11.0))
                        .child(cell_text(
                            non_empty(&instance.engine),
                            MUTED,
                            Some(78.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &host_label(instance),
                            MUTED,
                            Some(136.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            non_empty(&instance.environment),
                            MUTED,
                            Some(90.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &format::format_count(instance.event_count),
                            FAINT,
                            Some(64.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &relative_or_dash(instance.last_event_at.as_deref(), now),
                            MUTED,
                            Some(98.0),
                            false,
                            11.0,
                        ))
                        .child(instance_status_cell(instance, now, Some(88.0)))
                        .into_any_element(),
                );
            }
        }
        let scroll = div()
            .id("instances-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Instances.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(table_head)
            .child(scroll)
    }

    fn render_databases(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let databases = &snapshot.databases;
        let header = view_header(
            "DATABASES",
            format!("{} tracked", databases.len()),
            "Enter drills into audit log · Esc clears filter",
        );
        let table_head = table_head(&[
            ("INSTANCE", None),
            ("DATABASE", None),
            ("EVENTS", Some(90.0)),
            ("LAST EVENT", Some(120.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if databases.is_empty() {
            rows.push(
                empty_state(
                    "No databases yet",
                    "Databases appear once agents report audit events.",
                )
                .into_any_element(),
            );
        } else {
            for (index, database) in databases.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(
                    selectable_row(
                        format!(
                            "database-row-{}-{}",
                            database.instance_id, database.database_name
                        ),
                        is_selected,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_row(View::Databases, index, cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(&database.instance_id, TEXT, None, true, 11.0))
                    .child(cell_text(&database.database_name, TEXT, None, false, 11.0))
                    .child(cell_text(
                        &format::format_count(database.event_count),
                        FAINT,
                        Some(90.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(database.last_event_at.as_deref(), now),
                        MUTED,
                        Some(120.0),
                        false,
                        11.0,
                    ))
                    .into_any_element(),
                );
            }
        }
        let scroll = div()
            .id("databases-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Databases.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(table_head)
            .child(scroll)
    }

    fn render_agents(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let agents = &snapshot.agents;
        let online = agents.iter().filter(|agent| agent.online).count();
        let header = view_header(
            "AGENTS",
            format!("{} registered · {online} online", agents.len()),
            "Esc clears filter",
        );
        let table_head = table_head(&[
            ("AGENT", None),
            ("INSTANCE", None),
            ("STATUS", Some(100.0)),
            ("LAST SEEN", Some(120.0)),
            ("VERSION", Some(90.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if agents.is_empty() {
            rows.push(
                empty_state(
                    "No agents connected yet",
                    "Agents appear here once an instance enrolls and reports a heartbeat.",
                )
                .into_any_element(),
            );
        } else {
            for (index, agent) in agents.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(agent_row(agent, index, is_selected, now, cx));
            }
        }
        let scroll = div()
            .id("agents-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Agents.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(table_head)
            .child(scroll)
    }

    fn render_status_bar(&self) -> Div {
        let view = self.view.label().to_lowercase();
        let filters = self.filters_summary();
        let len = self.current_len();
        let row = if len == 0 {
            "row 0/0".to_string()
        } else {
            format!("row {}/{}", self.selected_index() + 1, len)
        };
        let left = format!("view: {view} · filters: {filters} · {row}");
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(26.0))
            .px(px(16.0))
            .bg(rgb(BG2))
            .border_t_1()
            .border_color(rgb(LINE2))
            .text_size(px(10.5))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(left),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(MUTED))
                    .child("j/k select · Enter details · 1-4 views · r refresh · q quit"),
            )
    }
}

impl Render for ControlPlane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Utc::now();
        let system_now = SystemTime::now();
        div()
            .id("root")
            .key_context("sql-audit")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.render_sidebar(system_now, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_main(now, cx))
                    .child(self.render_status_bar()),
            )
    }
}

fn category_color(category: &str) -> u32 {
    match category {
        "login" => LOGIN,
        "ddl" => DDL,
        "dml" => DML,
        "permission" => PERMISSION,
        "admin" => ADMIN,
        _ => MUTED,
    }
}

fn sized_cell(cell: Div, width: Option<f32>) -> Div {
    match width {
        Some(width) => cell.flex_none().w(px(width)),
        None => cell.flex_1().min_w_0(),
    }
}

fn header_bar() -> Div {
    div().flex_none().w(px(W_BAR))
}

fn header_gutter() -> Div {
    div().flex_none().w(px(W_GUTTER))
}

fn header_cell(label: &str, width: Option<f32>) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(FAINT))
        .child(label.to_string());
    sized_cell(cell, width)
}

fn table_head(columns: &[(&str, Option<f32>)]) -> Div {
    let mut head = div()
        .flex()
        .items_center()
        .h(px(28.0))
        .bg(rgb(BG2))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(LINE))
        .child(header_bar())
        .child(header_gutter());
    for (label, width) in columns {
        head = head.child(header_cell(label, *width));
    }
    head
}

fn selectable_row(id: String, selected: bool) -> Stateful<Div> {
    let row = div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .h(px(28.0))
        .border_b_1()
        .border_color(rgb(LINE))
        .cursor_pointer();
    if selected {
        row.bg(rgb(SEL_BG))
    } else {
        row.hover(|style| style.bg(rgb(BG3)))
    }
}

fn row_bar(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_BAR))
        .h(px(27.0))
        .bg(rgb(if selected { SEL_BAR } else { BG }))
}

fn row_gutter(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_GUTTER))
        .h(px(28.0))
        .flex()
        .items_center()
        .pl(px(4.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(SEL_BAR))
        .child(if selected { "›" } else { "" })
}

fn cell_text(text: &str, color: u32, width: Option<f32>, bold: bool, size: f32) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.to_string());
    let cell = if bold {
        cell.font_weight(FontWeight::SEMIBOLD)
    } else {
        cell
    };
    sized_cell(cell, width)
}

fn category_cell(event: &Event, width: Option<f32>) -> Div {
    let color = category_color(&event.category);
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(div().truncate().child(event.category.to_uppercase()));
    sized_cell(cell, width)
}

fn outcome_cell(success: bool, width: Option<f32>) -> Div {
    let (glyph, label, color) = if success {
        ("✓", "success", OK)
    } else {
        ("✗", "failed", FAIL)
    };
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(glyph.to_string())
        .child(label.to_string());
    sized_cell(cell, width)
}

fn status_cell(label: &str, color: u32, width: Option<f32>) -> Div {
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(label.to_string());
    sized_cell(cell, width)
}

fn fact_item(label: &str, value: &str, color: u32) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(FAINT))
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(value.to_string()),
        )
}

fn render_event_detail(event: &Event, now: DateTime<Utc>) -> Div {
    let occurred = format!(
        "{} · {}",
        format::format_exact(&event.occurred_at),
        format::format_relative(&event.occurred_at, now)
    );
    let outcome_color = if event.success { OK } else { FAIL };
    let facts: Vec<(&str, String, u32)> = vec![
        ("id", event.id.clone(), TEXT),
        ("occurred_at", occurred, TEXT),
        (
            "received_at",
            format::format_exact(&event.received_at),
            TEXT,
        ),
        ("instance_id", event.instance_id.clone(), TEXT),
        (
            "database_name",
            event
                .database_name
                .clone()
                .unwrap_or_else(|| "server level".to_string()),
            TEXT,
        ),
        ("engine", event.engine.clone(), TEXT),
        (
            "category",
            event.category.clone(),
            category_color(&event.category),
        ),
        ("action", event.action.clone(), TEXT),
        ("principal", event.principal.clone(), TEXT),
        (
            "outcome",
            if event.success {
                "success".to_string()
            } else {
                "failed".to_string()
            },
            outcome_color,
        ),
        ("severity", event.severity.clone(), TEXT),
        (
            "client_host",
            event.client_host.clone().unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        (
            "object_name",
            event.object_name.clone().unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        ("session_id", event.session_id.clone(), TEXT),
        ("sequence_no", event.sequence_no.to_string(), TEXT),
    ];

    let mut fact_rows: Vec<AnyElement> = Vec::new();
    for chunk in facts.chunks(3) {
        let mut row = div().flex().items_start().gap(px(16.0)).w_full();
        for (label, value, color) in chunk {
            row = row.child(fact_item(label, value, *color));
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        fact_rows.push(row.into_any_element());
    }

    let raw = format::pretty_raw_json(&event.raw);
    let raw_text = if raw.is_empty() {
        "{}".to_string()
    } else {
        raw
    };
    let raw_block = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAINT))
                .child("RAW PAYLOAD"),
        )
        .child(
            div()
                .id(SharedString::from(format!("raw-{}", event.id)))
                .max_h(px(196.0))
                .overflow_y_scroll()
                .bg(rgb(BG))
                .border_1()
                .border_color(rgb(LINE))
                .rounded_sm()
                .p(px(8.0))
                .text_size(px(10.5))
                .text_color(rgb(0xc4d0dc))
                .whitespace_nowrap()
                .child(raw_text),
        );

    div()
        .flex()
        .bg(rgb(BG2))
        .border_b_1()
        .border_color(rgb(LINE2))
        .child(div().flex_none().w(px(W_BAR)).bg(rgb(SEL_BAR)))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(px(20.0))
                .px(px(14.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .children(fact_rows),
                )
                .child(raw_block),
        )
}

fn agent_row(
    agent: &Agent,
    index: usize,
    is_selected: bool,
    now: DateTime<Utc>,
    cx: &mut Context<ControlPlane>,
) -> AnyElement {
    selectable_row(format!("agent-row-{}", agent.id), is_selected)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.select_row(View::Agents, index, cx);
        }))
        .child(row_bar(is_selected))
        .child(row_gutter(is_selected))
        .child(cell_text(&agent.id, TEXT, None, true, 11.0))
        .child(cell_text(
            non_empty(&agent.instance_id),
            MUTED,
            None,
            false,
            11.0,
        ))
        .child(status_cell(
            if agent.online { "online" } else { "offline" },
            if agent.online { OK } else { FAIL },
            Some(100.0),
        ))
        .child(cell_text(
            &relative_or_dash(agent.last_seen_at.as_deref(), now),
            MUTED,
            Some(120.0),
            false,
            11.0,
        ))
        .child(cell_text(
            non_empty(&agent.version),
            MUTED,
            Some(90.0),
            false,
            11.0,
        ))
        .into_any_element()
}

fn instance_status_cell(instance: &Instance, now: DateTime<Utc>, width: Option<f32>) -> Div {
    let last_seen = instance.agent_last_seen_at.as_deref();
    if last_seen.is_none() {
        return status_cell("no agent", FAINT, width);
    }
    if format::is_online(last_seen, now) {
        status_cell("online", OK, width)
    } else {
        status_cell("offline", FAIL, width)
    }
}

fn host_label(instance: &Instance) -> String {
    if instance.host.is_empty() {
        "—".to_string()
    } else if instance.port > 0 {
        format!("{}:{}", instance.host, instance.port)
    } else {
        instance.host.clone()
    }
}

fn non_empty(value: &str) -> &str {
    if value.is_empty() {
        "—"
    } else {
        value
    }
}

fn relative_or_dash(value: Option<&str>, now: DateTime<Utc>) -> String {
    match value {
        Some(value) if !value.is_empty() => format::format_relative(value, now),
        _ => "—".to_string(),
    }
}

fn view_header(title: &str, subtitle: String, hint: &str) -> Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(12.0))
        .pb(px(8.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED))
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.5))
                .text_color(rgb(FAINT))
                .child(hint.to_string()),
        )
}

fn empty_state(title: &str, detail: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .py(px(44.0))
        .w_full()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(TEXT))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .child(detail.to_string()),
        )
}

fn render_unauthorized_state() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAIL))
                .text_center()
                .child(api::UNAUTHORIZED_MESSAGE),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .text_center()
                .child("Press r to retry."),
        )
}

fn render_error_state(error: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAIL))
                .text_center()
                .child(error.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .text_center()
                .child(
                    "Check that controld is running on the loopback interface, then press r to retry.",
                ),
        )
}

fn render_loading_state(api_base: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(TEXT))
                .child("Loading audit data…"),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(FAINT))
                .child(format!("from {api_base}")),
        )
}
