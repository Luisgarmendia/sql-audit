//! Embedded desktop log viewer for `Ajustes › Registros`.

use std::time::Duration;

use super::*;
use crate::logging::{self, LogScrollIntent};

const LOG_PAGE_FRACTION: f32 = 0.85;
const LOG_LINE_STEP: f32 = 54.0;
const COPY_FEEDBACK: Duration = Duration::from_millis(2000);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DesktopLogKey {
    PageUp,
    PageDown,
    Home,
    End,
    LineUp,
    LineDown,
    Copy,
}

pub(super) fn desktop_log_key(
    key: &str,
    primary: bool,
    shift: bool,
    alt: bool,
) -> Option<DesktopLogKey> {
    if alt {
        return None;
    }
    if primary {
        return (key.eq_ignore_ascii_case("c") && !shift).then_some(DesktopLogKey::Copy);
    }
    match key {
        "pageup" | "page_up" => Some(DesktopLogKey::PageUp),
        "pagedown" | "page_down" => Some(DesktopLogKey::PageDown),
        "home" => Some(DesktopLogKey::Home),
        "end" => Some(DesktopLogKey::End),
        "up" => Some(DesktopLogKey::LineUp),
        "down" => Some(DesktopLogKey::LineDown),
        _ => None,
    }
}

pub(super) fn log_scroll_target(
    action: DesktopLogKey,
    current_y: f32,
    max_y: f32,
    page: f32,
    line_step: f32,
) -> Option<f32> {
    let max_y = max_y.max(0.0);
    let current = current_y.clamp(-max_y, 0.0);
    match action {
        DesktopLogKey::PageUp => Some((current + page.max(1.0)).min(0.0)),
        DesktopLogKey::PageDown => Some((current - page.max(1.0)).max(-max_y)),
        DesktopLogKey::Home => Some(0.0),
        DesktopLogKey::End => Some(-max_y),
        DesktopLogKey::LineUp => Some((current + line_step.max(1.0)).min(0.0)),
        DesktopLogKey::LineDown => Some((current - line_step.max(1.0)).max(-max_y)),
        DesktopLogKey::Copy => None,
    }
}

pub(super) fn log_scrollbar_thumb(
    offset_y: f32,
    max_y: f32,
    viewport_h: f32,
) -> Option<(f32, f32)> {
    if max_y <= 0.5 || viewport_h <= 0.0 {
        return None;
    }
    let content_h = viewport_h + max_y;
    let thumb_h = (viewport_h * viewport_h / content_h)
        .clamp(24.0_f32.min(viewport_h), viewport_h);
    let travel = (viewport_h - thumb_h).max(0.0);
    let progress = (-offset_y / max_y).clamp(0.0, 1.0);
    Some((progress * travel, thumb_h))
}

pub(super) fn format_log_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{:.1} MB", value / MB)
    }
}

fn log_badge(label: String, color: u32) -> Div {
    div()
        .flex_none()
        .px(px(5.0))
        .py(px(1.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(color))
        .text_size(px(9.5))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(label)
}

impl ControlPlane {
    pub(super) fn desktop_log_visible(&self) -> bool {
        !self.unauthorized
            && !self.needs_login()
            && self.view == View::Settings
            && self.settings_active().1 == settings_nav::SettingsSection::Logs
    }

    fn observe_desktop_log_scroll(&mut self) {
        self.desktop_log.observe_scroll(
            f32::from(self.desktop_log_scroll.offset().y),
            f32::from(self.desktop_log_scroll.max_offset().y),
        );
    }

    /// Refreshes the desktop log tail; auto-refresh skips unchanged files by
    /// length/mtime, while `force` rereads for the Refresh button.
    pub(super) fn refresh_desktop_log(&mut self, force: bool, cx: &mut Context<Self>) {
        self.observe_desktop_log_scroll();
        let offset = self.desktop_log_scroll.offset();
        let before_revision = self.desktop_log.revision;
        let changed = self.desktop_log.refresh(&logging::log_path(), force);
        if self.desktop_log.revision != before_revision {
            self.desktop_log_text =
                SharedString::from(self.desktop_log.tail.content.clone());
        }
        match self.desktop_log.take_scroll_intent() {
            Some(LogScrollIntent::Bottom) => self.desktop_log_scroll.scroll_to_bottom(),
            Some(LogScrollIntent::Preserve) => self.desktop_log_scroll.set_offset(offset),
            None => {}
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn poll_desktop_log(&mut self, cx: &mut Context<Self>) {
        if !self.desktop_log_visible() || self.desktop_log.paused {
            return;
        }
        self.refresh_desktop_log(false, cx);
    }

    fn toggle_desktop_log_pause(&mut self, cx: &mut Context<Self>) {
        self.desktop_log.toggle_pause();
        if !self.desktop_log.paused {
            self.refresh_desktop_log(false, cx);
        }
        cx.notify();
    }

    fn follow_desktop_log(&mut self, cx: &mut Context<Self>) {
        self.desktop_log.follow_bottom();
        self.desktop_log.take_scroll_intent();
        self.desktop_log_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn focus_desktop_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.clear_settings_section_focus();
        self.desktop_log.focus();
        cx.notify();
    }

    fn copy_desktop_log(&mut self, cx: &mut Context<Self>) {
        self.desktop_log.focus();
        let text = self.desktop_log.copy_text().to_string();
        if text.is_empty() {
            self.transient_notice(i18n::t("app.log_viewer.copy_empty"), theme().warn, cx);
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let seq = self.desktop_log.mark_copied();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPY_FEEDBACK).await;
            let _ = this.update(cx, |this, cx| {
                if this.desktop_log.clear_copied(seq) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Routes viewer scroll/copy keys only while `Ajustes › Registros` is
    /// active and the log pane has focus (text fields consume keys first).
    pub(super) fn desktop_log_key_event(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.view != View::Settings
            || !self.desktop_log_visible()
            || !self.desktop_log.focused
        {
            return false;
        }
        let (primary, alt) = key_modifiers(&event.keystroke);
        let Some(action) = desktop_log_key(
            event.keystroke.key.as_str(),
            primary,
            event.keystroke.modifiers.shift,
            alt,
        ) else {
            return false;
        };
        if action == DesktopLogKey::Copy {
            self.copy_desktop_log(cx);
            return true;
        }
        self.desktop_log.focus();
        let offset = self.desktop_log_scroll.offset();
        let max_offset = self.desktop_log_scroll.max_offset();
        let viewport = f32::from(self.desktop_log_scroll.bounds().size.height);
        let page = if viewport > 0.0 {
            viewport * LOG_PAGE_FRACTION
        } else {
            LOG_LINE_STEP * 10.0
        };
        if let Some(target) = log_scroll_target(
            action,
            f32::from(offset.y),
            f32::from(max_offset.y),
            page,
            LOG_LINE_STEP,
        ) {
            self.desktop_log_scroll
                .set_offset(point(offset.x, px(target)));
            self.observe_desktop_log_scroll();
            cx.notify();
        }
        true
    }

    pub(super) fn render_desktop_log_viewer(&self, cx: &mut Context<Self>) -> Div {
        let tail = &self.desktop_log.tail;
        let focused = self.desktop_log.focused;
        let paused = self.desktop_log.paused;
        let follow = self.desktop_log.follow_tail;
        let copied = self.desktop_log.copied;

        let line_count = tail.line_count.to_string();
        let lines_label = if tail.line_count == 1 {
            i18n::t_fmt("app.log_viewer.lines_one", &[("lines", &line_count)])
        } else {
            i18n::t_fmt("app.log_viewer.lines_many", &[("lines", &line_count)])
        };
        let status_text = i18n::t_fmt(
            "app.log_viewer.status",
            &[
                ("lines", &lines_label),
                ("size", &format_log_size(tail.total_bytes)),
                (
                    "updated",
                    &format::format_freshness(tail.modified, SystemTime::now()),
                ),
            ],
        );
        let badges = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .when(tail.truncated, |row| {
                row.child(log_badge(
                    i18n::t("app.log_viewer.truncated").to_string(),
                    theme().warn,
                ))
            })
            .when(paused, |row| {
                row.child(log_badge(
                    i18n::t("app.log_viewer.paused").to_string(),
                    theme().warn,
                ))
            })
            .when(follow, |row| {
                row.child(log_badge(
                    i18n::t("app.log_viewer.following").to_string(),
                    theme().success,
                ))
            });
        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(status_text),
            )
            .child(badges);
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                action_button(
                    "desktop-log-refresh",
                    i18n::t("app.log_viewer.refresh"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.refresh_desktop_log(true, cx))),
            )
            .child(
                action_button(
                    "desktop-log-pause",
                    if paused {
                        i18n::t("app.log_viewer.resume")
                    } else {
                        i18n::t("app.log_viewer.pause")
                    },
                    if paused {
                        theme().warn
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_desktop_log_pause(cx))),
            )
            .child(
                action_button(
                    "desktop-log-follow",
                    i18n::t("app.log_viewer.follow"),
                    if follow {
                        theme().accent
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.follow_desktop_log(cx))),
            )
            .child(
                action_button(
                    "desktop-log-copy",
                    if copied {
                        i18n::t("app.log_viewer.copied")
                    } else {
                        i18n::t("app.log_viewer.copy")
                    },
                    if copied {
                        theme().success
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_desktop_log(cx))),
            );
        let hint = div()
            .flex_none()
            .text_size(px(10.0))
            .text_color(rgb(if focused {
                theme().muted
            } else {
                theme().faint
            }))
            .whitespace_normal()
            .child(i18n::t("app.log_viewer.scroll_hint"));

        let mut log_pane = div()
            .id("desktop-log-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .p(px(8.0))
            .font_family(MONO)
            .text_size(px(10.5))
            .line_height(px(15.0))
            .text_color(rgb(theme().detail_text))
            .overflow_y_scroll()
            .track_scroll(&self.desktop_log_scroll);
        if tail.missing {
            log_pane = log_pane.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(rgb(theme().muted))
                    .child(i18n::t_fmt(
                        "app.log_viewer.missing",
                        &[("path", &logging::log_path().display().to_string())],
                    )),
            );
        } else if let Some(error) = &tail.error {
            log_pane = log_pane.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(rgb(theme().danger))
                    .child(i18n::t_fmt(
                        "app.log_viewer.read_error",
                        &[("error", error)],
                    )),
            );
        } else if tail.line_count == 0 {
            log_pane = log_pane.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("app.log_viewer.empty")),
            );
        } else {
            log_pane = log_pane.child(
                div()
                    .flex_none()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(self.desktop_log_text.clone()),
            );
        }
        let thumb = log_scrollbar_thumb(
            f32::from(self.desktop_log_scroll.offset().y),
            f32::from(self.desktop_log_scroll.max_offset().y),
            f32::from(self.desktop_log_scroll.bounds().size.height),
        )
        .map(|(top, height)| {
            div()
                .absolute()
                .top(px(top))
                .right(px(1.0))
                .w(px(4.0))
                .h(px(height))
                .rounded_sm()
                .bg(rgb(if focused {
                    theme().accent
                } else {
                    theme().line2
                }))
        });
        let pane_wrap = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .child(log_pane)
            .children(thumb);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(5.0))
            .p(px(8.0))
            .h(px(380.0))
            .w_full()
            .min_h_0()
            .border_1()
            .border_color(rgb(if focused {
                theme().accent
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_desktop_log(window, cx);
                }),
            )
            .child(toolbar)
            .child(actions)
            .child(hint)
            .child(pane_wrap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_log_keys_route_copy_and_navigation() {
        assert_eq!(
            desktop_log_key("pageup", false, false, false),
            Some(DesktopLogKey::PageUp)
        );
        assert_eq!(
            desktop_log_key("pagedown", false, false, false),
            Some(DesktopLogKey::PageDown)
        );
        assert_eq!(
            desktop_log_key("home", false, false, false),
            Some(DesktopLogKey::Home)
        );
        assert_eq!(
            desktop_log_key("end", false, false, false),
            Some(DesktopLogKey::End)
        );
        assert_eq!(
            desktop_log_key("up", false, false, false),
            Some(DesktopLogKey::LineUp)
        );
        assert_eq!(
            desktop_log_key("down", false, false, false),
            Some(DesktopLogKey::LineDown)
        );
        assert_eq!(
            desktop_log_key("c", true, false, false),
            Some(DesktopLogKey::Copy)
        );
        assert_eq!(desktop_log_key("c", false, false, false), None);
        assert_eq!(desktop_log_key("c", true, true, false), None);
        assert_eq!(desktop_log_key("c", true, false, true), None);
        assert_eq!(desktop_log_key("pageup", true, false, false), None);
    }

    #[test]
    fn desktop_log_scroll_targets_clamp_pages_and_edges() {
        assert_eq!(
            log_scroll_target(DesktopLogKey::PageUp, -100.0, 200.0, 90.0, 18.0),
            Some(-10.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::PageDown, -100.0, 200.0, 90.0, 18.0),
            Some(-190.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::PageUp, -20.0, 200.0, 90.0, 18.0),
            Some(0.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::PageDown, -180.0, 200.0, 90.0, 18.0),
            Some(-200.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::Home, -150.0, 200.0, 90.0, 18.0),
            Some(0.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::End, -150.0, 200.0, 90.0, 18.0),
            Some(-200.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::LineUp, -100.0, 200.0, 90.0, 18.0),
            Some(-82.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::LineDown, -100.0, 200.0, 90.0, 18.0),
            Some(-118.0)
        );
        assert_eq!(
            log_scroll_target(DesktopLogKey::Copy, -100.0, 200.0, 90.0, 18.0),
            None
        );
    }

    #[test]
    fn desktop_log_scrollbar_thumb_hides_when_fits_and_moves_with_offset() {
        assert_eq!(log_scrollbar_thumb(0.0, 0.0, 300.0), None);
        let (top, height) = log_scrollbar_thumb(0.0, 300.0, 300.0).unwrap();
        assert_eq!(top, 0.0);
        assert_eq!(height, 150.0);
        let (bottom, _) = log_scrollbar_thumb(-300.0, 300.0, 300.0).unwrap();
        assert_eq!(bottom, 150.0);
    }

    #[test]
    fn desktop_log_size_formats_bytes_kb_mb() {
        assert_eq!(format_log_size(0), "0 B");
        assert_eq!(format_log_size(512), "512 B");
        assert_eq!(format_log_size(2048), "2.0 KB");
        assert_eq!(format_log_size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn desktop_log_viewer_copy_is_bilingual() {
        use crate::i18n::Lang;
        let table_text = super::super::table_text;
        for (key, es, en) in [
            ("app.log_viewer.refresh", "Actualizar", "Refresh"),
            ("app.log_viewer.pause", "Pausar", "Pause"),
            ("app.log_viewer.resume", "Reanudar", "Resume"),
            ("app.log_viewer.follow", "Seguir cola", "Follow tail"),
            ("app.log_viewer.copy", "Copiar registro", "Copy log"),
            ("app.log_viewer.copied", "Registro copiado", "Log copied"),
        ] {
            assert_eq!(table_text(Lang::Es, key), es, "ES {key}");
            assert_eq!(table_text(Lang::En, key), en, "EN {key}");
        }
        for key in [
            "app.log_viewer.status",
            "app.log_viewer.lines_one",
            "app.log_viewer.lines_many",
            "app.log_viewer.truncated",
            "app.log_viewer.following",
            "app.log_viewer.paused",
            "app.log_viewer.copy_empty",
            "app.log_viewer.empty",
            "app.log_viewer.missing",
            "app.log_viewer.read_error",
            "app.log_viewer.scroll_hint",
        ] {
            assert!(!table_text(Lang::Es, key).trim().is_empty(), "ES {key}");
            assert!(!table_text(Lang::En, key).trim().is_empty(), "EN {key}");
            assert_ne!(table_text(Lang::Es, key), key, "ES {key}");
            assert_ne!(table_text(Lang::En, key), key, "EN {key}");
        }
    }
}
