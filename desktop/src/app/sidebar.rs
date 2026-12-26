//! Sidebar rail: embedded Lucide icons (ISC, see `assets/icons/LICENSE`), the
//! collapsed/expanded width and the persisted collapsed preference.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{
    div, prelude::*, px, rgb, svg, AnyView, App, AssetSource, Context, Div, Render, SharedString,
    Svg, Window,
};

use super::health_view::HealthCounts;
use super::View;
use crate::api::Incident;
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

/// Chart icon of the Informes view, embedded here because only `src/` is an
/// editable surface for this view (same Lucide style, ISC).
const CHART_COLUMN_ICON: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
    r#"<path d="M3 3v16a2 2 0 0 0 2 2h16"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/></svg>"#
);

const EXTRA_ICONS: &[(&str, &str)] = &[
    ("icons/chart-column.svg", CHART_COLUMN_ICON),
    ("icons/shield-check.svg", SHIELD_CHECK_ICON),
];

/// Shield icon of the Integridad view, embedded here for the same reason.
const SHIELD_CHECK_ICON: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
    r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/></svg>"#
);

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
    "palette",
    "clock",
    "archive",
    "download",
    "calendar-clock",
    "users",
    "key-round",
    "monitor",
    "mail",
    "webhook",
    "send",
    "activity",
    "lock",
];

/// Serves the embedded icons to `svg().path(..)`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .chain(EXTRA_ICONS)
            .find(|(name, _)| *name == path)
            .map(|(_, body)| Cow::Borrowed(body.as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(EXTRA_ICONS)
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
        View::Reports => "icons/chart-column.svg",
        View::Timeline => "icons/scroll-text.svg",
        View::Integridad => "icons/shield-check.svg",
    }
}

/// Incidents waiting for someone: open and not yet acknowledged.
pub fn open_incident_count(incidents: &[Incident]) -> usize {
    incidents
        .iter()
        .filter(|incident| incident.status == "open")
        .count()
}

/// Text of the Alarmas badge; hidden at zero and capped at `99+`.
pub fn badge_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_string()),
    }
}

/// Count pill of the Agentes item (warn + critical agents); red only when one
/// of them is critical.
pub fn health_badge(counts: &HealthCounts) -> Option<(String, bool)> {
    badge_text(counts.total()).map(|text| (text, counts.critical > 0))
}

pub fn health_tip(tip: String, counts: &HealthCounts) -> String {
    if counts.total() == 0 {
        tip
    } else {
        format!("{tip} · {}", counts.summary())
    }
}

/// Count pill; on the collapsed rail it sits on the icon's corner.
pub fn badge_colored(text: String, overlay: bool, color: u32) -> Div {
    let pill = div()
        .flex_none()
        .px(px(5.0))
        .rounded_full()
        .bg(rgb(color))
        .text_size(px(9.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(rgb(0xffffff))
        .child(text);
    if overlay {
        pill.absolute().top(px(2.0)).right(px(2.0))
    } else {
        pill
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

/// Tooltip text of a rail item: the label and its number key, when it has
/// one (the views past the ninth do not).
pub fn nav_tip(view: View) -> String {
    let shortcut = view.shortcut();
    if shortcut.is_empty() {
        view.label().to_string()
    } else {
        format!("{} ({})", view.label(), shortcut)
    }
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
        assert_eq!(view_icon(View::Integridad), "icons/shield-check.svg");
        for path in [COLLAPSE_ICON, EXPAND_ICON, UPDATE_ICON] {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }

    fn incident(status: &str) -> Incident {
        serde_json::from_value(serde_json::json!({ "id": "i", "status": status })).unwrap()
    }

    #[test]
    fn badge_counts_only_open_incidents() {
        let list = [
            incident("open"),
            incident("ack"),
            incident("open"),
            incident("resolved"),
        ];
        assert_eq!(open_incident_count(&list), 2);
        assert_eq!(open_incident_count(&[]), 0);
    }

    #[test]
    fn badge_is_hidden_at_zero_and_capped() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(1).as_deref(), Some("1"));
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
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

    #[test]
    fn agents_badge_counts_unhealthy_agents_and_is_red_only_with_critical() {
        use super::super::health_view::HealthCounts;
        assert_eq!(health_badge(&HealthCounts::default()), None);
        assert_eq!(
            health_badge(&HealthCounts {
                warn: 2,
                critical: 0
            }),
            Some(("2".to_string(), false))
        );
        assert_eq!(
            health_badge(&HealthCounts {
                warn: 1,
                critical: 1
            }),
            Some(("2".to_string(), true))
        );
        assert_eq!(
            health_badge(&HealthCounts {
                warn: 120,
                critical: 0
            }),
            Some(("99+".to_string(), false))
        );
        assert_eq!(
            health_tip(
                "Agentes (5)".to_string(),
                &HealthCounts {
                    warn: 1,
                    critical: 1
                }
            ),
            "Agentes (5) · 1 crítico · 1 advertencia"
        );
        assert_eq!(
            health_tip("Agentes (5)".to_string(), &HealthCounts::default()),
            "Agentes (5)"
        );
    }
}
