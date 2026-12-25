//! Ajustes → "Canales de notificación", "Historial de envíos" and "Salud de la
//! auditoría" (channel choice), plus the channel multi-select of the alarm
//! rule form. State and rules live in `channels_model` (pure, unit tested);
//! this file renders them and spawns the blocking calls.

use super::channels_model::{self as model, FormKey};
use super::*;
use serde_json::json;

const INPUT_WIDTH: f32 = 300.0;
const ADMIN_TIMEOUT: Duration = Duration::from_secs(10);
/// A test send retries on the server, which takes far longer than a call.
const TEST_TIMEOUT: Duration = Duration::from_secs(40);

fn channel_path(id: &str) -> String {
    format!("{}/{}", model::CHANNELS_PATH, api::encode_query_value(id))
}

fn status_color(status: &str) -> u32 {
    if status == i18n::t("channels_model.status_sent") {
        theme().success
    } else if status == i18n::t("channels_model.status_failed") {
        theme().danger
    } else if status == i18n::t("channels_model.status_suppressed") {
        theme().warn
    } else {
        theme().faint
    }
}

impl ControlPlane {
    fn notifications_allowed(&self) -> bool {
        self.startup_error.is_none() && self.session_is_admin() && self.token.is_some()
    }

    /// Settings view opened / refreshed: channels, history and health choice.
    pub(super) fn refresh_notifications(&mut self, cx: &mut Context<Self>) {
        self.refresh_channels(cx);
        self.refresh_deliveries(cx);
        self.refresh_health_settings(cx);
    }

    pub(super) fn refresh_channels(&mut self, cx: &mut Context<Self>) {
        if !self.notifications_allowed() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.channels.start_load();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let channels = model::parse_channels(&api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "GET",
                        model::CHANNELS_PATH,
                        None,
                        ADMIN_TIMEOUT,
                    )?)?;
                    // The last-status column is best effort.
                    let recent = api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "GET",
                        &model::recent_deliveries_path(),
                        None,
                        ADMIN_TIMEOUT,
                    )
                    .ok()
                    .and_then(|body| model::parse_deliveries(&body).ok())
                    .map(|page| page.items)
                    .unwrap_or_default();
                    Ok::<_, String>((channels, recent))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.channels.finish_load(generation, result);
                let loaded: Vec<model::Channel> = this.channels.channels().to_vec();
                if let Some(form) = this.form.as_mut() {
                    let existing = form.rule_channels();
                    form.set_channel_options(&loaded, &existing);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_deliveries(&mut self, cx: &mut Context<Self>) {
        if !self.notifications_allowed() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.channels.start_deliveries();
        let path = model::deliveries_path(&self.channels.filter, self.channels.offset);
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    model::parse_deliveries(&api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "GET",
                        &path,
                        None,
                        ADMIN_TIMEOUT,
                    )?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.channels.finish_deliveries(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_health_settings(&mut self, cx: &mut Context<Self>) {
        if !self.notifications_allowed() || self.channels.health_saving {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    model::parse_health(&api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "GET",
                        model::HEALTH_PATH,
                        None,
                        ADMIN_TIMEOUT,
                    )?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(ids) => this.channels.apply_health(ids),
                    Err(error) => this.channels.health_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- channel form ----------------------------------------------------

    pub(super) fn open_channel_form(
        &mut self,
        channel: Option<model::Channel>,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        self.smtp.blur();
        self.ldap.blur();
        self.retention_focused = false;
        self.channels.form = Some(match &channel {
            Some(channel) => model::ChannelForm::edit(channel),
            None => model::ChannelForm::new_channel(),
        });
        self.channels.focused = true;
        self.channels.message = None;
        cx.notify();
    }

    pub(super) fn close_channel_form(&mut self, cx: &mut Context<Self>) {
        self.channels.close_form();
        cx.notify();
    }

    /// "Crear canal" of the rule form: leaves the rule form for Ajustes.
    pub(super) fn create_channel_from_rule(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.form = None;
        self.reset_form_preview();
        self.dropdown.close();
        self.set_view(View::Settings, cx);
        self.open_channel_form(None, cx);
    }

    fn channel_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.smtp.blur();
        self.ldap.blur();
        self.retention_focused = false;
        self.channels.focused = true;
        if let Some(form) = self.channels.form.as_mut() {
            form.form.set_active(index);
        }
        cx.notify();
    }

    fn channel_cycle_kind(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.channels.form.as_mut().filter(|form| !form.busy) {
            form.form.cycle_choice(model::KIND, 1);
            form.edited();
            self.channels.focused = true;
        }
        cx.notify();
    }

    pub(super) fn channel_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let Some(form) = self.channels.form.as_mut() else {
            return;
        };
        let action = form.handle_key(key, modifiers.shift, primary, alt, || {
            cx.read_from_clipboard().and_then(|item| item.text())
        });
        match action {
            FormKey::Ignored => {}
            FormKey::Changed => cx.notify(),
            FormKey::Cancel => self.close_channel_form(cx),
            FormKey::Save => self.channel_save(cx),
        }
    }

    pub(super) fn channel_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(form) = self.channels.form.as_mut().filter(|form| !form.busy) else {
            return;
        };
        let body = match form.body() {
            Ok(body) => body,
            Err(error) => {
                form.error = Some(error);
                cx.notify();
                return;
            }
        };
        form.busy = true;
        form.error = None;
        let editing = form.editing.as_ref().map(|channel| channel.id.clone());
        let name = form.form.value(model::NAME).trim().to_string();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let (method, path) = match &editing {
                        Some(id) => ("PUT", channel_path(id)),
                        None => ("POST", model::CHANNELS_PATH.to_string()),
                    };
                    api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        method,
                        &path,
                        Some(&body),
                        ADMIN_TIMEOUT,
                    )
                    .map(|_| ())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.channels.close_form();
                        this.channels.message = Some((
                            i18n::t_fmt("channels_view.channel_saved", &[("name", &name)]),
                            true,
                        ));
                        this.refresh_channels(cx);
                    }
                    Err(error) => {
                        if let Some(form) = this.channels.form.as_mut() {
                            form.busy = false;
                            form.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- row actions -----------------------------------------------------

    fn channel_test(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.channels.busy_id.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.channels.busy_id = Some(id.clone());
        self.channels.message = Some((
            i18n::t_fmt("channels_view.testing_channel", &[("name", &name)]),
            true,
        ));
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    model::parse_test_result(&api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "POST",
                        &format!("{}/test", channel_path(&id)),
                        None,
                        TEST_TIMEOUT,
                    )?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.channels.busy_id = None;
                this.channels.message = Some(match result {
                    Ok(result) => result.line(&name),
                    Err(error) => (
                        i18n::t_fmt(
                            "channels_view.test_error",
                            &[("name", &name), ("error", &error)],
                        ),
                        false,
                    ),
                });
                this.refresh_channels(cx);
                this.refresh_deliveries(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn channel_set_enabled(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        self.channel_request(id, "PATCH", Some(json!({ "enabled": enabled })), None, cx);
    }

    fn channel_delete_click(&mut self, id: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        match self.channels.ask_delete(&id) {
            None => cx.notify(),
            Some(id) => {
                let name = self.channel_name(&id);
                self.channel_request(
                    id,
                    "DELETE",
                    None,
                    Some(i18n::t_fmt(
                        "channels_view.channel_deleted",
                        &[("name", &name)],
                    )),
                    cx,
                )
            }
        }
    }

    fn channel_name(&self, id: &str) -> String {
        self.channels
            .channels()
            .iter()
            .find(|channel| channel.id == id)
            .map_or_else(|| id.to_string(), |channel| channel.name.clone())
    }

    fn channel_request(
        &mut self,
        id: String,
        method: &'static str,
        body: Option<Value>,
        success: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) || self.channels.busy_id.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.channels.busy_id = Some(id.clone());
        self.channels.message = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        method,
                        &channel_path(&id),
                        body.as_ref(),
                        ADMIN_TIMEOUT,
                    )
                    .map(|_| ())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.channels.busy_id = None;
                this.channels.message = match result {
                    Ok(()) => success.map(|text| (text, true)),
                    Err(error) => Some((error, false)),
                };
                this.refresh_channels(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- history filters -------------------------------------------------

    fn delivery_filter_changed(&mut self, cx: &mut Context<Self>) {
        self.channels.offset = 0;
        self.refresh_deliveries(cx);
    }

    fn page_deliveries(&mut self, offset: Option<usize>, cx: &mut Context<Self>) {
        if let Some(offset) = offset {
            self.channels.offset = offset;
            self.refresh_deliveries(cx);
        }
    }

    // ---- audit health channels ---------------------------------------------

    fn health_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.channels.health_saving {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let body = match model::health_body(&self.channels.health_draft) {
            Ok(body) => body,
            Err(error) => {
                self.channels.health_message = Some((error, false));
                cx.notify();
                return;
            }
        };
        self.channels.health_saving = true;
        self.channels.health_message = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    model::parse_health(&api::send_request(
                        &api_base,
                        &token,
                        &tls,
                        "PUT",
                        model::HEALTH_PATH,
                        Some(&body),
                        ADMIN_TIMEOUT,
                    )?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.channels.health_saving = false;
                match result {
                    Ok(ids) => {
                        this.channels.health_draft = ids.clone();
                        this.channels.apply_health(ids);
                        this.channels.health_message = Some((
                            i18n::t("channels_view.health_saved").to_string(),
                            true,
                        ));
                    }
                    Err(error) => this.channels.health_message = Some((error, false)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- rendering: channels -------------------------------------------------

    pub(super) fn render_channels_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.channels;
        let hint = if state.loading {
            i18n::t("channels_view.loading_hint")
        } else {
            i18n::t("channels_view.subtitle")
        };
        let mut section = dash_section(i18n::t("channels_view.title"), hint.to_string());
        let Some(items) = &state.items else {
            let (text, color) = match &state.load_error {
                Some(error) => (
                    i18n::t_fmt("channels_view.load_failed", &[("error", error)]),
                    theme().danger,
                ),
                None => (
                    i18n::t("channels_view.loading").to_string(),
                    theme().muted,
                ),
            };
            return section.child(text_line(text, color));
        };
        if let Some(error) = &state.load_error {
            section = section.child(text_line(
                i18n::t_fmt("channels_view.refresh_error", &[("error", error)]),
                theme().danger,
            ));
        }
        section = section.child(
            div().flex().items_center().gap(px(8.0)).child(
                gated_button(
                    self.can_mutate(),
                    "channel-new",
                    i18n::t("channels_view.new_channel"),
                    theme().success,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_channel_form(None, cx);
                })),
            ),
        );
        if items.is_empty() {
            section = section.child(text_line(
                i18n::t("channels_view.empty").to_string(),
                theme().faint,
            ));
        }
        for channel in items {
            section = section.child(self.render_channel_row(channel, cx));
        }
        if let Some((text, ok)) = &state.message {
            section = section.child(text_line(
                text.clone(),
                if *ok { theme().success } else { theme().danger },
            ));
        }
        if let Some(form) = &state.form {
            section = section.child(self.render_channel_form(form, cx));
        }
        section.child(text_line(
            i18n::t("channels_view.footer_note").to_string(),
            theme().faint,
        ))
    }

    fn render_channel_row(&self, channel: &model::Channel, cx: &mut Context<Self>) -> Div {
        let state = &self.channels;
        let busy = state.busy_id.as_deref() == Some(channel.id.as_str());
        let last = state.last_status(&channel.id).to_string();
        let can = self.can_mutate() && !busy;
        let (id, name) = (channel.id.clone(), channel.name.clone());
        let confirming = state.confirm_delete.as_deref() == Some(channel.id.as_str());
        let enabled = channel.enabled;
        let button_id = |action: &str| format!("channel-{action}-{}", channel.id);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(10.0))
            .gap_y(px(2.0))
            .py(px(4.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(220.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(if enabled {
                                        theme().text
                                    } else {
                                        theme().faint
                                    }))
                                    .child(channel.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.5))
                                    .text_color(rgb(theme().muted))
                                    .child(model::kind_label(&channel.kind).to_string()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.5))
                                    .text_color(rgb(status_color(&last)))
                                    .child(i18n::t_fmt(
                                        "channels_view.last_delivery",
                                        &[("status", &last)],
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(channel.target_label()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        gated_button(
                            can,
                            button_id("toggle"),
                            if enabled {
                                i18n::t("channels_view.enabled")
                            } else {
                                i18n::t("channels_view.disabled")
                            },
                            if enabled {
                                theme().success
                            } else {
                                theme().faint
                            },
                        )
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| this.channel_set_enabled(id.clone(), !enabled, cx)
                        })),
                    )
                    .child(
                        gated_button(
                            can,
                            button_id("test"),
                            if busy {
                                i18n::t("channels_view.testing")
                            } else {
                                i18n::t("channels_view.test")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener({
                            let (id, name) = (id.clone(), name.clone());
                            move |this, _, _, cx| this.channel_test(id.clone(), name.clone(), cx)
                        })),
                    )
                    .child(
                        gated_button(can, button_id("edit"), i18n::t("channels_view.edit"), theme().text)
                            .on_click(
                            cx.listener({
                                let channel = channel.clone();
                                move |this, _, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    this.open_channel_form(Some(channel.clone()), cx)
                                }
                            }),
                        ),
                    )
                    .child(
                        gated_button(
                            can,
                            button_id("delete"),
                            if confirming {
                                i18n::t("channels_view.confirm_delete")
                            } else {
                                i18n::t("channels_view.delete")
                            },
                            if confirming {
                                theme().danger
                            } else {
                                theme().muted
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.channel_delete_click(id.clone(), cx)
                        })),
                    ),
            )
    }

    fn render_channel_form(&self, form: &model::ChannelForm, cx: &mut Context<Self>) -> Div {
        let editing = form.editing.is_some();
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .mt(px(4.0))
            .p(px(8.0))
            .border_1()
            .border_color(rgb(theme().line2))
            .rounded_sm()
            .child(text_line(
                if editing {
                    i18n::t("channels_view.edit_channel")
                } else {
                    i18n::t("channels_view.new_channel_form")
                }
                .to_string(),
                theme().accent,
            ));
        for index in [model::NAME, model::KIND, model::RECIPIENTS, model::URL] {
            if !form.is_visible(index) {
                continue;
            }
            let active = self.channels.focused && form.form.active == index;
            let label = match index {
                model::URL if editing => i18n::t("channels_view.url_keep_label").to_string(),
                _ => model::field_label(index).to_string(),
            };
            let control = if index == model::KIND {
                action_button(
                    "channel-kind",
                    format!("{} ▸", model::kind_label(form.kind())),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.channel_cycle_kind(cx);
                }))
                .into_any_element()
            } else {
                self.channel_input(form, index, cx).into_any_element()
            };
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(150.0))
                            .text_size(px(11.0))
                            .text_color(rgb(if active { theme().text } else { theme().muted }))
                            .child(label),
                    )
                    .child(control),
            );
        }
        if let Some(error) = &form.error {
            block = block.child(text_line(error.clone(), theme().danger));
        }
        block.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    action_button(
                        "channel-save",
                        if form.busy {
                            i18n::t("channels_view.saving")
                        } else {
                            i18n::t("channels_view.save")
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.channel_save(cx))),
                )
                .child(
                    action_button("channel-cancel", i18n::t("channels_view.cancel"), theme().muted)
                        .on_click(cx.listener(|this, _, _, cx| this.close_channel_form(cx))),
                )
                .child(text_line(
                    i18n::t("channels_view.form_hints").to_string(),
                    theme().faint,
                )),
        )
    }

    fn channel_input(
        &self,
        form: &model::ChannelForm,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.channels.focused && form.form.active == index;
        let placeholder = match index {
            model::RECIPIENTS => "a@x.com, b@x.com".to_string(),
            model::URL => form.url_placeholder(),
            _ => String::new(),
        };
        div()
            .id(SharedString::from(format!("channel-field-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.0))
            .w(px(INPUT_WIDTH))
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
            .child(
                self.text_field(FieldId::Channel(index), placeholder, cx)
                    .text_size(px(12.0)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.channel_click_field(index, cx);
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            })
    }

    // ---- rendering: delivery history ---------------------------------------

    pub(super) fn render_deliveries_section(
        &self,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.channels;
        let hint = if state.deliveries_loading {
            i18n::t("channels_view.loading_hint")
        } else {
            i18n::t("channels_view.last_30_days")
        };
        let mut section = dash_section(i18n::t("channels_view.history_title"), hint.to_string());
        let channels = state.channels();
        let status_label = state
            .filter
            .status
            .as_deref()
            .map_or(i18n::t("channels_view.filter_all"), |s| match s {
                "sent" => i18n::t("channels_view.filter_sent"),
                "failed" => i18n::t("channels_view.filter_failed"),
                _ => i18n::t("channels_view.filter_suppressed"),
            });
        let source_label = state
            .filter
            .source
            .as_deref()
            .map_or(i18n::t("channels_view.filter_all"), |s| match s {
                "alarm" => i18n::t("channels_view.filter_alarm"),
                "health" => i18n::t("channels_view.filter_health"),
                _ => i18n::t("channels_view.filter_test"),
            });
        let channel_label =
            model::filter_channel_label(channels, state.filter.channel_id.as_deref());
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    action_button(
                        "deliveries-status",
                        i18n::t_fmt("channels_view.filter_status", &[("value", status_label)]),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.channels.filter.status = model::cycle_option(
                            this.channels.filter.status.as_deref(),
                            &model::STATUSES,
                        );
                        this.delivery_filter_changed(cx);
                    })),
                )
                .child(
                    action_button(
                        "deliveries-channel",
                        i18n::t_fmt("channels_view.filter_channel", &[("value", channel_label)]),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let next = model::cycle_channel(
                            this.channels.filter.channel_id.as_deref(),
                            this.channels.channels(),
                        );
                        this.channels.filter.channel_id = next;
                        this.delivery_filter_changed(cx);
                    })),
                )
                .child(
                    action_button(
                        "deliveries-source",
                        i18n::t_fmt("channels_view.filter_source", &[("value", source_label)]),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.channels.filter.source = model::cycle_option(
                            this.channels.filter.source.as_deref(),
                            &model::SOURCES,
                        );
                        this.delivery_filter_changed(cx);
                    })),
                )
                .child(
                    action_button("deliveries-refresh", "↻", theme().muted)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_deliveries(cx))),
                ),
        );
        if let Some(error) = &state.deliveries_error {
            section = section.child(text_line(
                i18n::t_fmt("channels_view.history_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        let Some(page) = &state.deliveries else {
            return section.child(text_line(
                i18n::t("channels_view.history_loading").to_string(),
                theme().muted,
            ));
        };
        if page.items.is_empty() {
            section = section.child(text_line(
                i18n::t("channels_view.history_empty").to_string(),
                theme().faint,
            ));
        }
        for item in &page.items {
            let detail = match (item.category.as_str(), item.message.as_str()) {
                ("", "") => String::new(),
                (category, "") => category.to_string(),
                ("", message) => message.to_string(),
                (category, message) => format!("{category} — {message}"),
            };
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(10.5))
                    .child(
                        div()
                            .flex_none()
                            .w(px(76.0))
                            .text_color(rgb(theme().muted))
                            .child(format::format_relative(&item.created_at, now)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(120.0))
                            .truncate()
                            .text_color(rgb(theme().text))
                            .child(item.channel_label().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(48.0))
                            .text_color(rgb(theme().muted))
                            .child(item.source_label().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(64.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(status_color(item.status_label())))
                            .child(item.status_label().to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme().faint))
                            .child(i18n::t_fmt(
                                "channels_view.attempts",
                                &[
                                    ("count", &item.attempts.to_string()),
                                    ("detail", &detail),
                                ],
                            )),
                    ),
            );
        }
        let offset = state.offset;
        let (prev, next) = (
            model::prev_offset(offset),
            model::next_offset(offset, page.total),
        );
        section.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    gated_button(
                        prev.is_some(),
                        "deliveries-prev",
                        i18n::t("channels_view.prev"),
                        theme().text,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.page_deliveries(prev, cx))),
                )
                .child(text_line(
                    model::page_label(offset, page.items.len(), page.total),
                    theme().muted,
                ))
                .child(
                    gated_button(
                        next.is_some(),
                        "deliveries-next",
                        i18n::t("channels_view.next"),
                        theme().text,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.page_deliveries(next, cx))),
                ),
        )
    }

    // ---- rendering: audit health channels ------------------------------------

    pub(super) fn render_health_channels_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.channels;
        let mut section = dash_section(
            i18n::t("channels_view.health_title"),
            i18n::t("channels_view.health_subtitle").to_string(),
        );
        if let Some(error) = &state.health_error {
            section = section.child(text_line(
                i18n::t_fmt("channels_view.health_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        let channels = state.channels();
        if channels.is_empty() {
            section = section.child(text_line(
                i18n::t("channels_view.health_no_channels").to_string(),
                theme().faint,
            ));
        }
        let mut chips = div().flex().flex_wrap().items_center().gap(px(4.0));
        for channel in channels {
            let on = state.health_draft.iter().any(|id| id == &channel.id);
            let id = channel.id.clone();
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("health-channel-{}", channel.id)))
                    .flex()
                    .items_center()
                    .h(px(22.0))
                    .px(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if on { theme().success } else { theme().line2 }))
                    .bg(rgb(if on { theme().selection } else { theme().bg2 }))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(rgb(if on { theme().text } else { theme().muted }))
                    .child(format!(
                        "{} {} · {}",
                        if on { "[x]" } else { "[ ]" },
                        channel.name,
                        model::kind_label(&channel.kind)
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.deny_viewer(cx) {
                            this.channels.toggle_health(&id);
                            cx.notify();
                        }
                    })),
            );
        }
        section = section.child(chips).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    gated_button(
                        self.can_mutate() && state.health_loaded,
                        "health-save",
                        if state.health_saving {
                            i18n::t("channels_view.saving")
                        } else {
                            i18n::t("channels_view.save")
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.health_save(cx))),
                )
                .child(text_line(
                    if state.health_dirty() {
                        i18n::t("channels_view.unsaved_changes").to_string()
                    } else {
                        i18n::t("channels_view.no_channels_no_alerts").to_string()
                    },
                    theme().faint,
                )),
        );
        if let Some((text, ok)) = &state.health_message {
            section = section.child(text_line(
                text.clone(),
                if *ok { theme().success } else { theme().danger },
            ));
        }
        section
    }

    // ---- rendering: channel multi-select of the alarm rule form --------------

    pub(super) fn render_rule_channels(
        &self,
        form: &TextForm,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .flex_1()
            .min_w_0()
            .pr(px(8.0));
        if form.channel_options.is_empty() {
            let text = match &self.channels.load_error {
                Some(_) => i18n::t("channels_view.channels_load_error"),
                None if self.channels.items.is_none() => i18n::t("channels_view.loading"),
                None => i18n::t("channels_view.no_channels"),
            };
            chips = chips.child(text_line(text.to_string(), theme().faint));
        }
        for (option, item) in form.channel_options.iter().enumerate() {
            let on = form.channel_ids.iter().any(|id| id == &item.id);
            let focused = active && form.channel_focus == option;
            let suffix = if item.enabled == Some(false) {
                i18n::t("channels_view.disabled_suffix")
            } else {
                ""
            };
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("form-channel-{option}")))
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
                    .child(format!(
                        "{} {} ({}){suffix}",
                        if on { "[x]" } else { "[ ]" },
                        item.name,
                        model::kind_label(&item.kind)
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus_handle, cx);
                        if let Some(form) = this.form.as_mut().filter(|form| !form.submitting) {
                            form.active = RULE_CHANNEL_FIELD;
                            form.channel_focus = option;
                            form.toggle_channel(option);
                        }
                        cx.notify();
                    })),
            );
        }
        chips = chips.child(
            action_button(
                "form-channel-create",
                i18n::t("channels_view.create_channel"),
                theme().accent,
            )
            .on_click(
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.create_channel_from_rule(cx)
                }),
            ),
        );
        chips
    }
}

fn text_line(text: String, color: u32) -> Div {
    div()
        .text_size(px(10.5))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text)
}
