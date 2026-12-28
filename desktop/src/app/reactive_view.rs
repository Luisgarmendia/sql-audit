//! Reactive console wiring: background SSE stream lifecycle, channel drain,
//! debounced refresh dispatch, fallback poll cadence, live status indicator
//! and toast rendering/navigation.

use super::*;
use crate::event_stream::{self, StreamEvent};
use crate::reactive::{self, RefreshTarget};
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

impl ControlPlane {
    /// Starts the stream when authenticated and not already running for this
    /// API base. Safe to call after every session start.
    pub(super) fn ensure_stream(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some()
            || self.unauthorized
            || self.needs_login()
            || self.token.is_none()
        {
            self.stop_stream();
            return;
        }
        if self.stream.is_some() && self.stream_base.as_deref() == Some(self.api_base.as_str()) {
            return;
        }
        self.stop_stream();
        let Some(token) = self.token.clone() else {
            return;
        };
        let config = event_stream::StreamConfig::new(
            self.api_base.clone(),
            token,
            event_stream::ALL_TOPICS,
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = event_stream::spawn_stream(config, self.tls.clone(), sender);
        self.stream = Some(handle);
        self.stream_rx = Some(receiver);
        self.stream_base = Some(self.api_base.clone());
        self.reactive.status = reactive::StreamStatus::Connecting;
        cx.notify();
    }

    /// Stops the background stream, drops pending events and clears reactive
    /// transient state. Called on logout, 401, expiry and API base changes.
    pub(super) fn stop_stream(&mut self) {
        if let Some(handle) = self.stream.take() {
            handle.stop();
        }
        self.stream_rx = None;
        self.stream_base = None;
        self.reactive.reset();
        self.last_auto_poll = Instant::now();
    }

    /// Called once per second by the timer loop: fallback polling at 60s
    /// while SSE is live and 15s when disconnected; auto refresh off disables
    /// it; manual refresh is independent.
    pub(super) fn poll_tick(&mut self, cx: &mut Context<Self>) {
        self.poll_desktop_log(cx);
        if self.unauthorized || !self.auto_refresh || self.needs_login() {
            return;
        }
        let elapsed = self.last_auto_poll.elapsed();
        if reactive::poll_due(elapsed, self.reactive.status.is_live(), self.auto_refresh) {
            self.last_auto_poll = Instant::now();
            self.refresh(cx);
        }
    }

    /// Drains stream events without blocking the UI thread, updates status,
    /// queues coalesced refreshes and expires toasts.
    pub(super) fn pump_reactive(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut disconnected = false;
        let events: Vec<StreamEvent> = if let Some(receiver) = &self.stream_rx {
            let mut events = Vec::new();
            loop {
                match receiver.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            events
        } else {
            Vec::new()
        };
        let now = now_ms();
        for event in events {
            self.reactive.on_stream_event(&event, now);
            changed = true;
        }
        if disconnected {
            if let Some(handle) = self.stream.take() {
                handle.stop();
            }
            self.stream_rx = None;
            self.stream_base = None;
            self.reactive.status = reactive::StreamStatus::Idle;
            changed = true;
        }
        let toasts_before = self.reactive.toasts.len();
        let targets = self.reactive.take_due_refreshes(now);
        if self.reactive.toasts.len() != toasts_before {
            changed = true;
        }
        if !targets.is_empty() {
            self.apply_refresh_targets(targets, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn apply_refresh_targets(&mut self, targets: Vec<RefreshTarget>, cx: &mut Context<Self>) {
        if self.needs_login() || self.unauthorized {
            return;
        }
        if targets.contains(&RefreshTarget::All) {
            self.refresh(cx);
            return;
        }
        let has = |want: RefreshTarget| targets.contains(&want);
        if has(RefreshTarget::Dashboard) && self.view == View::Dashboard {
            self.refresh_dashboard(cx);
        }
        if has(RefreshTarget::Audit) && self.view == View::Audit {
            self.refresh(cx);
        }
        if has(RefreshTarget::Alarms) && self.view == View::Alarms {
            self.refresh(cx);
        }
        if has(RefreshTarget::Agents) && self.view == View::Agents {
            self.refresh(cx);
        }
        if self.view == View::Settings {
            if has(RefreshTarget::Settings) {
                self.refresh(cx);
            } else {
                if has(RefreshTarget::Backups) {
                    self.refresh_backup_settings(cx);
                }
                if has(RefreshTarget::Archive) {
                    self.refresh_archive(cx);
                }
                if has(RefreshTarget::Security) {
                    self.refresh_security(cx);
                }
            }
        }
        if has(RefreshTarget::Reports) && self.view == View::Reports {
            self.refresh_reports(cx);
        }
        if has(RefreshTarget::Integrity) && self.view == View::Integridad {
            self.refresh_integrity(cx);
        }
    }

    pub(super) fn render_stream_status(&self) -> Option<Stateful<Div>> {
        if self.needs_login() {
            return None;
        }
        let status = self.reactive.status;
        let color = match status {
            reactive::StreamStatus::Live => theme().success,
            reactive::StreamStatus::Reconnecting => theme().warn,
            reactive::StreamStatus::Connecting => theme().accent,
            reactive::StreamStatus::Idle => theme().faint,
        };
        Some(
            div()
                .id("status-stream")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .tooltip(sidebar::tooltip(
                    i18n::t("reactive.stream.tooltip").to_string(),
                ))
                .child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded(px(3.0))
                        .bg(rgb(color)),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(rgb(color))
                        .child(i18n::t(status.label_key())),
                ),
        )
    }

    fn open_toast_target(&mut self, target: reactive::ToastTarget, cx: &mut Context<Self>) {
        let view = match target {
            reactive::ToastTarget::Alarms => View::Alarms,
            reactive::ToastTarget::Agents => View::Agents,
            reactive::ToastTarget::Settings => View::Settings,
            reactive::ToastTarget::Reports => View::Reports,
            reactive::ToastTarget::Integrity => View::Integridad,
        };
        self.set_view(view, cx);
    }

    pub(super) fn render_toasts(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.needs_login() || self.reactive.toasts.is_empty() {
            return None;
        }
        let hint = format!(
            "{} · {}",
            i18n::t("reactive.toast.center"),
            i18n::t("reactive.toast.hint")
        );
        let toasts = self.reactive.toasts.toasts().iter().map(|toast| {
            let id = toast.id;
            let color = match toast.spec.severity {
                reactive::ToastSeverity::Info => theme().accent,
                reactive::ToastSeverity::Success => theme().success,
                reactive::ToastSeverity::Warn => theme().warn,
                reactive::ToastSeverity::Danger => theme().danger,
            };
            let message = toast.spec.render();
            let target = toast.spec.target;
            let hint = hint.clone();
            div()
                .id(SharedString::from(format!("toast-{id}")))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(color))
                .bg(rgb(theme().bg2))
                .text_size(px(11.0))
                .text_color(rgb(theme().text))
                .cursor_pointer()
                .tooltip(sidebar::tooltip(hint))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reactive.dismiss_toast(id);
                    this.open_toast_target(target, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(rgb(color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(message),
                )
                .child(
                    action_button(
                        format!("toast-dismiss-{id}"),
                        "×",
                        theme().muted,
                    )
                    .tooltip(sidebar::tooltip(
                        i18n::t("reactive.toast.dismiss").to_string(),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.reactive.dismiss_toast(id);
                        cx.notify();
                    })),
                )
        });
        Some(
            div()
                .id("toast-stack")
                .absolute()
                .top(px(42.0))
                .right(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w(px(340.0))
                .max_w_full()
                .occlude()
                .children(toasts),
        )
    }
}
