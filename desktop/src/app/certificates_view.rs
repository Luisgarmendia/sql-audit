//! Instances/Agents certificate panel and revocation confirm form.

use super::*;
use crate::certificates::{self, FormAction};

pub(super) struct CertificatesPanel {
    pub(super) instance_id: String,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) data: Option<certificates::CertificatesResponse>,
    seq: u64,
}

impl CertificatesPanel {
    fn new(instance_id: String) -> Self {
        Self {
            instance_id,
            loading: true,
            error: None,
            data: None,
            seq: 0,
        }
    }

    fn with_data(instance_id: String, data: certificates::CertificatesResponse) -> Self {
        Self {
            instance_id,
            loading: false,
            error: None,
            data: Some(data),
            seq: 0,
        }
    }
}

impl ControlPlane {
    fn selected_instance_id(&self) -> Option<String> {
        match self.view {
            View::Instances => self
                .snapshot
                .as_ref()?
                .instances
                .get(self.selected_index())
                .map(|instance| instance.id.clone()),
            View::Agents => self
                .snapshot
                .as_ref()?
                .agents
                .get(self.selected_index())
                .map(|agent| agent.instance_id.clone()),
            _ => None,
        }
    }

    pub(super) fn open_certificates(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(instance_id) = self.selected_instance_id() else {
            self.transient_notice(
                i18n::t("certificates_view.select_instance"),
                theme().warn,
                cx,
            );
            return;
        };
        self.form = None;
        self.scripts = None;
        self.revoke_form = None;
        self.pending_prepare = None;
        self.confirm_delete = None;
        self.dropdown.close();
        self.notice = None;
        self.certificate_panel = Some(CertificatesPanel::new(instance_id));
        self.load_certificates(cx);
        cx.notify();
    }

    pub(super) fn open_revoke_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(instance_id) = self.selected_instance_id() else {
            self.transient_notice(
                i18n::t("certificates_view.select_instance"),
                theme().warn,
                cx,
            );
            return;
        };
        self.form = None;
        self.scripts = None;
        self.certificate_panel = None;
        self.pending_prepare = None;
        self.confirm_delete = None;
        self.dropdown.close();
        self.notice = None;
        self.revoke_form = Some(certificates::RevokeForm::new(instance_id));
        cx.notify();
    }

    pub(super) fn load_certificates(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.certificate_panel.as_mut() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            panel.loading = false;
            panel.error = Some(api::unauthorized_message().to_string());
            return;
        };
        panel.loading = true;
        panel.error = None;
        self.certificate_request = self.certificate_request.wrapping_add(1);
        panel.seq = self.certificate_request;
        let seq = panel.seq;
        let epoch = self.me_generation;
        let instance_id = panel.instance_id.clone();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    certificates::fetch_certificates(&api_base, &token, &tls, &instance_id)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let open = this.certificate_panel.as_ref().map(|p| p.seq);
                let cur = (this.me_generation, this.active_admin());
                let ok = certificates::allowed((epoch, seq), cur, open);
                if !ok {
                    return;
                }
                if result
                    .as_ref()
                    .err()
                    .is_some_and(|message| message == api::unauthorized_message())
                {
                    this.on_unauthorized();
                    cx.notify();
                    return;
                }
                let Some(panel) = this.certificate_panel.as_mut().filter(|_| ok) else {
                    return;
                };
                panel.loading = false;
                match result {
                    Ok(data) => {
                        panel.data = Some(data);
                        panel.error = None;
                    }
                    Err(message) => panel.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn revoke_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = key_modifiers(&event.keystroke);
        let action = {
            let Some(form) = self.revoke_form.as_mut() else {
                return;
            };
            form.handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            })
        };
        match action {
            FormAction::Ignored => {}
            FormAction::Changed => cx.notify(),
            FormAction::Cancel => {
                self.revoke_form = None;
                cx.notify();
            }
            FormAction::Submit => self.submit_revoke(cx),
        }
    }

    pub(super) fn certificates_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key.as_str() != "escape" || event.is_held {
            return;
        }
        self.certificate_panel = None;
        cx.notify();
    }

    fn submit_revoke(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(form) = self.revoke_form.as_mut().filter(|form| !form.busy) else {
            return;
        };
        let body = match form.body() {
            Ok(body) => body,
            Err(message) => {
                form.error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            form.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        form.busy = true;
        form.error = None;
        let instance_id = form.instance_id.clone();
        let epoch = self.me_generation;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    certificates::revoke_instance(&api_base, &token, &tls, &instance_id, &body)
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) if this.me_generation != epoch || !this.active_admin() => {}
                Ok(response) => {
                    let panel_id = if response.instance_id.trim().is_empty() {
                        this.revoke_form
                            .as_ref()
                            .map(|form| form.instance_id.clone())
                            .unwrap_or_default()
                    } else {
                        response.instance_id.clone()
                    };
                    this.revoke_form = None;
                    this.certificate_panel = Some(CertificatesPanel::with_data(panel_id, response));
                    this.transient_notice(
                        i18n::t("certificates_view.revoked_notice"),
                        theme().success,
                        cx,
                    );
                    this.refresh(cx);
                }
                Err(message) if message == api::unauthorized_message() => {
                    this.revoke_form = None;
                    this.on_unauthorized();
                    cx.notify();
                }
                Err(message) => {
                    if let Some(form) = this.revoke_form.as_mut() {
                        form.busy = false;
                        form.error = Some(message);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_revoke_form(
        &self,
        form: &certificates::RevokeForm,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.focused_field() == Some(FieldId::Revoke(certificates::REASON_FIELD));
        let counter = certificates::reason_counter(form.reason());
        let over_limit = form.reason().trim().chars().count() > certificates::MAX_REASON_CHARS;
        let input = div()
            .id("revoke-reason-field")
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h(px(30.0))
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
            .text_color(rgb(theme().text))
            .child(self.text_field(
                FieldId::Revoke(certificates::REASON_FIELD),
                i18n::t("certificates_view.reason_placeholder"),
                cx,
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                if let Some(form) = this.revoke_form.as_mut() {
                    form.form.set_active(certificates::REASON_FIELD);
                }
                cx.notify();
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            });
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .max_w(px(760.0))
            .child(view_header(
                i18n::t("certificates_view.revoke_title"),
                i18n::t_fmt(
                    "certificates_view.instance_subtitle",
                    &[("instance", &form.instance_id)],
                ),
                i18n::t("certificates_view.revoke_hints"),
            ))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(certificates::warning()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().muted))
                            .child(i18n::t("certificates_view.reason_label")),
                    )
                    .child(input)
                    .child(
                        div()
                            .flex_none()
                            .w(px(52.0))
                            .text_size(px(10.5))
                            .text_color(rgb(if over_limit {
                                theme().danger
                            } else {
                                theme().faint
                            }))
                            .child(counter),
                    ),
            );
        if let Some(error) = &form.error {
            panel = panel.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        let confirm_label = if form.busy {
            i18n::t("certificates_view.revoking")
        } else {
            i18n::t("certificates_view.confirm_revoke")
        };
        panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(2.0))
                .child(
                    gated_button(
                        self.can_mutate(),
                        "revoke-confirm",
                        confirm_label,
                        theme().danger,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.submit_revoke(cx))),
                )
                .child(
                    action_button(
                        "revoke-cancel",
                        i18n::t("certificates_view.cancel"),
                        theme().muted,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| {
                            if this.revoke_form.as_ref().is_some_and(|form| !form.busy) {
                                this.revoke_form = None;
                                cx.notify();
                            }
                        }),
                    ),
                ),
        )
    }

    pub(super) fn render_certificates_panel(
        &self,
        panel: &CertificatesPanel,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let header = view_header(
            i18n::t("certificates_view.title"),
            i18n::t_fmt(
                "certificates_view.instance_subtitle",
                &[("instance", &panel.instance_id)],
            ),
            i18n::t("certificates_view.close_hint"),
        );
        let toolbar = div().flex().items_center().gap(px(6.0)).pb(px(6.0)).child(
            action_button(
                "certificates-close",
                i18n::t("certificates_view.back"),
                theme().muted,
            )
            .on_click(
                cx.listener(|this, _, _, cx| {
                    this.certificate_panel = None;
                    cx.notify();
                }),
            ),
        );
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(toolbar);
        let Some(data) = &panel.data else {
            let (text, color) = match &panel.error {
                Some(error) => (error.clone(), theme().danger),
                None => (
                    i18n::t("certificates_view.loading").to_string(),
                    theme().muted,
                ),
            };
            return root.child(
                div()
                    .py(px(18.0))
                    .text_size(px(12.0))
                    .text_color(rgb(color))
                    .whitespace_normal()
                    .child(text),
            );
        };
        if let Some(error) = &panel.error {
            root = root.child(
                div()
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "certificates_view.refresh_error",
                        &[("error", error)],
                    )),
            );
        }
        let status_color = if data.revoked {
            theme().danger
        } else {
            theme().success
        };
        root = root.child(
            div().flex().items_center().gap(px(6.0)).pb(px(8.0)).child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(status_color))
                    .whitespace_normal()
                    .child(certificates::instance_status_line(data)),
            ),
        );
        if data.certificates.is_empty() {
            return root.child(empty_state(
                i18n::t("certificates_view.empty_title"),
                i18n::t("certificates_view.empty_body"),
            ));
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for entry in &data.certificates {
            let view = certificates::certificate_view(entry, now);
            let expiry_color = if view.expired {
                theme().danger
            } else {
                theme().success
            };
            let mut row = div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .px(px(10.0))
                .py(px(7.0))
                .border_b_1()
                .border_color(rgb(theme().line))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme().text))
                                .child(view.serial_short.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().faint))
                                .child(view.serial_full.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded_sm()
                                .border_1()
                                .border_color(rgb(theme().line2))
                                .text_size(px(9.5))
                                .text_color(rgb(theme().accent))
                                .child(view.kind.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(expiry_color))
                                .child(view.expiry.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t_fmt(
                            "certificates_view.issued_at",
                            &[("date", &view.issued_at)],
                        ))
                        .child(i18n::t_fmt(
                            "certificates_view.expires_at",
                            &[("date", &view.not_after)],
                        )),
                );
            if let Some(revoked) = &view.revoked {
                row = row.child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme().danger))
                        .whitespace_normal()
                        .child(revoked.clone()),
                );
            }
            rows.push(row.into_any_element());
        }
        let scroll = div()
            .id("certificates-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .border_t_1()
            .border_color(rgb(theme().line))
            .children(rows);
        root.child(scroll)
    }
}
