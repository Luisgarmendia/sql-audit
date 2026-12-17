//! Ajustes → "Correo (SMTP)": keyboard routing, the blocking load / save /
//! test calls and the section rendering. State and rules live in
//! `crate::smtp` (pure, unit tested).

use super::*;
use crate::smtp::KeyAction;

/// Position of the SMTP section among the children of the Settings scroll
/// body (theme, storage and retention come first; see `render_settings`).
const SECTION_CHILD: usize = 3;
const INPUT_WIDTH: f32 = 320.0;
const RECIPIENT_WIDTH: f32 = 230.0;

/// Options of the "Seguridad (TLS)" dropdown, in their natural order.
pub(super) fn tls_picker_options() -> Vec<PickerOption> {
    smtp::TLS_MODES
        .iter()
        .map(|mode| PickerOption {
            value: PickerValue::SmtpTls(mode.to_string()),
            label: mode.to_string(),
        })
        .collect()
}

impl ControlPlane {
    /// Loads the saved SMTP settings (Settings view open / refresh). Unsaved
    /// edits in the form are kept; see `SmtpForm::apply_loaded`.
    pub(super) fn refresh_smtp(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || !auth::can_mutate(self.session.as_ref()) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.smtp.start_load() else {
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { smtp::fetch(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.smtp.finish_load(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    /// `c` on the Settings view: moves the keyboard into the SMTP form.
    pub(super) fn focus_smtp(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        // The section is only on screen once the storage block has loaded too.
        if self.smtp.settings.is_none() || self.storage.is_none() {
            self.transient_notice(
                "La configuración SMTP aún no está cargada · r reintenta",
                theme().warn,
                cx,
            );
            return;
        }
        self.ldap.blur();
        self.retention_focused = false;
        self.smtp.focus(smtp::HOST);
        self.scroll[View::Settings.index()]
            .scroll_to_item(SECTION_CHILD + usize::from(self.storage_error.is_some()));
        cx.notify();
    }

    fn smtp_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.ldap.blur();
        self.smtp.focus(index);
        if index == smtp::TLS {
            self.toggle_picker(Picker::SmtpTls, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn smtp_choose_tls(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.smtp.choose_tls(value) {
            self.retention_focused = false;
        }
        cx.notify();
    }

    /// Key press while the SMTP form owns the keyboard, so the global
    /// shortcuts (`q`, `r`, digits…) never fire while typing.
    pub(super) fn smtp_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke {
            modifiers,
            key,
            key_char,
            ..
        } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let action = self.smtp.handle_key(
            key,
            key_char.as_deref(),
            modifiers.shift,
            primary,
            alt,
            || cx.read_from_clipboard().and_then(|item| item.text()),
        );
        match action {
            KeyAction::Ignored => {}
            KeyAction::Changed => cx.notify(),
            KeyAction::Save => self.smtp_save(cx),
            KeyAction::Test => self.smtp_test(cx),
        }
    }

    fn smtp_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.smtp.set_error(api::UNAUTHORIZED_MESSAGE);
            cx.notify();
            return;
        };
        let Some(body) = self.smtp.begin_save() else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { smtp::update(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.smtp.finish_save(result) {
                    let text = this
                        .smtp
                        .message
                        .as_ref()
                        .map(|message| message.text.clone())
                        .unwrap_or_default();
                    this.transient_notice(text, theme().success, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn smtp_test(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.smtp.set_error(api::UNAUTHORIZED_MESSAGE);
            cx.notify();
            return;
        };
        let Some(body) = self.smtp.begin_test() else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { smtp::send_test(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.smtp.finish_test(result);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_smtp_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.smtp;
        let hint = if state.loading {
            "actualizando…"
        } else {
            "servidor de correo de las notificaciones de alarmas"
        };
        let section = dash_section(&smtp::SECTION_TITLE.to_uppercase(), hint.to_string());
        let note = div()
            .pt(px(6.0))
            .text_size(px(10.5))
            .text_color(rgb(theme().faint))
            .whitespace_normal()
            .child(smtp::NOTE);
        let Some(settings) = &state.settings else {
            let (text, color) = match &state.load_error {
                Some(error) => (
                    format!("No se pudo cargar la configuración SMTP: {error} · r reintenta"),
                    theme().danger,
                ),
                None => ("Cargando configuración SMTP…".to_string(), theme().muted),
            };
            return section
                .child(
                    div()
                        .py(px(6.0))
                        .text_size(px(11.0))
                        .text_color(rgb(color))
                        .whitespace_normal()
                        .child(text),
                )
                .child(note);
        };

        let status_color = if settings.configured() {
            theme().success
        } else {
            theme().muted
        };
        let mut section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(220.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child("Estado"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(status_color))
                        .child(settings.status_label()),
                ),
        );
        if let Some(error) = &state.load_error {
            section = section.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(format!(
                        "Error al actualizar — mostrando los últimos datos: {error}"
                    )),
            );
        }
        for index in [
            smtp::HOST,
            smtp::PORT,
            smtp::USER,
            smtp::PASSWORD,
            smtp::FROM,
        ] {
            let mut row = self
                .smtp_row(index)
                .child(self.smtp_input(index, INPUT_WIDTH, cx));
            if index == smtp::PASSWORD && state.password_configured() {
                row = row.child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().success))
                        .child("(configurada)"),
                );
            }
            section = section.child(row);
        }
        section = section.child(self.smtp_row(smtp::TLS).child(self.render_smtp_tls(cx)));

        let recipient_active = state.focused && state.form.active == smtp::TO;
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(6.0))
                .child(
                    action_button(
                        "smtp-save",
                        if state.saving {
                            "Guardando…"
                        } else {
                            "Guardar"
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.smtp_save(cx))),
                )
                .child(
                    div()
                        .flex_none()
                        .pl(px(12.0))
                        .text_size(px(11.0))
                        .text_color(rgb(if recipient_active {
                            theme().text
                        } else {
                            theme().muted
                        }))
                        .child(state.form.fields[smtp::TO].label.clone()),
                )
                .child(self.smtp_input(smtp::TO, RECIPIENT_WIDTH, cx))
                .child(
                    action_button(
                        "smtp-test",
                        if state.testing {
                            "Enviando…"
                        } else {
                            "Probar envío"
                        },
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.smtp_test(cx))),
                ),
        );
        if let Some(message) = &state.message {
            section = section.child(
                div()
                    .pt(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(if message.ok {
                        theme().success
                    } else {
                        theme().danger
                    }))
                    .whitespace_normal()
                    .child(message.text.clone()),
            );
        }
        section.child(note)
    }

    fn smtp_row(&self, index: usize) -> Div {
        let active = self.smtp.focused && self.smtp.form.active == index;
        div().flex().items_center().gap(px(12.0)).child(
            div()
                .flex_none()
                .w(px(220.0))
                .text_size(px(11.0))
                .text_color(rgb(if active { theme().text } else { theme().muted }))
                .child(self.smtp.form.fields[index].label.clone()),
        )
    }

    /// One single-line text box; the password is masked and never echoed.
    fn smtp_input(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.smtp;
        let active = state.focused && state.form.active == index;
        let cursor = if active { "▏" } else { "" };
        let raw = state.form.value(index);
        let (text, color) = if raw.is_empty() {
            match smtp::placeholder(index) {
                Some(hint) => (format!("{cursor}{hint}"), theme().faint),
                None => (cursor.to_string(), theme().text),
            }
        } else if index == smtp::PASSWORD {
            (
                format!("{}{cursor}", "•".repeat(raw.chars().count())),
                theme().text,
            )
        } else {
            (format!("{raw}{cursor}"), theme().text)
        };
        div()
            .id(SharedString::from(format!("smtp-field-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.0))
            .w(px(width))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg2
            }))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(rgb(color))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.smtp_click_field(index, cx);
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            })
    }

    /// "Seguridad (TLS)" combobox: click opens the anchored option list.
    fn render_smtp_tls(&self, cx: &mut Context<Self>) -> Div {
        let picker = Picker::SmtpTls;
        let open = self.dropdown.is_open_for(picker);
        let active = self.smtp.focused && self.smtp.form.active == smtp::TLS;
        let control = div()
            .id(SharedString::from(format!("smtp-field-{}", smtp::TLS)))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .h(px(30.0))
            .w(px(INPUT_WIDTH))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if open || active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if open { theme().selection } else { theme().bg2 }))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(rgb(theme().text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.smtp.tls().to_string()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .text_color(rgb(if open { theme().accent } else { theme().faint }))
                    .child(dropdown::CHEVRON),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.smtp_click_field(smtp::TLS, cx);
            }))
            .hover(|style| {
                style
                    .bg(rgb(theme().hover))
                    .border_color(rgb(theme().sel_bar))
            });
        let mut wrapper = div().relative().flex().flex_none().child(control);
        if open {
            let options = self.picker_options(picker);
            let current = self.picker_current_value(picker);
            let panel = self.render_dropdown_panel(picker, options, &current, cx);
            wrapper = wrapper.child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(0.0), px(30.0)))
                    .snap_to_window_with_margin(px(4.0))
                    .child(panel),
            ));
        }
        wrapper
    }
}
