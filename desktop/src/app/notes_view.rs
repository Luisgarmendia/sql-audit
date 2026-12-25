//! "Ver novedades": the release notes of the versions newer than the installed
//! one, and of the installed one, in a panel over the console.

use std::ops::Range;

use gpui::{rgba, HighlightStyle, StyledText};

use super::*;
use crate::api::ReleaseNotes;

/// Group title the control plane sends for "before updating" notes.
const WARNING_TITLE: &str = "Antes de actualizar";
const LINE_STEP: f32 = 40.0;

/// The open panel. It keeps its own copy of the notes, so a refresh does not
/// change the text being read.
pub(super) struct NotesPanel {
    releases: Vec<ReleaseNotes>,
    /// Before updating, the warnings of every version go on top.
    pending: bool,
    scroll: ScrollHandle,
}

/// Styles of one stretch of an item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub(super) bold: bool,
    pub(super) code: bool,
}

/// An item without its `**bold**` and `` `code` `` marks, and the styled
/// ranges of what is left, in order and without overlaps.
pub(super) fn marked(text: &str) -> (String, Vec<(Range<usize>, Mark)>) {
    // Code first: asterisks inside a code span are code.
    let mut code = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find('`').map(|at| from + at) {
        let Some(close) = text[open + 1..].find('`').map(|at| open + 1 + at) else {
            break;
        };
        if close > open + 1 {
            code.push((open, close));
        }
        from = close + 1;
    }
    // Delimiters to drop, as `(position, length, is_code)`.
    let mut marks: Vec<(usize, usize, bool)> = code
        .iter()
        .flat_map(|&(open, close)| [(open, 1, true), (close, 1, true)])
        .collect();
    let mut opened = None;
    for (at, _) in text.match_indices("**") {
        if code.iter().any(|&(open, close)| at >= open && at <= close) {
            continue;
        }
        // As in Markdown, the marks touch the text they enclose.
        match opened {
            Some(open) if at > open + 2 && !text[..at].ends_with(char::is_whitespace) => {
                marks.extend([(open, 2, false), (at, 2, false)]);
                opened = None;
            }
            _ if text[at + 2..].starts_with(|next: char| !next.is_whitespace()) => {
                opened = Some(at);
            }
            _ => {}
        }
    }
    marks.sort_unstable();

    let mut plain = String::new();
    let mut ranges: Vec<(Range<usize>, Mark)> = Vec::new();
    let mut mark = Mark::default();
    let mut last = 0;
    for (at, len, is_code) in marks.into_iter().chain([(text.len(), 0, false)]) {
        if at > last {
            let start = plain.len();
            plain.push_str(&text[last..at]);
            if mark != Mark::default() {
                ranges.push((start..plain.len(), mark));
            }
        }
        last = at + len;
        match len {
            0 => {}
            _ if is_code => mark.code = !mark.code,
            _ => mark.bold = !mark.bold,
        }
    }
    (plain, ranges)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Block<'a> {
    /// "Antes de actualizar" items of every version, with the version of each.
    Warning(Vec<(&'a str, &'a str)>),
    Release {
        version: &'a str,
        date: &'a str,
        groups: Vec<(&'a str, &'a [String])>,
    },
}

/// The blocks of the panel, in reading order.
pub(super) fn blocks(releases: &[ReleaseNotes], warnings_first: bool) -> Vec<Block<'_>> {
    let warning = |title: &str| warnings_first && title == WARNING_TITLE;
    let warnings: Vec<_> = releases
        .iter()
        .flat_map(|release| {
            release
                .groups
                .iter()
                .filter(|group| warning(&group.title))
                .flat_map(|group| &group.items)
                .map(|item| (release.version.as_str(), item.as_str()))
        })
        .collect();
    let mut blocks = Vec::new();
    if !warnings.is_empty() {
        blocks.push(Block::Warning(warnings));
    }
    blocks.extend(releases.iter().map(|release| {
        Block::Release {
            version: &release.version,
            date: &release.date,
            groups: release
                .groups
                .iter()
                .filter(|group| !warning(&group.title))
                .map(|group| (group.title.as_str(), group.items.as_slice()))
                .collect(),
        }
    }));
    blocks
}

/// Vertical offset after a scroll key: `0` is the top and `-max` the bottom.
/// `None` for keys that do not scroll.
pub(super) fn scrolled(key: &str, offset: f32, max: f32, page: f32) -> Option<f32> {
    let target = match key {
        "down" | "j" => offset - LINE_STEP,
        "up" | "k" => offset + LINE_STEP,
        "pagedown" | "space" => offset - page,
        "pageup" => offset + page,
        "home" => 0.0,
        "end" => -max,
        _ => return None,
    };
    Some(target.clamp(-max.max(0.0), 0.0))
}

/// One bullet with its bold and code marks styled.
fn bullet(item: &str, suffix: Option<String>) -> Div {
    let (plain, ranges) = marked(item);
    let styles = ranges.into_iter().map(|(range, mark)| {
        let mut style = HighlightStyle::default();
        if mark.bold {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if mark.code {
            style.color = Some(rgb(theme().accent).into());
            style.background_color = Some(rgb(theme().bg3).into());
        }
        (range, style)
    });
    let mut text = div()
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .child(StyledText::new(plain).with_highlights(styles));
    if let Some(suffix) = suffix {
        text = text.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().faint))
                .child(suffix),
        );
    }
    div()
        .flex()
        .flex_none()
        .gap(px(6.0))
        .child(div().flex_none().child("•"))
        .child(text)
}

fn heading(text: String, color: u32) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(color))
        .child(text)
}

fn render_block(block: Block<'_>) -> Div {
    let column = div().flex().flex_col().flex_none().gap(px(4.0));
    match block {
        Block::Warning(items) => column
            .p(px(8.0))
            .rounded_sm()
            .border_2()
            .border_color(rgb(theme().warn))
            .child(heading(
                format!(
                    "⚠ {}",
                    i18n::t("notes_view.warning_title").to_uppercase()
                ),
                theme().warn,
            ))
            .children(
                items
                    .into_iter()
                    .map(|(version, item)| bullet(item, Some(api::version_label(version)))),
            ),
        Block::Release {
            version,
            date,
            groups,
        } => {
            let title = format!(
                "{} · {}",
                api::version_label(version),
                format::format_calendar_day(date)
            );
            let mut column = column.child(heading(title, theme().text));
            for (title, items) in groups {
                column = column
                    .child(
                        div()
                            .flex_none()
                            .pt(px(2.0))
                            .text_size(px(10.5))
                            .text_color(rgb(theme().accent))
                            .child(title.to_string()),
                    )
                    .children(items.iter().map(|item| bullet(item, None)));
            }
            column
        }
    }
}

impl ControlPlane {
    /// "Ver novedades" before updating (`pending`), or the notes of the
    /// installed version. Nothing opens when there are none.
    pub(super) fn open_notes(&mut self, pending: bool, cx: &mut Context<Self>) {
        let Some(status) = self.update_status.as_ref() else {
            return;
        };
        let releases = if pending {
            status.pending_notes().map(<[ReleaseNotes]>::to_vec)
        } else {
            status.installed_notes().map(|notes| vec![notes.clone()])
        };
        let Some(releases) = releases else {
            return;
        };
        self.account_menu_open = false;
        self.dropdown.close();
        self.notes_panel = Some(NotesPanel {
            releases,
            pending,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    fn close_notes(&mut self, cx: &mut Context<Self>) {
        self.notes_panel = None;
        cx.notify();
    }

    /// Keys while the panel is open; every key is consumed.
    pub(super) fn notes_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.close_notes(cx);
            return;
        }
        let Some(panel) = &self.notes_panel else {
            return;
        };
        let offset = panel.scroll.offset();
        let page = f32::from(panel.scroll.bounds().size.height) * 0.9;
        let max = f32::from(panel.scroll.max_offset().y);
        if let Some(y) = scrolled(key, f32::from(offset.y), max, page) {
            panel.scroll.set_offset(point(offset.x, px(y)));
            cx.notify();
        }
    }

    /// The panel over the console; it blocks the mouse for what is behind.
    pub(super) fn render_notes(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let panel = self.notes_panel.as_ref()?;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .child(heading(
                if panel.pending {
                    i18n::t("notes_view.title_pending").to_string()
                } else {
                    i18n::t("notes_view.title_installed").to_string()
                },
                theme().accent,
            ))
            .child(
                action_button("notes-close", i18n::t("notes_view.close"), theme().muted)
                    .on_click(cx.listener(|this, _, _, cx| this.close_notes(cx))),
            );
        let body = div()
            .id("notes-scroll")
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(12.0))
            .p(px(12.0))
            .overflow_y_scroll()
            .track_scroll(&panel.scroll)
            .children(
                blocks(&panel.releases, panel.pending)
                    .into_iter()
                    .map(render_block),
            );
        let footer = div()
            .flex_none()
            .px(px(12.0))
            .py(px(4.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .text_size(px(10.0))
            .text_color(rgb(theme().faint))
            .child(i18n::t("notes_view.footer_hints"));
        let window = div()
            .flex()
            .flex_col()
            .w(px(640.0))
            .max_w_full()
            .max_h_full()
            .min_h_0()
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line2))
            .bg(rgb(theme().bg2))
            .child(header)
            .child(body)
            .child(footer);
        Some(
            div()
                .id("notes-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .bg(rgba((theme().bg << 8) | 0xcc))
                .child(window),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::NoteGroup;

    const BOLD: Mark = Mark {
        bold: true,
        code: false,
    };
    const CODE: Mark = Mark {
        bold: false,
        code: true,
    };
    const BOTH: Mark = Mark {
        bold: true,
        code: true,
    };

    /// The plain text and each styled piece of it.
    fn pieces(text: &str) -> (String, Vec<(String, Mark)>) {
        let (plain, ranges) = marked(text);
        let pieces = ranges
            .into_iter()
            .map(|(range, mark)| (plain[range].to_string(), mark))
            .collect();
        (plain, pieces)
    }

    fn styled(plain: &str, pieces: &[(&str, Mark)]) -> (String, Vec<(String, Mark)>) {
        let pieces = pieces
            .iter()
            .map(|(text, mark)| (text.to_string(), *mark))
            .collect();
        (plain.to_string(), pieces)
    }

    #[test]
    fn marks_are_styled_and_never_shown() {
        assert_eq!(
            pieces("**No lo interrumpa.** Use `sqlcmd` ya"),
            styled(
                "No lo interrumpa. Use sqlcmd ya",
                &[("No lo interrumpa.", BOLD), ("sqlcmd", CODE)]
            )
        );
        assert_eq!(
            pieces("**campo `Usuario` visible**"),
            styled(
                "campo Usuario visible",
                &[("campo ", BOLD), ("Usuario", BOTH), (" visible", BOLD)]
            )
        );
        // Asterisks inside code are code.
        assert_eq!(
            pieces("`a ** b` y **fin**"),
            styled("a ** b y fin", &[("a ** b", CODE), ("fin", BOLD)])
        );
        assert_eq!(
            pieces("**a `**` b**"),
            styled("a ** b", &[("a ", BOLD), ("**", BOTH), (" b", BOLD)])
        );
    }

    #[test]
    fn odd_text_stays_as_written() {
        for text in [
            "",
            "sin marcas",
            "2 ** 3",
            "una ` suelta",
            "****",
            "``",
            "a * b * c",
            "<script>alert(1)</script> &amp; [x](y)",
            "señal — «Top 10» 🚀",
        ] {
            assert_eq!(pieces(text), styled(text, &[]), "{text}");
        }
        assert_eq!(
            pieces("ñ **año** 🚀 ** `é`"),
            styled("ñ año 🚀 ** é", &[("año", BOLD), ("é", CODE)])
        );
        assert_eq!(pieces("**a** **"), styled("a **", &[("a", BOLD)]));
    }

    fn release(version: &str, groups: &[(&str, &[&str])]) -> ReleaseNotes {
        ReleaseNotes {
            version: version.to_string(),
            date: "2026-12-24".to_string(),
            groups: groups
                .iter()
                .map(|(title, items)| NoteGroup {
                    title: title.to_string(),
                    items: items.iter().map(|item| item.to_string()).collect(),
                })
                .collect(),
        }
    }

    #[test]
    fn warnings_of_every_version_come_first() {
        let releases = [
            release(
                "0.1.44",
                &[("Novedades", &["n"]), ("Antes de actualizar", &["copia"])],
            ),
            release("0.1.43", &[("Antes de actualizar", &["servidor primero"])]),
        ];
        let blocks = blocks(&releases, true);
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[0],
            Block::Warning(vec![("0.1.44", "copia"), ("0.1.43", "servidor primero")])
        );
        assert_eq!(
            blocks[1],
            Block::Release {
                version: "0.1.44",
                date: "2026-12-24",
                groups: vec![("Novedades", &releases[0].groups[0].items[..])],
            }
        );
        // Every newer version is listed, even with nothing but warnings.
        assert_eq!(
            blocks[2],
            Block::Release {
                version: "0.1.43",
                date: "2026-12-24",
                groups: Vec::new(),
            }
        );
    }

    #[test]
    fn installed_notes_keep_their_groups_in_place() {
        let releases = [release("0.1.42", &[("Antes de actualizar", &["copia"])])];
        assert_eq!(
            blocks(&releases, false),
            [Block::Release {
                version: "0.1.42",
                date: "2026-12-24",
                groups: vec![("Antes de actualizar", &releases[0].groups[0].items[..])],
            }]
        );
        // No warnings, no warning block.
        let plain = [release("0.1.42", &[("Mejoras", &["m"])])];
        assert_eq!(blocks(&plain, true).len(), 1);
    }

    #[test]
    fn keys_scroll_inside_the_content() {
        let at = |key: &str, offset: f32| scrolled(key, offset, 500.0, 200.0);
        assert_eq!(at("down", 0.0), Some(-40.0));
        assert_eq!(at("j", -480.0), Some(-500.0));
        assert_eq!(at("up", -100.0), Some(-60.0));
        assert_eq!(at("k", 0.0), Some(0.0));
        assert_eq!(at("pagedown", 0.0), Some(-200.0));
        assert_eq!(at("space", -400.0), Some(-500.0));
        assert_eq!(at("pageup", -300.0), Some(-100.0));
        assert_eq!(at("home", -300.0), Some(0.0));
        assert_eq!(at("end", 0.0), Some(-500.0));
        assert_eq!(at("r", -100.0), None);
        // Content that fits does not move.
        assert_eq!(scrolled("down", 0.0, 0.0, 200.0), Some(0.0));
    }
}
