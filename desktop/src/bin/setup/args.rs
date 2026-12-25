//! Command line: `/quiet [KEY=VALUE ...] [/installdir=<dir>] [/extract=<dir>]`.
//! `--quiet` and `-quiet` are equivalent spellings of `/quiet` (same for the others).

use std::path::{Path, PathBuf};

use sql_audit_desktop::i18n::{self, Lang};

const KNOWN_OPTIONS: [&str; 8] = [
    "quiet",
    "q",
    "silent",
    "installdir",
    "extract",
    "lang",
    "help",
    "h",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub quiet: bool,
    pub extract: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub overrides: Vec<(String, String)>,
    pub lang: Option<Lang>,
    pub help: bool,
}

/// Splits an option-like argument into (lowercase name, value).
/// Besides `/x`, `--x` and `-x`, this recognises the form MSYS / Git Bash
/// produces by converting `/quiet` into `C:/Program Files/Git/quiet`
/// (only when that path does not exist).
fn classify(arg: &str) -> Option<(String, Option<String>)> {
    let split = |option: &str| match option.split_once('=') {
        Some((n, v)) => (n.to_ascii_lowercase(), Some(v.to_string())),
        None => (option.to_ascii_lowercase(), None),
    };
    for prefix in ["/", "--", "-"] {
        if let Some(option) = arg.strip_prefix(prefix) {
            return Some(split(option));
        }
    }
    if Path::new(arg).exists() {
        return None;
    }
    let norm = arg.to_ascii_lowercase().replace('\\', "/");
    if norm.len() > "/quiet".len() && norm.ends_with("/quiet") {
        return Some(("quiet".into(), None));
    }
    for marker in ["/installdir=", "/extract=", "/lang="] {
        if let Some(i) = norm.find(marker) {
            if i > 0 {
                return Some(split(&arg[i + 1..]));
            }
        }
    }
    None
}

/// Option name for error messages: only the known names are echoed, never free text.
fn option_label(name: &str) -> &str {
    if KNOWN_OPTIONS.contains(&name) {
        name
    } else {
        i18n::t("setup.args.unrecognised")
    }
}

/// True when the token looks like an option or a `KEY=VALUE` override, never a bare value.
fn looks_like_option(arg: &str) -> bool {
    classify(arg).is_some()
        || arg.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// Raw value of the first `--lang`/`--lang=` option (also `/lang`, `-lang`).
pub fn language_flag(args: &[String]) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some((name, value)) = classify(arg) {
            if name == "lang" {
                if let Some(value) = value {
                    return Some(value);
                }
                return iter.next().filter(|next| !looks_like_option(next)).cloned();
            }
        }
    }
    None
}

/// Language precedence for the setup wizards: flag > `SQLAUDIT_LANG` > Spanish default.
pub fn resolve_language(flag: Option<&str>, env: Option<&str>) -> Lang {
    i18n::resolve(flag, env, None)
}

pub fn usage() -> &'static str {
    i18n::t("setup.args.usage")
}

/// True when any argument asks for unattended mode: such runs must never open a window.
pub fn wants_quiet(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(classify(a), Some((n, None)) if matches!(n.as_str(), "quiet" | "q" | "silent")))
}

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        lang: language_flag(args).as_deref().and_then(Lang::parse),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some((name, value)) = classify(arg) {
            match (name.as_str(), value) {
                ("quiet" | "q" | "silent", None) => out.quiet = true,
                ("help" | "h", None) => out.help = true,
                ("lang", value) => {
                    if value.is_none()
                        && args.get(i + 1).is_some_and(|next| !looks_like_option(next))
                    {
                        i += 1;
                    }
                }
                ("installdir", Some(v)) if !v.is_empty() => out.install_dir = Some(v.into()),
                ("extract", Some(v)) if !v.is_empty() => out.extract = Some(v.into()),
                _ => {
                    return Err(i18n::t_fmt(
                        "setup.args.unknown_option",
                        &[("name", option_label(&name))],
                    ))
                }
            }
            i += 1;
            continue;
        }
        match arg.split_once('=') {
            Some((key, value))
                if !key.is_empty()
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                out.overrides
                    .push((key.to_ascii_uppercase(), value.to_string()));
            }
            _ => {
                let label = crate::log::arg_label(arg);
                return Err(i18n::t_fmt(
                    "setup.args.unrecognised_argument",
                    &[("arg", &label)],
                ));
            }
        }
        i += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn p(a: &[&str]) -> Result<Args, String> {
        parse(&v(a))
    }

    #[test]
    fn quiet_in_every_spelling() {
        for form in ["/quiet", "--quiet", "-quiet", "/QUIET", "/q"] {
            assert!(p(&[form]).unwrap().quiet, "{form}");
            assert!(wants_quiet(&v(&[form])), "{form}");
        }
        assert!(!p(&[]).unwrap().quiet);
        assert!(!wants_quiet(&v(&["SQL_HOST=a"])));
    }

    #[test]
    fn msys_mangled_quiet_is_recognised() {
        for form in [
            "C:/Program Files/Git/quiet",
            "C:\\Program Files\\Git\\quiet",
        ] {
            assert!(p(&[form]).unwrap().quiet, "{form}");
            assert!(wants_quiet(&v(&[form])), "{form}");
        }
    }

    #[test]
    fn msys_mangled_valued_options_are_recognised() {
        let a = p(&[
            "C:/Program Files/Git/installdir=C:/Agent",
            "C:/Program Files/Git/extract=D:/out",
        ])
        .unwrap();
        assert_eq!(a.install_dir, Some(PathBuf::from("C:/Agent")));
        assert_eq!(a.extract, Some(PathBuf::from("D:/out")));
    }

    #[test]
    fn dashed_valued_options() {
        let a = p(&["--installdir=C:\\Agent", "-extract=/tmp/x"]).unwrap();
        assert_eq!(a.install_dir, Some(PathBuf::from("C:\\Agent")));
        assert_eq!(a.extract, Some(PathBuf::from("/tmp/x")));
    }

    #[test]
    fn parses_overrides_with_equals_and_hash_in_value() {
        let a = p(&["/quiet", "SQL_HOST=db1", "sql_password=a=b #c", "SQL_USER="]).unwrap();
        assert_eq!(
            a.overrides,
            vec![
                ("SQL_HOST".into(), "db1".into()),
                ("SQL_PASSWORD".into(), "a=b #c".into()),
                ("SQL_USER".into(), String::new())
            ]
        );
    }

    #[test]
    fn unknown_argument_errors_never_contain_the_value() {
        for bad in [
            "SQL-PASSWORD=Hunter2!",
            "SQL PASSWORD=Hunter2!",
            "--weird=Hunter2!",
            "Hunter2!",
            "--Hunter2!",
        ] {
            let e = p(&[bad]).unwrap_err();
            assert!(!e.contains("Hunter2"), "{e}");
        }
    }

    #[test]
    fn rejects_unknown_and_incomplete() {
        for bad in [
            &["/bogus"][..],
            &["--installdir"],
            &["-extract="],
            &["nonsense"],
            &["BAD KEY=1"],
            &["/quiet", "stray"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn lang_flag_parses_separate_and_equals_forms() {
        assert_eq!(p(&["--lang", "en"]).unwrap().lang, Some(Lang::En));
        assert_eq!(p(&["--lang=en"]).unwrap().lang, Some(Lang::En));
        assert_eq!(p(&["/lang=es"]).unwrap().lang, Some(Lang::Es));
        assert_eq!(p(&["-lang", "EN"]).unwrap().lang, Some(Lang::En));
        assert_eq!(p(&[]).unwrap().lang, None);
    }

    #[test]
    fn invalid_or_missing_lang_is_ignored_without_failing_startup() {
        for args in [
            &["--lang", "fr"][..],
            &["--lang=fr"],
            &["--lang=12"],
            &["--lang"],
        ] {
            let parsed = p(args).unwrap();
            assert_eq!(parsed.lang, None, "{args:?}");
            assert!(!parsed.quiet);
        }
        let parsed = p(&["--lang", "fr", "/quiet", "SQL_HOST=db1"]).unwrap();
        assert_eq!(parsed.lang, None);
        assert!(parsed.quiet);
        assert_eq!(parsed.overrides, vec![("SQL_HOST".into(), "db1".into())]);
        let parsed = p(&["--lang", "/quiet"]).unwrap();
        assert_eq!(parsed.lang, None);
        assert!(parsed.quiet);
    }

    #[test]
    fn lang_precedence_is_flag_then_env_then_spanish() {
        assert_eq!(resolve_language(Some("en"), Some("es")), Lang::En);
        assert_eq!(resolve_language(Some("es"), Some("en")), Lang::Es);
        assert_eq!(resolve_language(None, Some("en")), Lang::En);
        assert_eq!(resolve_language(Some("fr"), Some("en")), Lang::En);
        assert_eq!(resolve_language(None, Some("fr")), Lang::Es);
        assert_eq!(resolve_language(None, None), Lang::Es);
    }

    #[test]
    fn language_flag_reads_first_value_from_raw_argv() {
        assert_eq!(language_flag(&v(&["--lang", "en"])), Some("en".into()));
        assert_eq!(
            language_flag(&v(&["--lang=es", "--quiet"])),
            Some("es".into())
        );
        assert_eq!(language_flag(&v(&["--lang", "fr"])), Some("fr".into()));
        assert_eq!(language_flag(&v(&["--lang"])), None);
        assert_eq!(language_flag(&v(&["--lang", "/quiet"])), None);
        assert_eq!(language_flag(&v(&["/quiet"])), None);
    }

    #[test]
    fn help_usage_documents_language_selection_and_switches_language() {
        let _locale = crate::test_locale(Lang::Es);
        let spanish = usage();
        assert!(spanish.contains("Uso:"), "{spanish}");
        assert!(spanish.contains("--lang"), "{spanish}");
        assert!(spanish.contains("SQLAUDIT_LANG"), "{spanish}");
        assert!(p(&["--help"]).unwrap().help);

        crate::apply_language(Lang::En);
        let english = usage();
        assert!(english.contains("Usage:"), "{english}");
        assert!(english.contains("--lang"), "{english}");
        assert!(english.contains("SQLAUDIT_LANG"), "{english}");
        assert!(!english.contains("Uso:"), "{english}");
    }
}
