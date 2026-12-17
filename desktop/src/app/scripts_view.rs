//! Per-instance SQL scripts center: pick a script, edit its options, generate
//! the T-SQL, then copy or save it.

use super::noise_view::FormTarget;
use super::*;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};
use crate::scripts::{self, ScriptInfo};
use crate::theme::theme;

const LIST_W: f32 = 300.0;

pub(super) struct ScriptsState {
    instance_id: String,
    catalog: Option<Vec<ScriptInfo>>,
    loading: bool,
    error: Option<String>,
    selected: usize,
    pub(super) form: MiniForm,
    pub(super) in_options: bool,
    generating: bool,
    /// Script name the output belongs to, and the text or the server error.
    pub(super) output: Option<(String, Result<String, String>)>,
    seq: u64,
    output_scroll: ScrollHandle,
}

impl ScriptsState {
    fn new(instance_id: String) -> Self {
        Self {
            instance_id,
            catalog: None,
            loading: true,
            error: None,
            selected: 0,
            form: MiniForm::default(),
            in_options: false,
            generating: false,
            output: None,
            seq: 0,
            output_scroll: ScrollHandle::new(),
        }
    }

    fn current(&self) -> Option<&ScriptInfo> {
        self.catalog.as_ref()?.get(self.selected)
    }

    /// Rebuilds the option form of the selected script with its defaults.
    fn load_selected(&mut self) {
        let fields = match self.current() {
            Some(script) => script
                .options
                .iter()
                .map(|option| {
                    let label = if option.label.is_empty() {
                        option.key.clone()
                    } else {
                        option.label.clone()
                    };
                    MiniField::text(label, option.default.clone()).with_hint(format!(
                        "{} · {}",
                        option.key,
                        if option.kind.is_empty() {
                            "texto"
                        } else {
                            &option.kind
                        }
                    ))
                })
                .collect(),
            None => Vec::new(),
        };
        self.form = MiniForm::new(fields);
        self.output = None;
        self.in_options = false;
        self.generating = false;
        self.seq = self.seq.wrapping_add(1);
    }

    fn generated_text(&self) -> Option<&str> {
        match &self.output {
            Some((_, Ok(text))) => Some(text.as_str()),
            _ => None,
        }
    }
}

impl ControlPlane {
    pub(super) fn scripts_open(&self) -> bool {
        self.scripts.is_some()
    }

    pub(super) fn open_scripts(&mut self, cx: &mut Context<Self>) {
        let Some(instance_id) = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .instances
                .get(self.selected_index())
                .map(|instance| instance.id.clone())
        }) else {
            return;
        };
        self.form = None;
        self.notice = None;
        self.dropdown.close();
        self.scripts = Some(ScriptsState::new(instance_id));
        self.load_script_catalog(cx);
        cx.notify();
    }

    fn close_scripts(&mut self, cx: &mut Context<Self>) {
        self.dropdown.close();
        if self.scripts.take().is_some() {
            cx.notify();
        }
    }

    fn load_script_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.scripts.as_mut() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            state.loading = false;
            state.error = Some(api::UNAUTHORIZED_MESSAGE.to_string());
            return;
        };
        state.loading = true;
        state.error = None;
        state.seq = state.seq.wrapping_add(1);
        let seq = state.seq;
        let instance_id = state.instance_id.clone();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { scripts::fetch_catalog(&api_base, &token, &tls, &instance_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.scripts.as_mut().filter(|s| s.seq == seq) else {
                    return;
                };
                state.loading = false;
                match result {
                    Ok(catalog) => {
                        state.catalog = Some(catalog);
                        state.selected = 0;
                        state.load_selected();
                    }
                    Err(message) => state.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_script(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(state) = self.scripts.as_mut() else {
            return;
        };
        let len = state.catalog.as_ref().map_or(0, Vec::len);
        if index >= len || (index == state.selected && state.output.is_some()) {
            return;
        }
        if index != state.selected {
            state.selected = index;
            state.load_selected();
        }
        cx.notify();
    }

    fn move_script_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(state) = self.scripts.as_ref() else {
            return;
        };
        let len = state.catalog.as_ref().map_or(0, Vec::len);
        if len == 0 {
            return;
        }
        let next = if delta < 0 {
            state.selected.saturating_sub(1)
        } else {
            (state.selected + 1).min(len - 1)
        };
        self.select_script(next, cx);
    }

    fn generate_script(&mut self, cx: &mut Context<Self>) {
        // The catalogue is readable, but `scripts/{name}` is admin only.
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.set_notice(api::UNAUTHORIZED_MESSAGE, theme().danger, cx);
            return;
        };
        let Some(state) = self.scripts.as_mut() else {
            return;
        };
        let Some(script) = state.current().cloned() else {
            return;
        };
        if state.generating {
            return;
        }
        let values: Vec<String> = state
            .form
            .fields
            .iter()
            .map(|field| field.value.clone())
            .collect();
        state.generating = true;
        state.output = None;
        state.seq = state.seq.wrapping_add(1);
        let seq = state.seq;
        let instance_id = state.instance_id.clone();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let name = script.name.clone();
            let result = executor
                .spawn(async move {
                    scripts::fetch_script(
                        &api_base,
                        &token,
                        &tls,
                        &instance_id,
                        &script.name,
                        &script.options,
                        &values,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.scripts.as_mut().filter(|s| s.seq == seq) else {
                    return;
                };
                state.generating = false;
                state.output = Some((name, result));
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_script(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self
            .scripts
            .as_ref()
            .and_then(|state| state.generated_text().map(str::to_string))
        else {
            self.transient_notice("Genera un script primero", theme().warn, cx);
            return;
        };
        self.copy_text("script SQL", text, cx);
    }

    fn save_script(&mut self, cx: &mut Context<Self>) {
        let Some((instance_id, name, text)) = self.scripts.as_ref().and_then(|state| {
            let (name, output) = state.output.as_ref()?;
            Some((
                state.instance_id.clone(),
                name.clone(),
                output.as_ref().ok()?.clone(),
            ))
        }) else {
            self.transient_notice("Genera un script primero", theme().warn, cx);
            return;
        };
        let filename = scripts::script_filename(&instance_id, &name);
        self.open_save_chooser(filename, PendingSave::Script { text }, cx);
    }

    pub(super) fn scripts_form_click(&mut self, index: usize, cx: &mut Context<Self>) {
        let is_choice = {
            let Some(state) = self.scripts.as_mut() else {
                return;
            };
            state.in_options = true;
            state.form.set_active(index);
            state
                .form
                .fields
                .get(index)
                .is_some_and(|field| field.is_choice())
        };
        if is_choice {
            self.toggle_picker(Picker::ScriptFormChoice(index), cx);
        } else {
            cx.notify();
        }
    }

    /// Keys while the scripts center is open; every key is consumed.
    pub(super) fn scripts_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke {
            modifiers,
            key,
            key_char,
            ..
        } = &event.keystroke;
        let pressed = key.as_str();
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        if primary {
            match pressed {
                "c" if !event.is_held => self.copy_script(cx),
                "s" if !event.is_held => self.save_script(cx),
                "g" if !event.is_held => self.generate_script(cx),
                _ => {}
            }
            if !(self.scripts.as_ref().is_some_and(|s| s.in_options) && pressed == "v") {
                return;
            }
        }
        let Some(state) = self.scripts.as_mut() else {
            return;
        };
        if state.in_options {
            if event.is_held && matches!(pressed, "enter" | "escape") {
                return;
            }
            let outcome = state.form.handle_key(
                pressed,
                key_char.as_deref(),
                modifiers.shift,
                primary,
                alt,
                || cx.read_from_clipboard().and_then(|item| item.text()),
            );
            match outcome {
                KeyOutcome::Cancel => {
                    state.in_options = false;
                    cx.notify();
                }
                KeyOutcome::Submit => self.generate_script(cx),
                KeyOutcome::Edited => {
                    state.output = None;
                    cx.notify();
                }
                KeyOutcome::Moved => cx.notify(),
                KeyOutcome::Ignored => {}
            }
            return;
        }
        if event.is_held && !matches!(pressed, "j" | "k" | "up" | "down") {
            return;
        }
        let has_options = state.current().is_some_and(|s| !s.options.is_empty());
        match pressed {
            "escape" | "q" => self.close_scripts(cx),
            "j" | "down" => self.move_script_selection(1, cx),
            "k" | "up" => self.move_script_selection(-1, cx),
            "tab" | "right" | "l" if has_options => {
                state.in_options = true;
                cx.notify();
            }
            "enter" | "g" => self.generate_script(cx),
            "c" => self.copy_script(cx),
            "s" => self.save_script(cx),
            "r" => self.load_script_catalog(cx),
            _ => {}
        }
    }

    pub(super) fn render_scripts(&self, cx: &mut Context<Self>) -> Div {
        let Some(state) = self.scripts.as_ref() else {
            return div();
        };
        let header = view_header(
            "SCRIPTS SQL",
            format!("instancia {}", state.instance_id),
            "j/k script · Tab opciones · Enter generar · c copiar · s guardar · Esc cerrar",
        );
        let toolbar = div().flex().items_center().gap(px(6.0)).pb(px(6.0)).child(
            action_button("scripts-close", "← Instancias (Esc)", theme().muted)
                .on_click(cx.listener(|this, _, _, cx| this.close_scripts(cx))),
        );
        let root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(toolbar);
        if state.loading {
            return root.child(
                div()
                    .py(px(24.0))
                    .text_size(px(12.0))
                    .text_color(rgb(theme().muted))
                    .child("Cargando scripts…"),
            );
        }
        if let Some(error) = &state.error {
            return root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .py(px(16.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(theme().danger))
                            .child(error.clone()),
                    )
                    .child(
                        action_button("scripts-retry", "Reintentar (r)", theme().text)
                            .w(px(80.0))
                            .on_click(cx.listener(|this, _, _, cx| this.load_script_catalog(cx))),
                    ),
            );
        }
        let Some(catalog) = state.catalog.as_ref().filter(|c| !c.is_empty()) else {
            return root.child(empty_state(
                "No hay scripts disponibles",
                "El plano de control devolvió un catálogo de scripts vacío.",
            ));
        };
        let mut list = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(LIST_W))
            .gap(px(2.0));
        for (index, script) in catalog.iter().enumerate() {
            let selected = index == state.selected;
            let item = div()
                .id(SharedString::from(format!("script-item-{index}")))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(10.0))
                .py(px(6.0))
                .border_l_2()
                .border_color(rgb(if selected {
                    theme().sel_bar
                } else {
                    theme().bg
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(state) = this.scripts.as_mut() {
                        state.in_options = false;
                    }
                    this.select_script(index, cx);
                }))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if selected {
                            theme().text
                        } else {
                            theme().muted
                        }))
                        .child(script.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .child(script.name.clone()),
                );
            list = list.child(if selected {
                item.bg(rgb(theme().selection))
            } else {
                item.hover(|style| style.bg(rgb(theme().hover)))
            });
        }
        let list = div()
            .id("scripts-list")
            .flex_none()
            .w(px(LIST_W))
            .h_full()
            .overflow_y_scroll()
            .child(list);
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(16.0))
                .child(list)
                .child(self.render_script_detail(state, cx)),
        )
    }

    fn render_script_detail(&self, state: &ScriptsState, cx: &mut Context<Self>) -> Div {
        let Some(script) = state.current() else {
            return div();
        };
        let mut detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme().text))
                    .child(script.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(script.description.clone()),
            );
        if script.options.is_empty() {
            detail = detail.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child("Este script no tiene opciones."),
            );
        } else {
            detail = detail
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .child(if state.in_options {
                            "OPCIONES · escribe para editar · Tab/↑↓ campo · Enter generar · Esc vuelve a la lista"
                        } else {
                            "OPCIONES · haz clic en un campo o pulsa Tab para editar · vacío usa el valor predeterminado del servidor"
                        }),
                )
                .child(self.render_mini_fields(
                    &state.form,
                    "script-option",
                    FormTarget::Script,
                    300.0,
                    cx,
                ));
        }
        let can_use = state.generated_text().is_some();
        let mut buttons = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                action_button(
                    "script-generate",
                    if state.generating {
                        "Generando…"
                    } else {
                        "Generar (Enter)"
                    },
                    theme().success,
                )
                .on_click(cx.listener(|this, _, _, cx| this.generate_script(cx))),
            )
            .child(
                action_button(
                    "script-copy",
                    "Copiar (c)",
                    if can_use { theme().text } else { theme().faint },
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_script(cx))),
            )
            .child(
                action_button(
                    "script-save",
                    "Guardar .sql (s)",
                    if can_use { theme().text } else { theme().faint },
                )
                .on_click(cx.listener(|this, _, _, cx| this.save_script(cx))),
            );
        if can_use {
            buttons = buttons.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(scripts::script_filename(&state.instance_id, &script.name)),
            );
        }
        detail = detail.child(buttons);
        for warning in scripts::warnings(&script.name, state.generated_text()) {
            detail = detail.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(format!("⚠ {warning}")),
            );
        }
        match &state.output {
            Some((name, Err(message))) if *name == script.name => {
                detail = detail.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme().danger))
                        .whitespace_normal()
                        .child(message.clone()),
                );
            }
            Some((name, Ok(text))) if *name == script.name => {
                detail = detail.child(
                    div()
                        .id("script-output")
                        .flex_1()
                        .min_h(px(120.0))
                        .overflow_y_scroll()
                        .track_scroll(&state.output_scroll)
                        .bg(rgb(theme().bg))
                        .border_1()
                        .border_color(rgb(theme().line))
                        .rounded_sm()
                        .p(px(8.0))
                        .font_family(MONO)
                        .text_size(px(11.0))
                        .text_color(rgb(theme().detail_text))
                        .child(text.clone()),
                );
            }
            _ if state.generating => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().accent))
                        .child("Generando…"),
                );
            }
            _ => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().faint))
                        .child("Pulsa Generar para renderizar el T-SQL de esta instancia."),
                );
            }
        }
        detail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<ScriptInfo> {
        scripts::parse_catalog(
            br#"[{"name":"database-spec","title":"T","description":"d","options":[
                {"key":"databases","label":"Databases (required)","type":"list","default":""},
                {"key":"schema","label":"Schema","type":"string","default":"dbo"}]},
                {"name":"verify","title":"V","description":"d"}]"#,
        )
        .unwrap()
    }

    #[test]
    fn selecting_a_script_prefills_defaults_and_clears_output() {
        let mut state = ScriptsState::new("sql-01".into());
        state.catalog = Some(catalog());
        state.load_selected();
        assert_eq!(state.form.fields.len(), 2);
        assert_eq!(state.form.value(0), "");
        assert_eq!(state.form.value(1), "dbo");
        assert_eq!(state.form.fields[0].label, "Databases (required)");
        state.output = Some(("database-spec".into(), Ok("SELECT 1".into())));
        assert_eq!(state.generated_text(), Some("SELECT 1"));
        state.selected = 1;
        state.load_selected();
        assert!(state.form.fields.is_empty());
        assert_eq!(state.generated_text(), None);
    }

    #[test]
    fn server_errors_are_not_generated_text() {
        let mut state = ScriptsState::new("sql-01".into());
        state.output = Some(("x".into(), Err("databases is required".into())));
        assert_eq!(state.generated_text(), None);
    }
}
