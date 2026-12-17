//! Command line: `/quiet [KEY=VALUE ...] [/installdir=<dir>] [/extract=<dir>]`.
//! `--quiet` and `-quiet` are equivalent spellings of `/quiet` (same for the others).

use std::path::{Path, PathBuf};

const KNOWN_OPTIONS: [&str; 5] = ["quiet", "q", "silent", "installdir", "extract"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub quiet: bool,
    pub extract: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub overrides: Vec<(String, String)>,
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
    for marker in ["/installdir=", "/extract="] {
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
        "<unrecognised>"
    }
}

/// True when any argument asks for unattended mode: such runs must never open a window.
pub fn wants_quiet(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(classify(a), Some((n, None)) if matches!(n.as_str(), "quiet" | "q" | "silent")))
}

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    for arg in args {
        if let Some((name, value)) = classify(arg) {
            match (name.as_str(), value) {
                ("quiet" | "q" | "silent", None) => out.quiet = true,
                ("installdir", Some(v)) if !v.is_empty() => out.install_dir = Some(v.into()),
                ("extract", Some(v)) if !v.is_empty() => out.extract = Some(v.into()),
                _ => {
                    return Err(format!(
                        "unknown or incomplete option: {}",
                        option_label(&name)
                    ))
                }
            }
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
                return Err(format!(
                    "unrecognised argument: {}",
                    crate::log::arg_label(arg)
                ))
            }
        }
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
}
