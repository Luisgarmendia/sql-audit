//! Settings › Servidor → "Certificado del portal": certificate metadata,
//! refresh and the local PEM paths that upload a new certificate/key pair.

use super::portal_tls_model::{
    self, PortalTlsStatus, CERT_FIELD, KEY_FIELD,
};
use super::*;

fn value_or_none(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        i18n::t("app.server.none").to_string()
    } else {
        trimmed.to_string()
    }
}

fn info_badge(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(14.0))
        .h(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(rgb(theme().line2))
        .rounded_sm()
        .text_size(px(9.0))
        .text_color(rgb(theme().faint))
        .cursor_pointer()
        .tooltip(sidebar::tooltip(text))
        .child("i")
}

fn days_row(days: i64) -> Div {
    let mut value = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(11.5))
        .text_color(rgb(theme().text))
        .child(days.to_string());
    if portal_tls_model::expiry_warning(days) {
        value = value.child(
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().warn))
                .bg(rgb(theme().bg3))
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().warn))
                .child(i18n::t("app.portal_tls.expiring_badge")),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .py(px(4.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .child(
            div()
                .flex_none()
                .w(px(220.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(i18n::t("app.portal_tls.days_remaining")),
        )
        .child(value.flex_1().min_w_0())
}

impl ControlPlane {
    /// Loads `GET /api/settings/tls` (Settings view open / refresh).
    pub(super) fn refresh_portal_tls(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || !self.session_is_admin() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.portal_tls.start_load() else {
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_portal_tls(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.portal_tls.finish_load(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn portal_tls_focus_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.zone.focused = false;
        self.backup_schedule.blur();
        self.security.blur();
        self.server.blur();
        self.portal_tls.focus_field(index);
        cx.notify();
    }

    /// Keys of the focused TLS path field; editing keys were already handled
    /// by the shared text field layer.
    pub(super) fn portal_tls_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.is_held && matches!(key, "enter" | "escape" | "tab") {
            return;
        }
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        match key {
            "escape" => {
                self.portal_tls.blur();
                cx.notify();
            }
            "tab" => {
                self.portal_tls.toggle_focus();
                cx.notify();
            }
            "enter" => self.portal_tls_update(cx),
            _ => {}
        }
    }

    /// Reads both local PEM files and sends them once to
    /// `PUT /api/settings/tls`; the key bytes never live in the form state.
    pub(super) fn portal_tls_update(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.portal_tls.set_error(api::unauthorized_message());
            cx.notify();
            return;
        };
        let Some((cert_path, key_path)) = self.portal_tls.begin_update() else {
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
                    api::update_portal_tls(&api_base, &token, &tls, &cert_path, &key_path)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let updated = this.portal_tls.finish_update(result);
                let message = if updated {
                    this.portal_tls
                        .message
                        .as_ref()
                        .map(|message| message.text.clone())
                } else {
                    None
                };
                if let Some(text) = message {
                    this.transient_notice(text, theme().success, cx);
                }
                if updated {
                    this.refresh_portal_tls(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_portal_tls_form(&self, cx: &mut Context<Self>) -> Div {
        let cert_focused = self.portal_tls.focused == Some(CERT_FIELD);
        let key_focused = self.portal_tls.focused == Some(KEY_FIELD);
        let cert_field = self.text_field(
            FieldId::Backup(super::PORTAL_TLS_CERT_FIELD_INDEX),
            i18n::t("app.portal_tls.cert_placeholder"),
            cx,
        );
        let key_field = self.text_field(
            FieldId::Backup(super::PORTAL_TLS_KEY_FIELD_INDEX),
            i18n::t("app.portal_tls.key_placeholder"),
            cx,
        );
        let input_row = |label: &str,
                         info_id: &'static str,
                         info_text: String,
                         id: &'static str,
                         focused: bool,
                         field: Div,
                         index: usize,
                         cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(4.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(220.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(div().flex_1().min_w_0().child(label.to_string()))
                        .child(info_badge(info_id, info_text)),
                )
                .child(
                    input_box(id, "", focused, field)
                        .flex_1()
                        .min_w_0()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.portal_tls_focus_field(index, cx);
                        })),
                )
        };
        let updating = self.portal_tls.updating;
        let button_label = if updating {
            i18n::t("app.portal_tls.updating")
        } else {
            i18n::t("app.portal_tls.update_button")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pt(px(8.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().text))
                    .child(i18n::t("app.portal_tls.update_heading")),
            )
            .child(
                div()
                    .pt(px(2.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("app.portal_tls.update_helper")),
            )
            .child(input_row(
                i18n::t("app.portal_tls.cert_label"),
                "portal-tls-cert-info",
                i18n::t("app.portal_tls.cert_info").to_string(),
                "portal-tls-cert-path",
                cert_focused,
                cert_field,
                CERT_FIELD,
                cx,
            ))
            .child(input_row(
                i18n::t("app.portal_tls.key_label"),
                "portal-tls-key-info",
                i18n::t("app.portal_tls.key_info").to_string(),
                "portal-tls-key-path",
                key_focused,
                key_field,
                KEY_FIELD,
                cx,
            ))
            .child(
                div().flex().items_center().gap(px(6.0)).pt(px(8.0)).child(
                    gated_button(
                        self.can_mutate() && !updating,
                        "portal-tls-update",
                        button_label,
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.portal_tls_update(cx);
                    })),
                ),
            )
    }

    /// "Certificado del portal" section of Settings › Servidor.
    pub(super) fn render_portal_tls_section(&self, cx: &mut Context<Self>) -> Div {
        let title = i18n::t("app.portal_tls.title").to_uppercase();
        let hint = i18n::t("app.portal_tls.hint").to_string();
        let mut section = dash_section(&title, hint);
        if self.session.is_some() && !self.session_is_admin() {
            return section.child(note_line(auth::viewer_hint(), theme().muted));
        }
        let state = &self.portal_tls;
        let refresh_label = if state.loading {
            i18n::t("app.portal_tls.refreshing")
        } else {
            i18n::t("app.portal_tls.refresh")
        };
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .child(
                    action_button("portal-tls-refresh", refresh_label, theme().accent)
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.refresh_portal_tls(cx);
                        })),
                ),
        );
        match &state.status {
            PortalTlsStatus::Loading => {
                section = section.child(note_line(
                    i18n::t("app.portal_tls.loading"),
                    theme().muted,
                ));
            }
            PortalTlsStatus::Error(error) => {
                section = section.child(note_line(
                    i18n::t_fmt("app.portal_tls.refresh_error", &[("error", error)]),
                    theme().danger,
                ));
            }
            PortalTlsStatus::NotManaged { .. } => {
                section = section.child(note_line(
                    i18n::t("app.portal_tls.not_managed"),
                    theme().muted,
                ));
            }
            PortalTlsStatus::Managed(managed) => {
                let certificate = &managed.certificate;
                section = section
                    .child(settings_row(
                        i18n::t("app.portal_tls.subject"),
                        value_or_none(&certificate.subject),
                    ))
                    .child(settings_row(
                        i18n::t("app.portal_tls.issuer"),
                        value_or_none(&certificate.issuer),
                    ))
                    .child(settings_row(
                        i18n::t("app.portal_tls.dns_names"),
                        portal_tls_model::dns_names_text(&certificate.dns_names),
                    ))
                    .child(settings_row(
                        i18n::t("app.portal_tls.not_before"),
                        value_or_none(&certificate.not_before),
                    ))
                    .child(settings_row(
                        i18n::t("app.portal_tls.not_after"),
                        value_or_none(&certificate.not_after),
                    ))
                    .child(days_row(certificate.days_remaining))
                    .child(settings_row(
                        i18n::t("app.portal_tls.fingerprint"),
                        value_or_none(&certificate.fingerprint_sha256),
                    ));
                if !managed.host_matches {
                    section = section.child(note_line(
                        i18n::t("app.portal_tls.host_mismatch"),
                        theme().warn,
                    ));
                }
                section = section.child(self.render_portal_tls_form(cx));
            }
        }
        if let Some(message) = &state.message {
            let color = if message.ok {
                theme().success
            } else {
                theme().danger
            };
            section = section.child(note_line(message.text.clone(), color));
        }
        section
    }
}
