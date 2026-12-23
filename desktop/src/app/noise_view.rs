//! Noise / Exclusions view: ranked suggestions, rule list and the new-rule form.

use super::*;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};
use crate::noise::{self, ExclusionRule, Preview, Suggestion, Suggestions};
use crate::theme::theme;

const ALL_INSTANCES: &str = "todas las instancias";
const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(400);
const BAR_W: f32 = 120.0;
const FORM_FIELD: usize = 0;
const FORM_PATTERN: usize = 1;
const FORM_SCOPE: usize = 2;
const FORM_NOTE: usize = 3;

fn next_noise_range(range: DashRange) -> DashRange {
    match range {
        DashRange::Last24h => DashRange::Last7d,
        DashRange::Last7d => DashRange::Last30d,
        DashRange::Last30d | DashRange::All => DashRange::Last24h,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum NoisePane {
    #[default]
    Suggestions,
    Rules,
}

/// Which mini form a mouse click on a field row refers to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormTarget {
    Noise,
    Script,
}

pub(super) enum PreviewState {
    Loading,
    Ready(Preview),
    Failed(String),
}

struct PendingExclude {
    field: &'static str,
    value: String,
    pattern: String,
    instance: Option<String>,
    preview: PreviewState,
    seq: u64,
}

pub(super) struct RuleForm {
    pub(super) form: MiniForm,
    preview: Option<PreviewState>,
    seq: u64,
    pub(super) submitting: bool,
    pub(super) error: Option<String>,
}

pub(super) struct NoiseState {
    scope: Option<String>,
    range: DashRange,
    pane: NoisePane,
    suggestions: Option<Suggestions>,
    rules: Option<Vec<ExclusionRule>>,
    loading: bool,
    error: Option<String>,
    generation: u64,
    preview_seq: u64,
    sel_suggestion: usize,
    sel_rule: usize,
    pending: Option<PendingExclude>,
    confirm_delete: Option<String>,
    pub(super) form: Option<RuleForm>,
    scroll_suggestions: ScrollHandle,
    scroll_rules: ScrollHandle,
}

impl NoiseState {
    pub(super) fn new() -> Self {
        Self {
            scope: None,
            range: DashRange::default(),
            pane: NoisePane::default(),
            suggestions: None,
            rules: None,
            loading: false,
            error: None,
            generation: 0,
            preview_seq: 0,
            sel_suggestion: 0,
            sel_rule: 0,
            pending: None,
            confirm_delete: None,
            form: None,
            scroll_suggestions: ScrollHandle::new(),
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
    }

    pub(super) fn status_line(&self) -> String {
        format!(
            "vista: ruido · ámbito: {} · rango: {}",
            self.scope.as_deref().unwrap_or("todas"),
            self.range.key()
        )
    }

    fn flat(&self) -> Vec<(&'static str, &Suggestion)> {
        let mut out = Vec::new();
        if let Some(suggestions) = &self.suggestions {
            for (field, _) in noise::FIELDS {
                for row in suggestions.rows(field) {
                    out.push((field, row));
                }
            }
        }
        out
    }

    fn clamp(&mut self) {
        let suggestions = self.flat().len();
        self.sel_suggestion = self.sel_suggestion.min(suggestions.saturating_sub(1));
        let rules = self.rules.as_ref().map_or(0, Vec::len);
        self.sel_rule = self.sel_rule.min(rules.saturating_sub(1));
    }
}

fn scope_text(instance: Option<&str>) -> &str {
    instance.unwrap_or(ALL_INSTANCES)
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
            let (suggestions, rules) = executor
                .spawn(async move {
                    (
                        noise::fetch_suggestions(&api_base, &token, &tls, scope.as_deref(), range),
                        noise::fetch_rules(&api_base, &token, &tls, scope.as_deref()),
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
        self.noise.sel_suggestion = 0;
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
        self.noise.pending = None;
        self.refresh_noise(cx);
    }

    fn set_noise_pane(&mut self, pane: NoisePane, cx: &mut Context<Self>) {
        self.noise.pane = pane;
        self.noise.confirm_delete = None;
        cx.notify();
    }

    fn move_noise_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        match self.noise.pane {
            NoisePane::Suggestions => {
                let counts = self.suggestion_counts();
                let len = self.noise.flat().len();
                if len == 0 {
                    return;
                }
                let next = step(self.noise.sel_suggestion, delta, len);
                self.noise.sel_suggestion = next;
                self.noise
                    .scroll_suggestions
                    .scroll_to_item(noise::suggestion_child_index(&counts, next));
            }
            NoisePane::Rules => {
                let len = self.noise.rules.as_ref().map_or(0, Vec::len);
                if len == 0 {
                    return;
                }
                let next = step(self.noise.sel_rule, delta, len);
                self.noise.sel_rule = next;
                self.noise.confirm_delete = None;
                self.noise.scroll_rules.scroll_to_item(next);
            }
        }
        cx.notify();
    }

    fn suggestion_counts(&self) -> Vec<usize> {
        match &self.noise.suggestions {
            Some(suggestions) => noise::FIELDS
                .iter()
                .map(|(field, _)| suggestions.rows(field).len())
                .collect(),
            None => Vec::new(),
        }
    }

    /// Normal (no form open) key handling of the Noise view. Returns whether
    /// the key was consumed; unhandled keys fall through to the global ones.
    pub(super) fn noise_key(&mut self, pressed: &str, cx: &mut Context<Self>) -> bool {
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
        let suggestions = self.noise.pane == NoisePane::Suggestions;
        match pressed {
            "i" => self.toggle_picker(Picker::NoiseInstance, cx),
            "t" => {
                let next = next_noise_range(self.noise.range);
                self.set_noise_range(next, cx);
            }
            "n" => self.open_noise_form(cx),
            "tab" => {
                let pane = if suggestions {
                    NoisePane::Rules
                } else {
                    NoisePane::Suggestions
                };
                self.set_noise_pane(pane, cx);
            }
            "j" | "down" => self.move_noise_selection(1, cx),
            "k" | "up" => self.move_noise_selection(-1, cx),
            "enter" | "x" if suggestions => self.start_exclude(self.noise.sel_suggestion, cx),
            "enter" | "e" if !suggestions => self.toggle_noise_rule(self.noise.sel_rule, cx),
            "d" if !suggestions => self.delete_noise_rule(self.noise.sel_rule, cx),
            _ => return false,
        }
        true
    }

    // ---- exclude from a suggestion -------------------------------------

    fn start_exclude(&mut self, flat_index: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some((field, value, excluded)) = self
            .noise
            .flat()
            .get(flat_index)
            .map(|(field, row)| (*field, row.value.clone(), row.excluded))
        else {
            return;
        };
        if excluded {
            self.transient_notice(
                format!("{} «{value}» ya está excluido", noise::field_label(field)),
                theme().warn,
                cx,
            );
            return;
        }
        self.noise.sel_suggestion = flat_index;
        self.begin_exclude(field, value, cx);
    }

    /// Starts the confirmation (with its impact preview) to exclude one exact
    /// value of `field`, from a suggestion row or from an incident group.
    pub(super) fn begin_exclude(
        &mut self,
        field: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let pattern = noise::exact_pattern(&value);
        let instance = self.noise.scope.clone();
        let body = match noise::preview_body(field, &pattern, instance.as_deref(), self.noise.range)
        {
            Ok(body) => body,
            Err(message) => {
                self.transient_notice(message, theme().danger, cx);
                return;
            }
        };
        self.noise.preview_seq = self.noise.preview_seq.wrapping_add(1);
        let seq = self.noise.preview_seq;
        self.noise.pending = Some(PendingExclude {
            field,
            value,
            pattern,
            instance,
            preview: PreviewState::Loading,
            seq,
        });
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
            self.apply_preview(seq, PreviewState::Failed(api::UNAUTHORIZED_MESSAGE.into()));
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
                        this.noise.form.as_ref().is_some_and(|form| form.seq == seq)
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
            pending.preview = state;
        } else if let Some(form) = self.noise.form.as_mut().filter(|f| f.seq == seq) {
            form.preview = Some(state);
        }
    }

    fn cancel_exclude(&mut self, cx: &mut Context<Self>) {
        if self.noise.pending.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn confirm_exclude(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.noise.pending.as_ref() else {
            return;
        };
        if matches!(pending.preview, PreviewState::Loading) {
            return;
        }
        let body = match noise::create_body(
            pending.instance.as_deref(),
            pending.field,
            &pending.pattern,
            "",
        ) {
            Ok(body) => body,
            Err(message) => {
                self.noise.pending = None;
                self.set_notice(message, theme().danger, cx);
                return;
            }
        };
        let label = format!(
            "{} «{}» ({})",
            noise::field_label(pending.field),
            pending.value,
            scope_text(pending.instance.as_deref())
        );
        self.noise.pending = None;
        self.run_action(
            format!("Excluyendo {label}…"),
            move |base, token, tls| {
                noise::create_rule(base, token, tls, &body)
                    .map(|_| format!("Excluido {label} · se aplica en ~60 s"))
            },
            cx,
        );
    }

    // ---- rules ---------------------------------------------------------

    fn toggle_noise_rule(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((id, pattern, enabled)) = self
            .noise
            .rules
            .as_ref()
            .and_then(|rules| rules.get(index))
            .map(|rule| (rule.id.clone(), rule.pattern.clone(), !rule.enabled))
        else {
            return;
        };
        let state = if enabled {
            "habilitada"
        } else {
            "deshabilitada"
        };
        self.run_action(
            format!("Actualizando regla {pattern}…"),
            move |base, token, tls| {
                noise::set_enabled(base, token, tls, &id, enabled)
                    .map(|_| format!("Regla {pattern} {state}"))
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
            .map(|rule| (rule.id.clone(), rule.pattern.clone()))
        else {
            return;
        };
        self.noise.sel_rule = index;
        if self.noise.confirm_delete.as_deref() != Some(id.as_str()) {
            self.noise.confirm_delete = Some(id);
            self.set_notice(
                format!("Pulsa d o Enter de nuevo, o haz clic en eliminar otra vez, para borrar la regla {pattern} · cualquier otra tecla cancela"),
                theme().warn,
                cx,
            );
            return;
        }
        self.noise.confirm_delete = None;
        self.run_action(
            format!("Eliminando regla {pattern}…"),
            move |base, token, tls| {
                noise::delete_rule(base, token, tls, &id)
                    .map(|_| format!("Regla {pattern} eliminada"))
            },
            cx,
        );
    }

    // ---- new rule form -------------------------------------------------

    pub(super) fn open_noise_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let mut scopes = vec![ALL_INSTANCES.to_string()];
        if let Some(snapshot) = &self.snapshot {
            scopes.extend(snapshot.instances.iter().map(|i| i.id.clone()));
        }
        let current = scope_text(self.noise.scope.as_deref()).to_string();
        if !scopes.contains(&current) {
            scopes.push(current.clone());
        }
        let fields: Vec<String> = noise::FIELDS.iter().map(|(f, _)| f.to_string()).collect();
        let mut form = MiniForm::new(vec![
            MiniField::choice("Campo", "principal", fields),
            MiniField::text("Patrón *", "")
                .with_hint("* cualquier secuencia de caracteres · ? un carácter"),
            MiniField::choice("Ámbito", &current, scopes),
            MiniField::text("Nota", "").with_hint("opcional"),
        ]);
        form.set_active(FORM_PATTERN);
        self.noise.form = Some(RuleForm {
            form,
            preview: None,
            seq: 0,
            submitting: false,
            error: None,
        });
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    fn close_noise_form(&mut self, cx: &mut Context<Self>) {
        if self.noise.form.as_ref().is_some_and(|f| !f.submitting) {
            self.dropdown.close();
            self.noise.form = None;
            cx.notify();
        }
    }

    fn form_scope(form: &MiniForm) -> Option<String> {
        let value = form.value(FORM_SCOPE);
        (value != ALL_INSTANCES).then(|| value.to_string())
    }

    /// Debounced preview of the form's pattern ("matches N of M in 24h").
    fn schedule_form_preview(&mut self, cx: &mut Context<Self>) {
        self.noise.preview_seq = self.noise.preview_seq.wrapping_add(1);
        let seq = self.noise.preview_seq;
        let range = self.noise.range;
        let Some(form) = self.noise.form.as_mut() else {
            return;
        };
        form.seq = seq;
        let scope = Self::form_scope(&form.form);
        match noise::preview_body(
            form.form.value(FORM_FIELD),
            form.form.value(FORM_PATTERN),
            scope.as_deref(),
            range,
        ) {
            Ok(body) => {
                form.preview = Some(PreviewState::Loading);
                cx.notify();
                self.fetch_preview(body, seq, PREVIEW_DEBOUNCE.as_millis() as u64, cx);
            }
            Err(_) => {
                form.preview = None;
                cx.notify();
            }
        }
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
        let outcome = rule_form
            .form
            .handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            });
        self.after_noise_form_input(outcome, cx);
    }

    pub(super) fn after_noise_form_input(&mut self, outcome: KeyOutcome, cx: &mut Context<Self>) {
        match outcome {
            KeyOutcome::Ignored => {}
            KeyOutcome::Cancel => self.close_noise_form(cx),
            KeyOutcome::Submit => self.submit_noise_form(cx),
            KeyOutcome::Moved => cx.notify(),
            KeyOutcome::Edited => {
                let active = self.noise.form.as_ref().map(|f| f.form.active);
                if let Some(form) = self.noise.form.as_mut() {
                    form.error = None;
                }
                if matches!(active, Some(FORM_FIELD | FORM_PATTERN | FORM_SCOPE)) {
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
            rule_form.form.set_active(index);
            rule_form.error = None;
            rule_form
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
        let scope = Self::form_scope(&rule_form.form);
        let field = rule_form.form.value(FORM_FIELD).to_string();
        let pattern = rule_form.form.value(FORM_PATTERN).trim().to_string();
        let body = match noise::create_body(
            scope.as_deref(),
            &field,
            &pattern,
            rule_form.form.value(FORM_NOTE),
        ) {
            Ok(body) => body,
            Err(message) => {
                rule_form.error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            rule_form.error = Some(api::UNAUTHORIZED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        rule_form.submitting = true;
        rule_form.error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { noise::create_rule(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.noise.form = None;
                    this.set_notice(
                        format!(
                            "Regla creada: {} {pattern} ({}) · se aplica en ~60 s",
                            noise::field_label(&field),
                            scope_text(scope.as_deref())
                        ),
                        theme().success,
                        cx,
                    );
                    this.refresh_noise(cx);
                }
                Err(message) => {
                    if let Some(form) = this.noise.form.as_mut() {
                        form.submitting = false;
                        form.error = Some(message);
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
                        "ámbito (i)",
                        scope_label.clone(),
                        Picker::NoiseInstance,
                        self.noise.scope.is_some(),
                        cx,
                    ))
                    .child(range_buttons)
                    .child(self.noise_pane_tab(
                        "noise-pane-suggestions",
                        "Sugerencias (Tab)",
                        NoisePane::Suggestions,
                        cx,
                    ))
                    .child(self.noise_pane_tab(
                        "noise-pane-rules",
                        "Reglas (Tab)",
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
                            "+ nueva regla (n)",
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.open_noise_form(cx))),
                    )
                    .child(
                        action_button(
                            "noise-refresh",
                            if self.noise.loading {
                                "↻ Cargando…"
                            } else {
                                "↻ Actualizar (r)"
                            },
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_noise(cx))),
                    ),
            );
        let rules_count = self.noise.rules.as_ref().map_or(0, Vec::len);
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(view_header(
                "RUIDO / EXCLUSIONES",
                format!(
                    "{scope_label} · últimas {} · {rules_count} reglas",
                    self.noise.range.key()
                ),
                "i ámbito · t rango · Tab panel · x/Enter excluir · n nueva regla · r actualizar",
            ))
            .child(controls)
            .child(
                div()
                    .pb(px(6.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child("Los agentes aplican las reglas dentro de SQL Server en ~60 s y no son retroactivas: los eventos ya almacenados permanecen en el registro de auditoría."),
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
            return match error {
                Some(error) => root.child(render_error_state(&error)),
                None => root.child(render_loading_state(&self.api_base)),
            };
        }
        if let Some(error) = error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(format!(
                        "{error} · mostrando los últimos datos cargados · r reintenta"
                    )),
            );
        }
        match self.noise.pane {
            NoisePane::Suggestions => root.child(self.render_suggestions(cx)),
            NoisePane::Rules => root.child(self.render_noise_rules(cx)),
        }
    }

    fn noise_pane_tab(
        &self,
        id: &'static str,
        label: &'static str,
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
        let in_pane = self.noise.pane == NoisePane::Suggestions;
        let mut children: Vec<AnyElement> = Vec::new();
        let mut flat = 0usize;
        if suggestions.total == 0 {
            children.push(
                empty_state(
                    "Sin eventos en este rango",
                    "Las sugerencias se obtienen de los eventos almacenados; prueba un rango mayor.",
                )
                .into_any_element(),
            );
        }
        for (field, label) in noise::FIELDS {
            let rows = suggestions.rows(field);
            let max = suggestions.max_count(field);
            children.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().accent))
                            .child(label.to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(format!("{} valores", rows.len())),
                    )
                    .into_any_element(),
            );
            if rows.is_empty() {
                children.push(
                    div()
                        .py(px(4.0))
                        .px(px(8.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().faint))
                        .child("sin valores en este rango")
                        .into_any_element(),
                );
            }
            for row in rows {
                let index = flat;
                flat += 1;
                let selected = in_pane && index == self.noise.sel_suggestion;
                children.push(self.render_suggestion_row(field, row, max, index, selected, cx));
            }
        }
        div()
            .id("noise-suggestions-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.noise.scroll_suggestions)
            .children(children)
            .into_any_element()
    }

    fn render_suggestion_row(
        &self,
        field: &'static str,
        row: &Suggestion,
        max: i64,
        index: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fraction = noise::bar_fraction(row.count, max);
        let color = if row.excluded {
            theme().faint
        } else {
            theme().accent
        };
        let bar = div()
            .flex_none()
            .w(px(BAR_W))
            .h(px(6.0))
            .rounded_sm()
            .bg(rgb(theme().line))
            .child(
                div()
                    .h(px(6.0))
                    .w(px(BAR_W * fraction))
                    .rounded_sm()
                    .bg(rgb(color)),
            );
        let action: AnyElement = if row.excluded {
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme().success))
                .child("✓ excluido")
                .into_any_element()
        } else {
            gated_button(
                self.can_mutate(),
                SharedString::from(format!("noise-exclude-{field}-{index}")),
                "Excluir",
                theme().warn,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.noise.pane = NoisePane::Suggestions;
                this.start_exclude(index, cx);
            }))
            .into_any_element()
        };
        let select = div()
            .id(SharedString::from(format!("noise-sugg-{field}-{index}")))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.noise.pane = NoisePane::Suggestions;
                this.noise.sel_suggestion = index;
                cx.notify();
            }))
            .child(cell_text(
                &row.value,
                if row.excluded {
                    theme().faint
                } else {
                    theme().text
                },
                None,
                false,
                11.0,
            ))
            .child(cell_text(
                &format::format_count(row.count),
                if row.excluded {
                    theme().faint
                } else {
                    theme().danger
                },
                Some(64.0),
                true,
                11.0,
            ))
            .child(bar);
        selectable_row(format!("noise-sugg-row-{field}-{index}"), selected)
            .child(row_bar(selected))
            .child(row_gutter(selected))
            .child(select)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .w(px(104.0))
                    .px(px(6.0))
                    .child(action),
            )
            .into_any_element()
    }

    fn render_noise_rules(&self, cx: &mut Context<Self>) -> Div {
        let rules = self.noise.rules.as_deref().unwrap_or(&[]);
        let in_pane = self.noise.pane == NoisePane::Rules;
        let mut rows: Vec<AnyElement> = Vec::new();
        if rules.is_empty() {
            rows.push(
                empty_state(
                    "Sin reglas de exclusión",
                    "Excluye un valor sugerido o haz clic en + nueva regla para escribir un patrón.",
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
            .children(noise::server_side_reminder(rules).map(|text| {
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(text)
            }))
            .child(table_head_actions(
                &[
                    ("ÁMBITO", Some(130.0)),
                    ("CAMPO", Some(100.0)),
                    ("PATRÓN", None),
                    ("APLICA EN", Some(78.0)),
                    ("NOTA", Some(160.0)),
                ],
                &[
                    ("ESTADO", actions_width(&["○ deshabilitada"])),
                    ("", actions_width(&["Eliminar (d)"])),
                ],
            ))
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
            ("● habilitada", theme().success)
        } else {
            ("○ deshabilitada", theme().faint)
        };
        let text_color = if rule.enabled {
            theme().text
        } else {
            theme().faint
        };
        let select = div()
            .id(SharedString::from(format!("noise-rule-{index}")))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.noise.pane = NoisePane::Rules;
                this.noise.sel_rule = index;
                cx.notify();
            }))
            .child(cell_text(
                &rule.scope_label(),
                theme().muted,
                Some(130.0),
                false,
                11.0,
            ))
            .child(cell_text(
                noise::field_label(&rule.field),
                theme().muted,
                Some(100.0),
                false,
                11.0,
            ))
            .child(cell_text(&rule.pattern, text_color, None, true, 11.0))
            .child(cell_text(
                noise::applied_label(rule),
                if rule.server_side {
                    theme().accent
                } else {
                    theme().faint
                },
                Some(78.0),
                rule.server_side,
                10.5,
            ))
            .child(cell_text(
                &rule.note,
                theme().faint,
                Some(160.0),
                false,
                10.5,
            ));
        selectable_row(format!("noise-rule-row-{index}"), selected)
            .child(row_bar(selected))
            .child(row_gutter(selected))
            .child(select)
            .child(
                fixed_cell(div(), actions_width(&["○ deshabilitada"]))
                    .px(px(4.0))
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
                    ),
            )
            .child(
                fixed_cell(div(), actions_width(&["Eliminar (d)"]))
                    .px(px(4.0))
                    .child(
                        gated_button(
                            self.can_mutate(),
                            SharedString::from(format!("noise-delete-{index}")),
                            if confirming {
                                "¿Confirmar?"
                            } else {
                                "Eliminar (d)"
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

    fn render_noise_form(&self, rule_form: &RuleForm, cx: &mut Context<Self>) -> Div {
        let preview = match &rule_form.preview {
            None => (
                "Escribe un patrón para ver cuántos eventos almacenados coincidirían.".to_string(),
                theme().faint,
            ),
            Some(PreviewState::Loading) => ("comprobando…".to_string(), theme().accent),
            Some(PreviewState::Failed(message)) => (message.clone(), theme().danger),
            Some(PreviewState::Ready(preview)) => {
                let samples = preview.samples_line(3);
                let line = if samples.is_empty() {
                    preview.line()
                } else {
                    format!("{} · {samples}", preview.line())
                };
                (
                    line,
                    if preview.matched > 0 {
                        theme().warn
                    } else {
                        theme().muted
                    },
                )
            }
        };
        let status = if rule_form.submitting {
            Some(("Creando regla…".to_string(), theme().accent))
        } else {
            rule_form.error.clone().map(|error| (error, theme().danger))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_w(px(760.0))
            .child(view_header(
                "NUEVA REGLA DE EXCLUSIÓN",
                "oculta un valor ruidoso del registro de auditoría".to_string(),
                "Haz clic en un campo u opción · Espacio/←/→ cambia · ↑↓ + Enter elige · Enter/clic Guardar · Esc/clic Cancelar",
            ))
            .child(self.render_mini_fields(
                &rule_form.form,
                "noise-form-field",
                FormTarget::Noise,
                220.0,
                cx,
            ))
            .child(
                div()
                    .pt(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(preview.1))
                    .child(format!(
                        "Vista previa ({}): {}",
                        self.noise.range.key(),
                        preview.0
                    )),
            )
            .children(status.map(|(text, color)| {
                div()
                    .pt(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(color))
                    .child(text)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .child(
                        action_button("noise-form-save", "Crear regla", theme().success)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_noise_form(cx))),
                    )
                    .child(
                        action_button("noise-form-cancel", "Cancelar", theme().muted)
                            .on_click(cx.listener(|this, _, _, cx| this.close_noise_form(cx))),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().faint))
                            .child("Los agentes lo aplican en ~60 s · no es retroactivo"),
                    ),
            )
    }

    /// The confirm line shown in the notice area while an exclusion waits.
    pub(super) fn render_pending_exclude(&self, cx: &mut Context<Self>) -> Option<Div> {
        let pending = self.noise.pending.as_ref()?;
        let (impact, color, ready) = match &pending.preview {
            PreviewState::Loading => ("comprobando impacto…".to_string(), theme().accent, false),
            PreviewState::Failed(message) => (
                format!("error de vista previa: {message}"),
                theme().warn,
                true,
            ),
            PreviewState::Ready(preview) => (preview.line(), theme().warn, true),
        };
        let mut confirm = action_button(
            "noise-confirm-exclude",
            "Confirmar (Enter)",
            if ready {
                theme().success
            } else {
                theme().faint
            },
        );
        if ready {
            confirm = confirm.on_click(cx.listener(|this, _, _, cx| this.confirm_exclude(cx)));
        }
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .px(px(16.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .text_size(px(11.0))
                .child(div().truncate().text_color(rgb(color)).child(format!(
                    "Excluir {} «{}» en {}: {impact}",
                    noise::field_label(pending.field),
                    pending.value,
                    scope_text(pending.instance.as_deref()),
                )))
                .child(confirm)
                .child(
                    action_button("noise-cancel-exclude", "Cancelar (Esc)", theme().muted)
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_exclude(cx))),
                ),
        )
    }
}

/// Moves `current` by `delta`, clamped to `0..len`.
fn step(current: usize, delta: isize, len: usize) -> usize {
    if delta < 0 {
        current.saturating_sub(1)
    } else {
        (current + 1).min(len - 1)
    }
}

impl ControlPlane {
    /// Editable rows of a [`MiniForm`] (shared by the rule and script forms).
    pub(super) fn render_mini_fields(
        &self,
        form: &MiniForm,
        id_prefix: &'static str,
        target: FormTarget,
        label_width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, field) in form.fields.iter().enumerate() {
            let active = index == form.active;
            let cursor = if active { "▏" } else { "" };
            let picker = match target {
                FormTarget::Noise => Picker::NoiseFormChoice(index),
                FormTarget::Script => Picker::ScriptFormChoice(index),
            };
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
                let id = match target {
                    FormTarget::Noise => FieldId::Noise(index),
                    FormTarget::Script => FieldId::Script(index),
                };
                row = row.child(
                    self.text_field(id, field.hint.clone(), cx)
                        .text_size(px(12.0))
                        .text_color(rgb(theme().text)),
                );
            }
            row = row.on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.mini_form_click(target, index, cx);
            }));
            if !active && !open {
                row = row.hover(|style| style.bg(rgb(theme().hover)));
            }
            rows.push(row.into_any_element());
        }
        div().flex().flex_col().children(rows)
    }

    fn mini_form_click(&mut self, target: FormTarget, index: usize, cx: &mut Context<Self>) {
        match target {
            FormTarget::Noise => self.noise_form_click(index, cx),
            FormTarget::Script => self.scripts_form_click(index, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_clamps_at_both_ends() {
        assert_eq!(step(0, -1, 3), 0);
        assert_eq!(step(0, 1, 3), 1);
        assert_eq!(step(2, 1, 3), 2);
        assert_eq!(step(2, -1, 3), 1);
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
    fn state_flattens_suggestions_in_field_order_and_clamps() {
        let mut state = NoiseState::new();
        state.suggestions = Some(
            noise::parse_suggestions(
                br#"{"range":"24h","total":9,"fields":{
                "action":[{"value":"X","count":1}],
                "principal":[{"value":"sa","count":5},{"value":"b","count":2}]}}"#,
            )
            .unwrap(),
        );
        let flat: Vec<(&str, &str)> = state
            .flat()
            .iter()
            .map(|(field, row)| (*field, row.value.as_str()))
            .collect();
        assert_eq!(
            flat,
            [("principal", "sa"), ("principal", "b"), ("action", "X")]
        );
        state.sel_suggestion = 10;
        state.clamp();
        assert_eq!(state.sel_suggestion, 2);
        state.reset_transient();
        assert!(state.pending.is_none() && state.form.is_none());
        assert_eq!(
            state.status_line(),
            "vista: ruido · ámbito: todas · rango: 24h"
        );
    }
}
