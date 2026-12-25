//! Ajustes → "Archivo": cold archive settings, signing key, archived days with
//! verification and the consult session that puts the audit log in archived
//! mode. State and rules live in `archive_model` (pure, unit tested); this file
//! holds the keyboard routing, the blocking API calls and the rendering.

use std::collections::HashMap;

use super::archive_model::{self as model, Level};
use super::*;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

/// Field positions in [`ArchiveState::form`].
pub const DESTINATION: usize = 0;
pub const FROM_DAY: usize = 1;
pub const TO_DAY: usize = 2;
const INPUT_WIDTH: f32 = 320.0;
const DAY_WIDTH: f32 = 130.0;

pub struct ArchiveState {
    settings: Option<model::ArchiveSettings>,
    load_error: Option<String>,
    loading: bool,
    generation: u64,
    /// Draft of the enable toggle (saved with the destination).
    enabled: bool,
    pub form: MiniForm,
    pub focused: bool,
    saving: bool,
    message: Option<(bool, String)>,
    days: Option<model::ArchiveDays>,
    days_error: Option<String>,
    days_offset: usize,
    verifying: Option<String>,
    results: HashMap<String, Result<model::VerifyResult, String>>,
    key_busy: bool,
    pub consult: model::ConsultState,
}

impl ArchiveState {
    pub fn new() -> Self {
        Self {
            settings: None,
            load_error: None,
            loading: false,
            generation: 0,
            enabled: false,
            form: MiniForm::new(vec![
                MiniField::text(
                    i18n::t("archive_view.field_destination"),
                    "",
                ),
                MiniField::text(i18n::t("archive_view.field_from"), ""),
                MiniField::text(i18n::t("archive_view.field_to"), ""),
            ]),
            focused: false,
            saving: false,
            message: None,
            days: None,
            days_error: None,
            days_offset: 0,
            verifying: None,
            results: HashMap::new(),
            key_busy: false,
            consult: model::ConsultState::default(),
        }
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    fn focus(&mut self, index: usize) {
        self.focused = true;
        self.form.set_active(index);
    }

    fn edited(&mut self) {
        self.message = None;
        self.consult.error = None;
    }
}

fn level_color(level: Level) -> u32 {
    match level {
        Level::Ok => theme().success,
        Level::Warn => theme().warn,
        Level::Bad => theme().danger,
        Level::Muted => theme().muted,
    }
}

impl ControlPlane {
    /// Loads the settings and the first page of archived days (admin only).
    pub(super) fn refresh_archive(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() || !self.session_is_admin() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let state = &mut self.archive;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        state.loading = true;
        let offset = state.days_offset;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let settings = model::fetch_settings(&api_base, &token, &tls);
                    let days = model::fetch_days(&api_base, &token, &tls, offset);
                    (settings, days)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.archive;
                if state.generation != generation {
                    return;
                }
                state.loading = false;
                match result.0 {
                    Ok(settings) => {
                        if !state.focused && !state.saving {
                            state.enabled = settings.enabled;
                            state.form.fields[DESTINATION].set_value(settings.destination.clone());
                        }
                        state.settings = Some(settings);
                        state.load_error = None;
                    }
                    Err(error) => state.load_error = Some(error),
                }
                match result.1 {
                    Ok(days) => {
                        state.days = Some(days);
                        state.days_error = None;
                    }
                    Err(error) => state.days_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn archive_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.channels.focused = false;
        self.archive.focus(index);
        cx.notify();
    }

    /// Key press while an Archivo field owns the keyboard.
    pub(super) fn archive_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let outcome = self
            .archive
            .form
            .handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            });
        match outcome {
            KeyOutcome::Submit if self.archive.form.active == DESTINATION => self.archive_save(cx),
            KeyOutcome::Submit => self.archive_consult(cx),
            KeyOutcome::Cancel => {
                self.archive.blur();
                cx.notify();
            }
            KeyOutcome::Ignored => {}
            KeyOutcome::Edited | KeyOutcome::Moved => cx.notify(),
        }
    }

    pub(super) fn archive_edited(&mut self) {
        self.archive.edited();
    }

    fn archive_toggle_enabled(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        self.archive.enabled = !self.archive.enabled;
        self.archive.message = None;
        cx.notify();
    }

    fn archive_save(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.archive.saving {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let state = &mut self.archive;
        let body = match model::settings_body(state.enabled, state.form.value(DESTINATION)) {
            Ok(body) => body,
            Err(error) => {
                state.message = Some((false, error));
                cx.notify();
                return;
            }
        };
        state.saving = true;
        state.message = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { model::update_settings(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.archive;
                state.saving = false;
                match result {
                    Ok(settings) => {
                        state.enabled = settings.enabled;
                        state.form.fields[DESTINATION].set_value(settings.destination.clone());
                        state.settings = Some(settings);
                        state.message = Some((
                            true,
                            i18n::t("archive_view.saved").to_string(),
                        ));
                    }
                    // The server's text says why the destination was refused.
                    Err(error) => state.message = Some((false, error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn archive_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        let total = self.archive.days.as_ref().map_or(0, |days| days.total) as usize;
        let current = self.archive.days_offset;
        let next = if forward {
            (current + model::DAYS_PAGE < total).then_some(current + model::DAYS_PAGE)
        } else {
            (current > 0).then(|| current.saturating_sub(model::DAYS_PAGE))
        };
        if let Some(offset) = next {
            self.archive.days_offset = offset;
            self.refresh_archive(cx);
        }
    }

    fn archive_verify(&mut self, day: String, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.archive.verifying.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.archive.verifying = Some(day.clone());
        self.archive.results.remove(&day);
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let requested = day.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { model::verify_day(&api_base, &token, &tls, &requested) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.archive.verifying = None;
                this.archive.results.insert(day, result);
                // The list shows the status each unit has now.
                this.refresh_archive(cx);
            });
        })
        .detach();
    }

    /// "Descargar clave pública": the save dialog first, then the download.
    fn archive_download_key(&mut self, cx: &mut Context<Self>) {
        if self.archive.key_busy {
            return;
        }
        self.open_save_chooser(
            model::PUBLIC_KEY_FILENAME.to_string(),
            PendingSave::ArchiveKey,
            cx,
        );
    }

    pub(super) fn start_archive_key_save(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        self.archive.key_busy = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let bytes = model::fetch_public_key(&api_base, &token, &tls)?;
                    api::save_to_path(&path, &bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.archive.key_busy = false;
                match result {
                    Ok(path) => this.set_notice(
                        i18n::t_fmt(
                            "archive_view.key_saved",
                            &[("path", &path.display().to_string())],
                        ),
                        theme().success,
                        cx,
                    ),
                    Err(message) => this.set_notice(message, theme().danger, cx),
                }
            });
        })
        .detach();
    }

    /// "Consultar": loads the day range and opens the audit log in archived mode.
    fn archive_consult(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let state = &mut self.archive;
        let (from, to) =
            match model::validate_range(state.form.value(FROM_DAY), state.form.value(TO_DAY)) {
                Ok(range) => range,
                Err(error) => {
                    state.consult.error = Some(error);
                    cx.notify();
                    return;
                }
            };
        if !state.consult.begin() {
            cx.notify();
            return;
        }
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { model::create_consult(&api_base, &token, &tls, &from, &to) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let opened = result.is_ok();
                this.archive.consult.finish(result);
                if opened {
                    this.open_archived_audit(cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Switches to the audit log bound to the open consult session.
    pub(super) fn open_archived_audit(&mut self, cx: &mut Context<Self>) {
        if self.archive.consult.session().is_none() {
            return;
        }
        self.archive.blur();
        self.filters = Filters::cleared();
        self.set_search_draft(String::new());
        self.set_label_draft(String::new());
        self.set_statement_draft(String::new());
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        self.set_expanded_event(None);
        self.view = View::Audit;
        self.filters_changed(cx);
    }

    /// Leaves archived mode: drops the session on the server and shows the
    /// live events again.
    pub(super) fn exit_archived_mode(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.archive.consult.clear() else {
            return;
        };
        if let Some(token) = self.token.clone() {
            let api_base = self.api_base.clone();
            let tls = self.tls.clone();
            cx.spawn(async move |this, cx| {
                let executor = cx.background_executor().clone();
                let result = executor
                    .spawn(async move { model::delete_consult(&api_base, &token, &tls, &session) })
                    .await;
                if result.is_err() {
                    let _ = this.update(cx, |this, cx| {
                        this.transient_notice(
                            i18n::t("archive_view.close_session_failed"),
                            theme().warn,
                            cx,
                        );
                    });
                }
            })
            .detach();
        }
        self.filters_changed(cx);
    }

    /// Events fetch failed: when the consult session expired, go back to live data.
    pub(super) fn archive_session_lost(&mut self, message: &str, cx: &mut Context<Self>) -> bool {
        if self.archive.consult.session_id().is_none() || !model::is_session_gone(message) {
            return false;
        }
        self.archive.consult.clear();
        self.transient_notice(
            i18n::t("archive_view.session_expired"),
            theme().warn,
            cx,
        );
        self.filters_changed(cx);
        true
    }

    /// Filters of a fetch: the user's, bound to the consult session when open.
    pub(super) fn fetch_filters(&self) -> Filters {
        let mut filters = self.filters.clone();
        filters.archive_session = self.archive.consult.session_id().map(str::to_string);
        filters
    }

    // ---- rendering -----------------------------------------------------

    /// Banner of the audit log while it shows archived data.
    pub(super) fn render_archived_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = self.archive.consult.session()?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .mb(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().warn))
                .bg(rgb(theme().bg2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme().warn))
                        .whitespace_normal()
                        .child(i18n::t_fmt(
                            "archive_view.banner_note",
                            &[("banner", &session.banner())],
                        )),
                )
                .child(
                    action_button(
                        "archived-exit",
                        i18n::t("archive_view.leave_archived"),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.exit_archived_mode(cx))),
                ),
        )
    }

    pub(super) fn render_archive_section(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.archive;
        let hint = if state.loading {
            i18n::t("archive_view.hint_loading")
        } else {
            i18n::t("archive_view.hint")
        };
        let mut section = dash_section(i18n::t("archive_view.title"), hint.to_string());
        let note = |text: &str| {
            div()
                .pt(px(4.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(text.to_string())
        };
        let status_line = |text: String, color: u32| {
            div()
                .pt(px(4.0))
                .text_size(px(11.0))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(text)
        };
        if let Some(error) = &state.load_error {
            section = section.child(status_line(
                i18n::t_fmt(
                    "archive_view.load_error",
                    &[("error", error)],
                ),
                theme().danger,
            ));
        }
        let Some(settings) = &state.settings else {
            return if state.load_error.is_some() {
                section
            } else {
                section.child(status_line(
                    i18n::t("archive_view.loading").to_string(),
                    theme().muted,
                ))
            };
        };

        let enabled = state.enabled;
        section = section
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        action_button(
                            "archive-enabled",
                            i18n::t_fmt(
                                "archive_view.toggle",
                                &[
                                    ("mark", if enabled { "[x]" } else { "[ ]" }),
                                    (
                                        "state",
                                        if enabled {
                                            i18n::t("archive_view.state_enabled")
                                        } else {
                                            i18n::t("archive_view.state_disabled")
                                        },
                                    ),
                                ],
                            ),
                            if enabled {
                                theme().success
                            } else {
                                theme().muted
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.archive_toggle_enabled(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(6.0))
                    .child(self.archive_label(DESTINATION))
                    .child(self.archive_input(DESTINATION, INPUT_WIDTH, cx))
                    .child(
                        gated_button(
                            self.can_mutate(),
                            "archive-save",
                            if state.saving {
                                i18n::t("archive_view.saving")
                            } else {
                                i18n::t("archive_view.save")
                            },
                            theme().success,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.archive_save(cx))),
                    ),
            )
            .child(note(i18n::t("archive_view.destination_note")));
        if let Some((ok, text)) = &state.message {
            section = section.child(status_line(
                text.clone(),
                if *ok { theme().success } else { theme().danger },
            ));
        }
        let (key_text, key_level) = settings.key_status();
        section = section
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(level_color(key_level)))
                            .child(key_text),
                    )
                    .child(
                        action_button(
                            "archive-download-key",
                            if state.key_busy {
                                i18n::t("archive_view.downloading")
                            } else {
                                i18n::t("archive_view.download_key")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.archive_download_key(cx))),
                    ),
            )
            .child(note(i18n::t("archive_view.key_note")));
        if settings.key_error.as_deref().is_some_and(|e| !e.is_empty()) {
            section = section.child(note(i18n::t("archive_view.key_restore_note")));
        }

        section = section.child(self.render_archive_days(cx));
        section.child(self.render_archive_consult(cx))
    }

    fn render_archive_days(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.archive;
        let mut block = div().flex().flex_col().pt(px(10.0)).child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().faint))
                .child(i18n::t("archive_view.days_title")),
        );
        if let Some(error) = &state.days_error {
            block = block.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "archive_view.days_error",
                        &[("error", error)],
                    )),
            );
        }
        let Some(days) = &state.days else {
            return block;
        };
        if days.items.is_empty() {
            return block.child(dash_empty(i18n::t("archive_view.days_empty")));
        }
        let mut previous_day = "";
        for (index, item) in days.items.iter().enumerate() {
            let row = model::day_row(item);
            let first_of_day = item.day != previous_day;
            previous_day = item.day.as_str();
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(10.0))
                .gap_y(px(2.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(rgb(theme().line))
                .child(
                    div()
                        .flex_none()
                        .w(px(210.0))
                        .text_size(px(11.5))
                        .text_color(rgb(theme().text))
                        .child(row.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(90.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(row.rows.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(70.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(row.size.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.0))
                        .text_size(px(11.0))
                        .text_color(rgb(level_color(row.level)))
                        .whitespace_normal()
                        .child(row.status.clone()),
                );
            if first_of_day {
                let day = row.day.clone();
                let busy = state.verifying.as_deref() == Some(row.day.as_str());
                line = line.child(
                    gated_button(
                        self.can_mutate(),
                        SharedString::from(format!("archive-verify-{index}")),
                        if busy {
                            i18n::t("archive_view.verifying")
                        } else {
                            i18n::t("archive_view.verify")
                        },
                        theme().accent,
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.archive_verify(day.clone(), cx)),
                    ),
                );
            }
            block = block.child(line).child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "archive_view.location",
                        &[("location", &row.location)],
                    )),
            );
            let next_day = days.items.get(index + 1).map(|next| next.day.as_str());
            if next_day != Some(item.day.as_str()) {
                block = block.children(self.render_verify_result(&row.day));
            }
        }
        let total = days.total.max(0) as usize;
        let from = state.days_offset + 1;
        let to = (state.days_offset + days.items.len()).min(total);
        let prev = pager_button("archive-prev", i18n::t("archive_view.prev"), state.days_offset > 0);
        let prev = if state.days_offset > 0 {
            prev.on_click(cx.listener(|this, _, _, cx| this.archive_page(false, cx)))
        } else {
            prev
        };
        let has_next = state.days_offset + model::DAYS_PAGE < total;
        let next = pager_button("archive-next", i18n::t("archive_view.next"), has_next);
        let next = if has_next {
            next.on_click(cx.listener(|this, _, _, cx| this.archive_page(true, cx)))
        } else {
            next
        };
        block.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t_fmt(
                            "archive_view.range_of",
                            &[
                                ("from", &from.to_string()),
                                ("to", &to.to_string()),
                                ("total", &total.to_string()),
                            ],
                        )),
                )
                .child(prev)
                .child(next),
        )
    }

    fn render_verify_result(&self, day: &str) -> Option<Div> {
        let result = self.archive.results.get(day)?;
        let mut block = div().flex().flex_col().pl(px(12.0)).pb(px(4.0));
        match result {
            Err(error) => {
                block = block.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme().danger))
                        .whitespace_normal()
                        .child(i18n::t_fmt(
                            "archive_view.verify_failed",
                            &[("day", day), ("error", error)],
                        )),
                );
            }
            Ok(result) => {
                let failed = result.files.iter().any(|f| !f.ok && f.skipped.is_empty());
                block = block.child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if failed || !result.ok && result.files.is_empty() {
                            theme().danger
                        } else {
                            theme().success
                        }))
                        .whitespace_normal()
                        .child(model::verify_summary(result)),
                );
                for (text, level) in model::verify_file_lines(result) {
                    block = block.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(level_color(level)))
                            .whitespace_normal()
                            .child(text),
                    );
                }
            }
        }
        Some(block)
    }

    fn render_archive_consult(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.archive;
        let mut block = div().flex().flex_col().pt(px(10.0)).child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme().faint))
                .child(i18n::t("archive_view.consult_title")),
        );
        block = block.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .pt(px(4.0))
                .child(self.archive_label(FROM_DAY))
                .child(self.archive_input(FROM_DAY, DAY_WIDTH, cx))
                .child(self.archive_label(TO_DAY))
                .child(self.archive_input(TO_DAY, DAY_WIDTH, cx))
                .child(
                    gated_button(
                        self.can_mutate(),
                        "archive-consult",
                        if state.consult.creating {
                            i18n::t("archive_view.loading_short")
                        } else {
                            i18n::t("archive_view.consult")
                        },
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.archive_consult(cx))),
                ),
        );
        if let Some(error) = &state.consult.error {
            block = block.child(
                div()
                    .pt(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        if let Some(session) = state.consult.session() {
            block = block.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().warn))
                            .child(session.banner()),
                    )
                    .child(
                        action_button(
                            "archive-open",
                            i18n::t("archive_view.open_archived"),
                            theme().accent,
                        )
                            .on_click(cx.listener(|this, _, _, cx| this.open_archived_audit(cx))),
                    )
                    .child(
                        action_button(
                            "archive-close",
                            i18n::t("archive_view.close_session"),
                            theme().text,
                        )
                            .on_click(cx.listener(|this, _, _, cx| this.exit_archived_mode(cx))),
                    ),
            );
        }
        block.child(
            div()
                .pt(px(4.0))
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("archive_view.consult_note")),
        )
    }

    fn archive_label(&self, index: usize) -> Div {
        let active = self.archive.focused && self.archive.form.active == index;
        div()
            .flex_none()
            .text_size(px(11.0))
            .text_color(rgb(if active { theme().text } else { theme().muted }))
            .child(self.archive.form.fields[index].label.clone())
    }

    fn archive_input(&self, index: usize, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.archive.focused && self.archive.form.active == index;
        let placeholder = if index == DESTINATION {
            i18n::t("archive_view.dest_placeholder")
        } else {
            "2026-01-31"
        };
        div()
            .id(SharedString::from(format!("archive-field-{index}")))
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
            .text_color(rgb(theme().text))
            .child(
                self.text_field(FieldId::Archive(index), placeholder, cx)
                    .text_size(px(12.0)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.archive_click_field(index, cx);
            }))
            .hover(|style| {
                style
                    .border_color(rgb(theme().sel_bar))
                    .bg(rgb(theme().bg3))
            })
    }
}
