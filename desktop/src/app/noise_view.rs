//! Noise / Exclusions view: ranked suggestions, rule list and the new-rule form.

use super::*;
use crate::inputs::{KeyOutcome, MiniForm};
use crate::noise::{
    self, Condition, Draft, ExclusionOverview, ExclusionRule, Pending, PendingWrite, PreviewState,
    Recheck, Suggestion, Suggestions, Write,
};
use crate::theme::theme;

const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(400);

fn next_noise_range(range: DashRange) -> DashRange {
    match range {
        DashRange::Last24h => DashRange::Last7d,
        DashRange::Last7d => DashRange::Last30d,
        DashRange::Last30d | DashRange::All => DashRange::Last24h,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum NoisePane {
    #[default]
    Suggestions,
    Rules,
}

/// Focused sub-pane of Sugerencias: the field list (left) or its values (right).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum NoiseFocus {
    #[default]
    Fields,
    Values,
}

pub(super) struct RuleForm {
    pub(super) draft: Draft,
    scroll: ScrollHandle,
    pub(super) submitting: bool,
    pub(super) error: Option<String>,
}

pub(super) struct NoiseState {
    scope: Option<String>,
    range: DashRange,
    pane: NoisePane,
    focus: NoiseFocus,
    suggestions: Option<Suggestions>,
    rules: Option<Vec<ExclusionRule>>,
    overview: Option<ExclusionOverview>,
    loading: bool,
    error: Option<String>,
    generation: u64,
    preview_seq: u64,
    selected_field: usize,
    sel_value: usize,
    pub(super) filter: String,
    pub(super) filter_edit: EditState,
    pub(super) filter_focused: bool,
    sel_rule: usize,
    pending: Option<Pending>,
    confirm_delete: Option<String>,
    pub(super) form: Option<RuleForm>,
    scroll_fields: ScrollHandle,
    scroll_values: ScrollHandle,
    scroll_rules: ScrollHandle,
}

impl NoiseState {
    pub(super) fn new() -> Self {
        Self {
            scope: None,
            range: DashRange::default(),
            pane: NoisePane::default(),
            focus: NoiseFocus::default(),
            suggestions: None,
            rules: None,
            overview: None,
            loading: false,
            error: None,
            generation: 0,
            preview_seq: 0,
            selected_field: 0,
            sel_value: 0,
            filter: String::new(),
            filter_edit: EditState::default(),
            filter_focused: false,
            sel_rule: 0,
            pending: None,
            confirm_delete: None,
            form: None,
            scroll_fields: ScrollHandle::new(),
            scroll_values: ScrollHandle::new(),
            scroll_rules: ScrollHandle::new(),
        }
    }

    pub(super) fn scope(&self) -> Option<&String> {
        self.scope.as_ref()
    }

    /// Drops everything that must not outlive leaving the view.
    pub(super) fn reset_transient(&mut self) {
        self.pending = None;
        self.confirm_delete = None;
        self.form = None;
        self.filter_focused = false;
    }

    pub(super) fn status_line(&self) -> String {
        let scope = self
            .scope
            .as_deref()
            .unwrap_or_else(|| i18n::t("noise_view.scope_all_short"));
        i18n::t_fmt(
            "noise_view.status_line",
            &[("scope", scope), ("range", self.range.key())],
        )
    }

    pub(super) fn selected_field_key(&self) -> &'static str {
        noise::FIELDS
            .get(self.selected_field)
            .map(|(field, _)| *field)
            .unwrap_or(noise::FIELDS[0].0)
    }

    pub(super) fn filtered_values(&self) -> Vec<&Suggestion> {
        match &self.suggestions {
            Some(suggestions) => suggestions.filtered_rows(self.selected_field_key(), &self.filter),
            None => Vec::new(),
        }
    }

    pub(super) fn selected_value(&self) -> Option<&Suggestion> {
        self.filtered_values().get(self.sel_value).copied()
    }

    pub(super) fn field_count(&self, field: &str) -> usize {
        self.suggestions
            .as_ref()
            .map_or(0, |suggestions| suggestions.rows(field).len())
    }

    pub(super) fn field_total(&self, field: &str) -> i64 {
        self.suggestions
            .as_ref()
            .map_or(0, |suggestions| suggestions.total_count(field))
    }

    pub(super) fn value_filter_changed(&mut self) {
        self.sel_value = 0;
    }

    pub(super) fn clamp(&mut self) {
        self.selected_field = self
            .selected_field
            .min(noise::FIELDS.len().saturating_sub(1));
        let values = self.filtered_values().len();
        self.sel_value = self.sel_value.min(values.saturating_sub(1));
        let rules = self.rules.as_ref().map_or(0, Vec::len);
        self.sel_rule = self.sel_rule.min(rules.saturating_sub(1));
    }
}

/// What a confirmed write is called in its notices.
fn pending_label(pending: &Pending) -> String {
    match &pending.write {
        PendingWrite::Exclude { field, value, .. } => i18n::t_fmt(
            "noise_view.pending_exclude_label",
            &[
                ("field", noise::field_label(field)),
                ("value", value),
                ("scope", scope_text(pending.instance())),
            ],
        ),
        PendingWrite::Enable(rule) => short_rule(rule),
    }
}

/// The rule read back, shortened for notices.
fn short_rule(rule: &ExclusionRule) -> String {
    let text = noise::read_back(&rule.all_conditions());
    match text.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn scope_text(instance: Option<&str>) -> &str {
    instance.unwrap_or_else(|| noise::all_instances())
}

impl ControlPlane {
    pub(super) fn refresh_noise(&mut self, cx: &mut Context<Self>) {
        self.noise.generation = self.noise.generation.wrapping_add(1);
        let generation = self.noise.generation;
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.noise.loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let scope = self.noise.scope.clone();
        let range = self.noise.range;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let scope_for_overview = scope.clone();
            let (suggestions, rules, overview) = executor
                .spawn(async move {
                    (
                        noise::fetch_suggestions(&api_base, &token, &tls, scope.as_deref(), range),
                        noise::fetch_rules(&api_base, &token, &tls, scope.as_deref()),
                        noise::fetch_overview(
                            &api_base,
                            &token,
                            &tls,
                            scope_for_overview.as_deref(),
                            range,
                        ),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.noise.generation != generation {
                    return;
                }
                let state = &mut this.noise;
                state.loading = false;
                state.error = None;
                match suggestions {
                    Ok(value) => state.suggestions = Some(value),
                    Err(message) => state.error = Some(message),
                }
                match rules {
                    Ok(value) => state.rules = Some(value),
                    Err(message) => {
                        state.error.get_or_insert(message);
                    }
                }
                state.overview = overview.ok();
                state.clamp();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_noise_scope(&mut self, scope: Option<String>, cx: &mut Context<Self>) {
        if self.noise.scope == scope {
            cx.notify();
            return;
        }
        self.noise.scope = scope;
        self.noise.suggestions = None;
        self.noise.rules = None;
        self.noise.overview = None;
        self.noise.selected_field = 0;
        self.noise.sel_value = 0;
        self.noise.sel_rule = 0;
        self.noise.pending = None;
        self.noise.confirm_delete = None;
        self.refresh_noise(cx);
    }

    fn set_noise_range(&mut self, range: DashRange, cx: &mut Context<Self>) {
        if self.noise.range == range {
            return;
        }
        self.noise.range = range;
        // An open confirmation is asked again, so its counts match the range.
        if let Some(pending) = self.noise.pending.take() {
            match pending.write {
                PendingWrite::Enable(rule) => self.begin_enable(*rule, pending.changed, cx),
                write => self.begin_pending(write, cx),
            }
        }
        self.refresh_noise(cx);
    }

    fn set_noise_pane(&mut self, pane: NoisePane, cx: &mut Context<Self>) {
        self.noise.pane = pane;
        self.noise.focus = NoiseFocus::Fields;
        self.noise.confirm_delete = None;
        cx.notify();
    }

    /// Tab / Shift+Tab walks the fields pane, the values pane and Reglas.
    fn cycle_noise_focus(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let (pane, focus) = next_noise_focus(self.noise.pane, self.noise.focus, backwards);
        self.noise.pane = pane;
        self.noise.focus = focus;
        self.noise.confirm_delete = None;
        cx.notify();
    }

    fn move_noise_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        match (self.noise.pane, self.noise.focus) {
            (NoisePane::Suggestions, NoiseFocus::Fields) => {
                let len = noise::FIELDS.len();
                let next = step_clamped(self.noise.selected_field, delta, len);
                self.noise.selected_field = next;
                self.noise.sel_value = 0;
                self.noise.scroll_fields.scroll_to_item(next);
            }
            (NoisePane::Suggestions, NoiseFocus::Values) => {
                let len = self.noise.filtered_values().len();
                if len == 0 {
                    return;
                }
                let next = step_clamped(self.noise.sel_value, delta, len);
                self.noise.sel_value = next;
                self.noise.scroll_values.scroll_to_item(next);
            }
            (NoisePane::Rules, _) => {
                let len = self.noise.rules.as_ref().map_or(0, Vec::len);
                if len == 0 {
                    return;
                }
                let next = step_clamped(self.noise.sel_rule, delta, len);
                self.noise.sel_rule = next;
                self.noise.confirm_delete = None;
                self.noise.scroll_rules.scroll_to_item(next);
            }
        }
        cx.notify();
    }

    /// Normal (no form open) key handling of the Noise view. Returns whether
    /// the key was consumed; unhandled keys fall through to the global ones.
    pub(super) fn noise_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let pressed = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        if self.noise.pending.is_some() {
            match pressed {
                "enter" => {
                    self.confirm_exclude(cx);
                    return true;
                }
                "escape" => {
                    self.cancel_exclude(cx);
                    return true;
                }
                "space" => {
                    self.toggle_pending_understood(cx);
                    return true;
                }
                // Changing the range asks again; it does not cancel.
                "t" => {}
                "a" => {
                    self.refine_exclude(cx);
                    return true;
                }
                _ => self.cancel_exclude(cx),
            }
        }
        if self.noise.confirm_delete.is_some() {
            if matches!(pressed, "enter" | "d") {
                self.delete_noise_rule(self.noise.sel_rule, cx);
                return true;
            }
            self.noise.confirm_delete = None;
            self.notice = None;
            cx.notify();
            if pressed == "escape" {
                return true;
            }
        }
        if self.noise.filter_focused {
            match pressed {
                "escape" => {
                    self.noise.filter_focused = false;
                }
                "enter" if !event.is_held => {
                    self.noise.filter_focused = false;
                    self.noise.focus = NoiseFocus::Values;
                    self.noise.clamp();
                }
                "tab" => {
                    self.noise.filter_focused = false;
                    self.cycle_noise_focus(shift, cx);
                    return true;
                }
                _ => {}
            }
            cx.notify();
            return true;
        }
        let suggestions = self.noise.pane == NoisePane::Suggestions;
        match pressed {
            "i" => self.toggle_picker(Picker::NoiseInstance, cx),
            "t" => {
                let next = next_noise_range(self.noise.range);
                self.set_noise_range(next, cx);
            }
            "n" => self.open_noise_form(cx),
            "m" if !suggestions => self.edit_noise_rule(self.noise.sel_rule, cx),
            "tab" => self.cycle_noise_focus(shift, cx),
            "/" if suggestions => {
                self.noise.filter_focused = true;
                self.noise.focus = NoiseFocus::Values;
                self.dropdown.close();
                cx.notify();
            }
            "j" | "down" => self.move_noise_selection(1, cx),
            "k" | "up" => self.move_noise_selection(-1, cx),
            "enter" if suggestions => {
                if self.noise.focus == NoiseFocus::Fields {
                    self.noise.focus = NoiseFocus::Values;
                    self.noise.clamp();
                    cx.notify();
                } else {
                    self.start_exclude_selected(cx);
                }
            }
            "x" if suggestions => self.start_exclude_selected(cx),
            "enter" | "e" if !suggestions => self.toggle_noise_rule(self.noise.sel_rule, cx),
            "d" if !suggestions => self.delete_noise_rule(self.noise.sel_rule, cx),
            _ => return false,
        }
        true
    }

    // ---- exclude from a suggestion -------------------------------------

    fn start_exclude_selected(&mut self, cx: &mut Context<Self>) {
        self.noise.clamp();
        let field = self.noise.selected_field_key();
        let Some(row) = self.noise.selected_value().cloned() else {
            return;
        };
        self.start_exclude_value(field, row.value, row.excluded, cx);
    }

    fn start_exclude_value(
        &mut self,
        field: &'static str,
        value: String,
        excluded: bool,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        if excluded {
            self.transient_notice(
                i18n::t_fmt(
                    "noise_view.already_excluded",
                    &[("field", noise::field_label(field)), ("value", &value)],
                ),
                theme().warn,
                cx,
            );
            return;
        }
        self.noise.filter_focused = false;
        let write = PendingWrite::Exclude {
            field,
            value,
            instance: self.noise.scope.clone(),
        };
        self.begin_pending(write, cx);
    }

    /// Shows the confirmation of a write, with its preview.
    fn begin_pending(&mut self, write: PendingWrite, cx: &mut Context<Self>) {
        self.noise.preview_seq = self.noise.preview_seq.wrapping_add(1);
        let seq = self.noise.preview_seq;
        let (pending, body) = match Pending::new(write, seq, self.noise.range) {
            Ok(started) => started,
            Err(message) => {
                self.transient_notice(message, theme().danger, cx);
                return;
            }
        };
        self.noise.pending = Some(pending);
        self.notice = None;
        cx.notify();
        self.fetch_preview(body, seq, 0, cx);
    }

    /// Fetches a preview after `delay`; the result lands on whichever of the
    /// pending exclusion or the open form still waits for `seq`.
    fn fetch_preview(
        &mut self,
        body: serde_json::Value,
        seq: u64,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.apply_preview(seq, PreviewState::Failed(api::unauthorized_message().into()));
            cx.notify();
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            if delay_ms > 0 {
                executor.timer(Duration::from_millis(delay_ms)).await;
                let current = this
                    .update(cx, |this, _| {
                        this.noise
                            .form
                            .as_ref()
                            .is_some_and(|form| form.draft.seq == seq)
                    })
                    .unwrap_or(false);
                if !current {
                    return;
                }
            }
            let result = executor
                .spawn(async move { noise::fetch_preview(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = match result {
                    Ok(preview) => PreviewState::Ready(preview),
                    Err(message) => PreviewState::Failed(message),
                };
                this.apply_preview(seq, state);
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_preview(&mut self, seq: u64, state: PreviewState) {
        if let Some(pending) = self.noise.pending.as_mut().filter(|p| p.seq == seq) {
            pending.apply_preview(seq, state);
        } else if let Some(form) = self.noise.form.as_mut() {
            form.draft.apply_preview(seq, state);
        }
    }

    fn cancel_exclude(&mut self, cx: &mut Context<Self>) {
        if self.noise.pending.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn confirm_exclude(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.noise.pending.as_mut() else {
            return;
        };
        let write = match pending.confirm() {
            Ok(Some(write)) => write,
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(message) => {
                self.noise.pending = None;
                self.set_notice(message, theme().danger, cx);
                return;
            }
        };
        let label = pending_label(pending);
        self.noise.pending = None;
        match write {
            Write::Create(body) => self.run_action(
                i18n::t_fmt("noise_view.excluding", &[("label", &label)]),
                move |base, token, tls| {
                    noise::create_rule(base, token, tls, &body)
                        .map(|_| i18n::t_fmt("noise_view.excluded", &[("label", &label)]))
                        .map_err(noise::plain_error)
                },
                cx,
            ),
            Write::Enable(rule) => self.enable_rule(*rule, cx),
        }
    }

    fn toggle_pending_understood(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.noise.pending.as_mut() {
            pending.toggle_understood();
            cx.notify();
        }
    }

    /// Previews the rule as stored now, which somebody else may have changed.
    fn begin_enable(&mut self, listed: ExclusionRule, changed: bool, cx: &mut Context<Self>) {
        self.noise.preview_seq = self.noise.preview_seq.wrapping_add(1);
        let seq = self.noise.preview_seq;
        let range = self.noise.range;
        let id = listed.id.clone();
        let write = PendingWrite::Enable(Box::new(listed));
        let mut pending = match Pending::new(write, seq, range) {
            Ok((pending, _)) => pending,
            Err(message) => {
                self.transient_notice(message, theme().danger, cx);
                return;
            }
        };
        pending.changed = changed;
        self.noise.pending = Some(pending);
        self.notice = None;
        cx.notify();
        let Some(token) = self.token.clone() else {
            self.apply_preview(seq, PreviewState::Failed(api::unauthorized_message().into()));
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let rules = noise::fetch_rules(&api_base, &token, &tls, None)?;
                    let Some(rule) = rules.into_iter().find(|r| r.id == id && !r.enabled) else {
                        return Ok(None);
                    };
                    let state = match noise::preview_body(
                        &rule.all_conditions(),
                        rule.instance_id.as_deref(),
                        range,
                    )
                    .and_then(|body| noise::fetch_preview(&api_base, &token, &tls, &body))
                    {
                        Ok(preview) => PreviewState::Ready(preview),
                        Err(message) => PreviewState::Failed(message),
                    };
                    Ok::<_, String>(Some((rule, state)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let current = this.noise.pending.as_ref().is_some_and(|p| p.seq == seq);
                if !current {
                    return;
                }
                match result {
                    Ok(Some((rule, state))) => {
                        if let Some(pending) = this.noise.pending.as_mut() {
                            pending.apply_stored(seq, rule, state);
                        }
                    }
                    Ok(None) => {
                        this.noise.pending = None;
                        this.set_notice(
                            i18n::t("noise_view.rule_gone_or_enabled"),
                            theme().warn,
                            cx,
                        );
                        this.refresh_noise(cx);
                    }
                    Err(message) => {
                        this.noise.pending = None;
                        this.set_notice(message, theme().danger, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Enables the previewed rule unless it changed in between, in which case
    /// it is previewed again.
    fn enable_rule(&mut self, previewed: ExclusionRule, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        let seq = self.noise.preview_seq;
        let label = short_rule(&previewed);
        self.set_notice(
            i18n::t_fmt("noise_view.activating_rule", &[("label", &label)]),
            theme().accent,
            cx,
        );
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let rules = noise::fetch_rules(&api_base, &token, &tls, None)?;
                    let stored = rules.into_iter().find(|r| r.id == previewed.id);
                    let outcome = noise::recheck(&previewed, stored.as_ref());
                    if outcome == Recheck::Same {
                        noise::set_enabled(&api_base, &token, &tls, &previewed.id, true)?;
                    }
                    Ok::<_, String>((outcome, stored))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((Recheck::Same, _)) => this.set_notice(
                        i18n::t_fmt("noise_view.rule_enabled", &[("label", &label)]),
                        theme().success,
                        cx,
                    ),
                    Ok((Recheck::Changed, Some(stored))) => {
                        // Not over a newer question or another view.
                        if this.noise.preview_seq == seq && this.view == View::Noise {
                            this.begin_enable(stored, true, cx);
                        }
                    }
                    Ok((Recheck::AlreadyEnabled, _)) => {
                        this.set_notice(i18n::t("noise_view.rule_already_enabled"), theme().warn, cx)
                    }
                    Ok(_) => this.set_notice(i18n::t("noise_view.rule_gone"), theme().warn, cx),
                    Err(message) => {
                        this.set_notice(noise::plain_error(message), theme().danger, cx)
                    }
                }
                this.refresh_noise(cx);
            });
        })
        .detach();
    }

    /// From the one-click confirmation to the form, to add more criteria.
    fn refine_exclude(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.noise.pending.take() else {
            return;
        };
        if !matches!(pending.write, PendingWrite::Exclude { .. }) {
            cx.notify();
            return;
        }
        let instance = pending.instance().map(str::to_string);
        let mut draft = Draft::new(
            &pending.conditions(),
            self.noise_scopes(instance.as_deref()),
            instance.as_deref(),
        );
        draft.add_condition();
        self.show_noise_form(draft, cx);
    }

    /// "Excluir…" on an incident; its events can be older than the view's
    /// window, so the preview looks at 30 days.
    pub(super) fn exclude_choices(
        &mut self,
        choices: &[(&'static str, String, bool)],
        instance: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut draft = Draft::from_choices(
            choices,
            self.noise_scopes(instance.as_deref()),
            instance.as_deref(),
        );
        draft.range = Some(DashRange::Last30d);
        draft.unscoped_incident = instance.is_none();
        self.set_view(View::Noise, cx);
        self.show_noise_form(draft, cx);
    }

    /// "Excluir…" on an event: the form opens with the event's values.
    pub(super) fn exclude_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let draft = Draft::from_event(
            &noise::event_values(event),
            self.noise_scopes(Some(&event.instance_id)),
            Some(&event.instance_id),
        );
        self.set_view(View::Noise, cx);
        self.show_noise_form(draft, cx);
    }

    pub(super) fn exclude_expanded_event(&mut self, cx: &mut Context<Self>) {
        let Some(event) = self.snapshot.as_ref().and_then(|snapshot| {
            let id = self.expanded_event.as_ref()?;
            snapshot.events.items.iter().find(|event| &event.id == id)
        }) else {
            return;
        };
        let event = event.clone();
        self.exclude_event(&event, cx);
    }

    // ---- rules ---------------------------------------------------------

    /// Disabling only narrows what is hidden and goes straight; enabling
    /// shows the preview and its warnings first.
    fn toggle_noise_rule(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(rule) = self
            .noise
            .rules
            .as_ref()
            .and_then(|rules| rules.get(index))
            .cloned()
        else {
            return;
        };
        if !rule.enabled {
            self.begin_enable(rule, false, cx);
            return;
        }
        self.noise.pending = None;
        let (id, label) = (rule.id.clone(), short_rule(&rule));
        self.run_action(
            i18n::t_fmt("noise_view.updating_rule", &[("label", &label)]),
            move |base, token, tls| {
                noise::set_enabled(base, token, tls, &id, false)
                    .map(|_| i18n::t_fmt("noise_view.rule_disabled", &[("label", &label)]))
            },
            cx,
        );
    }

    fn delete_noise_rule(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some((id, pattern)) = self
            .noise
            .rules
            .as_ref()
            .and_then(|rules| rules.get(index))
            .map(|rule| (rule.id.clone(), short_rule(rule)))
        else {
            return;
        };
        self.noise.sel_rule = index;
        if self.noise.confirm_delete.as_deref() != Some(id.as_str()) {
            self.noise.confirm_delete = Some(id);
            self.set_notice(
                i18n::t_fmt("noise_view.confirm_delete", &[("pattern", &pattern)]),
                theme().warn,
                cx,
            );
            return;
        }
        self.noise.confirm_delete = None;
        self.run_action(
            i18n::t_fmt("noise_view.deleting_rule", &[("pattern", &pattern)]),
            move |base, token, tls| {
                noise::delete_rule(base, token, tls, &id)
                    .map(|_| i18n::t_fmt("noise_view.rule_deleted", &[("pattern", &pattern)]))
            },
            cx,
        );
    }

    // ---- rule form -----------------------------------------------------

    fn noise_scopes(&self, current: Option<&str>) -> Vec<String> {
        let mut scopes = vec![noise::all_instances().to_string()];
        if let Some(snapshot) = &self.snapshot {
            scopes.extend(snapshot.instances.iter().map(|i| i.id.clone()));
        }
        let current = scope_text(current).to_string();
        if !scopes.contains(&current) {
            scopes.push(current);
        }
        scopes
    }

    fn show_noise_form(&mut self, draft: Draft, cx: &mut Context<Self>) {
        self.noise.pending = None;
        self.noise.form = Some(RuleForm {
            draft,
            scroll: ScrollHandle::new(),
            submitting: false,
            error: None,
        });
        self.notice = None;
        self.dropdown.close();
        self.schedule_form_preview(cx);
        cx.notify();
    }

    pub(super) fn open_noise_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let scope = self.noise.scope.clone();
        let draft = Draft::new(&[], self.noise_scopes(scope.as_deref()), scope.as_deref());
        self.show_noise_form(draft, cx);
    }

    fn edit_noise_rule(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(draft) = self
            .noise
            .rules
            .as_ref()
            .and_then(|rules| rules.get(index))
            .map(Draft::edit)
        else {
            return;
        };
        self.noise.sel_rule = index;
        self.show_noise_form(draft, cx);
    }

    fn close_noise_form(&mut self, cx: &mut Context<Self>) {
        if self.noise.form.as_ref().is_some_and(|f| !f.submitting) {
            self.dropdown.close();
            self.noise.form = None;
            cx.notify();
        }
    }

    /// Debounced preview of the rule being written.
    fn schedule_form_preview(&mut self, cx: &mut Context<Self>) {
        self.noise.preview_seq = self.noise.preview_seq.wrapping_add(1);
        let seq = self.noise.preview_seq;
        let range = self.noise.range;
        let Some(form) = self.noise.form.as_mut() else {
            return;
        };
        if let Some(body) = form.draft.request_preview(seq, range) {
            self.fetch_preview(body, seq, PREVIEW_DEBOUNCE.as_millis() as u64, cx);
        }
        cx.notify();
    }

    pub(super) fn noise_form_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        let Some(rule_form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
            return;
        };
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let row = rule_form.draft.form.active / 2;
        if primary && !alt {
            match key.as_str() {
                "e" => {
                    rule_form.draft.toggle_understood();
                    cx.notify();
                    return;
                }
                "n" => return self.add_noise_condition(cx),
                "d" => return self.remove_noise_condition(row, cx),
                "t" => return self.toggle_noise_tick(row, cx),
                _ => {}
            }
        }
        if matches!(
            key.as_str(),
            "pageup" | "page_up" | "pagedown" | "page_down"
        ) {
            let step = if key.contains("down") { -200.0 } else { 200.0 };
            let mut offset = rule_form.scroll.offset();
            offset.y = (offset.y + px(step)).min(px(0.0));
            rule_form.scroll.set_offset(offset);
            cx.notify();
            return;
        }
        let outcome = rule_form
            .draft
            .form
            .handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            });
        self.after_noise_form_input(outcome, cx);
    }

    fn add_noise_condition(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
            return;
        };
        self.dropdown.close();
        form.draft.add_condition();
        form.scroll.scroll_to_item(form.draft.len() - 1);
        form.error = None;
        self.schedule_form_preview(cx);
    }

    fn remove_noise_condition(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
            return;
        };
        self.dropdown.close();
        form.draft.remove_condition(row);
        form.error = None;
        self.schedule_form_preview(cx);
    }

    fn toggle_noise_tick(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
            return;
        };
        form.draft.toggle_tick(row);
        form.error = None;
        self.schedule_form_preview(cx);
    }

    pub(super) fn after_noise_form_input(&mut self, outcome: KeyOutcome, cx: &mut Context<Self>) {
        match outcome {
            KeyOutcome::Ignored => {}
            KeyOutcome::Cancel => self.close_noise_form(cx),
            KeyOutcome::Submit => self.submit_noise_form(cx),
            KeyOutcome::Moved => {
                if let Some(form) = self.noise.form.as_ref() {
                    let (active, rows) = (form.draft.form.active, form.draft.len());
                    // Children: the conditions, the add button, scope, note.
                    let child = if active < rows * 2 {
                        active / 2
                    } else {
                        active - rows + 1
                    };
                    form.scroll.scroll_to_item(child);
                }
                cx.notify();
            }
            KeyOutcome::Edited => {
                let note = self
                    .noise
                    .form
                    .as_ref()
                    .is_some_and(|f| f.draft.form.active == f.draft.len() * 2 + 1);
                if let Some(form) = self.noise.form.as_mut() {
                    form.error = None;
                }
                if !note {
                    self.schedule_form_preview(cx);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn noise_form_click(&mut self, index: usize, cx: &mut Context<Self>) {
        let is_choice = {
            let Some(rule_form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
                return;
            };
            rule_form.draft.form.set_active(index);
            rule_form.error = None;
            rule_form
                .draft
                .form
                .fields
                .get(index)
                .is_some_and(|field| field.is_choice())
        };
        if is_choice {
            self.toggle_picker(Picker::NoiseFormChoice(index), cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn submit_noise_form(&mut self, cx: &mut Context<Self>) {
        let Some(rule_form) = self.noise.form.as_mut().filter(|f| !f.submitting) else {
            return;
        };
        rule_form.error = None;
        let body = match rule_form.draft.save() {
            Ok(Some(body)) => body,
            // The button and the box already say what is missing.
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(message) => {
                rule_form.error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            rule_form.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let editing = rule_form.draft.editing.clone();
        let action = if editing.is_some() {
            i18n::t("noise_view.rule_saved")
        } else {
            i18n::t("noise_view.rule_created")
        };
        let done = i18n::t_fmt(
            "noise_view.form_saved",
            &[
                ("action", action),
                (
                    "rule",
                    &noise::read_back(&rule_form.draft.conditions().unwrap_or_default()),
                ),
            ],
        );
        rule_form.submitting = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    match editing {
                        Some(id) => noise::update_rule(&api_base, &token, &tls, &id, &body),
                        None => noise::create_rule(&api_base, &token, &tls, &body),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.noise.form = None;
                    this.set_notice(done, theme().success, cx);
                    this.refresh_noise(cx);
                }
                Err(message) => {
                    if let Some(form) = this.noise.form.as_mut() {
                        form.submitting = false;
                        form.error = Some(noise::plain_error(message));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_noise(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let _ = now;
        if let Some(form) = &self.noise.form {
            return self.render_noise_form(form, cx);
        }
        let scope_label = scope_text(self.noise.scope.as_deref()).to_string();
        let mut range_buttons = div().flex().items_center().gap(px(4.0));
        for range in DashRange::NOISE {
            let active = self.noise.range == range;
            range_buttons = range_buttons.child(
                div()
                    .id(SharedString::from(format!("noise-range-{}", range.key())))
                    .flex()
                    .items_center()
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg3
                    }))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(rgb(if active { theme().text } else { theme().muted }))
                    .child(range.key())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_noise_range(range, cx)))
                    .hover(|style| {
                        style
                            .bg(rgb(theme().selection))
                            .border_color(rgb(theme().sel_bar))
                    }),
            );
        }
        let suggestion_count = self
            .noise
            .suggestions
            .as_ref()
            .map(|suggestions| {
                noise::FIELDS
                    .iter()
                    .map(|(field, _)| suggestions.rows(field).len())
                    .sum::<usize>()
            })
            .unwrap_or(0);
        let rules_count = self.noise.rules.as_ref().map_or(0, Vec::len);
        let controls = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.render_filter_control(
                        "noise-scope",
                        i18n::t("noise_view.scope_filter"),
                        scope_label.clone(),
                        Picker::NoiseInstance,
                        self.noise.scope.is_some(),
                        cx,
                    ))
                    .child(range_buttons)
                    .child(self.noise_pane_tab(
                        "noise-pane-suggestions",
                        i18n::t_fmt(
                            "noise_view.tab_suggestions",
                            &[("count", &suggestion_count.to_string())],
                        ),
                        NoisePane::Suggestions,
                        cx,
                    ))
                    .child(self.noise_pane_tab(
                        "noise-pane-rules",
                        i18n::t_fmt(
                            "noise_view.tab_rules",
                            &[("count", &rules_count.to_string())],
                        ),
                        NoisePane::Rules,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        gated_button(
                            self.can_mutate(),
                            "noise-new-rule",
                            i18n::t("noise_view.new_rule"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_noise_form(cx))),
                    )
                    .child(
                        action_button(
                            "noise-refresh",
                            if self.noise.loading {
                                i18n::t("noise_view.refreshing")
                            } else {
                                i18n::t("noise_view.refresh")
                            },
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_noise(cx))),
                    ),
            );
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(view_header_fitted(
                i18n::t("noise_view.title"),
                i18n::t_fmt(
                    "noise_view.subtitle",
                    &[
                        ("scope", &scope_label),
                        ("range", self.noise.range.key()),
                        ("rules", &rules_count.to_string()),
                    ],
                ),
                i18n::t("noise_view.hint"),
            ))
            .child(controls)
            .child(
                div()
                    .pb(px(6.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("noise_view.note")),
            );
        let error = self
            .noise
            .error
            .clone()
            .or_else(|| self.startup_error.clone());
        let loaded = match self.noise.pane {
            NoisePane::Suggestions => self.noise.suggestions.is_some(),
            NoisePane::Rules => self.noise.rules.is_some(),
        };
        if !loaded {
            root = match error {
                Some(error) => root.child(render_error_state(&error)),
                None => root.child(render_loading_state(&self.api_base)),
            };
            return root.child(self.render_noise_footer());
        }
        if let Some(error) = error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt("noise_view.stale_error", &[("error", &error)])),
            );
        }
        let content = match self.noise.pane {
            NoisePane::Suggestions => self.render_suggestions(cx),
            NoisePane::Rules => self.render_noise_rules(cx).into_any_element(),
        };
        root.child(content).child(self.render_noise_footer())
    }

    fn render_noise_footer(&self) -> Div {
        let text = self
            .noise
            .overview
            .as_ref()
            .map(noise::overview_summary)
            .unwrap_or_else(|| i18n::t("noise_view.overview_unavailable").to_string());
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .text_size(px(10.5))
            .text_color(rgb(theme().muted))
            .child(div().size(px(6.0)).rounded_full().bg(rgb(theme().success)))
            .child(text)
    }

    fn noise_pane_tab(
        &self,
        id: &'static str,
        label: String,
        pane: NoisePane,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.noise.pane == pane;
        div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .h(px(26.0))
            .px(px(10.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg3
            }))
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if active { theme().text } else { theme().muted }))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.set_noise_pane(pane, cx)))
            .hover(|style| {
                style
                    .bg(rgb(theme().selection))
                    .border_color(rgb(theme().sel_bar))
            })
            .into_any_element()
    }

    fn render_suggestions(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(suggestions) = &self.noise.suggestions else {
            return div().into_any_element();
        };
        if suggestions.total == 0 {
            return empty_state(
                i18n::t("noise_view.no_events_title"),
                i18n::t("noise_view.no_events_help"),
            )
            .into_any_element();
        }
        let selected_field = self.noise.selected_field_key();
        let field_focused = self.noise.focus == NoiseFocus::Fields;
        let values_focused = self.noise.focus == NoiseFocus::Values;
        let mut fields: Vec<AnyElement> = Vec::new();
        for (index, (field, _)) in noise::FIELDS.iter().enumerate() {
            let label = noise::field_label(field);
            let selected = index == self.noise.selected_field;
            let count = self.noise.field_count(field);
            let focused = selected && field_focused;
            let row = div()
                .id(SharedString::from(format!("noise-field-{field}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(7.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(if focused {
                    theme().sel_bar
                } else if selected {
                    theme().accent_soft
                } else {
                    theme().bg
                }))
                .bg(rgb(if selected {
                    theme().selection
                } else {
                    theme().bg
                }))
                .cursor_pointer()
                .text_size(px(11.0))
                .text_color(rgb(if selected || focused {
                    theme().text
                } else if count == 0 {
                    theme().faint
                } else {
                    theme().muted
                }))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(10.5))
                        .text_color(rgb(if selected {
                            theme().accent
                        } else {
                            theme().faint
                        }))
                        .child(format::format_count(count as i64)),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.noise.pane = NoisePane::Suggestions;
                    this.noise.focus = NoiseFocus::Fields;
                    this.noise.selected_field = index;
                    this.noise.sel_value = 0;
                    this.noise.confirm_delete = None;
                    cx.notify();
                }));
            fields.push(row.into_any_element());
        }
        let left = div()
            .id("noise-fields-scroll")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(196.0))
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.noise.scroll_fields)
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(6.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().accent))
                            .child(i18n::t("noise_view.fields_header")),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t_fmt(
                                "noise_view.fields_count",
                                &[("count", &noise::FIELDS.len().to_string())],
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .p(px(4.0))
                    .children(fields),
            );

        let filter_box = input_box(
            "noise-value-filter",
            "/",
            self.noise.filter_focused,
            self.text_field(
                FieldId::NoiseValueFilter,
                i18n::t("noise_view.filter_placeholder"),
                cx,
            ),
        )
        .w(px(210.0))
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.noise.filter_focused = true;
            this.noise.focus = NoiseFocus::Values;
            this.dropdown.close();
            cx.notify();
        }));

        let filtered = self.noise.filtered_values();
        let total = self.noise.field_total(selected_field);
        let max = filtered.iter().map(|row| row.count).max().unwrap_or(0);
        let mut value_rows: Vec<AnyElement> = Vec::new();
        if filtered.is_empty() {
            value_rows.push(
                div()
                    .py(px(8.0))
                    .px(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .child(if self.noise.filter.trim().is_empty() {
                        i18n::t("noise_view.no_values_range")
                    } else {
                        i18n::t("noise_view.no_values_filter")
                    })
                    .into_any_element(),
            );
        }
        for (index, row) in filtered.iter().enumerate() {
            let selected = index == self.noise.sel_value;
            let focused = selected && values_focused;
            let fraction = noise::bar_fraction(row.count, max);
            let field = selected_field;
            let value = row.value.clone();
            let excluded = row.excluded;
            let action = gated_button(
                self.can_mutate() && !excluded,
                SharedString::from(format!("noise-exclude-{field}-{index}")),
                if excluded {
                    i18n::t("noise_view.excluded_tag")
                } else {
                    i18n::t("noise_view.exclude_button")
                },
                if excluded {
                    theme().success
                } else {
                    theme().warn
                },
            );
            let action = if excluded {
                action
            } else {
                action.on_click(cx.listener(move |this, _, _, cx| {
                    this.noise.pane = NoisePane::Suggestions;
                    this.noise.focus = NoiseFocus::Values;
                    this.noise.selected_field = noise::FIELDS
                        .iter()
                        .position(|(key, _)| *key == field)
                        .unwrap_or(0);
                    this.noise.sel_value = index;
                    this.start_exclude_value(field, value.clone(), false, cx);
                }))
            };
            let bar = div()
                .flex_none()
                .w(px(90.0))
                .h(px(6.0))
                .rounded_sm()
                .bg(rgb(theme().line))
                .child(div().h(px(6.0)).w(px(90.0 * fraction)).rounded_sm().bg(rgb(
                    if row.excluded {
                        theme().faint
                    } else {
                        theme().accent
                    },
                )));
            let row_element = div()
                .id(SharedString::from(format!("noise-value-{field}-{index}")))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .px(px(7.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(if focused {
                    theme().sel_bar
                } else if selected {
                    theme().accent_soft
                } else {
                    theme().bg
                }))
                .bg(rgb(if selected {
                    theme().selection
                } else {
                    theme().bg
                }))
                .cursor_pointer()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgb(if excluded {
                                    theme().faint
                                } else {
                                    theme().text
                                }))
                                .child(row.value.clone()),
                        )
                        .children(excluded.then(|| {
                            div()
                                .flex_none()
                                .px(px(5.0))
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(theme().success))
                                .text_size(px(9.5))
                                .text_color(rgb(theme().success))
                                .child(i18n::t("noise_view.excluded_tag"))
                        })),
                )
                .child(bar)
                .child(
                    div()
                        .flex_none()
                        .w(px(112.0))
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .child(noise::value_stats_label(row.count, total)),
                )
                .child(div().flex_none().child(action))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.noise.pane = NoisePane::Suggestions;
                    this.noise.focus = NoiseFocus::Values;
                    this.noise.selected_field = noise::FIELDS
                        .iter()
                        .position(|(key, _)| *key == field)
                        .unwrap_or(0);
                    this.noise.sel_value = index;
                    cx.notify();
                }));
            value_rows.push(row_element.into_any_element());
        }
        let right = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme().accent))
                                    .child(noise::field_label(selected_field).to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme().faint))
                                    .child(i18n::t_fmt(
                                        "noise_view.values_count",
                                        &[("count", &filtered.len().to_string())],
                                    )),
                            ),
                    )
                    .child(filter_box),
            )
            .child(
                div()
                    .id("noise-values-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.noise.scroll_values)
                    .p(px(4.0))
                    .gap(px(1.0))
                    .children(value_rows),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(8.0))
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn render_noise_rules(&self, cx: &mut Context<Self>) -> Div {
        let rules = self.noise.rules.as_deref().unwrap_or(&[]);
        let in_pane = self.noise.pane == NoisePane::Rules;
        let mut rows: Vec<AnyElement> = Vec::new();
        if rules.is_empty() {
            rows.push(
                empty_state(
                    i18n::t("noise_view.no_rules_title"),
                    i18n::t("noise_view.no_rules_help"),
                )
                .into_any_element(),
            );
        }
        for (index, rule) in rules.iter().enumerate() {
            let selected = in_pane && index == self.noise.sel_rule;
            rows.push(self.render_noise_rule_row(index, rule, selected, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(table_head(&[(
                i18n::t("noise_view.rules_header"),
                None,
            )]))
            .child(
                div()
                    .id("noise-rules-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.noise.scroll_rules)
                    .children(rows),
            )
    }

    fn render_noise_rule_row(
        &self,
        index: usize,
        rule: &ExclusionRule,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let confirming = self.noise.confirm_delete.as_deref() == Some(rule.id.as_str());
        let (state_label, state_color) = if rule.enabled {
            (i18n::t("noise_view.rule_enabled_state"), theme().success)
        } else {
            (i18n::t("noise_view.rule_disabled_state"), theme().faint)
        };
        let text_color = if rule.enabled {
            theme().text
        } else {
            theme().faint
        };
        let chips = rule.all_conditions().into_iter().enumerate().map(|(i, c)| {
            let and = if i == 0 {
                ""
            } else {
                i18n::t("noise_view.and_prefix")
            };
            div()
                .max_w_full()
                .px(px(6.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().line2))
                .whitespace_normal()
                .text_size(px(11.0))
                .text_color(rgb(text_color))
                .child(format!("{and}{}", noise::condition_text(&c)))
        });
        let mut meta = vec![rule.scope_label()];
        if !rule.note.is_empty() {
            meta.push(rule.note.clone());
        }
        meta.push(rule.history_line());
        let select = div()
            .id(SharedString::from(format!("noise-rule-{index}")))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .py(px(5.0))
            .px(px(6.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.noise.pane = NoisePane::Rules;
                this.noise.sel_rule = index;
                cx.notify();
            }))
            .child(div().flex().flex_wrap().gap(px(4.0)).children(chips))
            .child(
                div()
                    .whitespace_normal()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(meta.join(" · ")),
            );
        div()
            .id(SharedString::from(format!("noise-rule-row-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .border_b_1()
            .border_color(rgb(theme().line))
            .cursor_pointer()
            .bg(rgb(if selected {
                theme().selection
            } else {
                theme().bg
            }))
            .child(row_gutter(selected))
            .child(select)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(4.0))
                    .px(px(4.0))
                    .child(
                        gated_button(
                            self.can_mutate(),
                            SharedString::from(format!("noise-edit-{index}")),
                            i18n::t("noise_view.edit_button"),
                            theme().text,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_noise_rule(index, cx);
                        })),
                    )
                    .child(
                        gated_button(
                            self.can_mutate(),
                            SharedString::from(format!("noise-toggle-{index}")),
                            state_label,
                            state_color,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.noise.sel_rule = index;
                            this.toggle_noise_rule(index, cx);
                        })),
                    )
                    .child(
                        gated_button(
                            self.can_mutate(),
                            SharedString::from(format!("noise-delete-{index}")),
                            if confirming {
                                i18n::t("noise_view.confirm_button")
                            } else {
                                i18n::t("noise_view.delete_button")
                            },
                            if confirming {
                                theme().danger
                            } else {
                                theme().muted
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.delete_noise_rule(index, cx);
                        })),
                    ),
            )
            .into_any_element()
    }

    /// A choice of the rule form, with the shared dropdown.
    fn render_noise_choice(&self, draft: &Draft, index: usize, cx: &mut Context<Self>) -> Div {
        let picker = Picker::NoiseFormChoice(index);
        let open = self.dropdown.is_open_for(picker);
        let active = draft.form.active == index;
        let value = draft.form.value(index).to_string();
        // A fixed value is plain text: it takes no focus and offers nothing.
        if draft.form.fields.get(index).is_some_and(|f| f.is_fixed()) {
            return div()
                .h(px(26.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(div().min_w_0().truncate().child(value));
        }
        let control = div()
            .id(SharedString::from(format!("noise-form-choice-{index}")))
            .flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .h(px(26.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if open || active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if open || active {
                theme().selection
            } else {
                theme().bg2
            }))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(rgb(theme().text))
            .child(div().flex_1().min_w_0().truncate().child(value))
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .text_color(rgb(theme().faint))
                    .child(dropdown::CHEVRON),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.noise_form_click(index, cx);
            }));
        let mut cell = div().relative().child(control);
        if open {
            let options = self.picker_options(picker);
            let current = self.picker_current_value(picker);
            let panel = self.render_dropdown_panel(picker, options, &current, cx);
            cell = cell.child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(0.0), px(30.0)))
                    .snap_to_window_with_margin(px(4.0))
                    .child(panel),
            ));
        }
        cell
    }

    /// A text field of the rule form, drawn like the search box.
    fn render_noise_input(
        &self,
        draft: &Draft,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hint = draft
            .form
            .fields
            .get(index)
            .map(|field| field.hint.clone())
            .unwrap_or_default();
        let field = self.text_field(FieldId::Noise(index), hint, cx);
        input_box(
            format!("noise-form-field-{index}"),
            "›",
            draft.form.active == index,
            field,
        )
        .flex_1()
        .min_w_0()
        .on_click(cx.listener(move |this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.noise_form_click(index, cx);
        }))
    }

    fn render_noise_form(&self, rule_form: &RuleForm, cx: &mut Context<Self>) -> Div {
        let draft = &rule_form.draft;
        let rows = draft.len();
        let ticks = (0..rows).any(|row| draft.tick(row).is_some());
        let line = |text: String, color: u32| {
            div()
                .whitespace_normal()
                .text_size(px(11.0))
                .text_color(rgb(color))
                .child(text)
        };
        let row_box = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .py(px(2.0))
        };
        let label = |text: &'static str| {
            div()
                .flex_none()
                .w(px(130.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(text)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        for row in 0..rows {
            let mut element = row_box();
            if ticks {
                let (mark, color) = match draft.tick(row) {
                    Some(false) => (i18n::t("noise_view.tick_no"), theme().faint),
                    _ => (i18n::t("noise_view.tick_yes"), theme().success),
                };
                element = element.child(
                    action_button(format!("noise-form-tick-{row}"), mark, color)
                        .w(px(48.0))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_noise_tick(row, cx)),
                        ),
                );
            }
            element = element
                .child(
                    self.render_noise_choice(draft, row * 2, cx)
                        .flex_none()
                        .w(px(130.0)),
                )
                .child(self.render_noise_input(draft, row * 2 + 1, cx));
            if rows > 1 {
                element = element.child(
                    action_button(
                        format!("noise-form-remove-{row}"),
                        i18n::t("noise_view.remove_condition"),
                        theme().muted,
                    )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.remove_noise_condition(row, cx)),
                        ),
                );
            }
            children.push(element.into_any_element());
        }
        children.push(
            row_box()
                .child(
                    action_button(
                        "noise-form-add",
                        i18n::t("noise_view.add_condition"),
                        theme().text,
                    )
                        .on_click(cx.listener(|this, _, _, cx| this.add_noise_condition(cx))),
                )
                .child(line(
                    if ticks {
                        i18n::t("noise_view.form_hint_ticks").to_string()
                    } else {
                        i18n::t("noise_view.form_hint").to_string()
                    },
                    theme().faint,
                ))
                .into_any_element(),
        );
        let scope = self.render_noise_choice(draft, rows * 2, cx).w(px(260.0));
        let unscoped = draft.unscoped_incident && draft.instance().is_none();
        children.push(
            row_box()
                .child(label(i18n::t("noise_view.scope_label")))
                .child(scope)
                .children(unscoped.then(|| {
                    line(
                        i18n::t("noise_view.unscoped_warning").to_string(),
                        theme().warn,
                    )
                }))
                .into_any_element(),
        );
        children.push(
            row_box()
                .child(label(i18n::t("noise_view.note_label")))
                .child(self.render_noise_input(draft, rows * 2 + 1, cx))
                .into_any_element(),
        );

        let mut preview = div().flex().flex_col().flex_none().gap(px(2.0)).pt(px(8.0));
        match draft.conditions() {
            Ok(conditions) => {
                preview = preview.child(line(
                    i18n::t_fmt(
                        "noise_view.will_exclude",
                        &[("rule", &noise::read_back(&conditions))],
                    ),
                    theme().text,
                ));
            }
            Err(message) => preview = preview.child(line(message, theme().faint)),
        }
        match &draft.preview {
            None => {}
            Some(PreviewState::Loading) => {
                preview = preview.child(line(
                    i18n::t("noise_view.checking").to_string(),
                    theme().accent,
                ));
            }
            Some(PreviewState::Failed(message)) => {
                preview = preview.child(line(noise::plain_error(message.clone()), theme().danger));
            }
            Some(PreviewState::Ready(ready)) => {
                for count in &ready.conditions {
                    let condition = Condition {
                        field: count.field.clone(),
                        pattern: count.pattern.clone(),
                    };
                    preview = preview.child(line(
                        i18n::t_fmt(
                            "noise_view.condition_events",
                            &[
                                ("condition", &noise::condition_text(&condition)),
                                ("events", &format::format_count(count.matched)),
                            ],
                        ),
                        theme().muted,
                    ));
                }
                if let Some(partial) = ready.partial_line() {
                    preview = preview.child(line(partial, theme().warn));
                }
                preview = preview.child(line(
                    i18n::t_fmt("noise_view.all_together", &[("line", &ready.line())]),
                    if ready.matched > 0 {
                        theme().warn
                    } else {
                        theme().muted
                    },
                ));
                for notice in ready.notices() {
                    preview = preview.child(line(format!("⚠ {notice}"), theme().warn));
                }
                let samples = ready.samples_line(3);
                if !samples.is_empty() {
                    preview = preview.child(line(samples, theme().muted));
                }
                if !ready.events.is_empty() {
                    preview = preview.child(line(
                        i18n::t("noise_view.last_events").to_string(),
                        theme().faint,
                    ));
                }
                for event in &ready.events {
                    preview = preview.child(line(event.line(), theme().muted));
                }
            }
        }
        children.push(preview.into_any_element());

        let status = if rule_form.submitting {
            Some((i18n::t("noise_view.saving").to_string(), theme().accent))
        } else {
            rule_form.error.clone().map(|error| (error, theme().danger))
        };
        // What has to be accepted, always on screen beside its box.
        let confirm = draft.acknowledgement().map(|label| {
            let notices = match &draft.preview {
                Some(PreviewState::Ready(ready)) => ready.notices(),
                _ => vec![noise::unknown_effect().to_string()],
            };
            let mark = if draft.understood { "☑" } else { "☐" };
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(3.0))
                .child(
                    div()
                        .id("noise-form-confirm")
                        .flex()
                        .flex_col()
                        .max_h(px(90.0))
                        .overflow_y_scroll()
                        .children(
                            notices
                                .into_iter()
                                .map(|notice| line(format!("⚠ {notice}"), theme().warn)),
                        ),
                )
                .child(
                    div().flex().child(
                        action_button(
                            "noise-form-understood",
                            format!("{mark} {label} (Ctrl+E)"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(form) = this.noise.form.as_mut() {
                                form.draft.toggle_understood();
                                cx.notify();
                            }
                        })),
                    ),
                )
        });
        let ready = draft.ready() && draft.conditions().is_ok();
        let save_label = if draft.checking() && draft.conditions().is_ok() {
            i18n::t("noise_view.checking")
        } else if draft.acknowledgement().is_some() {
            i18n::t("noise_view.save_anyway")
        } else if draft.editing.is_some() {
            i18n::t("noise_view.save_changes")
        } else {
            i18n::t("noise_view.create_rule")
        };
        let title = if draft.editing.is_some() {
            i18n::t("noise_view.form_title_edit")
        } else {
            i18n::t("noise_view.form_title_new")
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_w(px(860.0))
            .child(view_header_fitted(
                title,
                i18n::t("noise_view.form_subtitle").to_string(),
                i18n::t("noise_view.form_hint_bar"),
            ))
            .child(div().flex_none().pb(px(4.0)).child(line(
                i18n::t("noise_view.form_warning").to_string(),
                theme().warn,
            )))
            .child(
                div()
                    .id("noise-form-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&rule_form.scroll)
                    .children(children),
            )
            .children(status.map(|(text, color)| line(text, color).flex_none().pt(px(4.0))))
            .children(confirm)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .py(px(6.0))
                    .child(
                        gated_button(ready, "noise-form-save", save_label, theme().success)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_noise_form(cx))),
                    )
                    .child(
                        action_button(
                            "noise-form-cancel",
                            i18n::t("noise_view.cancel"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_noise_form(cx))),
                    )
                    .child(line(
                        i18n::t_fmt(
                            "noise_view.preview_range",
                            &[("range", draft.range.unwrap_or(self.noise.range).key())],
                        ),
                        theme().faint,
                    )),
            )
    }

    /// The confirm line shown in the notice area while a write waits.
    pub(super) fn render_pending_exclude(&self, cx: &mut Context<Self>) -> Option<Div> {
        let pending = self.noise.pending.as_ref()?;
        let enabling = matches!(pending.write, PendingWrite::Enable(_));
        let (impact, color, notices) = match &pending.preview {
            PreviewState::Loading => (
                i18n::t("noise_view.checking_impact").to_string(),
                theme().accent,
                Vec::new(),
            ),
            PreviewState::Failed(message) => (
                i18n::t_fmt("noise_view.preview_error", &[("message", message)]),
                theme().warn,
                Vec::new(),
            ),
            PreviewState::Ready(preview) => (preview.line(), theme().warn, preview.notices()),
        };
        let acknowledgement = pending.acknowledgement();
        let checking = matches!(pending.preview, PreviewState::Loading);
        let button = match (enabling, acknowledgement.is_some()) {
            _ if checking => i18n::t("noise_view.checking"),
            (false, false) => i18n::t("noise_view.confirm"),
            (false, true) => i18n::t("noise_view.exclude_anyway"),
            (true, false) => i18n::t("noise_view.enable"),
            (true, true) => i18n::t("noise_view.enable_anyway"),
        };
        let what = match &pending.write {
            PendingWrite::Exclude { field, value, .. } => i18n::t_fmt(
                "noise_view.exclude_what",
                &[("field", noise::field_label(field)), ("value", value)],
            ),
            PendingWrite::Enable(rule) => i18n::t_fmt(
                "noise_view.enable_what",
                &[("rule", &short_rule(rule))],
            ),
        };
        let forge = pending.conditions().iter().any(|c| c.field == "host_name");
        let warning = |text: String| {
            div()
                .whitespace_normal()
                .text_color(rgb(theme().warn))
                .child(text)
        };
        let mut buttons = div().flex().flex_wrap().items_center().gap(px(8.0)).child(
            gated_button(
                pending.ready(),
                "noise-confirm-exclude",
                button,
                theme().success,
            )
            .on_click(cx.listener(|this, _, _, cx| this.confirm_exclude(cx))),
        );
        if let Some(label) = acknowledgement {
            let mark = if pending.understood { "☑" } else { "☐" };
            buttons = buttons.child(
                action_button(
                    "noise-pending-understood",
                    i18n::t_fmt(
                        "noise_view.ack_button",
                        &[("mark", mark), ("label", &label)],
                    ),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_pending_understood(cx))),
            );
        }
        let partial = match &pending.preview {
            PreviewState::Ready(preview) => preview.partial_line(),
            _ => None,
        };
        if !enabling {
            buttons = buttons.child(
                action_button(
                    "noise-refine-exclude",
                    i18n::t("noise_view.refine"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.refine_exclude(cx))),
            );
        }
        buttons = buttons.child(
            action_button(
                "noise-cancel-exclude",
                i18n::t("noise_view.cancel"),
                theme().muted,
            )
                .on_click(cx.listener(|this, _, _, cx| this.cancel_exclude(cx))),
        );
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(2.0))
                .px(px(16.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .text_size(px(11.0))
                .child(div().whitespace_normal().text_color(rgb(color)).child(
                    i18n::t_fmt(
                        "noise_view.pending_summary",
                        &[
                            ("what", &what),
                            ("scope", scope_text(pending.instance())),
                            ("impact", &impact),
                        ],
                    ),
                ))
                .children(forge.then(|| {
                    warning(i18n::t("noise_view.host_name_warning").to_string())
                }))
                .children(
                    notices
                        .into_iter()
                        .map(|notice| warning(format!("⚠ {notice}"))),
                )
                .children(partial.map(warning))
                .children(
                    matches!(pending.preview, PreviewState::Failed(_))
                        .then(|| warning(noise::unknown_effect().to_string())),
                )
                .children(pending.changed.then(|| {
                    warning(i18n::t("noise_view.rule_changed").to_string())
                }))
                .child(buttons),
        )
    }
}

/// Tab / Shift+Tab order of the two suggestion sub-panes and the rules pane.
fn next_noise_focus(
    pane: NoisePane,
    focus: NoiseFocus,
    backwards: bool,
) -> (NoisePane, NoiseFocus) {
    match (pane, focus, backwards) {
        (NoisePane::Suggestions, NoiseFocus::Fields, false) => {
            (NoisePane::Suggestions, NoiseFocus::Values)
        }
        (NoisePane::Suggestions, NoiseFocus::Values, false) => {
            (NoisePane::Rules, NoiseFocus::Fields)
        }
        (NoisePane::Rules, _, false) => (NoisePane::Suggestions, NoiseFocus::Fields),
        (NoisePane::Suggestions, NoiseFocus::Fields, true) => {
            (NoisePane::Rules, NoiseFocus::Fields)
        }
        (NoisePane::Suggestions, NoiseFocus::Values, true) => {
            (NoisePane::Suggestions, NoiseFocus::Fields)
        }
        (NoisePane::Rules, _, true) => (NoisePane::Suggestions, NoiseFocus::Values),
    }
}

fn step_clamped(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        0
    } else if delta < 0 {
        current.saturating_sub(1).min(len - 1)
    } else {
        (current + 1).min(len - 1)
    }
}

impl ControlPlane {
    /// Editable rows of a [`MiniForm`] (the script options form).
    pub(super) fn render_mini_fields(
        &self,
        form: &MiniForm,
        id_prefix: &'static str,
        label_width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, field) in form.fields.iter().enumerate() {
            let active = index == form.active;
            let cursor = if active { "▏" } else { "" };
            let picker = Picker::ScriptFormChoice(index);
            let is_choice = field.is_choice();
            let open = is_choice && self.dropdown.is_open_for(picker);
            let mut row = div()
                .id(SharedString::from(format!("{id_prefix}-{index}")))
                .flex()
                .items_center()
                .h(px(30.0))
                .border_b_1()
                .border_color(rgb(theme().line))
                .bg(rgb(if active {
                    theme().selection
                } else {
                    theme().bg
                }))
                .cursor_pointer()
                .child(
                    div()
                        .flex_none()
                        .w(px(W_BAR))
                        .h(px(29.0))
                        .bg(rgb(if active { theme().sel_bar } else { theme().bg })),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(label_width))
                        .px(px(10.0))
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(rgb(if active { theme().text } else { theme().muted }))
                        .child(field.label.clone()),
                );
            if is_choice {
                let control = div()
                    .id(SharedString::from(format!("{id_prefix}-choice-{index}")))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .h(px(26.0))
                    .px(px(8.0))
                    .border_1()
                    .border_color(rgb(if open || active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .rounded_sm()
                    .bg(rgb(if open { theme().selection } else { theme().bg2 }))
                    .text_size(px(12.0))
                    .text_color(rgb(if active || open {
                        theme().text
                    } else {
                        theme().muted
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("{}{cursor}", field.value)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(if open { theme().accent } else { theme().faint }))
                            .child(dropdown::CHEVRON),
                    )
                    .hover(|style| {
                        style
                            .bg(rgb(theme().hover))
                            .border_color(rgb(theme().sel_bar))
                    });
                let mut value_cell = div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(30.0))
                    .items_center()
                    .pr(px(8.0))
                    .child(control);
                if open {
                    let options = self.picker_options(picker);
                    let current = self.picker_current_value(picker);
                    let panel = self.render_dropdown_panel(picker, options, &current, cx);
                    value_cell = value_cell.child(deferred(
                        anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .position(point(px(0.0), px(30.0)))
                            .snap_to_window_with_margin(px(4.0))
                            .child(panel),
                    ));
                }
                row = row.child(value_cell);
            } else {
                row = row.child(
                    self.text_field(FieldId::Script(index), field.hint.clone(), cx)
                        .text_size(px(12.0))
                        .text_color(rgb(theme().text)),
                );
            }
            row = row.on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.scripts_form_click(index, cx);
            }));
            if !active && !open {
                row = row.hover(|style| style.bg(rgb(theme().hover)));
            }
            rows.push(row.into_any_element());
        }
        div().flex().flex_col().children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_clamps_at_both_ends() {
        assert_eq!(step_clamped(0, -1, 3), 0);
        assert_eq!(step_clamped(0, 1, 3), 1);
        assert_eq!(step_clamped(2, 1, 3), 2);
        assert_eq!(step_clamped(2, -1, 3), 1);
        assert_eq!(step_clamped(0, 1, 0), 0);
    }

    #[test]
    fn scope_text_names_all_instances() {
        assert_eq!(scope_text(None), "todas las instancias");
        assert_eq!(scope_text(Some("sql-01")), "sql-01");
    }

    #[test]
    fn noise_range_cycle_stays_within_supported_ranges() {
        assert_eq!(next_noise_range(DashRange::Last24h), DashRange::Last7d);
        assert_eq!(next_noise_range(DashRange::Last7d), DashRange::Last30d);
        assert_eq!(next_noise_range(DashRange::Last30d), DashRange::Last24h);
        assert_eq!(next_noise_range(DashRange::All), DashRange::Last24h);
        assert!(!DashRange::NOISE.contains(&DashRange::All));
    }

    #[test]
    fn state_filters_values_and_clamps_two_pane_selection() {
        let mut state = NoiseState::new();
        state.suggestions = Some(
            noise::parse_suggestions(
                br#"{"range":"24h","total":9,"fields":{
                "action":[{"value":"X","count":1}],
                "principal":[{"value":"sa","count":5},{"value":"b","count":2}]}}"#,
            )
            .unwrap(),
        );
        assert_eq!(state.selected_field_key(), "principal");
        let values: Vec<&str> = state
            .filtered_values()
            .iter()
            .map(|row| row.value.as_str())
            .collect();
        assert_eq!(values, ["sa", "b"]);
        state.filter = "B".into();
        state.value_filter_changed();
        let values: Vec<&str> = state
            .filtered_values()
            .iter()
            .map(|row| row.value.as_str())
            .collect();
        assert_eq!(values, ["b"]);
        state.sel_value = 10;
        state.clamp();
        assert_eq!(state.sel_value, 0);
        state.filter.clear();
        state.selected_field = noise::FIELDS.len() + 3;
        state.clamp();
        assert_eq!(state.selected_field, noise::FIELDS.len() - 1);
        assert_eq!(state.field_count("action"), 1);
        assert_eq!(state.field_count("database"), 0);
        state.selected_field = 0;
        assert!(state.selected_value().is_some());
        assert_eq!(
            next_noise_focus(NoisePane::Suggestions, NoiseFocus::Fields, false),
            (NoisePane::Suggestions, NoiseFocus::Values)
        );
        assert_eq!(
            next_noise_focus(NoisePane::Suggestions, NoiseFocus::Values, false),
            (NoisePane::Rules, NoiseFocus::Fields)
        );
        assert_eq!(
            next_noise_focus(NoisePane::Rules, NoiseFocus::Fields, false),
            (NoisePane::Suggestions, NoiseFocus::Fields)
        );
        assert_eq!(
            next_noise_focus(NoisePane::Rules, NoiseFocus::Fields, true),
            (NoisePane::Suggestions, NoiseFocus::Values)
        );
        state.reset_transient();
        assert!(state.pending.is_none() && state.form.is_none());
        assert_eq!(
            state.status_line(),
            "vista: ruido · ámbito: todas · rango: 24h"
        );
    }

    #[test]
    fn overview_footer_reports_active_rules_hidden_events_alarms_and_partial() {
        let overview = noise::ExclusionOverview {
            range: "24h".into(),
            active_rules: 1,
            hidden_events: 240,
            affected_alarms: 2,
            partial: true,
            covered_from: Some("2026-01-01T00:00:00Z".into()),
        };
        let line = noise::overview_summary(&overview);
        assert!(line.contains("1 reglas activas"), "{line}");
        assert!(line.contains("240 eventos ocultos en 24h"), "{line}");
        assert!(line.contains("2 alarmas afectadas"), "{line}");
        assert!(
            line.contains("parcial desde 2026-01-01 00:00:00 UTC"),
            "{line}"
        );
    }
}
