//! Light/dark palettes, initial theme resolution and persisted preference.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Every color role used by the desktop views, as `0xRRGGBB` (or `0xRRGGBBAA`
/// for the modal overlay).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u32,
    pub bg2: u32,
    pub bg3: u32,
    pub line: u32,
    pub line2: u32,
    pub text: u32,
    pub muted: u32,
    pub faint: u32,
    pub accent: u32,
    pub accent_soft: u32,
    pub selection: u32,
    pub sel_bar: u32,
    pub hover: u32,
    pub success: u32,
    pub danger: u32,
    pub warn: u32,
    pub login: u32,
    pub ddl: u32,
    pub dml: u32,
    pub permission: u32,
    pub admin: u32,
    pub detail_text: u32,
    pub overlay: u32,
    pub close_hover: u32,
    pub close_icon_hover: u32,
    pub logo_bg: u32,
    pub logo_border: u32,
    pub logo_dot: u32,
}

/// Exact values of the original dark deck palette.
pub const DARK: Palette = Palette {
    bg: 0x050708,
    bg2: 0x080b0e,
    bg3: 0x0c1116,
    line: 0x1a222a,
    line2: 0x2a3540,
    text: 0xdde3ea,
    muted: 0x9aa5b1,
    faint: 0x7d8895,
    accent: 0x8cc4ff,
    accent_soft: 0x0d1a25,
    selection: 0x0d1a25,
    sel_bar: 0x7fb6ff,
    hover: 0x0c1116,
    success: 0x7fcf9b,
    danger: 0xff7b72,
    warn: 0xe8b866,
    login: 0x8cc4ff,
    ddl: 0xc9a7ff,
    dml: 0x74e0c8,
    permission: 0xe8b866,
    admin: 0xff8a80,
    detail_text: 0xc4d0dc,
    overlay: 0x000000b0,
    close_hover: 0xc42b1c,
    close_icon_hover: 0xffffff,
    logo_bg: 0x0d1620,
    logo_border: 0x3e7fba,
    logo_dot: 0xf5b547,
};

/// WCAG AA light palette.
pub const LIGHT: Palette = Palette {
    bg: 0xf6f7f9,
    bg2: 0xffffff,
    bg3: 0xeef1f5,
    line: 0xd9dee5,
    line2: 0xc3cbd6,
    text: 0x1b222c,
    muted: 0x566171,
    faint: 0x6b7787,
    accent: 0x1f6feb,
    accent_soft: 0xe3edfd,
    selection: 0xe6efff,
    sel_bar: 0x1f6feb,
    hover: 0xeef2f7,
    success: 0x1a7f37,
    danger: 0xc62828,
    warn: 0x9a6700,
    login: 0x1f6feb,
    ddl: 0x6f42c1,
    dml: 0x0f766e,
    permission: 0xb45309,
    admin: 0xc62828,
    detail_text: 0x334155,
    overlay: 0x00000066,
    close_hover: 0xc42b1c,
    close_icon_hover: 0xffffff,
    logo_bg: 0xe3edfd,
    logo_border: 0x1f6feb,
    logo_dot: 0xb45309,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    /// Parses the persisted/env/flag spelling; invalid values yield `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Tema: oscuro",
            Self::Light => "Tema: claro",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Dark => "☾",
            Self::Light => "☀",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

static LIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn current() -> Theme {
    if LIGHT_ACTIVE.load(Ordering::Relaxed) {
        Theme::Light
    } else {
        Theme::Dark
    }
}

pub fn set(theme: Theme) {
    LIGHT_ACTIVE.store(theme == Theme::Light, Ordering::Relaxed);
}

pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
    }
}

pub fn theme() -> Palette {
    palette(current())
}

pub fn toggle() -> Theme {
    let next = current().toggled();
    set(next);
    persist(next);
    next
}

/// Reads `--theme <light|dark>` or `--theme=<light|dark>` from process args.
pub fn flag_value(args: &[String]) -> Option<String> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--theme" {
            return iter.next().cloned();
        }
        if let Some(value) = arg.strip_prefix("--theme=") {
            return Some(value.to_string());
        }
    }
    None
}

/// Precedence: flag > env > persisted file > dark default.
pub fn resolve_theme(flag: Option<&str>, env: Option<&str>, file: Option<Theme>) -> Theme {
    flag.and_then(Theme::parse)
        .or_else(|| env.and_then(Theme::parse))
        .or(file)
        .unwrap_or(Theme::Dark)
}

pub const THEME_FILE: &str = "theme.txt";

/// `%APPDATA%\SQL Audit Platform\theme.txt` on Windows; the XDG config
/// directory equivalent elsewhere.
pub fn theme_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .map(|dir| dir.join("SQL Audit Platform").join(THEME_FILE))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|value| !value.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })?;
        Some(base.join("sql-audit-platform").join(THEME_FILE))
    }
}

pub fn load_theme(path: &Path) -> Option<Theme> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| Theme::parse(&text))
}

pub fn save_theme(path: &Path, theme: Theme) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, format!("{}\n", theme.as_str()))
}

pub fn persist(theme: Theme) {
    if let Some(path) = theme_path() {
        let _ = save_theme(&path, theme);
    }
}

pub fn initial_theme(args: &[String]) -> Theme {
    let flag = flag_value(args);
    let env = std::env::var("SQLAUDIT_THEME").ok();
    let file = theme_path().and_then(|path| load_theme(&path));
    resolve_theme(flag.as_deref(), env.as_deref(), file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn channel(value: u32) -> f64 {
        let s = value as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: u32) -> f64 {
        0.2126 * channel((color >> 16) & 0xff)
            + 0.7152 * channel((color >> 8) & 0xff)
            + 0.0722 * channel(color & 0xff)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn palettes_meet_contrast_sanity() {
        for (name, palette) in [("dark", DARK), ("light", LIGHT)] {
            assert!(
                contrast(palette.text, palette.bg) >= 4.5,
                "{name}: text/bg contrast is {}",
                contrast(palette.text, palette.bg)
            );
            assert!(
                contrast(palette.muted, palette.bg) >= 4.5,
                "{name}: muted/bg contrast is {}",
                contrast(palette.muted, palette.bg)
            );
            assert!(
                contrast(palette.accent, palette.bg) >= 3.0,
                "{name}: accent/bg contrast is {}",
                contrast(palette.accent, palette.bg)
            );
        }
    }

    #[test]
    fn theme_resolution_prefers_flag_then_env_then_file_then_dark() {
        assert_eq!(
            resolve_theme(Some("light"), Some("dark"), Some(Theme::Dark)),
            Theme::Light
        );
        assert_eq!(
            resolve_theme(None, Some("light"), Some(Theme::Dark)),
            Theme::Light
        );
        assert_eq!(resolve_theme(None, None, Some(Theme::Light)), Theme::Light);
        assert_eq!(resolve_theme(None, None, None), Theme::Dark);
        assert_eq!(
            resolve_theme(Some("dark"), Some("light"), Some(Theme::Light)),
            Theme::Dark
        );
        assert_eq!(
            resolve_theme(Some("bogus"), Some("light"), Some(Theme::Dark)),
            Theme::Light
        );
        assert_eq!(
            resolve_theme(Some("bogus"), Some("bogus"), Some(Theme::Light)),
            Theme::Light
        );
        assert_eq!(
            resolve_theme(Some("bogus"), Some("bogus"), None),
            Theme::Dark
        );
    }

    #[test]
    fn theme_flag_and_text_parse_and_serialize() {
        assert_eq!(
            flag_value(&["app".into(), "--theme".into(), "light".into()]),
            Some("light".to_string())
        );
        assert_eq!(
            flag_value(&["app".into(), "--theme=dark".into()]),
            Some("dark".to_string())
        );
        assert_eq!(flag_value(&["app".into()]), None);
        assert_eq!(Theme::parse(" Light \n"), Some(Theme::Light));
        assert_eq!(Theme::parse("dark"), Some(Theme::Dark));
        assert_eq!(Theme::parse("sepia"), None);
        assert_eq!(Theme::Dark.as_str(), "dark");
        assert_eq!(Theme::Light.as_str(), "light");
        assert_eq!(Theme::Dark.label(), "Tema: oscuro");
        assert_eq!(Theme::Light.label(), "Tema: claro");
        for theme in [Theme::Dark, Theme::Light] {
            assert_eq!(Theme::parse(theme.as_str()), Some(theme));
            assert_eq!(theme.toggled().toggled(), theme);
        }
    }

    #[test]
    fn theme_file_round_trips() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "sql-audit-theme-test-{}-{stamp}",
            std::process::id()
        ));
        let path = dir.join("nested").join(THEME_FILE);
        save_theme(&path, Theme::Light).unwrap();
        assert_eq!(load_theme(&path), Some(Theme::Light));
        save_theme(&path, Theme::Dark).unwrap();
        assert_eq!(load_theme(&path), Some(Theme::Dark));
        std::fs::write(&path, "unknown").unwrap();
        assert_eq!(load_theme(&path), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
