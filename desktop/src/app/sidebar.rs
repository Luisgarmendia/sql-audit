//! Sidebar rail: embedded Lucide icons (ISC, see `assets/icons/LICENSE`), the
//! collapsed/expanded width and the persisted collapsed preference.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{
    div, prelude::*, px, rgb, svg, AnyView, App, AssetSource, Context, Render, SharedString, Svg,
    Window,
};

use super::View;
use crate::theme::{self, theme};

pub const EXPANDED_WIDTH: f32 = 232.0;
pub const COLLAPSED_WIDTH: f32 = 52.0;
pub const COLLAPSE_ICON: &str = "icons/panel-left-close.svg";
pub const EXPAND_ICON: &str = "icons/panel-left-open.svg";
pub const UPDATE_ICON: &str = "icons/circle-arrow-up.svg";
const COLLAPSED_FILE: &str = "sidebar.txt";

macro_rules! icon_files {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("icons/", $name, ".svg"), include_str!(concat!("../../assets/icons/", $name, ".svg")))),*]
    };
}

const ICONS: &[(&str, &str)] = icon_files![
    "layout-dashboard",
    "scroll-text",
    "server",
    "database",
    "bot",
    "file-text",
    "bell",
    "filter-x",
    "settings",
    "panel-left-close",
    "panel-left-open",
    "circle-arrow-up",
];

/// Serves the embedded icons to `svg().path(..)`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, body)| Cow::Borrowed(body.as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

pub fn view_icon(view: View) -> &'static str {
    match view {
        View::Dashboard => "icons/layout-dashboard.svg",
        View::Audit => "icons/scroll-text.svg",
        View::Instances => "icons/server.svg",
        View::Databases => "icons/database.svg",
        View::Agents => "icons/bot.svg",
        View::Logs => "icons/file-text.svg",
        View::Alarms => "icons/bell.svg",
        View::Noise => "icons/filter-x.svg",
        View::Settings => "icons/settings.svg",
    }
}

pub fn sidebar_width(collapsed: bool) -> f32 {
    if collapsed {
        COLLAPSED_WIDTH
    } else {
        EXPANDED_WIDTH
    }
}

/// Ctrl+B (Cmd+B on macOS) toggles the sidebar; `primary`/`alt` come from `key_modifiers`.
pub fn is_toggle_key(key: &str, primary: bool, alt: bool) -> bool {
    primary && !alt && key.eq_ignore_ascii_case("b")
}

pub fn icon(path: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// Tooltip bubble (label + optional shortcut) for the collapsed rail.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded_sm()
            .bg(rgb(theme().bg3))
            .border_1()
            .border_color(rgb(theme().line2))
            .text_color(rgb(theme().text))
            .text_size(px(11.0))
            .child(self.0.clone())
    }
}

pub fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| {
        let text = SharedString::from(text.clone());
        cx.new(|_| Tip(text)).into()
    }
}

/// Tooltip text of a rail item: the label and its number key.
pub fn nav_tip(view: View) -> String {
    format!("{} ({})", view.label(), view.shortcut())
}

fn parse_collapsed(text: &str) -> Option<bool> {
    match text.trim() {
        "collapsed" => Some(true),
        "expanded" => Some(false),
        _ => None,
    }
}

pub fn load_collapsed(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_collapsed(&text))
        .unwrap_or(false)
}

pub fn save_collapsed(path: &Path, collapsed: bool) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = if collapsed { "collapsed" } else { "expanded" };
    std::fs::write(path, format!("{text}\n"))
}

/// Stored next to the theme preference.
pub fn collapsed_path() -> Option<PathBuf> {
    theme::theme_path().map(|path| path.with_file_name(COLLAPSED_FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_has_a_non_empty_embedded_icon() {
        for view in View::ALL {
            let path = view_icon(view);
            let body = Assets.load(path).unwrap().unwrap_or_default();
            let body = String::from_utf8(body.into_owned()).unwrap();
            assert!(body.contains("<svg"), "{path} for {view:?}");
        }
        for path in [COLLAPSE_ICON, EXPAND_ICON, UPDATE_ICON] {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }

    #[test]
    fn width_is_narrow_only_when_collapsed() {
        assert_eq!(sidebar_width(false), 232.0);
        assert_eq!(sidebar_width(true), 52.0);
    }

    #[test]
    fn ctrl_b_toggles_and_plain_b_does_not() {
        assert!(is_toggle_key("b", true, false));
        assert!(is_toggle_key("B", true, false));
        assert!(!is_toggle_key("b", false, false));
        assert!(!is_toggle_key("b", true, true));
        assert!(!is_toggle_key("q", true, false));
    }

    #[test]
    fn rail_tooltip_shows_label_and_shortcut() {
        assert_eq!(nav_tip(View::Audit), "Registro de auditoría (2)");
    }

    #[test]
    fn collapsed_preference_round_trips_and_defaults_to_expanded() {
        let dir =
            std::env::temp_dir().join(format!("sql-audit-sidebar-test-{}", std::process::id()));
        let path = dir.join("nested").join(COLLAPSED_FILE);
        assert!(!load_collapsed(&path));
        save_collapsed(&path, true).unwrap();
        assert!(load_collapsed(&path));
        save_collapsed(&path, false).unwrap();
        assert!(!load_collapsed(&path));
        std::fs::write(&path, "garbage").unwrap();
        assert!(!load_collapsed(&path));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
