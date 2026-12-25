//! Ajustes → "Directorio (LDAP)": keyboard routing, the blocking load / save /
//! test calls and the section rendering. State and rules live in
//! `crate::ldap` (pure, unit tested). Admin only.

use super::*;
use crate::ldap::KeyAction;

/// Position of the directory section among the children of the Settings
/// scroll body (theme, storage, retention and SMTP come first).
const SECTION_CHILD: usize = 7;
const INPUT_WIDTH: f32 = 420.0;
const TEST_WIDTH: f32 = 190.0;
const CA_MAX_LINES: usize = 8;

impl ControlPlane {
    /// Loads the saved directory settings (Settings view open / refresh).
    /// Viewers cannot read them (403), so they never ask.
    pub(super) fn refresh_ldap(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || !self.session_is_admin() {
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
                i18n::t("ldap_view.not_loaded"),
                theme().warn,
                cx,
            );
            return;
        }
        self.retention_focused = false;
        self.smtp.blur();
        self.channels.focused = false;
        self.ldap.focus(ldap::ENABLED);
        self.scroll[View::Settings.index()].scroll_to_item(
            SECTION_CHILD
                + usize::from(self.storage_error.is_some())
                + usize::from(format::zone_name().is_some()),
        );
        cx.notify();
    }

    fn ldap_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.smtp.blur();
        self.channels.focused = false;
        self.ldap.click(index);
        cx.notify();
    }

    /// Key press while the directory form owns the keyboard, so the global
    /// shortcuts never fire while typing.
    pub(super) fn ldap_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let action = self
            .ldap
            .handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            });
        match action {
            KeyAction::Ignored => {}
            KeyAction::Changed => cx.notify(),
            KeyAction::Save => self.ldap_save(cx),
            KeyAction::Test => self.ldap_test(cx),
            KeyAction::Search => self.ldap_search_groups(cx),
        }
    }

    /// Searches AD groups with the text of the focused group field (the saved
    /// server and service account are used by the control plane).
    fn ldap_search_groups(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            self.ldap.set_error(api::unauthorized_message());
            cx.notify();
            return;
        };
        let Some((query, generation)) = self.ldap.begin_group_search(self.ldap.form.active) else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { ldap::search_groups(&api_base, &token, &tls, &query) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ldap.finish_group_search(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    fn ldap_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.ldap.set_error(api::unauthorized_message());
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
            self.ldap.set_error(api::unauthorized_message());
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
            i18n::t("ldap_view.loading_hint")
        } else {
            i18n::t("ldap_view.subtitle")
        };
        let section = dash_section(&ldap::section_title().to_uppercase(), hint.to_string());
        let note = div()
            .pt(px(6.0))
            .text_size(px(10.5))
            .text_color(rgb(theme().faint))
            .whitespace_normal()
            .child(ldap::note());
        let Some(settings) = &state.settings else {
            let (text, color) = match &state.load_error {
                Some(error) => (
                    i18n::t_fmt("ldap_view.load_failed", &[("error", error)]),
                    theme().danger,
                ),
                None => (
                    i18n::t("ldap_view.loading").to_string(),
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
                        .child(i18n::t("ldap_view.status_label")),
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
                    .child(i18n::t_fmt(
                        "ldap_view.refresh_error",
                        &[("error", error)],
                    )),
            );
        }
        let tag = |text: &str, color: u32| {
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(rgb(color))
                .child(text.to_string())
        };
        let heading = |text: &str| {
            div()
                .pt(px(8.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().text))
                .child(text.to_string())
        };
        section = section.child(heading(i18n::t("ldap_view.heading_server")));
        for index in [ldap::ENABLED, ldap::SERVER, ldap::SECURITY, ldap::BASE_DN] {
            let mut row = self.ldap_row(index, INPUT_WIDTH, cx);
            if index == ldap::BASE_DN && state.base_suggested {
                row = row.child(tag(i18n::t("ldap_view.suggested"), theme().warn));
            }
            section = section.child(row);
            if index == ldap::SERVER {
                section = section.child(
                    div()
                        .ml(px(232.0))
                        .w(px(INPUT_WIDTH))
                        .text_size(px(10.5))
                        .text_color(rgb(theme().faint))
                        .whitespace_normal()
                        .child(ldap::server_help()),
                );
            }
        }
        section = section.child(heading(i18n::t("ldap_view.heading_account")));
        for index in [ldap::BIND_USER, ldap::BIND_PASSWORD] {
            let mut row = self.ldap_row(index, INPUT_WIDTH, cx);
            if index == ldap::BIND_PASSWORD && state.password_configured() {
                row = row.child(tag(
                    i18n::t("ldap_view.password_configured"),
                    theme().success,
                ));
            }
            section = section.child(row);
        }
        section = section.child(heading(i18n::t("ldap_view.heading_groups")));
        for index in [ldap::ADMIN_GROUP, ldap::VIEWER_GROUP] {
            let button = action_button(
                SharedString::from(format!("ldap-search-{index}")),
                if state.searching && state.group_field == index {
                    i18n::t("ldap_view.searching")
                } else {
                    i18n::t("ldap_view.search")
                },
                theme().accent,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.ldap.focus(index);
                this.ldap_search_groups(cx);
            }));
            section = section.child(self.ldap_row(index, INPUT_WIDTH, cx).child(button));
            if state.group_field == index && !state.groups.is_empty() {
                section = section.child(self.ldap_group_list(cx));
            }
        }
        let active = state.focused && state.form.active == ldap::ADVANCED;
        let open = state.is_visible(ldap::ADV_URL);
        section = section.child(
            div()
                .id("ldap-advanced")
                .mt(px(8.0))
                .px(px(6.0))
                .py(px(3.0))
                .cursor_pointer()
                .rounded_sm()
                .border_1()
                .border_color(rgb(if active { theme().sel_bar } else { theme().bg }))
                .text_size(px(11.5))
                .text_color(rgb(if active { theme().text } else { theme().muted }))
                .hover(|style| style.text_color(rgb(theme().text)))
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.ldap_click_field(ldap::ADVANCED, cx);
                }))
                .child(i18n::t_fmt(
                    "ldap_view.advanced_label",
                    &[("arrow", if open { "▾" } else { "▸" })],
                )),
        );
        if open {
            for index in [
                ldap::ADV_URL,
                ldap::USER_FILTER,
                ldap::CA_PEM,
                ldap::SKIP_VERIFY,
                ldap::SESSION_HOURS,
            ] {
                section = section.child(self.ldap_row(index, INPUT_WIDTH, cx));
                if index == ldap::SKIP_VERIFY && state.skip_verify() {
                    section = section.child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().danger))
                            .whitespace_normal()
                            .child(ldap::skip_verify_warning()),
                    );
                }
            }
        }
        section = section.child(heading(i18n::t("ldap_view.heading_save")));
        section = section.child(
            div().pt(px(6.0)).child(
                action_button(
                    "ldap-save",
                    if state.saving {
                        i18n::t("ldap_view.saving")
                    } else {
                        i18n::t("ldap_view.save")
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
                        .child(i18n::t("ldap_view.test_login")),
                )
                .child(self.ldap_input(ldap::TEST_USER, TEST_WIDTH, cx))
                .child(self.ldap_input(ldap::TEST_PASSWORD, TEST_WIDTH, cx))
                .child(
                    action_button(
                        "ldap-test",
                        if state.testing {
                            i18n::t("ldap_view.testing")
                        } else {
                            i18n::t("ldap_view.test")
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
        if let Some(host) = &state.cert_host {
            section = section.child(
                div().pt(px(4.0)).child(
                    action_button(
                        "ldap-use-cert-host",
                        i18n::t_fmt("ldap_view.use_cert_host", &[("host", host)]),
                        theme().accent,
                    )
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.ldap.use_cert_host();
                            cx.notify();
                        })),
                ),
            );
        }
        section.child(note)
    }

    /// Matches of the last group search: name and DN, click to pick.
    fn ldap_group_list(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.ldap;
        let mut list = div().flex().flex_col().ml(px(232.0)).w(px(INPUT_WIDTH));
        for (index, group) in state.groups.iter().enumerate() {
            let selected = index == state.group_cursor;
            list = list.child(
                div()
                    .id(SharedString::from(format!("ldap-group-{index}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(3.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().text))
                    .bg(rgb(if selected {
                        theme().selection
                    } else {
                        theme().bg2
                    }))
                    .hover(|style| style.bg(rgb(theme().bg3)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.ldap.pick_group(index);
                        cx.notify();
                    }))
                    .child(format!("{} — {}", group.name, group.dn)),
            );
        }
        if state.truncated {
            list = list.child(
                div()
                    .px(px(8.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().warn))
                    .child(i18n::t("ldap_view.more_results")),
            );
        }
        list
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
                    .child(ldap::field_label(index)),
            )
            .child(self.ldap_input(index, width, cx))
    }

    /// One text box. Secrets are masked and never echoed; «CA» shows its
    /// lines; the yes/no fields flip on click.
    fn ldap_input(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let state = &self.ldap;
        let active = state.focused && state.form.active == index;
        let field = &state.form.fields[index];
        let mut box_div = div()
            .id(SharedString::from(format!("ldap-field-{index}")))
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(30.0))
            .w(px(width))
            .px(px(8.0))
            .py(px(4.0))
            .border_1()
            .border_color(rgb(
                if index == ldap::BIND_PASSWORD && state.password_error {
                    theme().danger
                } else if active {
                    theme().sel_bar
                } else {
                    theme().line2
                },
            ))
            .rounded_sm()
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg2
            }))
            .cursor_pointer()
            .text_size(px(12.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.ldap_click_field(index, cx);
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            });
        if field.is_choice() {
            let color = if index == ldap::SKIP_VERIFY && field.value == ldap::YES {
                theme().danger
            } else {
                theme().text
            };
            box_div = box_div.child(
                div()
                    .truncate()
                    .text_color(rgb(color))
                    .child(ldap::choice_display(index, &field.value)),
            );
        } else {
            box_div = box_div.child(
                self.text_field_lines(
                    FieldId::Ldap(index),
                    ldap::placeholder(index, self.ldap.form.value(ldap::SERVER))
                        .unwrap_or_default(),
                    if index == ldap::CA_PEM {
                        CA_MAX_LINES
                    } else {
                        1
                    },
                    cx,
                )
                .text_size(px(12.0))
                .text_color(rgb(theme().text)),
            );
        }
        box_div
    }
}
