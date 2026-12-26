//! Reports → "Programados": scheduled report list, form, CRUD and latest
//! download through the native save dialog. State and validation live in
//! `report_schedules_model` (pure, unit tested); this file renders them and
//! spawns the blocking calls.

use super::report_schedules_model::{self as model, ScheduleForm};
use super::*;
use serde_json::json;

const INPUT_WIDTH: f32 = 300.0;
const FIELD_LABEL_WIDTH: f32 = 150.0;

fn field_row(label: &str, control: AnyElement, error: Option<&'static str>) -> Div {
    let mut value = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .min_w_0()
        .child(control);
    if let Some(key) = error {
        value = value.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().danger))
                .whitespace_normal()
                .child(i18n::t(key)),
        );
    }
    div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .child(
            div()
                .flex_none()
                .w(px(FIELD_LABEL_WIDTH))
                .pt(px(6.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(label.to_string()),
        )
        .child(value)
}

fn tag(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(6.0))
        .py(px(1.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(theme().line2))
        .text_size(px(9.5))
        .text_color(rgb(theme().faint))
        .child(text.into())
}

fn fact(label: &str, value: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .min_w(px(170.0))
        .flex_1()
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .child(label.to_string()),
        )
        .child(value)
}

fn preset_label(value: &str) -> String {
    if value.trim().is_empty() {
        i18n::t("report_schedules.fPresetDefault").to_string()
    } else {
        super::reports_view::RiskPreset::from_key(value)
            .label()
            .to_string()
    }
}

impl ControlPlane {
    /// GET `/api/report-schedules` (viewer readable). Keeps the last list on
    /// a failed reload and drops stale answers by generation.
    pub(super) fn refresh_report_schedules(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.reports.schedules.start_load();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_report_schedules(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.reports.schedules.is_current(generation) {
                    return;
                }
                match result {
                    Ok(rows) => this.reports.schedules.finish_load(generation, Ok(rows)),
                    Err(api::FetchError::Unauthorized) => {
                        this.reports.schedules.abort_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.reports.schedules.finish_load(
                            generation,
                            Err(format!(
                                "{}: {error}",
                                i18n::t("report_schedules.loadFailed")
                            )),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// GET `/api/notification-channels`: choices of the schedule form. A
    /// viewer's 403 is ignored like the web console.
    pub(super) fn refresh_report_schedule_channels(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.reports.schedules.start_channels();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_notification_channels(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.reports.schedules.channels_current(generation) {
                    return;
                }
                match result {
                    Ok(rows) => this.reports.schedules.finish_channels(generation, Ok(rows)),
                    Err(api::FetchError::Unauthorized) => {
                        this.reports.schedules.abort_channels(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) if error == auth::viewer_hint() => {
                        this.reports.schedules.abort_channels(generation);
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.reports.schedules.finish_channels(
                            generation,
                            Err(format!(
                                "{}: {error}",
                                i18n::t("report_schedules.loadChannelsFailed")
                            )),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the scheduled reports panel inside the Reports view.
    pub(super) fn show_report_schedules(&mut self, cx: &mut Context<Self>) {
        self.reports.show_schedules = true;
        self.reports.focused = None;
        self.dropdown.close();
        self.refresh_report_schedules(cx);
        self.refresh_report_schedule_channels(cx);
        cx.notify();
    }

    /// Leaves the scheduled reports panel back to the report tab on screen.
    pub(super) fn leave_report_schedules(&mut self, cx: &mut Context<Self>) {
        self.reports.show_schedules = false;
        self.reports.schedules.leave();
        self.dropdown.close();
        cx.notify();
    }

    pub(super) fn open_report_schedule_form(
        &mut self,
        schedule: Option<&api::ReportSchedule>,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        self.dropdown.close();
        self.reports.focused = None;
        self.reports.schedules.open_form(schedule);
        cx.notify();
    }

    fn close_report_schedule_form(&mut self, cx: &mut Context<Self>) {
        self.dropdown.close();
        self.reports.schedules.close_form();
        cx.notify();
    }

    pub(super) fn report_schedule_edited(&mut self, slot: usize) {
        if let Some(form) = self.reports.schedules.form.as_mut() {
            form.clear_field_error(slot);
        }
    }

    /// Applies a select or channel change to the open schedule form.
    pub(super) fn edit_report_schedule_form(
        &mut self,
        change: impl FnOnce(&mut ScheduleForm),
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self
            .reports
            .schedules
            .form
            .as_mut()
            .filter(|form| !form.saving)
        {
            change(form);
            form.set_focus(None);
            form.save_error = None;
        }
        self.dropdown.close();
        cx.notify();
    }

    pub(super) fn save_report_schedule(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(form) = self
            .reports
            .schedules
            .form
            .as_ref()
            .filter(|form| !form.saving)
        else {
            return;
        };
        let payload = model::schedule_payload(form);
        let editing_id = form.editing_id.clone();
        if let Some(form) = self.reports.schedules.form.as_mut() {
            form.errors = payload.errors;
            if !payload.ok {
                form.save_error = None;
            }
        }
        if !payload.ok {
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            if let Some(form) = self.reports.schedules.form.as_mut() {
                form.save_error = Some(api::unauthorized_message().to_string());
            }
            cx.notify();
            return;
        };
        if let Some(form) = self.reports.schedules.form.as_mut() {
            form.saving = true;
            form.save_error = None;
            form.set_focus(None);
        }
        self.reports.schedules.action_error = None;
        self.reports.schedules.notice = None;
        self.dropdown.close();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    match editing_id.as_deref() {
                        Some(id) => api::update_report_schedule(
                            &api_base,
                            &token,
                            &tls,
                            id,
                            &payload.body,
                        ),
                        None => {
                            api::create_report_schedule(&api_base, &token, &tls, &payload.body)
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(saved) => {
                        let name = this
                            .reports
                            .schedules
                            .form
                            .as_ref()
                            .map(|form| model::saved_name(Some(&saved), form))
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| saved.name.clone());
                        this.reports.schedules.close_form();
                        this.reports.schedules.action_error = None;
                        this.reports.schedules.notice = Some(i18n::t_fmt(
                            "report_schedules.saved",
                            &[("name", &name)],
                        ));
                        this.refresh_report_schedules(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        if let Some(form) = this
                            .reports
                            .schedules
                            .form
                            .as_mut()
                            .filter(|form| form.saving)
                        {
                            form.saving = false;
                            form.save_error = Some(message);
                        } else if this.reports.schedules.form.is_none() {
                            this.reports.schedules.action_error = Some(format!(
                                "{}: {message}",
                                i18n::t("report_schedules.saveFailed")
                            ));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_report_schedule(&mut self, schedule: &api::ReportSchedule, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.reports.schedules.busy_id.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.reports.schedules.action_error =
                Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let id = schedule.id.clone();
        let enabled = !schedule.enabled;
        self.reports.schedules.busy_id = Some(id.clone());
        self.reports.schedules.action_error = None;
        self.reports.schedules.notice = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::update_report_schedule(
                        &api_base,
                        &token,
                        &tls,
                        &id,
                        &json!({ "enabled": enabled }),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reports.schedules.busy_id = None;
                match result {
                    Ok(_) => this.refresh_report_schedules(cx),
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        this.reports.schedules.action_error = Some(format!(
                            "{}: {message}",
                            i18n::t("report_schedules.actionFailed")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_report_schedule_click(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.reports.schedules.busy_id.is_some() {
            return;
        }
        let Some(id) = self.reports.schedules.ask_delete(id) else {
            cx.notify();
            return;
        };
        let Some(token) = self.token.clone() else {
            self.reports.schedules.action_error =
                Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        self.reports.schedules.busy_id = Some(id.clone());
        self.reports.schedules.action_error = None;
        self.reports.schedules.notice = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::delete_report_schedule(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reports.schedules.busy_id = None;
                match result {
                    Ok(()) => {
                        this.reports.schedules.notice =
                            Some(i18n::t("report_schedules.deleted").to_string());
                        this.refresh_report_schedules(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        this.reports.schedules.action_error = Some(format!(
                            "{}: {message}",
                            i18n::t("report_schedules.actionFailed")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_report_schedule_delete(&mut self, cx: &mut Context<Self>) {
        self.reports.schedules.cancel_delete();
        cx.notify();
    }

    fn download_report_schedule_latest(
        &mut self,
        schedule: &api::ReportSchedule,
        cx: &mut Context<Self>,
    ) {
        if schedule.last_file.trim().is_empty()
            || self.save_dialog_open
            || self.reports.schedules.download_id.is_some()
        {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.reports.schedules.action_error =
                Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let id = schedule.id.clone();
        let request_id = id.clone();
        let format = schedule.format.clone();
        self.reports.schedules.download_id = Some(id.clone());
        self.reports.schedules.action_error = None;
        self.reports.schedules.notice = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_report_schedule_latest(&api_base, &token, &tls, &request_id, &format)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.reports.schedules.download_id.as_deref() == Some(id.as_str()) {
                    this.reports.schedules.download_id = None;
                }
                match result {
                    Ok(download) => {
                        if this.save_dialog_open {
                            this.reports.schedules.action_error = Some(format!(
                                "{}: {}",
                                i18n::t("report_schedules.downloadFailed"),
                                i18n::t("app.save_dialog.already_open")
                            ));
                        } else {
                            this.open_save_chooser(
                                download.filename,
                                PendingSave::ReportScheduleDownload {
                                    bytes: download.bytes,
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        this.reports.schedules.action_error = Some(format!(
                            "{}: {message}",
                            i18n::t("report_schedules.downloadFailed")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn start_report_schedule_save(
        &mut self,
        bytes: Vec<u8>,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_to_path(&path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(saved) => {
                        let file = saved
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| saved.display().to_string());
                        this.reports.schedules.action_error = None;
                        this.reports.schedules.notice = Some(i18n::t_fmt(
                            "report_schedules.downloaded",
                            &[("file", &file)],
                        ));
                    }
                    Err(message) => {
                        this.reports.schedules.action_error = Some(format!(
                            "{}: {message}",
                            i18n::t("report_schedules.downloadFailed")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn report_schedules_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let pressed = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return false;
        }
        if self.reports.schedules.form.is_some() {
            match pressed {
                "escape" if !event.is_held => self.close_report_schedule_form(cx),
                "enter" if !event.is_held => self.save_report_schedule(cx),
                "tab" => {
                    let channels = self.reports.schedules.channels.len();
                    self.reports
                        .schedules
                        .move_focus(!event.keystroke.modifiers.shift, channels);
                    cx.notify();
                }
                _ => {}
            }
            // Editing keys of a focused text field were already handled by
            // `text_field_key`; no global shortcut acts behind the form.
            return true;
        }
        match pressed {
            "escape" if !event.is_held => {
                if self.reports.schedules.confirm_delete.is_some() {
                    self.cancel_report_schedule_delete(cx);
                } else if self.reports.schedules.action_error.take().is_some()
                    | self.reports.schedules.notice.take().is_some()
                {
                    cx.notify();
                }
                true
            }
            "r" => {
                self.refresh_report_schedules(cx);
                self.refresh_report_schedule_channels(cx);
                true
            }
            "tab" if !event.is_held => {
                self.leave_report_schedules(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn render_report_schedules_content(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.reports.schedules;
        let can = self.can_mutate();
        let zone = format::zone_label();
        let mut column = div().flex().flex_col().gap(px(6.0)).py(px(4.0));
        column = column.child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme().text))
                                .child(i18n::t("report_schedules.title")),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().muted))
                                .whitespace_normal()
                                .child(i18n::t("report_schedules.intro")),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(theme().faint))
                                .child(i18n::t_fmt("report_schedules.zoneNote", &[("zone", &zone)])),
                        )
                        .child(
                            gated_button(
                                can,
                                "report-schedule-new",
                                i18n::t("report_schedules.new"),
                                theme().success,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.open_report_schedule_form(None, cx);
                            })),
                        ),
                ),
        );
        if !can {
            column = column.child(note_line(auth::viewer_hint(), theme().warn));
        }
        if let Some(error) = &state.action_error {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().danger))
                            .whitespace_normal()
                            .child(error.clone()),
                    )
                    .child(
                        action_button(
                            "report-schedule-action-dismiss",
                            i18n::t("report_schedules.dismiss"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reports.schedules.action_error = None;
                            cx.notify();
                        })),
                    ),
            );
        }
        if let Some(notice) = &state.notice {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().success))
                            .whitespace_normal()
                            .child(notice.clone()),
                    )
                    .child(
                        action_button(
                            "report-schedule-notice-dismiss",
                            i18n::t("report_schedules.dismiss"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reports.schedules.notice = None;
                            cx.notify();
                        })),
                    ),
            );
        }
        if let Some(form) = &state.form {
            column = column.child(self.render_report_schedule_form(form, cx));
        }
        if let Some(error) = &state.error {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .p(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme().danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().danger))
                            .whitespace_normal()
                            .child(error.clone()),
                    )
                    .child(
                        action_button(
                            "report-schedule-retry",
                            i18n::t("report_schedules.retry"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_report_schedules(cx))),
                    ),
            );
        }
        if state.schedules.is_none() {
            if state.error.is_none() {
                column = column.child(
                    div()
                        .py(px(8.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t("report_schedules.loading")),
                );
            }
        } else if state.schedules().is_empty() {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(i18n::t("report_schedules.empty")),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().faint))
                            .whitespace_normal()
                            .child(i18n::t("report_schedules.emptyHint")),
                    ),
            );
        } else {
            for schedule in state.schedules() {
                column = column.child(self.render_report_schedule_card(schedule, cx));
            }
        }
        column
    }

    fn render_report_schedule_card(
        &self,
        schedule: &api::ReportSchedule,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.reports.schedules;
        let can = self.can_mutate();
        let busy = state.busy_id.is_some();
        let confirming = state.confirm_delete.as_deref() == Some(schedule.id.as_str());
        let last_file = !schedule.last_file.trim().is_empty();
        let target = schedule.clone();
        let toggle_target = schedule.clone();
        let edit_target = schedule.clone();
        let delete_id = schedule.id.clone();
        let confirm_id = schedule.id.clone();

        let mut main_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(5.0))
            .gap_x(px(8.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme().text))
                    .child(schedule.name.clone()),
            )
            .child(tag(model::kind_label(&schedule.kind)))
            .child(tag(model::range_label(&schedule.range)))
            .child(tag(model::format_label(&schedule.format)));

        let last_run: AnyElement = match model::last_run_text(schedule) {
            Some(time) => {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(11.0))
                    .child(div().text_color(rgb(theme().text)).child(time));
                let status = schedule.last_status.trim();
                if !status.is_empty() {
                    row = row.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(if model::status_ok(status) {
                                theme().success
                            } else {
                                theme().danger
                            }))
                            .child(model::status_label(status).to_string()),
                    );
                }
                row.into_any_element()
            }
            None => div()
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child(i18n::t("report_schedules.neverRun"))
                .into_any_element(),
        };

        let mut actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(5.0))
            .child(
                gated_button(
                    last_file,
                    SharedString::from(format!("report-schedule-download-{}", schedule.id)),
                    i18n::t("report_schedules.downloadLatest"),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.download_report_schedule_latest(&target, cx);
                })),
            )
            .child(
                gated_button(
                    can && !busy,
                    SharedString::from(format!("report-schedule-toggle-{}", schedule.id)),
                    if schedule.enabled {
                        i18n::t("report_schedules.enabledLabel")
                    } else {
                        i18n::t("report_schedules.disabledLabel")
                    },
                    if schedule.enabled {
                        theme().success
                    } else {
                        theme().faint
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_report_schedule(&toggle_target, cx);
                })),
            )
            .child(
                gated_button(
                    can && !busy,
                    SharedString::from(format!("report-schedule-edit-{}", schedule.id)),
                    i18n::t("report_schedules.edit"),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_report_schedule_form(Some(&edit_target), cx);
                })),
            );
        if confirming {
            actions = actions
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().warn))
                        .child(i18n::t_fmt(
                            "report_schedules.deleteConfirm",
                            &[("name", &schedule.name)],
                        )),
                )
                .child(
                    gated_button(
                        can && !busy,
                        SharedString::from(format!("report-schedule-confirm-{}", schedule.id)),
                        i18n::t("report_schedules.confirm"),
                        theme().danger,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_report_schedule_click(&confirm_id, cx);
                    })),
                )
                .child(
                    action_button(
                        SharedString::from(format!("report-schedule-cancel-{}", schedule.id)),
                        i18n::t("report_schedules.cancel"),
                        theme().muted,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_report_schedule_delete(cx);
                    })),
                );
        } else {
            actions = actions.child(
                gated_button(
                    can && !busy,
                    SharedString::from(format!("report-schedule-delete-{}", schedule.id)),
                    i18n::t("report_schedules.delete"),
                    theme().danger,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.delete_report_schedule_click(&delete_id, cx);
                })),
            );
        }

        main_row = main_row.child(div().flex_1());
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line))
            .bg(rgb(theme().bg2))
            .child(main_row)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(fact(
                        i18n::t("report_schedules.fCadence"),
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(model::cadence_text(schedule))
                            .into_any_element(),
                    ))
                    .child(fact(
                        i18n::t("report_schedules.fChannels"),
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .whitespace_normal()
                            .child(model::channel_text(schedule, &state.channels))
                            .into_any_element(),
                    ))
                    .child(fact(
                        i18n::t("report_schedules.lastRun"),
                        last_run,
                    )),
            )
            .child(actions)
    }

    fn report_schedule_text_input(
        &self,
        slot: usize,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.reports.schedules.focused_slot() == Some(slot);
        div()
            .id(SharedString::from(format!("report-schedule-field-{slot}")))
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
            .cursor_text()
            .text_size(px(12.0))
            .text_color(rgb(theme().text))
            .child(self.text_field(FieldId::ReportSchedule(slot), placeholder, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.reports.schedules.set_focused_field(Some(slot));
                cx.notify();
            }))
    }

    fn render_report_schedule_form(
        &self,
        form: &ScheduleForm,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.reports.schedules;
        let can = self.can_mutate();
        let title = if form.editing() {
            i18n::t_fmt(
                "report_schedules.formEditTitle",
                &[("name", &form.editing_name)],
            )
        } else {
            i18n::t("report_schedules.formNewTitle").to_string()
        };

        let name_input = self
            .report_schedule_text_input(model::NAME_FIELD, "", cx)
            .into_any_element();
        let focus = self.reports.schedules.focused_control();
        let kind_control = self.render_filter_control(
            "report-schedule-kind",
            "",
            model::kind_label(&form.kind),
            Picker::ReportScheduleKind,
            focus == Some(model::ScheduleFocus::Kind),
            cx,
        );
        let instance_label = model::instance_label(
            &form.instance_id,
            self.snapshot
                .as_ref()
                .map(|snapshot| snapshot.instances.as_slice())
                .unwrap_or(&[]),
        );
        let instance_control = self.render_filter_control(
            "report-schedule-instance",
            "",
            instance_label,
            Picker::ReportScheduleInstance,
            focus == Some(model::ScheduleFocus::Instance),
            cx,
        );
        let range_control = self.render_filter_control(
            "report-schedule-range",
            "",
            model::range_label(&form.range),
            Picker::ReportScheduleRange,
            focus == Some(model::ScheduleFocus::Range),
            cx,
        );
        let cadence_control = self.render_filter_control(
            "report-schedule-cadence",
            "",
            model::cadence_label(&form.cadence),
            Picker::ReportScheduleCadence,
            focus == Some(model::ScheduleFocus::Cadence),
            cx,
        );
        let time_input = self
            .report_schedule_text_input(model::TIME_FIELD, "HH:MM", cx)
            .into_any_element();
        let format_control = self.render_filter_control(
            "report-schedule-format",
            "",
            model::format_label(&form.format),
            Picker::ReportScheduleFormat,
            focus == Some(model::ScheduleFocus::Format),
            cx,
        );

        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line2))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme().accent))
                            .child(title),
                    )
                    .child(
                        action_button(
                            "report-schedule-form-close",
                            i18n::t("report_schedules.closeEsc"),
                            theme().muted,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.close_report_schedule_form(cx)),
                        ),
                    ),
            )
            .child(field_row(
                i18n::t("report_schedules.fName"),
                name_input,
                form.errors.name,
            ))
            .child(field_row(
                i18n::t("report_schedules.fKind"),
                kind_control,
                form.errors.kind,
            ))
            .child(field_row(
                i18n::t("report_schedules.fInstance"),
                instance_control,
                None,
            ));
        if form.kind == "principal" {
            let principal = self
                .report_schedule_text_input(model::PRINCIPAL_FIELD, "*", cx)
                .into_any_element();
            block = block.child(field_row(
                i18n::t("report_schedules.fPrincipal"),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(principal)
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("report_schedules.fPrincipalHelp")),
                    )
                    .into_any_element(),
                None,
            ));
        }
        if form.kind == "risk" {
            let preset_control = self.render_filter_control(
                "report-schedule-preset",
                "",
                preset_label(&form.preset),
                Picker::ReportSchedulePreset,
                focus == Some(model::ScheduleFocus::Preset),
                cx,
            );
            block = block.child(field_row(
                i18n::t("report_schedules.fPreset"),
                preset_control,
                None,
            ));
        }
        block = block
            .child(field_row(
                i18n::t("report_schedules.fRange"),
                range_control,
                form.errors.range,
            ))
            .child(field_row(
                i18n::t("report_schedules.fCadence"),
                cadence_control,
                form.errors.cadence,
            ));
        if form.cadence == "weekly" {
            let weekday = model::parse_weekday(&form.weekday).unwrap_or(0);
            let weekday_control = self.render_filter_control(
                "report-schedule-weekday",
                "",
                model::weekday_label(weekday),
                Picker::ReportScheduleWeekday,
                focus == Some(model::ScheduleFocus::Weekday),
                cx,
            );
            block = block.child(field_row(
                i18n::t("report_schedules.fWeekday"),
                weekday_control,
                form.errors.weekday,
            ));
        }
        block = block
            .child(field_row(
                i18n::t("report_schedules.fTime"),
                time_input,
                form.errors.time_of_day,
            ))
            .child(field_row(
                i18n::t("report_schedules.fFormat"),
                format_control,
                form.errors.format,
            ));

        let mut channel_area = div().flex().flex_col().gap(px(3.0)).min_w_0();
        if state.channels.is_empty() {
            let text = if state.channels_loading {
                i18n::t("channels_view.loading").to_string()
            } else {
                i18n::t("report_schedules.noChannelsAvailable").to_string()
            };
            channel_area = channel_area.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(text),
            );
        } else {
            let mut chips = div().flex().flex_wrap().items_center().gap(px(4.0));
            for (index, channel) in state.channels.iter().enumerate() {
                let id = channel.id.clone();
                let on = form.channel_ids.iter().any(|known| known == &channel.id);
                let focused = focus == Some(model::ScheduleFocus::Channel(index));
                let suffix = if channel.enabled == Some(false) {
                    i18n::t("report_schedules.disabledSuffix")
                } else {
                    ""
                };
                let base = format!(
                    "{} {} ({})",
                    if on { "[x]" } else { "[ ]" },
                    channel.name,
                    model::channel_kind_label(&channel.kind),
                );
                let label = if suffix.is_empty() {
                    base
                } else {
                    format!("{base} {suffix}")
                };
                chips = chips.child(
                    div()
                        .id(SharedString::from(format!(
                            "report-schedule-channel-{}",
                            channel.id
                        )))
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
                        .bg(rgb(if on {
                            theme().selection
                        } else {
                            theme().bg2
                        }))
                        .cursor_pointer()
                        .text_size(px(10.5))
                        .text_color(rgb(if on {
                            theme().text
                        } else {
                            theme().muted
                        }))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_report_schedule_form(
                                |form| model::toggle_channel(form, &id),
                                cx,
                            );
                        })),
                );
            }
            channel_area = channel_area.child(chips);
        }
        channel_area = channel_area.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("report_schedules.noChannelHint")),
        );
        if form.errors.channel_ids.is_some() || state.channels_error.is_some() {
            if let Some(key) = form.errors.channel_ids {
                channel_area = channel_area.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().danger))
                        .child(i18n::t(key)),
                );
            }
            if let Some(error) = &state.channels_error {
                channel_area = channel_area.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().danger))
                        .whitespace_normal()
                        .child(error.clone()),
                );
            }
        }
        block = block.child(field_row(
            i18n::t("report_schedules.fChannels"),
            channel_area.into_any_element(),
            None,
        ));

        let enabled_focused = focus == Some(model::ScheduleFocus::Enabled);
        let mut enabled_control = div()
            .id("report-schedule-enabled")
            .flex()
            .items_center()
            .h(px(22.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(rgb(if form.enabled {
                theme().success
            } else {
                theme().faint
            }))
            .child(if form.enabled { "[x]" } else { "[ ]" })
            .on_click(cx.listener(|this, _, _, cx| {
                this.edit_report_schedule_form(|form| form.enabled = !form.enabled, cx);
            }));
        if enabled_focused {
            enabled_control = enabled_control
                .px(px(4.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().sel_bar));
        }
        block = block.child(field_row(
            i18n::t("report_schedules.fEnabled"),
            enabled_control.into_any_element(),
            None,
        ));

        if let Some(error) = &form.save_error {
            block = block.child(
                div()
                    .p(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme().danger))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(format!(
                        "{}: {error}",
                        i18n::t("report_schedules.saveFailed")
                    )),
            );
        }
        block.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    gated_button(
                        can && !form.saving,
                        "report-schedule-save",
                        if form.saving {
                            i18n::t("report_schedules.saving")
                        } else {
                            i18n::t("report_schedules.save")
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.save_report_schedule(cx))),
                )
                .child(
                    action_button(
                        "report-schedule-cancel",
                        i18n::t("report_schedules.cancel"),
                        theme().muted,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close_report_schedule_form(cx))),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .truncate()
                        .child(i18n::t("report_schedules.formHints")),
                ),
        )
    }
}
