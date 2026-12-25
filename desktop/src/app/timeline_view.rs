//! Cross-instance timeline view (`GET /api/timeline`): account or client IP
//! over a range, chronological list grouped by platform day, existing event
//! detail, paging and truncated counts.

use super::*;
use crate::text_input::FieldId;

/// Focused control of the timeline view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum TimelineFocus {
    #[default]
    Principal,
    Host,
    List,
}

#[derive(Default)]
pub(super) struct TimelineState {
    pub(super) principal: String,
    pub(super) principal_edit: EditState,
    pub(super) client_host: String,
    pub(super) host_edit: EditState,
    pub(super) instance: Option<String>,
    pub(super) range: PreviewRange,
    pub(super) offset: usize,
    pub(super) result: Option<api::TimelineResponse>,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) selected: usize,
    pub(super) focus: TimelineFocus,
    pub(super) generation: u64,
    pub(super) scroll: ScrollHandle,
}

impl TimelineState {
    pub(super) fn new() -> Self {
        Self {
            range: PreviewRange::Last24h,
            ..Self::default()
        }
    }

    pub(super) fn has_scope(&self) -> bool {
        !self.principal.trim().is_empty() || !self.client_host.trim().is_empty()
    }

    pub(super) fn query(&self) -> api::TimelineQuery {
        api::TimelineQuery {
            principal: self.principal.trim().to_string(),
            client_host: self.client_host.trim().to_string(),
            instance: self.instance.clone(),
            range: self.range,
            offset: self.offset,
            limit: api::EVENT_PAGE_LIMIT,
        }
    }

    pub(super) fn focused_field(&self) -> Option<FieldId> {
        match self.focus {
            TimelineFocus::Principal => Some(FieldId::TimelinePrincipal),
            TimelineFocus::Host => Some(FieldId::TimelineHost),
            TimelineFocus::List => None,
        }
    }

    pub(super) fn clamp(&mut self) {
        let len = self.result.as_ref().map_or(0, |page| page.items.len());
        self.selected = self.selected.min(len.saturating_sub(1));
    }

    pub(super) fn cycle_focus(&mut self, backwards: bool) {
        self.focus = match (self.focus, backwards) {
            (TimelineFocus::Principal, false) => TimelineFocus::Host,
            (TimelineFocus::Host, false) => TimelineFocus::List,
            (TimelineFocus::List, false) => TimelineFocus::Principal,
            (TimelineFocus::Principal, true) => TimelineFocus::List,
            (TimelineFocus::Host, true) => TimelineFocus::Principal,
            (TimelineFocus::List, true) => TimelineFocus::Host,
        };
    }
}

/// Platform-zone calendar day of an event time.
pub(super) fn timeline_day_key(occurred_at: &str) -> String {
    format::parse_time(occurred_at)
        .map(|time| format::local_time(time).format("%Y-%m-%d").to_string())
        .or_else(|| {
            let day = occurred_at.get(..10).unwrap_or("");
            (!day.is_empty()).then(|| day.to_string())
        })
        .unwrap_or_else(|| i18n::t("timeline_view.no_date").to_string())
}

/// Human day heading of the timeline.
pub(super) fn timeline_day_label(day: &str) -> String {
    format::format_calendar_day(day)
}

/// Database and object of one timeline event, in readable labels.
pub(super) fn timeline_event_details(event: &Event) -> String {
    let database = event
        .database_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("—");
    let object = event
        .object_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("—");
    i18n::t_fmt(
        "timeline_view.event_details",
        &[("database", database), ("object", object)],
    )
}

/// Groups chronological events by their local day, preserving order.
pub(super) fn group_timeline_days(
    events: &[Event],
    day_of: impl Fn(&str) -> String,
) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let day = day_of(&event.occurred_at);
        match groups.last_mut() {
            Some((current, indices)) if *current == day => indices.push(index),
            _ => groups.push((day, vec![index])),
        }
    }
    groups
}

impl ControlPlane {
    /// Opens the timeline prefilled from the audit log filters.
    pub(super) fn open_timeline(&mut self, cx: &mut Context<Self>) {
        if let Some(principal) = self
            .filters
            .principal
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if self.timeline.principal.trim().is_empty() {
                self.timeline.principal = principal.to_string();
            }
        }
        if let Some(host) = self
            .filters
            .client_host
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if self.timeline.client_host.trim().is_empty() {
                self.timeline.client_host = host.to_string();
            }
        }
        if self.timeline.instance.is_none() {
            self.timeline.instance = self.filters.instance.clone();
        }
        self.set_view(View::Timeline, cx);
        if self.timeline.has_scope() {
            self.submit_timeline(cx);
        } else {
            self.timeline.error = Some(i18n::t("timeline_view.scope_required").to_string());
            cx.notify();
        }
    }

    pub(super) fn submit_timeline(&mut self, cx: &mut Context<Self>) {
        self.timeline.offset = 0;
        self.set_expanded_event(None);
        self.reset_detail_scroll();
        self.refresh_timeline(cx);
    }

    pub(super) fn refresh_timeline(&mut self, cx: &mut Context<Self>) {
        self.timeline.generation = self.timeline.generation.wrapping_add(1);
        let generation = self.timeline.generation;
        if self.startup_error.is_some() {
            return;
        }
        if !self.timeline.has_scope() {
            self.timeline.loading = false;
            self.timeline.result = None;
            self.timeline.error = Some(i18n::t("timeline_view.scope_required").to_string());
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            self.timeline.loading = false;
            self.timeline.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        self.timeline.loading = true;
        self.timeline.error = None;
        let query = self.timeline.query();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_timeline(&api_base, &token, &tls, &query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.timeline.generation != generation {
                    return;
                }
                this.timeline.loading = false;
                match result {
                    Ok(page) => {
                        let expanded_missing = match &this.expanded_event {
                            Some(id) => !page.items.iter().any(|event| &event.id == id),
                            None => false,
                        };
                        if expanded_missing {
                            this.set_expanded_event(None);
                        }
                        this.timeline.result = Some(page);
                        this.timeline.error = None;
                        this.timeline.clamp();
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        this.timeline.result = None;
                        this.timeline.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_timeline_instance(
        &mut self,
        instance: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.timeline.instance == instance {
            cx.notify();
            return;
        }
        self.timeline.instance = instance;
        self.timeline.offset = 0;
        self.set_expanded_event(None);
        if self.timeline.has_scope() {
            self.refresh_timeline(cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn set_timeline_range(&mut self, range: PreviewRange, cx: &mut Context<Self>) {
        if self.timeline.range == range {
            cx.notify();
            return;
        }
        self.timeline.range = range;
        self.timeline.offset = 0;
        self.set_expanded_event(None);
        if self.timeline.has_scope() {
            self.refresh_timeline(cx);
        } else {
            cx.notify();
        }
    }

    fn cycle_timeline_range(&mut self, cx: &mut Context<Self>) {
        let all = PreviewRange::ALL;
        let at = all
            .iter()
            .position(|range| *range == self.timeline.range)
            .unwrap_or(1);
        let next = all[(at + 1) % all.len()];
        self.set_timeline_range(next, cx);
    }

    fn navigate_timeline_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(result) = &self.timeline.result else {
            return;
        };
        let next = if delta < 0 {
            api::prev_event_offset(self.timeline.offset)
        } else {
            api::next_event_offset(self.timeline.offset, result.total)
        };
        let Some(next) = next else {
            return;
        };
        self.timeline.offset = next;
        self.timeline.selected = 0;
        self.set_expanded_event(None);
        self.reset_detail_scroll();
        self.refresh_timeline(cx);
    }

    fn move_timeline_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(result) = &self.timeline.result else {
            return;
        };
        let len = result.items.len();
        if len == 0 {
            return;
        }
        let current = self.timeline.selected.min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        self.timeline.selected = next;
        self.timeline.scroll.scroll_to_item(next);
        self.reset_detail_scroll();
        cx.notify();
    }

    fn selected_timeline_event(&self) -> Option<&Event> {
        let result = self.timeline.result.as_ref()?;
        result.items.get(
            self.timeline
                .selected
                .min(result.items.len().saturating_sub(1)),
        )
    }

    pub(super) fn activate_timeline_selection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_timeline_event().map(|event| event.id.clone()) else {
            return;
        };
        let next = toggled_event_expansion(self.expanded_event.as_deref(), &id);
        self.set_expanded_event(next);
        if let Some(id) = self.expanded_event.clone() {
            self.open_event_detail(id, cx);
        }
        cx.notify();
    }

    pub(super) fn activate_timeline_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index
            >= self
                .timeline
                .result
                .as_ref()
                .map_or(0, |page| page.items.len())
        {
            return;
        }
        self.timeline.selected = index;
        self.activate_timeline_selection(cx);
    }

    pub(super) fn timeline_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        if self.timeline.focus != TimelineFocus::List {
            match key {
                "enter" if !event.is_held => self.submit_timeline(cx),
                "escape" => {
                    self.timeline.focus = TimelineFocus::List;
                    cx.notify();
                }
                "tab" => {
                    self.timeline.cycle_focus(event.keystroke.modifiers.shift);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match key {
            "tab" => {
                self.timeline.cycle_focus(event.keystroke.modifiers.shift);
                cx.notify();
            }
            "/" => {
                self.timeline.focus = TimelineFocus::Principal;
                cx.notify();
            }
            "j" | "down" => self.move_timeline_selection(1, cx),
            "k" | "up" => self.move_timeline_selection(-1, cx),
            "enter" if !event.is_held => self.activate_timeline_selection(cx),
            "escape" => {
                if self.expanded_event.is_some() {
                    self.set_expanded_event(None);
                    cx.notify();
                } else {
                    self.timeline.focus = TimelineFocus::Principal;
                    cx.notify();
                }
            }
            "t" => self.cycle_timeline_range(cx),
            "i" => self.toggle_picker(Picker::TimelineInstance, cx),
            "r" => self.refresh_timeline(cx),
            "pageup" | "page_up" | "<" => self.navigate_timeline_page(-1, cx),
            "pagedown" | "page_down" | ">" => self.navigate_timeline_page(1, cx),
            _ => {
                if let Some(view) = View::from_shortcut(key) {
                    self.set_view(view, cx);
                }
            }
        }
    }

    pub(super) fn render_timeline(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let state = &self.timeline;
        let scope = if state.instance.is_some() {
            state.instance.clone().unwrap_or_default()
        } else {
            i18n::t("timeline_view.all_instances").to_string()
        };
        let principal = if state.principal.trim().is_empty() {
            "—"
        } else {
            state.principal.trim()
        };
        let host = if state.client_host.trim().is_empty() {
            "—"
        } else {
            state.client_host.trim()
        };
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(view_header_fitted(
                i18n::t("timeline_view.title"),
                i18n::t_fmt(
                    "timeline_view.subtitle",
                    &[
                        ("principal", principal),
                        ("host", host),
                        ("scope", &scope),
                        ("range", state.range.label()),
                    ],
                ),
                i18n::t("timeline_view.hint"),
            ));
        let principal_box = input_box(
            "timeline-principal",
            i18n::t("timeline_view.account_label"),
            state.focus == TimelineFocus::Principal,
            self.text_field(
                FieldId::TimelinePrincipal,
                i18n::t("timeline_view.account_placeholder"),
                cx,
            ),
        )
        .w(px(260.0))
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.timeline.focus = TimelineFocus::Principal;
            this.dropdown.close();
            cx.notify();
        }));
        let host_box = input_box(
            "timeline-host",
            "IP/host",
            state.focus == TimelineFocus::Host,
            self.text_field(
                FieldId::TimelineHost,
                i18n::t("timeline_view.host_placeholder"),
                cx,
            ),
        )
        .w(px(250.0))
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.timeline.focus = TimelineFocus::Host;
            this.dropdown.close();
            cx.notify();
        }));
        let instance_label = state
            .instance
            .clone()
            .unwrap_or_else(|| i18n::t("timeline_view.all_scope_short").to_string());
        let range_button = action_button(
            "timeline-range",
            i18n::t_fmt("timeline_view.range_button", &[("range", state.range.label())]),
            theme().text,
        )
        .on_click(cx.listener(|this, _, _, cx| this.cycle_timeline_range(cx)));
        let search_button = action_button(
            "timeline-search",
            i18n::t("timeline_view.search"),
            theme().accent,
        )
        .on_click(cx.listener(|this, _, _, cx| this.submit_timeline(cx)));
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(principal_box)
            .child(host_box)
            .child(self.render_filter_control(
                "timeline-instance",
                i18n::t("timeline_view.instance_filter"),
                instance_label,
                Picker::TimelineInstance,
                state.instance.is_some(),
                cx,
            ))
            .child(range_button)
            .child(search_button);
        root = root.child(controls);

        let prev_enabled = api::prev_event_offset(state.offset).is_some();
        let result = state.result.as_ref();
        let total = result.map_or(0, |page| page.total);
        let next_enabled = api::next_event_offset(state.offset, total).is_some();
        let truncated = result.is_some_and(|page| page.truncated);
        let pagination = if let Some(page) = result {
            let prev = pager_button(
                "timeline-prev-page",
                i18n::t("timeline_view.prev_page"),
                prev_enabled,
            );
            let prev = if prev_enabled {
                prev.on_click(cx.listener(|this, _, _, cx| this.navigate_timeline_page(-1, cx)))
            } else {
                prev
            };
            let next = pager_button(
                "timeline-next-page",
                i18n::t("timeline_view.next_page"),
                next_enabled,
            );
            let next = if next_enabled {
                next.on_click(cx.listener(|this, _, _, cx| this.navigate_timeline_page(1, cx)))
            } else {
                next
            };
            let mut row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .py(px(4.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t_fmt(
                            "timeline_view.page_summary",
                            &[
                                (
                                    "showing",
                                    &format::format_showing(page.items.len(), page.total),
                                ),
                                ("count", &format::format_count(page.total)),
                            ],
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(prev)
                        .child(next),
                );
            if truncated || page.total as usize > page.items.len() {
                row = row.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().warn))
                        .child(i18n::t_fmt(
                            "timeline_view.truncated",
                            &[("count", &format::format_count(page.total))],
                        )),
                );
            }
            row
        } else {
            div()
        };
        root = root.child(pagination);

        if let Some(error) = &state.error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        if state.loading {
            return root.child(
                div()
                    .py(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("timeline_view.loading")),
            );
        }
        let Some(page) = result else {
            return root.child(empty_state(
                i18n::t("timeline_view.empty_title"),
                i18n::t("timeline_view.empty_help"),
            ));
        };
        if page.items.is_empty() {
            return root.child(empty_state(
                i18n::t("timeline_view.no_events_title"),
                i18n::t("timeline_view.no_events_help"),
            ));
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        let groups = group_timeline_days(&page.items, timeline_day_key);
        for (day, indices) in groups {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(8.0))
                    .pb(px(3.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme().accent))
                            .child(timeline_day_label(&day)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t_fmt(
                                "timeline_view.day_events",
                                &[("count", &indices.len().to_string())],
                            )),
                    )
                    .into_any_element(),
            );
            for index in indices {
                let Some(event) = page.items.get(index) else {
                    continue;
                };
                let selected = index == state.selected;
                let expanded = self.expanded_event.as_deref() == Some(event.id.as_str());
                let row = div()
                    .id(SharedString::from(format!("timeline-row-{}", event.id)))
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(rgb(theme().selection)))
                    .when(!selected, |row| {
                        row.hover(|style| style.bg(rgb(theme().hover)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.activate_timeline_row(index, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(28.0))
                            .child(row_bar(selected))
                            .child(row_gutter(selected))
                            .child(cell_text(
                                &format::format_relative(&event.occurred_at, now),
                                theme().muted,
                                Some(88.0),
                                false,
                                11.0,
                            ))
                            .child(cell_text(
                                &event.instance_id,
                                theme().muted,
                                None,
                                false,
                                11.0,
                            ))
                            .child(category_cell(event, Some(84.0)))
                            .child(cell_text(
                                &event.action,
                                theme().text,
                                Some(112.0),
                                true,
                                11.0,
                            ))
                            .child(cell_text(&event.principal, theme().text, None, false, 11.0))
                            .child(cell_text(
                                event.client_host.as_deref().unwrap_or("—"),
                                theme().faint,
                                Some(104.0),
                                false,
                                11.0,
                            ))
                            .child(cell_text(
                                if event.success {
                                    i18n::t("timeline_view.success")
                                } else {
                                    i18n::t("timeline_view.failed")
                                },
                                if event.success {
                                    theme().success
                                } else {
                                    theme().danger
                                },
                                Some(64.0),
                                false,
                                11.0,
                            )),
                    )
                    .child(
                        div()
                            .pl(px(22.0))
                            .pr(px(10.0))
                            .pb(px(3.0))
                            .text_size(px(10.0))
                            .text_color(rgb(theme().muted))
                            .whitespace_normal()
                            .child(timeline_event_details(event)),
                    )
                    .into_any_element();
                rows.push(row);
                if expanded {
                    rows.push(
                        render_event_detail(
                            event,
                            self.event_detail
                                .as_ref()
                                .filter(|state| state.id == event.id),
                            now,
                            &self.detail_scroll,
                            self.can_mutate(),
                            cx,
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        root.child(
            div()
                .id("timeline-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&state.scroll)
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, occurred_at: &str) -> Event {
        serde_json::from_value(serde_json::json!({
            "id": id, "occurred_at": occurred_at, "received_at": occurred_at,
            "instance_id": "i1", "database_name": null, "engine": "sqlserver",
            "category": "login", "action": "LOGIN_SUCCEEDED", "principal": "sa",
            "client_host": "10.0.0.1", "object_name": null, "application_name": null,
            "statement": null, "success": true, "severity": "info",
            "session_id": "s1", "sequence_no": 1, "raw": "{}"
        }))
        .unwrap()
    }

    #[test]
    fn timeline_requires_account_or_ip_and_builds_its_query() {
        let mut state = TimelineState::new();
        assert!(!state.has_scope());
        assert_eq!(state.range, PreviewRange::Last24h);
        state.principal = "  CORP\\maria ".into();
        state.client_host = " 10.0.0.5 ".into();
        state.instance = Some("sql-01".into());
        state.offset = 200;
        assert!(state.has_scope());
        let query = state.query();
        assert_eq!(query.principal, "CORP\\maria");
        assert_eq!(query.client_host, "10.0.0.5");
        assert_eq!(query.instance.as_deref(), Some("sql-01"));
        assert_eq!(query.range, PreviewRange::Last24h);
        assert_eq!(query.offset, 200);
        assert_eq!(query.limit, api::EVENT_PAGE_LIMIT);
        assert_eq!(timeline_day_key("2026-01-02T03:04:05Z"), "2026-01-02");
        assert_eq!(timeline_day_label("2026-01-02"), "02 ene 2026");
    }

    #[test]
    fn timeline_groups_chronological_events_by_platform_day() {
        let events = vec![
            event("a", "2026-01-02T05:30:00Z"),
            event("b", "2026-01-02T07:00:00Z"),
            event("c", "2026-01-03T01:00:00Z"),
        ];
        // Platform zone UTC-6: 05:30Z is 23:30 of Jan 1, 07:00Z and
        // 01:00Z (Jan 3) are Jan 2 in that zone.
        let zone = format::Zone::new(
            "Test/UTC-6",
            vec![(format::parse_time("2000-01-01T00:00:00Z").unwrap(), -21600)],
        )
        .unwrap();
        format::set_zone(Some(zone));
        let groups = group_timeline_days(&events, timeline_day_key);
        format::set_zone(None);
        assert_eq!(
            groups,
            vec![
                ("2026-01-01".to_string(), vec![0]),
                ("2026-01-02".to_string(), vec![1, 2]),
            ]
        );
    }

    #[test]
    fn timeline_event_details_show_database_and_object_or_dashes() {
        let mut event = event("a", "2026-01-02T05:30:00Z");
        assert_eq!(
            timeline_event_details(&event),
            "base de datos: — · objeto: —"
        );
        event.database_name = Some("Billing".into());
        event.object_name = Some("dbo.Clientes".into());
        assert_eq!(
            timeline_event_details(&event),
            "base de datos: Billing · objeto: dbo.Clientes"
        );
    }

    #[test]
    fn timeline_focus_cycles_with_tab_and_keeps_the_field_map() {
        let mut state = TimelineState::new();
        assert_eq!(state.focus, TimelineFocus::Principal);
        assert_eq!(state.focused_field(), Some(FieldId::TimelinePrincipal));
        state.cycle_focus(false);
        assert_eq!(state.focused_field(), Some(FieldId::TimelineHost));
        state.cycle_focus(false);
        assert_eq!(state.focus, TimelineFocus::List);
        assert_eq!(state.focused_field(), None);
        state.cycle_focus(true);
        assert_eq!(state.focused_field(), Some(FieldId::TimelineHost));
        state.focus = TimelineFocus::Principal;
        assert_eq!(state.focus, TimelineFocus::Principal);
    }
}
