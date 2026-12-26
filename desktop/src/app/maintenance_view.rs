//! Alarmas → "Mantenimiento": maintenance windows list, form and CRUD calls.
//! State and validation live in `maintenance_model` (pure, unit tested); this
//! file renders them and spawns the blocking calls.

use super::maintenance_model::{self as model, FormField, MaintenanceForm, WindowState};
use super::*;

const INPUT_WIDTH: f32 = 300.0;
const FIELD_LABEL_WIDTH: f32 = 150.0;

fn state_color(state: WindowState) -> u32 {
    match state {
        WindowState::Active => theme().success,
        WindowState::Upcoming => theme().accent,
        WindowState::Past => theme().faint,
    }
}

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

impl ControlPlane {
    /// GET `/api/maintenance-windows` (viewer readable). Keeps the last list
    /// on a failed reload and drops stale answers by generation.
    pub(super) fn refresh_maintenance(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.maintenance.start_load();
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_maintenance_windows(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.maintenance.is_current(generation) {
                    return;
                }
                match result {
                    Ok(rows) => this.maintenance.finish_load(generation, Ok(rows)),
                    Err(api::FetchError::Unauthorized) => {
                        this.maintenance.finish_load(generation, Err(String::new()));
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.maintenance.finish_load(generation, Err(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Tab click or keyboard cycle inside Alarmas.
    pub(super) fn select_alarm_pane(&mut self, pane: AlarmPane, cx: &mut Context<Self>) {
        let leaving_maintenance = self.alarm_pane == AlarmPane::Maintenance;
        self.alarm_pane = pane;
        self.confirm_delete = None;
        if leaving_maintenance && pane != AlarmPane::Maintenance {
            self.maintenance.leave();
            self.dropdown.close();
        } else if pane == AlarmPane::Maintenance {
            self.refresh_maintenance(cx);
        }
        cx.notify();
    }

    /// Text field of the maintenance form that owns the keyboard, if any.
    pub(super) fn maintenance_focused_field(&self) -> Option<FieldId> {
        if self.view != View::Alarms || self.alarm_pane != AlarmPane::Maintenance {
            return None;
        }
        if !self.maintenance.focused {
            return None;
        }
        let form = self.maintenance.form.as_ref()?;
        if form.saving {
            return None;
        }
        form.active.text_index().map(FieldId::Maintenance)
    }

    pub(super) fn maintenance_edited(&mut self, index: usize) {
        if let Some(form) = self.maintenance.form.as_mut() {
            form.clear_field_error(index);
        }
    }

    pub(super) fn open_maintenance_form(
        &mut self,
        window: Option<&api::MaintenanceWindow>,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        self.dropdown.close();
        self.maintenance.open_form(window);
        self.maintenance_scroll.scroll_to_item(0);
        cx.notify();
    }

    fn close_maintenance_form(&mut self, cx: &mut Context<Self>) {
        self.dropdown.close();
        self.maintenance.close_form();
        cx.notify();
    }

    fn maintenance_click_field(&mut self, field: FormField, cx: &mut Context<Self>) {
        if let Some(form) = self.maintenance.form.as_mut().filter(|form| !form.saving) {
            form.active = field;
        }
        self.maintenance.focused = true;
        cx.notify();
    }

    pub(super) fn set_maintenance_instance(
        &mut self,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(form) = self.maintenance.form.as_mut().filter(|form| !form.saving) {
            form.instance_id = value;
            form.edited();
        }
        self.dropdown.close();
        cx.notify();
    }

    pub(super) fn maintenance_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.is_held && matches!(key, "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        let Some((active, saving)) = self
            .maintenance
            .form
            .as_ref()
            .map(|form| (form.active, form.saving))
        else {
            if key == "escape" && self.maintenance.confirm_delete.is_some() {
                self.maintenance.cancel_delete();
                cx.notify();
            }
            return;
        };
        if saving {
            if key == "escape" {
                self.close_maintenance_form(cx);
            }
            return;
        }
        match key {
            "escape" => self.close_maintenance_form(cx),
            "tab" => {
                if let Some(form) = self.maintenance.form.as_mut() {
                    form.move_active(!event.keystroke.modifiers.shift);
                }
                self.maintenance.focused = true;
                cx.notify();
            }
            "down" => {
                if let Some(form) = self.maintenance.form.as_mut() {
                    form.move_active(true);
                }
                self.maintenance.focused = true;
                cx.notify();
            }
            "up" => {
                if let Some(form) = self.maintenance.form.as_mut() {
                    form.move_active(false);
                }
                self.maintenance.focused = true;
                cx.notify();
            }
            "space" | " " if active == FormField::Instance => {
                self.toggle_picker(Picker::MaintenanceInstance, cx);
            }
            "enter" => self.maintenance_save(cx),
            _ => {}
        }
    }

    pub(super) fn maintenance_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(form) = self
            .maintenance
            .form
            .as_ref()
            .filter(|form| !form.saving)
        else {
            return;
        };
        let payload = model::maintenance_window_payload(form);
        let editing_id = form.editing_id.clone();
        if let Some(form) = self.maintenance.form.as_mut() {
            form.errors = payload.errors.clone();
            if !payload.ok {
                form.save_error = None;
            }
        }
        if !payload.ok {
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            if let Some(form) = self.maintenance.form.as_mut() {
                form.save_error = Some(api::unauthorized_message().to_string());
            }
            cx.notify();
            return;
        };
        if let Some(form) = self.maintenance.form.as_mut() {
            form.saving = true;
            form.save_error = None;
        }
        self.maintenance.action_error = None;
        self.maintenance.notice = None;
        cx.notify();
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    match editing_id.as_deref() {
                        Some(id) => api::update_maintenance_window(
                            &api_base,
                            &token,
                            &tls,
                            id,
                            &payload.body,
                        ),
                        None => {
                            api::create_maintenance_window(&api_base, &token, &tls, &payload.body)
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.maintenance.close_form();
                        this.maintenance.notice =
                            Some(i18n::t("maintenance.saved").to_string());
                        this.refresh_maintenance(cx);
                    }
                    Err(error) => {
                        if let Some(form) = this
                            .maintenance
                            .form
                            .as_mut()
                            .filter(|form| form.saving)
                        {
                            form.saving = false;
                            form.save_error = Some(error);
                        } else {
                            this.maintenance.action_error = Some(format!(
                                "{}: {error}",
                                i18n::t("maintenance.saveFailed")
                            ));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn maintenance_delete_click(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.maintenance.busy_id.is_some() {
            return;
        }
        let Some(id) = self.maintenance.ask_delete(id) else {
            cx.notify();
            return;
        };
        let Some(token) = self.token.clone() else {
            self.maintenance.action_error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        self.maintenance.busy_id = Some(id.clone());
        self.maintenance.action_error = None;
        self.maintenance.notice = None;
        let (api_base, tls) = (self.api_base.clone(), self.tls.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::delete_maintenance_window(&api_base, &token, &tls, &id)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.maintenance.busy_id = None;
                match result {
                    Ok(()) => {
                        this.maintenance.notice =
                            Some(i18n::t("maintenance.deleted").to_string());
                        this.refresh_maintenance(cx);
                    }
                    Err(error) => {
                        this.maintenance.action_error = Some(format!(
                            "{}: {error}",
                            i18n::t("maintenance.deleteFailed")
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn maintenance_cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.maintenance.cancel_delete();
        cx.notify();
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_maintenance(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.maintenance;
        let instances = &snapshot.instances;
        let can = self.can_mutate();
        let zone = format::zone_label();
        let mut column = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        column = column.child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .pt(px(6.0))
                .pb(px(4.0))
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
                                .child(i18n::t("maintenance.title")),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().muted))
                                .whitespace_normal()
                                .child(i18n::t("maintenance.explanation")),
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
                                .child(i18n::t_fmt("maintenance.zoneNote", &[("zone", &zone)])),
                        )
                        .child(
                            gated_button(
                                can,
                                "maintenance-new",
                                i18n::t("maintenance.new"),
                                theme().success,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus_handle, cx);
                                this.open_maintenance_form(None, cx);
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
                    .pb(px(4.0))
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
                            "maintenance-action-dismiss",
                            i18n::t("maintenance.dismiss"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.maintenance.action_error = None;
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
                    .pb(px(4.0))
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
                            "maintenance-notice-dismiss",
                            i18n::t("maintenance.dismiss"),
                            theme().muted,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.maintenance.notice = None;
                            cx.notify();
                        })),
                    ),
            );
        }

        let mut body = div()
            .id("maintenance-scroll")
            .flex()
            .flex_col()
            .gap(px(6.0))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.maintenance_scroll);
        if let Some(form) = &state.form {
            body = body.child(self.render_maintenance_form(form, instances, cx));
        }
        if let Some(error) = &state.error {
            body = body.child(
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
                            .child(format!(
                                "{}: {error}",
                                i18n::t("maintenance.loadFailed")
                            )),
                    )
                    .child(
                        action_button(
                            "maintenance-retry",
                            i18n::t("maintenance.retry"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_maintenance(cx))),
                    ),
            );
        }
        if state.windows.is_none() {
            if state.error.is_none() {
                body = body.child(
                    div()
                        .py(px(8.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t("maintenance.loading")),
                );
            }
        } else {
            let rows = state.windows();
            if rows.is_empty() {
                body = body.child(
                    div()
                        .py(px(8.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().faint))
                        .child(i18n::t("maintenance.empty")),
                );
            } else {
                for window in rows {
                    body = body.child(self.render_maintenance_row(window, instances, now, cx));
                }
            }
        }
        column.child(body)
    }

    fn render_maintenance_row(
        &self,
        window: &api::MaintenanceWindow,
        instances: &[api::Instance],
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = model::window_state(window, now);
        let color = state_color(state);
        let busy = self.maintenance.busy_id.as_deref() == Some(window.id.as_str());
        let can = self.can_mutate() && !busy;
        let confirming = self.maintenance.confirm_delete.as_deref() == Some(window.id.as_str());
        let instance = model::instance_label(window.instance_id.as_deref(), instances);
        let when = format!(
            "{} → {} ({})",
            format::format_exact(&window.starts_at),
            format::format_exact(&window.ends_at),
            format::zone_label()
        );
        let target = window.clone();
        let edit_id = SharedString::from(format!("maintenance-edit-{}", window.id));
        let delete_id = SharedString::from(format!("maintenance-delete-{}", window.id));
        let confirm_id = SharedString::from(format!("maintenance-delete-confirm-{}", window.id));
        let cancel_id = SharedString::from(format!("maintenance-delete-cancel-{}", window.id));
        let row_id_confirm = window.id.clone();
        let row_id_delete = window.id.clone();

        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                gated_button(
                    can,
                    edit_id,
                    i18n::t("maintenance.edit"),
                    theme().text,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_maintenance_form(Some(&target), cx);
                })),
            );
        if confirming {
            actions = actions
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().warn))
                        .child(i18n::t("maintenance.deleteConfirm")),
                )
                .child(
                    gated_button(
                        can,
                        confirm_id,
                        i18n::t("maintenance.confirm"),
                        theme().danger,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.maintenance_delete_click(&row_id_confirm, cx);
                    })),
                )
                .child(
                    action_button(
                        cancel_id,
                        i18n::t("maintenance.cancel"),
                        theme().muted,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.maintenance_cancel_delete(cx)),
                    ),
                );
        } else {
            actions = actions.child(
                gated_button(
                    can,
                    delete_id,
                    i18n::t("maintenance.delete"),
                    theme().danger,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.maintenance_delete_click(&row_id_delete, cx);
                })),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .p(px(8.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line))
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme().text))
                            .child(instance),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(color))
                            .text_size(px(9.5))
                            .text_color(rgb(color))
                            .child(i18n::t(state.key())),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(when),
            )
            .children((!window.note.trim().is_empty()).then(|| {
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().text))
                    .whitespace_normal()
                    .child(window.note.clone())
            }))
            .children((!window.created_by.trim().is_empty()).then(|| {
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t_fmt(
                        "maintenance.createdBy",
                        &[("name", &window.created_by)],
                    ))
            }))
            .child(actions)
    }

    fn render_maintenance_form(
        &self,
        form: &MaintenanceForm,
        instances: &[api::Instance],
        cx: &mut Context<Self>,
    ) -> Div {
        let editing = form.editing();
        let instance_active = self.maintenance.focused && form.active == FormField::Instance;
        let instance_label = model::instance_label(form.instance_id.as_deref(), instances);
        let instance_control = self.render_filter_control(
            "maintenance-instance",
            i18n::t("maintenance.fInstance"),
            instance_label,
            Picker::MaintenanceInstance,
            instance_active,
            cx,
        );
        let starts = self
            .maintenance_text_input(
                model::STARTS_FIELD,
                form.active == FormField::Starts && self.maintenance.focused,
                i18n::t("maintenance.datetimePlaceholder"),
                1,
                cx,
            )
            .into_any_element();
        let ends = self
            .maintenance_text_input(
                model::ENDS_FIELD,
                form.active == FormField::Ends && self.maintenance.focused,
                i18n::t("maintenance.datetimePlaceholder"),
                1,
                cx,
            )
            .into_any_element();
        let note = self
            .maintenance_text_input(
                model::NOTE_FIELD,
                form.active == FormField::Note && self.maintenance.focused,
                i18n::t("maintenance.fNoteHelp"),
                2,
                cx,
            )
            .into_any_element();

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
                            .child(if editing {
                                i18n::t("maintenance.editTitle")
                            } else {
                                i18n::t("maintenance.newTitle")
                            }),
                    )
                    .child(
                        action_button(
                            "maintenance-form-close",
                            i18n::t("maintenance.closeEsc"),
                            theme().muted,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.close_maintenance_form(cx)),
                        ),
                    ),
            )
            .child(instance_control)
            .child(field_row(
                i18n::t("maintenance.fStarts"),
                starts,
                form.errors.starts_local,
            ))
            .child(field_row(
                i18n::t("maintenance.fEnds"),
                ends,
                form.errors.ends_local,
            ))
            .child(field_row(
                i18n::t("maintenance.fNote"),
                note,
                form.errors.note,
            ))
            .child(
                div()
                    .pl(px(FIELD_LABEL_WIDTH + 12.0))
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "maintenance.fZoneNote",
                        &[("zone", &format::zone_label())],
                    )),
            );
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
                    .child(format!("{}: {error}", i18n::t("maintenance.saveFailed"))),
            );
        }
        block.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    gated_button(
                        self.can_mutate() && !form.saving,
                        "maintenance-save",
                        if form.saving {
                            i18n::t("maintenance.saving")
                        } else {
                            i18n::t("maintenance.save")
                        },
                        theme().success,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.maintenance_save(cx))),
                )
                .child(
                    action_button(
                        "maintenance-cancel",
                        i18n::t("maintenance.cancel"),
                        theme().muted,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close_maintenance_form(cx))),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .truncate()
                        .child(i18n::t("maintenance.formHints")),
                ),
        )
    }

    fn maintenance_text_input(
        &self,
        field: usize,
        active: bool,
        placeholder: impl Into<SharedString>,
        lines: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut input = div()
            .id(SharedString::from(format!("maintenance-field-{field}")))
            .flex()
            .flex_none()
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
                theme().bg3
            }))
            .cursor_text()
            .text_size(px(12.0))
            .text_color(rgb(theme().text))
            .child(self.text_field_lines(
                FieldId::Maintenance(field),
                placeholder,
                lines,
                cx,
            ));
        input = if lines > 1 {
            input.items_start().min_h(px(46.0)).py(px(4.0))
        } else {
            input.items_center().h(px(30.0))
        };
        input.on_click(cx.listener(move |this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            if let Some(field) = FormField::from_text_index(field) {
                this.maintenance_click_field(field, cx);
            }
        }))
    }
}
