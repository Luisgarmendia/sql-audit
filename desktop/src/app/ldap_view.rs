//! Ajustes → "Directorio (LDAP)": keyboard routing, the blocking load / save /
//! test calls and the section rendering. State and rules live in
//! `crate::ldap` (pure, unit tested). Admin only.

use super::*;
use crate::ldap::KeyAction;

/// Position of the directory section among the children of the Settings
/// scroll body (theme, storage, retention and SMTP come first).
const SECTION_CHILD: usize = 4;
const INPUT_WIDTH: f32 = 420.0;
const TEST_WIDTH: f32 = 190.0;
const CA_MAX_LINES: usize = 8;

impl ControlPlane {
    /// Loads the saved directory settings (Settings view open / refresh).
    /// Viewers cannot read them (403), so they never ask.
    pub(super) fn refresh_ldap(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || !auth::can_mutate(self.session.as_ref()) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.ldap.start_load() else {
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { ldap::fetch(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ldap.finish_load(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    /// `l` on the Settings view: moves the keyboard into the directory form.
    pub(super) fn focus_ldap(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        if self.ldap.settings.is_none() || self.storage.is_none() {
            self.transient_notice(
                "La configuración del directorio aún no está cargada · r reintenta",
                theme().warn,
                cx,
            );
            return;
        }
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.focus(ldap::ENABLED);
        self.scroll[View::Settings.index()]
            .scroll_to_item(SECTION_CHILD + usize::from(self.storage_error.is_some()));
        cx.notify();
    }

    fn ldap_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.click(index);
        cx.notify();
    }

    /// Key press while the directory form owns the keyboard, so the global
    /// shortcuts never fire while typing.
    pub(super) fn ldap_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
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
        let action = self.ldap.handle_key(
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
            KeyAction::Save => self.ldap_save(cx),
            KeyAction::Test => self.ldap_test(cx),
        }
    }

    fn ldap_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.ldap.set_error(api::UNAUTHORIZED_MESSAGE);
            cx.notify();
            return;
        };
        let Some(mut body) = self.ldap.begin_save() else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let result = ldap::update(&api_base, &token, &tls, &body);
                    auth::wipe_passwords(&mut body);
                    result
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ldap.finish_save(result) {
                    let text = this
                        .ldap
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

    fn ldap_test(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.ldap.set_error(api::UNAUTHORIZED_MESSAGE);
            cx.notify();
            return;
        };
        let Some(mut body) = self.ldap.begin_test() else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { ldap::send_test(&api_base, &token, &tls, &mut body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ldap.finish_test(result);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_ldap_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.ldap;
        let hint = if state.loading {
            "actualizando…"
        } else {
            "inicio de sesión de usuarios con Active Directory / LDAP"
        };
        let section = dash_section(&ldap::SECTION_TITLE.to_uppercase(), hint.to_string());
        let note = div()
            .pt(px(6.0))
            .text_size(px(10.5))
            .text_color(rgb(theme().faint))
            .whitespace_normal()
            .child(ldap::NOTE);
        let Some(settings) = &state.settings else {
            let (text, color) = match &state.load_error {
                Some(error) => (
                    format!(
                        "No se pudo cargar la configuración del directorio: {error} · r reintenta"
                    ),
                    theme().danger,
                ),
                None => (
                    "Cargando configuración del directorio…".to_string(),
                    theme().muted,
                ),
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

        let status_color = if settings.enabled {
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
        for index in [ldap::ENABLED, ldap::URL, ldap::START_TLS, ldap::SKIP_VERIFY] {
            section = section.child(self.ldap_row(index, INPUT_WIDTH, cx));
            if index == ldap::SKIP_VERIFY && state.skip_verify() {
                section = section.child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().danger))
                        .whitespace_normal()
                        .child(ldap::SKIP_VERIFY_WARNING),
                );
            }
        }
        for index in [
            ldap::CA_PEM,
            ldap::BIND_DN,
            ldap::BIND_PASSWORD,
            ldap::BASE_DN,
            ldap::USER_FILTER,
            ldap::ADMIN_GROUP,
            ldap::VIEWER_GROUP,
            ldap::SESSION_HOURS,
        ] {
            let mut row = self.ldap_row(index, INPUT_WIDTH, cx);
            if index == ldap::BIND_PASSWORD && state.password_configured() {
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
        section = section.child(
            div().pt(px(6.0)).child(
                action_button(
                    "ldap-save",
                    if state.saving {
                        "Guardando…"
                    } else {
                        "Guardar"
                    },
                    theme().success,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.ldap_save(cx);
                })),
            ),
        );
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(6.0))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child("Probar inicio de sesión"),
                )
                .child(self.ldap_input(ldap::TEST_USER, TEST_WIDTH, cx))
                .child(self.ldap_input(ldap::TEST_PASSWORD, TEST_WIDTH, cx))
                .child(
                    action_button(
                        "ldap-test",
                        if state.testing {
                            "Probando…"
                        } else {
                            "Probar"
                        },
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.ldap_test(cx);
                    })),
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

    fn ldap_row(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Div {
        let active = self.ldap.focused && self.ldap.form.active == index;
        div()
            .flex()
            .items_start()
            .gap(px(12.0))
            .child(
                div()
                    .flex_none()
                    .w(px(220.0))
                    .pt(px(7.0))
                    .text_size(px(11.0))
                    .text_color(rgb(if active { theme().text } else { theme().muted }))
                    .child(self.ldap.form.fields[index].label.clone()),
            )
            .child(self.ldap_input(index, width, cx))
    }

    /// One text box. Secrets are masked and never echoed; «CA» shows its
    /// lines; the yes/no fields flip on click.
    fn ldap_input(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.ldap;
        let active = state.focused && state.form.active == index;
        let cursor = if active { "▏" } else { "" };
        let field = &state.form.fields[index];
        let raw = state.form.value(index);
        let mut lines: Vec<(String, u32)> = Vec::new();
        if raw.is_empty() {
            match ldap::placeholder(index) {
                Some(hint) => lines.push((format!("{cursor}{hint}"), theme().faint)),
                None => lines.push((cursor.to_string(), theme().text)),
            }
        } else if ldap::is_secret(index) {
            lines.push((
                format!("{}{cursor}", "•".repeat(raw.chars().count())),
                theme().text,
            ));
        } else if index == ldap::CA_PEM {
            let all: Vec<&str> = raw.split('\n').collect();
            let shown = all.len().min(CA_MAX_LINES);
            for (position, line) in all.iter().take(shown).enumerate() {
                let tail = if position + 1 == all.len() {
                    cursor
                } else {
                    ""
                };
                lines.push((format!("{line}{tail}"), theme().text));
            }
            if all.len() > shown {
                lines.push((
                    format!("… (+{} líneas){cursor}", all.len() - shown),
                    theme().muted,
                ));
            }
        } else if field.is_choice() {
            let color = if index == ldap::SKIP_VERIFY && raw == ldap::YES {
                theme().danger
            } else {
                theme().text
            };
            lines.push((format!("{raw}{cursor}"), color));
        } else {
            lines.push((format!("{raw}{cursor}"), theme().text));
        }
        let mut text = div().flex().flex_col().flex_1().min_w_0();
        for (line, color) in lines {
            text = text.child(
                div()
                    .truncate()
                    .text_color(rgb(color))
                    .child(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line
                    }),
            );
        }
        div()
            .id(SharedString::from(format!("ldap-field-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(30.0))
            .w(px(width))
            .px(px(8.0))
            .py(px(4.0))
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
            .child(text)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.ldap_click_field(index, cx);
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            })
    }
}
