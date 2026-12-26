//! Ajustes → "Copia de seguridad": scheduled backups, passphrase/timezone/last
//! run status, manual run and the list of platform backups. Pure state and
//! validation live in `backup_model`; this file routes keys, spawns the
//! blocking calls and renders the section.

use super::backup_model::{self as model, Level};
use super::*;

const DESTINATION_WIDTH: f32 = 420.0;
const TIME_WIDTH: f32 = 96.0;
const RETENTION_WIDTH: f32 = 84.0;

fn level_color(level: Level) -> u32 {
    match level {
        Level::Ok => theme().success,
        Level::Warn => theme().warn,
        Level::Bad => theme().danger,
        Level::Muted => theme().muted,
    }
}

fn status_line(text: String, color: u32) -> Div {
    div()
        .pt(px(4.0))
        .text_size(px(11.0))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text)
}

fn schedule_row(
    label: String,
    control: impl IntoElement,
    active: bool,
    error: Option<&'static str>,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .py(px(3.0))
        .child(
            div()
                .flex_none()
                .w(px(220.0))
                .text_size(px(11.0))
                .text_color(rgb(if active { theme().text } else { theme().muted }))
                .child(label),
        )
        .child(control);
    if let Some(key) = error {
        row = row.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().danger))
                .whitespace_normal()
                .child(i18n::t(key)),
        );
    }
    row
}

fn choice_button(
    editable: bool,
    selected: bool,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    if editable && selected {
        action_button(id, label, theme().success)
    } else {
        gated_button(
            editable,
            id,
            label,
            if selected { theme().success } else { theme().text },
        )
    }
}

impl ControlPlane {
    /// Loads the saved schedule (admin only; viewers never ask and get 403).
    pub(super) fn refresh_backup_schedule(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some()
            || self.unauthorized
            || !self.can_mutate()
            || self.backup_schedule.saving
        {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.backup_schedule.start_schedule_load();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_backup_schedule(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.backup_schedule.is_schedule_current(generation) {
                    return;
                }
                match result {
                    Ok(schedule) => this
                        .backup_schedule
                        .finish_schedule_load(generation, Ok(schedule)),
                    Err(api::FetchError::Unauthorized) => {
                        this.backup_schedule.abort_schedule_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => this
                        .backup_schedule
                        .finish_schedule_load(generation, Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Loads the backups present in the destination folder (admin only).
    pub(super) fn refresh_backups(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || self.unauthorized || !self.can_mutate() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.backup_schedule.start_backups_load();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_backups(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.backup_schedule.is_backups_current(generation) {
                    return;
                }
                match result {
                    Ok(list) => this.backup_schedule.finish_backups_load(generation, Ok(list)),
                    Err(api::FetchError::Unauthorized) => {
                        this.backup_schedule.abort_backups_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => this
                        .backup_schedule
                        .finish_backups_load(generation, Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_backup_settings(&mut self, cx: &mut Context<Self>) {
        self.refresh_backup_schedule(cx);
        self.refresh_backups(cx);
    }

    /// True when the scheduled backup form owns the keyboard and no other
    /// Settings section is focused.
    pub(super) fn backup_schedule_focused(&self) -> bool {
        self.view == View::Settings
            && self.backup_schedule.focused_field.is_some()
            && !self.unauthorized
            && !self.retention_focused
            && !self.zone.focused
            && !self.smtp.focused
            && !self.ldap.focused
            && !self.archive.focused
            && !self.channels.focused
    }

    /// Another Settings section took focus: release the scheduled backup field.
    pub(super) fn blur_backup_if_other_focused(&mut self) {
        if self.backup_schedule.focused_field.is_some()
            && (self.retention_focused
                || self.zone.focused
                || self.smtp.focused
                || self.ldap.focused
                || self.archive.focused
                || self.channels.focused)
        {
            self.backup_schedule.blur();
        }
    }

    fn focus_backup_field(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.retention_focused = false;
        self.zone.focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.backup_form = None;
        self.backup_schedule.focus_field(Some(slot));
        cx.notify();
    }

    pub(super) fn backup_schedule_edited(&mut self, slot: usize) {
        self.backup_schedule.edited(slot);
    }

    /// Key press while a scheduled backup field owns the keyboard. Editing
    /// keys were already consumed by the text field layer; Enter saves,
    /// Escape leaves the form and Tab cycles the three inputs.
    pub(super) fn backup_schedule_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape" | "tab") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        if primary || alt {
            cx.notify();
            return;
        }
        match key.as_str() {
            "escape" => {
                self.backup_schedule.blur();
                cx.notify();
            }
            "enter" if !event.is_held => self.save_backup_schedule(cx),
            "tab" => {
                let current = self.backup_schedule.focused_field.unwrap_or(0);
                let next = if modifiers.shift {
                    (current + model::FIELD_COUNT - 1) % model::FIELD_COUNT
                } else {
                    (current + 1) % model::FIELD_COUNT
                };
                self.backup_schedule.focus_field(Some(next));
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    fn toggle_backup_enabled(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.backup_schedule.toggle_enabled();
        cx.notify();
    }

    fn set_backup_cadence(&mut self, cadence: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.backup_schedule.set_cadence(cadence);
        cx.notify();
    }

    fn set_backup_weekday(&mut self, weekday: i64, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.backup_schedule.set_weekday(weekday);
        cx.notify();
    }

    fn save_backup_schedule(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.backup_schedule.saving {
            return;
        }
        let payload = model::schedule_payload(&self.backup_schedule.form);
        self.backup_schedule.apply_errors(payload.errors);
        if !payload.ok {
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            self.backup_schedule.save_message = Some(model::BackupMessage {
                ok: false,
                text: model::save_failed_message(api::unauthorized_message()),
            });
            cx.notify();
            return;
        };
        let generation = self.backup_schedule.start_save();
        cx.notify();
        let body = payload.body;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::update_backup_schedule(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.backup_schedule.is_save_current(generation) {
                    return;
                }
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                this.backup_schedule.finish_save(generation, result);
                if unauthorized {
                    this.on_unauthorized();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_backup_now_action(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(generation) = self.backup_schedule.start_run() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.backup_schedule
                .finish_run(generation, Err(api::unauthorized_message().to_string()));
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::run_backup_now(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.backup_schedule.is_run_current(generation) {
                    return;
                }
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                let applied = this.backup_schedule.finish_run(generation, result);
                if applied && !unauthorized {
                    this.refresh_backups(cx);
                    this.refresh_backup_schedule(cx);
                }
                if unauthorized {
                    this.on_unauthorized();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn backup_refresh_action(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.refresh_backup_settings(cx);
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_backup_schedule_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.backup_schedule;
        let admin = self.can_mutate() && !self.unauthorized;
        let denied = !self.can_mutate()
            || state.load_error.as_deref() == Some(auth::viewer_hint());
        let editable = admin && !denied;
        let hint = if state.loading {
            i18n::t("backup.loading")
        } else {
            i18n::t("backup.hint")
        };
        let mut section = dash_section_focus(
            i18n::t("backup.title"),
            hint.to_string(),
            self.backup_schedule_focused(),
        );
        let note = |text: &str| {
            div()
                .pt(px(3.0))
                .pl(px(232.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(text.to_string())
        };

        if denied {
            section = section.child(status_line(
                auth::viewer_hint().to_string(),
                theme().warn,
            ));
            let form = &state.form;
            let toggle = gated_button(
                false,
                "backup-enabled",
                format!(
                    "{} {}",
                    if form.enabled { "[x]" } else { "[ ]" },
                    i18n::t("backup.enabled")
                ),
                if form.enabled {
                    theme().success
                } else {
                    theme().muted
                },
            );
            section = section
                .child(toggle)
                .child(schedule_row(
                    i18n::t("backup.fCadence").to_string(),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(choice_button(
                            false,
                            form.cadence == "daily",
                            "backup-cadence-daily",
                            model::cadence_label("daily"),
                        ))
                        .child(choice_button(
                            false,
                            form.cadence == "weekly",
                            "backup-cadence-weekly",
                            model::cadence_label("weekly"),
                        )),
                    false,
                    None,
                ))
                .child(schedule_row(
                    i18n::t("backup.fTime").to_string(),
                    self.backup_input(model::TIME_FIELD, TIME_WIDTH, false, cx),
                    false,
                    None,
                ))
                .child(schedule_row(
                    i18n::t("backup.fDestination").to_string(),
                    self.backup_input(
                        model::DESTINATION_FIELD,
                        DESTINATION_WIDTH,
                        false,
                        cx,
                    ),
                    false,
                    None,
                ))
                .child(schedule_row(
                    i18n::t("backup.fRetention").to_string(),
                    self.backup_input(
                        model::RETENTION_FIELD,
                        RETENTION_WIDTH,
                        false,
                        cx,
                    ),
                    false,
                    None,
                ));
            return section;
        }

        if let Some(error) = &state.load_error {
            section = section.child(status_line(
                format!("{}: {error}", i18n::t("backup.loadFailed")),
                theme().danger,
            ));
        }
        let Some(schedule) = &state.schedule else {
            return if state.load_error.is_some() {
                section
            } else {
                section.child(status_line(
                    i18n::t("backup.loading").to_string(),
                    theme().muted,
                ))
            };
        };

        let form = &state.form;
        let toggle_label = format!(
            "{} {}",
            if form.enabled { "[x]" } else { "[ ]" },
            i18n::t("backup.enabled")
        );
        section = section.child(
            gated_button(
                editable,
                "backup-enabled",
                toggle_label,
                if form.enabled {
                    theme().success
                } else {
                    theme().muted
                },
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_backup_enabled(cx))),
        );

        section = section.child(schedule_row(
            i18n::t("backup.fCadence").to_string(),
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    choice_button(
                        editable,
                        form.cadence == "daily",
                        "backup-cadence-daily",
                        model::cadence_label("daily"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_backup_cadence("daily", cx))),
                )
                .child(
                    choice_button(
                        editable,
                        form.cadence == "weekly",
                        "backup-cadence-weekly",
                        model::cadence_label("weekly"),
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.set_backup_cadence("weekly", cx)),
                    ),
                ),
            false,
            state.save_errors.cadence,
        ));

        if form.cadence == "weekly" {
            let mut days = div().flex().flex_wrap().items_center().gap(px(6.0));
            for day in model::WEEKDAYS {
                days = days.child(
                    choice_button(
                        editable,
                        form.weekday == day,
                        SharedString::from(format!("backup-weekday-{day}")),
                        model::weekday_label(day),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_backup_weekday(day, cx)),
                    ),
                );
            }
            section = section.child(schedule_row(
                i18n::t("backup.fWeekday").to_string(),
                days,
                state.focused_field.is_none(),
                state.save_errors.weekday,
            ));
        }

        section = section
            .child(schedule_row(
                i18n::t("backup.fTime").to_string(),
                self.backup_input(model::TIME_FIELD, TIME_WIDTH, editable, cx),
                editable && state.focused_field == Some(model::TIME_FIELD),
                state.save_errors.time_of_day,
            ))
            .child(schedule_row(
                i18n::t("backup.fDestination").to_string(),
                self.backup_input(
                    model::DESTINATION_FIELD,
                    DESTINATION_WIDTH,
                    editable,
                    cx,
                ),
                editable && state.focused_field == Some(model::DESTINATION_FIELD),
                state.save_errors.destination,
            ))
            .child(note(i18n::t("backup.fDestinationHelp")))
            .child(schedule_row(
                i18n::t("backup.fRetention").to_string(),
                self.backup_input(
                    model::RETENTION_FIELD,
                    RETENTION_WIDTH,
                    editable,
                    cx,
                ),
                editable && state.focused_field == Some(model::RETENTION_FIELD),
                state.save_errors.retention_count,
            ))
            .child(note(i18n::t("backup.fRetentionHelp")))
            .child(
                div().flex().items_center().gap(px(8.0)).pt(px(6.0)).child(
                    gated_button(
                        editable,
                        "backup-save",
                        if state.saving {
                            i18n::t("backup.saving")
                        } else {
                            i18n::t("backup.save")
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.save_backup_schedule(cx))),
                ),
            );
        if let Some(message) = &state.save_message {
            section = section.child(status_line(
                message.text.clone(),
                if message.ok {
                    theme().success
                } else {
                    theme().danger
                },
            ));
        }

        let (passphrase, pass_level) = model::passphrase_line(schedule.passphrase_configured);
        section = section
            .child(status_line(passphrase, level_color(pass_level)))
            .child(status_line(
                i18n::t_fmt(
                    "backup.timezone",
                    &[("zone", &model::timezone_text(schedule))],
                ),
                theme().muted,
            ))
            .child(settings_row(
                i18n::t("backup.lastRun"),
                model::last_run_value(schedule),
            ))
            .child(status_line(
                format!(
                    "{}: {}",
                    i18n::t("backup.fStatus"),
                    model::status_text(&schedule.last_status)
                ),
                level_color(model::status_level(&schedule.last_status)),
            ));
        if let Some(error) = model::last_error_text(schedule) {
            section = section.child(status_line(
                i18n::t_fmt("backup.lastError", &[("error", &error)]),
                theme().danger,
            ));
        }
        if let Some(file) = model::last_file_text(schedule) {
            section = section.child(status_line(
                i18n::t_fmt("backup.lastFile", &[("file", &file)]),
                theme().muted,
            ));
        }

        let can_run = editable && !state.running;
        let mut list_block = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pt(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("backup.listTitle")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                gated_button(
                                    can_run,
                                    "backup-run",
                                    if state.running {
                                        i18n::t("backup.running")
                                    } else {
                                        i18n::t("backup.runNow")
                                    },
                                    theme().accent,
                                )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.run_backup_now_action(cx)),
                                ),
                            )
                            .child(
                                gated_button(
                                    editable,
                                    "backup-refresh",
                                    if state.backups_loading {
                                        i18n::t("backup.refreshing")
                                    } else {
                                        i18n::t("backup.refresh")
                                    },
                                    theme().text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.backup_refresh_action(cx)
                                })),
                            ),
                    ),
            );
        if let Some(message) = &state.run_message {
            list_block = list_block.child(status_line(
                message.text.clone(),
                if message.ok {
                    theme().success
                } else {
                    theme().danger
                },
            ));
        }
        if let Some(error) = &state.backups_error {
            list_block = list_block.child(status_line(
                format!("{}: {error}", i18n::t("backup.listLoadFailed")),
                theme().danger,
            ));
        }
        match &state.backups {
            Some(list) => {
                if !list.directory.trim().is_empty() {
                    list_block = list_block.child(status_line(
                        i18n::t_fmt("backup.directory", &[("dir", list.directory.trim())]),
                        theme().faint,
                    ));
                }
                if list.backups.is_empty() {
                    list_block = list_block.child(dash_empty(i18n::t("backup.empty")));
                } else {
                    list_block = list_block
                        .child(status_line(
                            i18n::t("backup.caption").to_string(),
                            theme().faint,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .py(px(2.0))
                                .border_b_1()
                                .border_color(rgb(theme().line))
                                .text_size(px(10.0))
                                .text_color(rgb(theme().faint))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(i18n::t("backup.thName")),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(110.0))
                                        .child(i18n::t("backup.thSize")),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(210.0))
                                        .child(i18n::t("backup.thCreated")),
                                ),
                        );
                    for entry in &list.backups {
                        let row = model::backup_row(entry);
                        list_block = list_block.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .py(px(3.0))
                                .border_b_1()
                                .border_color(rgb(theme().line))
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(rgb(theme().text))
                                        .truncate()
                                        .child(row.name),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(110.0))
                                        .text_color(rgb(theme().muted))
                                        .child(row.size),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(210.0))
                                        .text_color(rgb(theme().muted))
                                        .child(row.created),
                                ),
                        );
                    }
                }
            }
            None if state.backups_loading => {
                list_block = list_block.child(status_line(
                    i18n::t("backup.listLoading").to_string(),
                    theme().muted,
                ));
            }
            None if state.backups_error.is_none() => {
                list_block = list_block.child(status_line(
                    i18n::t("backup.listLoading").to_string(),
                    theme().muted,
                ));
            }
            None => {}
        }
        section.child(list_block)
    }

    fn backup_input(
        &self,
        index: usize,
        width: f32,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let state = &self.backup_schedule;
        let active = editable && state.focused_field == Some(index);
        let value = match index {
            model::TIME_FIELD => state.form.time_of_day.clone(),
            model::DESTINATION_FIELD => state.form.destination.clone(),
            model::RETENTION_FIELD => state.form.retention_count.clone(),
            _ => String::new(),
        };
        let placeholder = match index {
            model::TIME_FIELD => "HH:MM",
            model::DESTINATION_FIELD => "D:\\SqlAuditBackups",
            _ => "7",
        };
        let field = div()
            .id(SharedString::from(format!("backup-field-{index}")))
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
            .text_size(px(12.0))
            .text_color(rgb(if editable {
                theme().text
            } else {
                theme().faint
            }));
        let field = if editable {
            field
                .cursor_pointer()
                .child(
                    self.text_field(FieldId::BackupSchedule(index), placeholder, cx)
                        .text_size(px(12.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus_backup_field(index, cx);
                }))
                .hover(|style| {
                    style
                        .border_color(rgb(theme().sel_bar))
                        .bg(rgb(theme().bg3))
                })
        } else {
            field.child(if value.trim().is_empty() {
                placeholder.to_string()
            } else {
                value
            })
        };
        field
    }
}
