//! Bilingual ES/EN dictionaries and persisted desktop language preference.

pub mod tables;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Parses the persisted/env/flag spelling; invalid values yield `None`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "es" => Some(Self::Es),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::En => "en",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Es => Self::En,
            Self::En => Self::Es,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn current() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Es
    }
}

fn store(lang: Lang) {
    let value = match lang {
        Lang::Es => 0,
        Lang::En => 1,
    };
    CURRENT.store(value, Ordering::Relaxed);
}

/// Updates the in-memory locale and persists the choice to disk.
pub fn set(lang: Lang) {
    let path = lang_path();
    set_with_path(lang, path.as_deref());
}

fn persist_lang(lang: Lang, path: Option<&Path>) {
    if let Some(path) = path {
        let _ = save_lang(path, lang);
    }
}

fn set_with_path(lang: Lang, path: Option<&Path>) {
    store(lang);
    persist_lang(lang, path);
}

/// Parses `--lang <es|en>` or `--lang=<es|en>` from process args.
pub fn flag_value(args: &[String]) -> Option<String> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--lang" {
            return iter.next().cloned();
        }
        if let Some(value) = arg.strip_prefix("--lang=") {
            return Some(value.to_string());
        }
    }
    None
}

/// Precedence: flag > env > persisted file > Spanish default.
pub fn resolve(flag: Option<&str>, env: Option<&str>, file: Option<&str>) -> Lang {
    flag.and_then(Lang::parse)
        .or_else(|| env.and_then(Lang::parse))
        .or_else(|| file.and_then(Lang::parse))
        .unwrap_or(Lang::Es)
}

pub const LANG_FILE: &str = "lang.txt";

/// `%APPDATA%\SQL Audit Platform\lang.txt` on Windows; the XDG config
/// directory equivalent elsewhere.
pub fn lang_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .map(|dir| dir.join("SQL Audit Platform").join(LANG_FILE))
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
        Some(base.join("sql-audit-platform").join(LANG_FILE))
    }
}

pub fn load_lang(path: &Path) -> Option<Lang> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| Lang::parse(&text))
}

pub fn save_lang(path: &Path, lang: Lang) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, format!("{}\n", lang.as_str()))
}

/// Resolves the startup locale from args, environment and persisted choice.
pub fn init(args: &[String]) -> Lang {
    let flag = flag_value(args);
    let env = std::env::var("SQLAUDIT_LANG").ok();
    let file = lang_path().and_then(|path| std::fs::read_to_string(path).ok());
    let lang = resolve(flag.as_deref(), env.as_deref(), file.as_deref());
    store(lang);
    lang
}

fn lookup_in(
    primary: &HashMap<&'static str, &'static str>,
    other: &HashMap<&'static str, &'static str>,
    key: &str,
) -> &'static str {
    if let Some(value) = primary.get(key) {
        return value;
    }
    if let Some(value) = other.get(key) {
        return value;
    }
    Box::leak(key.to_owned().into_boxed_str())
}

fn build_map(english: bool) -> HashMap<&'static str, &'static str> {
    let mut map = HashMap::new();
    for table in tables::TABLES {
        let entries = if english { table.en } else { table.es };
        map.extend(entries.iter().copied());
    }
    map
}

fn map_for(lang: Lang) -> &'static HashMap<&'static str, &'static str> {
    static ES_MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static EN_MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    match lang {
        Lang::Es => ES_MAP.get_or_init(|| build_map(false)),
        Lang::En => EN_MAP.get_or_init(|| build_map(true)),
    }
}

fn t_in(lang: Lang, key: &str) -> &'static str {
    lookup_in(map_for(lang), map_for(lang.other()), key)
}

fn t_fmt_in(lang: Lang, key: &str, args: &[(&str, &str)]) -> String {
    let mut text = t_in(lang, key).to_string();
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

pub fn t(key: &str) -> &'static str {
    t_in(current(), key)
}

pub fn t_fmt(key: &str, args: &[(&str, &str)]) -> String {
    t_fmt_in(current(), key, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::{Mutex, MutexGuard};
    use std::time::{SystemTime, UNIX_EPOCH};

    static LOCALE_LOCK: Mutex<()> = Mutex::new(());

    struct LocaleGuard {
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for LocaleGuard {
        fn drop(&mut self) {
            store(Lang::Es);
        }
    }

    fn locale_lock() -> LocaleGuard {
        LocaleGuard {
            _guard: LOCALE_LOCK.lock().unwrap_or_else(|error| error.into_inner()),
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sql-audit-i18n-test-{tag}-{}-{stamp}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            let after = &rest[start + 1..];
            match after.find('}') {
                Some(end) => {
                    found.push(&after[..end]);
                    rest = &after[end + 1..];
                }
                None => break,
            }
        }
        found.sort_unstable();
        found
    }

    #[test]
    fn lang_parse_and_serialize() {
        assert_eq!(Lang::parse("es"), Some(Lang::Es));
        assert_eq!(Lang::parse(" EN \n"), Some(Lang::En));
        assert_eq!(Lang::parse("fr"), None);
        assert_eq!(Lang::parse(""), None);
        assert_eq!(Lang::Es.as_str(), "es");
        assert_eq!(Lang::En.as_str(), "en");
        assert_eq!(Lang::Es.other(), Lang::En);
        assert_eq!(Lang::En.other(), Lang::Es);
        for lang in [Lang::Es, Lang::En] {
            assert_eq!(Lang::parse(lang.as_str()), Some(lang));
        }
    }

    #[test]
    fn resolution_prefers_flag_then_env_then_file_then_spanish() {
        assert_eq!(resolve(Some("en"), Some("es"), Some("es")), Lang::En);
        assert_eq!(resolve(None, Some("en"), Some("es")), Lang::En);
        assert_eq!(resolve(None, None, Some("en")), Lang::En);
        assert_eq!(resolve(None, None, None), Lang::Es);
        assert_eq!(resolve(Some("es"), Some("en"), Some("en")), Lang::Es);
        assert_eq!(resolve(Some("bogus"), Some("en"), Some("es")), Lang::En);
        assert_eq!(resolve(Some("bogus"), Some("bogus"), Some("en")), Lang::En);
        assert_eq!(resolve(Some("bogus"), Some("bogus"), Some("bogus")), Lang::Es);
        assert_eq!(resolve(None, None, Some("bogus")), Lang::Es);
    }

    #[test]
    fn flag_value_reads_separate_and_equals_forms() {
        assert_eq!(
            flag_value(&["app".into(), "--lang".into(), "en".into()]),
            Some("en".to_string())
        );
        assert_eq!(
            flag_value(&["app".into(), "--lang=es".into()]),
            Some("es".to_string())
        );
        assert_eq!(flag_value(&["app".into()]), None);
        assert_eq!(flag_value(&["app".into(), "--lang".into()]), None);
    }

    #[test]
    fn language_file_round_trips_in_temp_dir() {
        let dir = TempDir::new("roundtrip");
        let path = dir.path().join("nested").join(LANG_FILE);
        save_lang(&path, Lang::En).unwrap();
        assert_eq!(load_lang(&path), Some(Lang::En));
        save_lang(&path, Lang::Es).unwrap();
        assert_eq!(load_lang(&path), Some(Lang::Es));
        std::fs::write(&path, "unknown").unwrap();
        assert_eq!(load_lang(&path), None);
    }

    #[test]
    fn persist_and_set_keep_default_global_locale_and_write_given_path() {
        let _guard = locale_lock();
        let dir = TempDir::new("set-persists");
        let path = dir.path().join("prefs").join(LANG_FILE);
        store(Lang::Es);
        persist_lang(Lang::En, Some(&path));
        assert_eq!(current(), Lang::Es);
        assert_eq!(load_lang(&path), Some(Lang::En));
        persist_lang(Lang::Es, Some(&path));
        assert_eq!(current(), Lang::Es);
        assert_eq!(load_lang(&path), Some(Lang::Es));
        set_with_path(Lang::Es, Some(&path));
        assert_eq!(current(), Lang::Es);
        assert_eq!(load_lang(&path), Some(Lang::Es));
    }

    #[test]
    fn missing_key_falls_back_to_other_locale_then_key_itself() {
        let mut primary = HashMap::new();
        primary.insert("test.only_primary", "primary");
        let mut other = HashMap::new();
        other.insert("test.only_other", "other");
        assert_eq!(lookup_in(&primary, &other, "test.only_primary"), "primary");
        assert_eq!(lookup_in(&primary, &other, "test.only_other"), "other");
        assert_eq!(lookup_in(&primary, &other, "test.missing"), "test.missing");
    }

    #[test]
    fn t_and_t_fmt_resolve_locale_and_substitute_placeholders() {
        assert_eq!(current(), Lang::Es);
        assert_eq!(t("app.settings.language_title"), "IDIOMA");
        assert_eq!(t("main.window_title"), "SQL Audit — Plano de control");
        assert_eq!(
            t_fmt("app.settings.language_current", &[("lang", "Español")]),
            "Idioma: Español"
        );
        assert_eq!(t_in(Lang::Es, "app.settings.language_title"), "IDIOMA");
        assert_eq!(
            t_in(Lang::Es, "main.window_title"),
            "SQL Audit — Plano de control"
        );
        assert_eq!(t_in(Lang::En, "app.settings.language_title"), "LANGUAGE");
        assert_eq!(
            t_in(Lang::En, "main.window_title"),
            "SQL Audit — Control Plane"
        );
        assert_eq!(
            t_fmt_in(
                Lang::Es,
                "app.settings.language_current",
                &[("lang", "Español")]
            ),
            "Idioma: Español"
        );
        assert_eq!(
            t_fmt_in(
                Lang::En,
                "app.settings.language_current",
                &[("lang", "English")]
            ),
            "Language: English"
        );
    }

    #[test]
    fn language_selector_keys_exist_in_both_locales() {
        let es = map_for(Lang::Es);
        let en = map_for(Lang::En);
        for key in [
            "app.settings.language_title",
            "app.settings.language_hint",
            "app.settings.language_current",
            "app.settings.language_es",
            "app.settings.language_en",
            "main.window_title",
        ] {
            assert!(
                es.get(key).is_some_and(|value| !value.trim().is_empty()),
                "missing or empty ES key {key}"
            );
            assert!(
                en.get(key).is_some_and(|value| !value.trim().is_empty()),
                "missing or empty EN key {key}"
            );
        }
    }

    #[test]
    fn reactive_stream_and_toast_keys_render_in_both_locales() {
        for key in [
            "reactive.stream.live",
            "reactive.stream.reconnecting",
            "reactive.stream.connecting",
            "reactive.stream.idle",
            "reactive.stream.tooltip",
            "reactive.toast.center",
            "reactive.toast.dismiss",
            "reactive.toast.hint",
            "reactive.toast.incident_opened",
            "reactive.toast.incident_closed",
            "reactive.toast.backup_failed",
            "reactive.toast.backup_finished",
            "reactive.toast.agent_offline",
            "reactive.toast.integrity_seal_failed",
            "reactive.toast.report_generated",
        ] {
            assert!(!t_in(Lang::Es, key).trim().is_empty(), "ES {key}");
            assert!(!t_in(Lang::En, key).trim().is_empty(), "EN {key}");
            assert_ne!(t_in(Lang::Es, key), key);
            assert_ne!(t_in(Lang::En, key), key);
        }
        assert_eq!(
            t_fmt_in(
                Lang::Es,
                "reactive.toast.incident_opened",
                &[("rule", "Regla A")]
            ),
            "Nueva incidencia: Regla A"
        );
        assert_eq!(
            t_fmt_in(
                Lang::En,
                "reactive.toast.incident_opened",
                &[("rule", "Rule A")]
            ),
            "New incident: Rule A"
        );
    }

    #[test]
    fn dictionary_parity_across_all_tables() {
        let mut seen_tables = BTreeMap::new();
        let mut seen_keys = BTreeMap::new();
        for table in tables::TABLES {
            assert!(!table.name.trim().is_empty(), "registered table with empty name");
            assert!(
                seen_tables.insert(table.name, ()).is_none(),
                "table {} registered more than once",
                table.name
            );
            let mut es = BTreeMap::new();
            for (key, value) in table.es {
                assert!(!key.trim().is_empty(), "{}: empty ES key", table.name);
                assert!(
                    es.insert(*key, *value).is_none(),
                    "{}: duplicate ES key {key}",
                    table.name
                );
                assert!(
                    !value.trim().is_empty(),
                    "{}: empty ES value for {key}",
                    table.name
                );
                assert!(
                    key.starts_with(table.name)
                        && key[table.name.len()..].starts_with('.'),
                    "{}: ES key {key} does not use the table prefix",
                    table.name
                );
            }
            let mut en = BTreeMap::new();
            for (key, value) in table.en {
                assert!(!key.trim().is_empty(), "{}: empty EN key", table.name);
                assert!(
                    en.insert(*key, *value).is_none(),
                    "{}: duplicate EN key {key}",
                    table.name
                );
                assert!(
                    !value.trim().is_empty(),
                    "{}: empty EN value for {key}",
                    table.name
                );
                assert!(
                    key.starts_with(table.name)
                        && key[table.name.len()..].starts_with('.'),
                    "{}: EN key {key} does not use the table prefix",
                    table.name
                );
            }
            for (key, es_value) in &es {
                assert!(
                    seen_keys.insert(*key, table.name).is_none(),
                    "{key} is registered in more than one table (last: {})",
                    table.name
                );
                let Some(en_value) = en.get(key) else {
                    panic!("{}: key {key} missing in EN", table.name);
                };
                assert_eq!(
                    placeholders(es_value),
                    placeholders(en_value),
                    "{}: placeholders differ for {key} (ES {es_value:?}, EN {en_value:?})",
                    table.name
                );
            }
            for key in en.keys() {
                assert!(
                    es.contains_key(key),
                    "{}: key {key} missing in ES",
                    table.name
                );
            }
        }
    }
}
