//! "Recomendadas" pane of Alarmas: the server's alarm templates, grouped, and
//! the activation panel. State and wording live in [`crate::alerts`].

use std::cell::Cell;
use std::collections::BTreeMap;

use super::channels_model;
use super::*;
use crate::alerts::{
    activation_error, day_label, fires_a_lot, fires_a_lot_warning, focus_order, group_templates,
    newer_console, no_channel_warning, panel_key, preview_incomplete, AlarmTemplate, Focus,
    PanelAction, StateFilter, TemplateForm, DAYS,
};

const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(400);
const LABEL_W: f32 = 230.0;

/// The open activation panel of one template.
pub(super) struct Activation {
    /// Snapshot: a catalog refresh must not reset what is being typed.
    template: AlarmTemplate,
    pub(super) form: TemplateForm,
    pub(super) focus: Focus,
    errors: BTreeMap<&'static str, String>,
    error: Option<String>,
    pub(super) submitting: bool,
    preview: PreviewState,
    serial: u64,
    scroll: ScrollHandle,
    /// The focus moved by keyboard: bring it into view once.
    reveal: Cell<bool>,
}

#[derive(Default)]
pub(super) struct RecommendedState {
    templates: Option<Vec<AlarmTemplate>>,
    /// The server is older and has no catalog: the pane is hidden.
    pub(super) unsupported: bool,
    error: Option<String>,
    generation: u64,
    serial: u64,
    filter: StateFilter,
    selected: usize,
    scroll: ScrollHandle,
    reveal: Cell<bool>,
    pub(super) panel: Option<Activation>,
}

impl RecommendedState {
    /// Templates in the order they are listed.
    fn visible(&self) -> Vec<&AlarmTemplate> {
        group_templates(self.templates.as_deref().unwrap_or(&[]), self.filter)
            .into_iter()
            .flat_map(|(_, items)| items)
            .collect()
    }

    fn tab_label(&self) -> String {
        match &self.templates {
            Some(list) => {
                let active = list.iter().filter(|t| t.active).count().to_string();
                let total = list.len().to_string();
                i18n::t_fmt(
                    "recommended_view.tab_count",
                    &[("active", &active), ("total", &total)],
                )
            }
            None => i18n::t("recommended_view.tab").to_string(),
        }
    }
}

fn severity_color(severity: &str) -> u32 {
    match severity {
        "critical" => theme().danger,
        "high" => theme().warn,
        _ => theme().muted,
    }
}

/// A toggle box: days and channels of the panel.
fn choice_chip(id: String, label: String, on: bool, focused: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .h(px(22.0))
        .px(px(6.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(if focused {
            theme().sel_bar
        } else if on {
            theme().success
        } else {
            theme().line2
        }))
        .bg(rgb(if on { theme().selection } else { theme().bg2 }))
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(rgb(if on { theme().text } else { theme().muted }))
        .child(format!("{} {label}", if on { "[x]" } else { "[ ]" }))
}

fn labelled(label: &str, focused: bool) -> Div {
    div().flex().items_start().gap(px(8.0)).child(
        div()
            .flex_none()
            .w(px(LABEL_W))
            .pt(px(4.0))
            .text_size(px(11.0))
            .text_color(rgb(if focused { theme().text } else { theme().muted }))
            .whitespace_normal()
            .child(label.to_string()),
    )
}

/// Marks the button that Enter would press.
fn focus_ring(button: Stateful<Div>, focused: bool) -> Stateful<Div> {
    if focused {
        button
            .border_color(rgb(theme().sel_bar))
            .bg(rgb(theme().selection))
    } else {
        button
    }
}

impl ControlPlane {
    /// The activation panel, while it is the thing on screen.
    pub(super) fn activation_panel(&self) -> Option<&Activation> {
        (self.view == View::Alarms && self.alarm_pane == AlarmPane::Recommended)
            .then_some(self.recommended.panel.as_ref())
            .flatten()
    }

    pub(super) fn refresh_templates(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            return;
        };
        self.recommended.generation = self.recommended.generation.wrapping_add(1);
        let generation = self.recommended.generation;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_alarm_templates(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.recommended.generation != generation {
                    return;
                }
                match result {
                    Ok(Some(templates)) => {
                        this.recommended.unsupported = false;
                        this.recommended.templates = Some(templates);
                        this.recommended.error = None;
                    }
                    Ok(None) => {
                        this.recommended.unsupported = true;
                        this.recommended.templates = None;
                        this.recommended.panel = None;
                        if this.alarm_pane == AlarmPane::Recommended {
                            this.alarm_pane = AlarmPane::Incidents;
                        }
                    }
                    Err(message) => this.recommended.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn recommended_tab(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.recommended.unsupported {
            return None;
        }
        Some(self.render_pane_tab(
            "alarm-pane-recommended",
            self.recommended.tab_label(),
            AlarmPane::Recommended,
            self.alarm_pane == AlarmPane::Recommended,
            cx,
        ))
    }

    /// Enter / click on a template: its rule when active, else the panel.
    fn open_template(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(template) = self
            .recommended
            .templates
            .iter()
            .flatten()
            .find(|t| t.key == key)
            .cloned()
        else {
            return;
        };
        if template.active {
            self.show_template_rule(template.rule_id.as_deref().unwrap_or_default(), cx);
            return;
        }
        if template.needs_newer_console() {
            self.transient_notice(newer_console(), theme().warn, cx);
            return;
        }
        if self.deny_viewer(cx) {
            return;
        }
        self.recommended.serial = self.recommended.serial.wrapping_add(1);
        let form = TemplateForm::from_template(&template);
        let focus = focus_order(&form, 0)[0];
        self.recommended.panel = Some(Activation {
            template,
            form,
            focus,
            errors: BTreeMap::new(),
            error: None,
            submitting: false,
            preview: PreviewState::default(),
            serial: self.recommended.serial,
            scroll: ScrollHandle::new(),
            reveal: Cell::new(false),
        });
        self.notice = None;
        self.dropdown.close();
        self.refresh_channels(cx);
        self.schedule_template_preview(cx);
        cx.notify();
    }

    fn show_template_rule(&mut self, rule_id: &str, cx: &mut Context<Self>) {
        let index = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .alarms
                .rules
                .iter()
                .position(|rule| rule.id == rule_id)
        });
        let Some(index) = index else {
            self.transient_notice(
                i18n::t("recommended_view.rule_not_loaded"),
                theme().warn,
                cx,
            );
            return;
        };
        self.alarm_pane = AlarmPane::Rules;
        self.selected[6] = index;
        self.scroll[6].scroll_to_item(index);
        cx.notify();
    }

    fn edit_template_rule(&mut self, rule_id: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let index = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .alarms
                .rules
                .iter()
                .position(|rule| rule.id == rule_id)
        });
        let Some(index) = index else {
            self.transient_notice(
                i18n::t("recommended_view.rule_not_loaded"),
                theme().warn,
                cx,
            );
            return;
        };
        self.alarm_pane = AlarmPane::Rules;
        self.selected[6] = index;
        self.scroll[6].scroll_to_item(index);
        self.edit_rule(cx);
    }

    fn close_activation(&mut self, cx: &mut Context<Self>) {
        if self
            .recommended
            .panel
            .as_ref()
            .is_some_and(|panel| !panel.submitting)
        {
            self.recommended.panel = None;
            cx.notify();
        }
    }

    pub(super) fn activation_edited(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.recommended.panel.as_mut() {
            panel.errors.clear();
            panel.error = None;
        }
        self.schedule_template_preview(cx);
        cx.notify();
    }

    fn schedule_template_preview(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.recommended.panel.as_mut() else {
            return;
        };
        let body = panel.form.preview_body(&panel.template).map(|mut body| {
            body["range"] = Value::from(panel.preview.range.key());
            body
        });
        if panel.preview.body == body {
            return;
        }
        panel.preview.body = body;
        self.start_template_preview(Some(PREVIEW_DEBOUNCE), cx);
    }

    pub(super) fn refresh_template_preview(&mut self, cx: &mut Context<Self>) {
        self.start_template_preview(None, cx);
    }

    fn start_template_preview(&mut self, delay: Option<Duration>, cx: &mut Context<Self>) {
        let Some(panel) = self.recommended.panel.as_mut() else {
            return;
        };
        panel.preview.generation = panel.preview.generation.wrapping_add(1);
        panel.preview.preview = None;
        panel.preview.error = None;
        let body = panel.preview.body.clone();
        panel.preview.loading = body.is_some();
        let (serial, generation, key) = (
            panel.serial,
            panel.preview.generation,
            panel.template.key.clone(),
        );
        cx.notify();
        let (Some(body), Some(token)) = (body, self.token.clone()) else {
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let current = |this: &Self| {
                this.recommended.panel.as_ref().is_some_and(|panel| {
                    panel.serial == serial && panel.preview.generation == generation
                })
            };
            if let Some(delay) = delay {
                cx.background_executor().timer(delay).await;
            }
            if !matches!(this.update(cx, |this, _| current(this)), Ok(true)) {
                return;
            }
            let executor = cx.background_executor().clone();
            let result =
                executor
                    .spawn(async move {
                        api::fetch_template_preview(&api_base, &token, &tls, &key, &body)
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                if !current(this) {
                    return;
                }
                if let Some(panel) = this.recommended.panel.as_mut() {
                    panel.preview.loading = false;
                    match result {
                        Ok(preview) => panel.preview.preview = Some(preview),
                        Err(message) => panel.preview.error = Some(message),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn set_template_range(&mut self, range: PreviewRange, cx: &mut Context<Self>) {
        if let Some(panel) = self.recommended.panel.as_mut() {
            panel.preview.range = range;
        }
        self.schedule_template_preview(cx);
        cx.notify();
    }

    fn step_template_range(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(panel) = self.recommended.panel.as_ref() else {
            return;
        };
        let all = PreviewRange::ALL;
        let at = all
            .iter()
            .position(|range| *range == panel.preview.range)
            .unwrap_or(0) as isize;
        let next = all[(at + step).rem_euclid(all.len() as isize) as usize];
        self.set_template_range(next, cx);
    }

    /// Every key while the panel is open stays in it: view shortcuts must not
    /// fire. Typing reaches the focused text field by the text input path.
    pub(super) fn activation_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary && key.eq_ignore_ascii_case("t") {
            self.step_template_range(1, cx);
            return;
        }
        if primary || alt || (event.is_held && !matches!(key, "tab" | "up" | "down")) {
            return;
        }
        let channels: Vec<String> = self
            .channels
            .channels()
            .iter()
            .map(|channel| channel.id.clone())
            .collect();
        let shift = event.keystroke.modifiers.shift;
        let Some(panel) = self.recommended.panel.as_mut() else {
            return;
        };
        if panel.submitting {
            return;
        }
        match panel_key(&mut panel.form, &mut panel.focus, &channels, key, shift) {
            PanelAction::None => {}
            PanelAction::Moved => {
                panel.reveal.set(true);
                cx.notify();
            }
            PanelAction::Changed => self.activation_edited(cx),
            PanelAction::Submit => self.submit_activation(cx),
            PanelAction::Close => self.close_activation(cx),
            PanelAction::CreateChannel => self.create_channel_from_activation(cx),
            PanelAction::Range(step) => self.step_template_range(step, cx),
        }
    }

    /// Keys of the list; `false` leaves the key to the console's shortcuts.
    pub(super) fn recommended_list_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let visible = self.recommended.visible();
        let len = visible.len();
        let selected = self.recommended.selected.min(len.saturating_sub(1));
        match key {
            "j" | "down" | "k" | "up" => {
                let step = if matches!(key, "j" | "down") { 1 } else { -1 };
                self.recommended.selected =
                    (selected as isize + step).clamp(0, len.saturating_sub(1) as isize) as usize;
                self.recommended.reveal.set(true);
                cx.notify();
            }
            "enter" => {
                if let Some(key) = visible.get(selected).map(|t| t.key.clone()) {
                    self.open_template(&key, cx);
                }
            }
            "e" => {
                let rule_id = visible.get(selected).and_then(|template| {
                    template.active.then(|| template.rule_id.clone()).flatten()
                });
                if let Some(rule_id) = rule_id {
                    self.edit_template_rule(&rule_id, cx);
                }
            }
            "f" => self.set_template_filter(self.recommended.filter.next(), cx),
            // These act on incidents or rules, which are not on screen.
            "a" | "x" | "d" | "m" | "v" | "i" | "p" | "s" => {}
            _ => return false,
        }
        true
    }

    fn set_template_filter(&mut self, filter: StateFilter, cx: &mut Context<Self>) {
        self.recommended.filter = filter;
        self.recommended.selected = 0;
        self.recommended.reveal.set(true);
        cx.notify();
    }

    /// Channels are managed in Ajustes; the panel is kept for the way back.
    fn create_channel_from_activation(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.set_view(View::Settings, cx);
        self.open_channel_form(None, cx);
    }

    fn submit_activation(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self
            .recommended
            .panel
            .as_mut()
            .filter(|panel| !panel.submitting)
        else {
            return;
        };
        panel.errors = panel.form.validate(&panel.template);
        panel.error = None;
        if !panel.errors.is_empty() {
            if let Some(index) = panel
                .form
                .keys
                .iter()
                .position(|key| panel.errors.contains_key(key.input()))
            {
                panel.focus = Focus::Text(index);
                panel.form.fields.set_active(index);
                panel.reveal.set(true);
            }
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            panel.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let title = panel.template.title().to_string();
        let mut body = panel.form.body(&panel.template);
        body["name"] = Value::from(title.clone());
        panel.submitting = true;
        let (serial, key) = (panel.serial, panel.template.key.clone());
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result =
                executor
                    .spawn(async move {
                        api::activate_alarm_template(&api_base, &token, &tls, &key, &body)
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = this
                    .recommended
                    .panel
                    .as_mut()
                    .filter(|panel| panel.serial == serial)
                else {
                    return;
                };
                panel.submitting = false;
                match result {
                    Ok(()) => {
                        this.recommended.panel = None;
                        this.set_notice(
                            i18n::t_fmt(
                                "recommended_view.activated",
                                &[("title", &title)],
                            ),
                            theme().success,
                            cx,
                        );
                        // In Alarmas this also reads the catalog again.
                        this.refresh(cx);
                    }
                    Err(message) => {
                        let explained = activation_error(&panel.template, &message);
                        match explained.field {
                            Some(field) => {
                                panel.errors.insert(field, explained.text);
                            }
                            None => panel.error = Some(explained.text),
                        }
                        if explained.reload {
                            this.refresh_templates(cx);
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn render_recommended(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        match &self.recommended.panel {
            Some(panel) => self.render_activation(panel, now, cx),
            None => self.render_template_list(cx),
        }
    }

    fn render_template_list(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.recommended;
        let mut filters = div().flex().items_center().gap(px(4.0)).pb(px(4.0)).child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().muted))
                .child(i18n::t("recommended_view.filter_label")),
        );
        for filter in StateFilter::ALL {
            let button = action_button(
                format!("rec-filter-{}", filter.label()),
                filter.label(),
                theme().text,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.set_template_filter(filter, cx)));
            filters = filters.child(focus_ring(button, state.filter == filter));
        }
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(note_line(
                i18n::t("recommended_view.hint"),
                theme().faint,
            ))
            .child(filters);
        if let Some(error) = &state.error {
            column = column.child(note_line(
                i18n::t_fmt("recommended_view.load_error", &[("error", error)]),
                theme().danger,
            ));
        }
        let Some(templates) = &state.templates else {
            if state.error.is_none() {
                column = column.child(note_line(
                    i18n::t("recommended_view.loading"),
                    theme().muted,
                ));
            }
            return column;
        };
        let groups = group_templates(templates, state.filter);
        if groups.is_empty() {
            return column.child(note_line(
                i18n::t("recommended_view.empty_filter"),
                theme().muted,
            ));
        }
        let instance_name = |id: &str| {
            self.snapshot
                .as_ref()
                .and_then(|s| s.instances.iter().find(|i| i.id == id))
                .map(|i| i.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.to_string())
        };
        let selected = state.selected.min(state.visible().len().saturating_sub(1));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut position = 0;
        let mut selected_child = 0;
        for (title, items) in groups {
            rows.push(
                div()
                    .flex_none()
                    .pt(px(8.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().accent))
                    .child(title.to_uppercase())
                    .into_any_element(),
            );
            for template in items {
                let is_selected = position == selected;
                if is_selected {
                    selected_child = rows.len();
                }
                position += 1;
                rows.push(self.render_template_row(template, is_selected, &instance_name, cx));
            }
        }
        if state.reveal.take() {
            state.scroll.scroll_to_item(selected_child);
        }
        column.child(
            div()
                .id("rec-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&state.scroll)
                .children(rows),
        )
    }

    fn render_template_row(
        &self,
        template: &AlarmTemplate,
        selected: bool,
        instance_name: &dyn Fn(&str) -> String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut heading = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(11.5))
                    .text_color(rgb(theme().text))
                    .child(template.title().to_string()),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(severity_color(&template.severity)))
                    .child(template.severity_label().to_string()),
            );
        if let Some(label) = template.state_label() {
            heading = heading.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(if template.rule_enabled == Some(false) {
                        theme().warn
                    } else {
                        theme().success
                    }))
                    .child(label),
            );
        }
        let mut text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(heading)
            .child(note_line(template.explanation().to_string(), theme().muted));
        for gap in template.coverage_texts(instance_name) {
            text = text.child(note_line(format!("▲ {gap}"), theme().warn));
        }
        let newer = !template.active && template.needs_newer_console();
        if newer {
            text = text.child(note_line(newer_console(), theme().warn));
        }
        let button = (!newer).then(|| {
            let (label, allowed) = if template.active {
                (i18n::t("recommended_view.view_rule"), true)
            } else {
                (i18n::t("recommended_view.activate"), self.can_mutate())
            };
            let key = template.key.clone();
            gated_button(
                allowed,
                format!("rec-open-{}", template.key),
                label,
                theme().text,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_template(&key, cx)))
        });
        let edit_button = (!newer)
            .then(|| template.active.then(|| template.rule_id.clone()).flatten())
            .flatten()
            .map(|_rule_id| {
                let key = template.key.clone();
                gated_button(
                    self.can_mutate(),
                    format!("rec-edit-{}", template.key),
                    i18n::t("recommended_view.edit"),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(rule_id) = this
                        .recommended
                        .templates
                        .as_ref()
                        .and_then(|templates| templates.iter().find(|item| item.key == key))
                        .and_then(|item| item.rule_id.clone())
                    {
                        this.edit_template_rule(&rule_id, cx);
                    }
                }))
            });
        let mut buttons = div().flex().flex_none().items_center().gap(px(4.0));
        if let Some(button) = button {
            buttons = buttons.child(button);
        }
        if let Some(button) = edit_button {
            buttons = buttons.child(button);
        }
        div()
            .id(SharedString::from(format!("rec-row-{}", template.key)))
            .flex()
            .flex_none()
            .items_start()
            .gap(px(8.0))
            .py(px(5.0))
            .pr(px(6.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .bg(rgb(if selected {
                theme().selection
            } else {
                theme().bg
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(W_BAR))
                    .h(px(18.0))
                    .bg(rgb(if selected {
                        theme().sel_bar
                    } else {
                        theme().bg
                    })),
            )
            .child(text)
            .child(buttons)
            .into_any_element()
    }

    fn render_activation(
        &self,
        panel: &Activation,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let template = &panel.template;
        let form = &panel.form;
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut focused_child = 0;
        rows.push(note_line(template.explanation().to_string(), theme().muted).into_any_element());

        for (index, key) in form.keys.iter().enumerate() {
            if *key == alerts::FieldKey::From {
                let mut days = div().flex().flex_wrap().gap(px(4.0));
                for (day, (value, _)) in DAYS.iter().enumerate() {
                    let label = day_label(value);
                    let focused = panel.focus == Focus::Day(day);
                    if focused {
                        focused_child = rows.len();
                    }
                    let on = form.days.iter().any(|d| d == value);
                    days = days.child(
                        choice_chip(format!("rec-day-{value}"), label.to_string(), on, focused)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                if let Some(panel) = this.recommended.panel.as_mut() {
                                    panel.focus = Focus::Day(day);
                                    panel.form.toggle_day(day);
                                }
                                this.activation_edited(cx);
                            })),
                    );
                }
                let days_focused = matches!(panel.focus, Focus::Day(_));
                rows.push(
                    labelled(
                        i18n::t("recommended_view.schedule_label"),
                        days_focused,
                    )
                    .child(days)
                    .into_any_element(),
                );
                rows.push(
                    note_line(
                        i18n::t_fmt(
                            "recommended_view.schedule_zone",
                            &[("zone", &format::zone_label())],
                        ),
                        theme().faint,
                    )
                    .into_any_element(),
                );
            }
            let focused = panel.focus == Focus::Text(index);
            if focused {
                focused_child = rows.len();
            }
            let field = self.text_field(FieldId::Template(index), "", cx);
            let input = input_box(format!("rec-field-{index}"), "›", focused, field)
                .w(px(320.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if let Some(panel) = this.recommended.panel.as_mut() {
                        panel.focus = Focus::Text(index);
                        panel.form.fields.set_active(index);
                    }
                    cx.notify();
                }));
            let mut value = div().flex().flex_col().child(input);
            if matches!(key.input(), "accounts" | "exclude_principals") {
                value = value.child(note_line(
                    i18n::t("recommended_view.accounts_hint"),
                    theme().faint,
                ));
            }
            // A two-field input shows its error once, under its last field.
            let last = form.keys.get(index + 1).map(|k| k.input()) != Some(key.input());
            if let Some(error) = panel.errors.get(key.input()).filter(|_| last) {
                value = value.child(note_line(error.clone(), theme().danger));
            }
            rows.push(
                labelled(&form.fields.fields[index].label, focused)
                    .py(px(2.0))
                    .child(value)
                    .into_any_element(),
            );
        }

        if template.has("channel_ids") {
            let mut chips = div().flex().flex_wrap().gap(px(4.0)).flex_1().min_w_0();
            let channels = self.channels.channels();
            if channels.is_empty() {
                let text = match &self.channels.load_error {
                    Some(_) => i18n::t("recommended_view.channels_load_error"),
                    None if self.channels.items.is_none() => {
                        i18n::t("recommended_view.channels_loading")
                    }
                    None => i18n::t("recommended_view.channels_empty"),
                };
                chips = chips.child(note_line(text, theme().faint));
            }
            for (at, channel) in channels.iter().enumerate() {
                let focused = panel.focus == Focus::Channel(at);
                if focused {
                    focused_child = rows.len();
                }
                let on = form.channel_ids.contains(&channel.id);
                let suffix = if channel.enabled {
                    ""
                } else {
                    i18n::t("recommended_view.channel_disabled_suffix")
                };
                let label = format!(
                    "{} ({}){suffix}",
                    channel.name,
                    channels_model::kind_label(&channel.kind)
                );
                let id = channel.id.clone();
                chips = chips.child(
                    choice_chip(format!("rec-channel-{at}"), label, on, focused).on_click(
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            if let Some(panel) = this.recommended.panel.as_mut() {
                                panel.focus = Focus::Channel(at);
                                panel.form.toggle_channel(&id);
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            let create_focused = panel.focus == Focus::CreateChannel;
            if create_focused {
                focused_child = rows.len();
            }
            chips = chips.child(focus_ring(
                action_button(
                    "rec-channel-create",
                    i18n::t("recommended_view.create_channel"),
                    theme().accent,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.create_channel_from_activation(cx)),
                ),
                create_focused,
            ));
            rows.push(
                labelled(
                    i18n::t("recommended_view.channels_label"),
                    matches!(panel.focus, Focus::Channel(_)),
                )
                    .py(px(2.0))
                    .child(chips)
                    .into_any_element(),
            );
            if let Some(error) = panel.errors.get("channel_ids") {
                rows.push(note_line(error.clone(), theme().danger).into_any_element());
            }
        }

        let range_focused = panel.focus == Focus::Range;
        if range_focused {
            focused_child = rows.len();
        }
        let mut preview = div()
            .flex()
            .flex_col()
            .flex_none()
            .mt(px(6.0))
            .border_1()
            .rounded_sm()
            .border_color(rgb(if range_focused {
                theme().sel_bar
            } else {
                theme().bg
            }))
            .child(render_preview_panel(
                &panel.preview,
                PreviewKind::Template,
                now,
                cx,
            ));
        if let Some(found) = &panel.preview.preview {
            let threshold = form.value(alerts::FieldKey::Threshold);
            if fires_a_lot(found.matched, found.breaching_groups, threshold) {
                preview = preview.child(note_line(fires_a_lot_warning(), theme().warn));
            }
        }
        rows.push(preview.into_any_element());

        if panel.reveal.take() {
            match panel.focus {
                Focus::Submit | Focus::Cancel => panel.scroll.scroll_to_item(rows.len() - 1),
                _ => panel.scroll.scroll_to_item(focused_child),
            }
        }

        let submit_label = if panel.submitting {
            i18n::t("recommended_view.activating")
        } else {
            i18n::t("recommended_view.submit")
        };
        let submit = action_button("rec-submit", submit_label, theme().success)
            .on_click(cx.listener(|this, _, _, cx| this.submit_activation(cx)));
        let cancel = action_button("rec-cancel", i18n::t("recommended_view.cancel"), theme().muted)
            .on_click(cx.listener(|this, _, _, cx| this.close_activation(cx)));
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_w(px(980.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme().text))
                    .child(i18n::t_fmt(
                        "recommended_view.panel_title",
                        &[("title", template.title())],
                    )),
            )
            .child(
                div()
                    .id("rec-activation-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&panel.scroll)
                    .children(rows),
            );
        // Kept out of the scroll area so they are seen before activating.
        if template.has("channel_ids") && form.channel_ids.is_empty() {
            column = column.child(note_line(no_channel_warning(), theme().warn));
        }
        if panel.preview.body.is_none() {
            column = column.child(note_line(preview_incomplete(), theme().faint));
        }
        if let Some(error) = &panel.error {
            column = column.child(note_line(error.clone(), theme().danger));
        }
        column.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(6.0))
                .child(focus_ring(submit, panel.focus == Focus::Submit))
                .child(focus_ring(cancel, panel.focus == Focus::Cancel))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().faint))
                        .child(i18n::t("recommended_view.footer_hint")),
                ),
        )
    }
}
