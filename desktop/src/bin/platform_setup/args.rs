//! Command line: `/quiet [KEY=VALUE ...] [/installdir=<dir>] [/datadir=<dir>]
//! [/extract=<dir>] [/uninstall] [/keepdata]`.
//! `--quiet` and `-quiet` are equivalent spellings of `/quiet` (same for the others).

use std::path::{Path, PathBuf};

pub const OVERRIDE_KEYS: [&str; 6] = [
    "HTTP_ADDR",
    "GRPC_ADDR",
    "INSTALL_DIR",
    "DATA_DIR",
    "ADVERTISE_ADDR",
    "LAUNCH",
];

const KNOWN_OPTIONS: [&str; 8] = [
    "quiet",
    "q",
    "silent",
    "installdir",
    "extract",
    "datadir",
    "uninstall",
    "keepdata",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub quiet: bool,
    pub extract: Option<PathBuf>,
    pub install_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub uninstall: bool,
    pub keep_data: bool,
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
    for flag in ["/quiet", "/q", "/silent", "/uninstall", "/keepdata"] {
        if norm.len() > flag.len() && norm.ends_with(flag) {
            return Some((flag[1..].to_string(), None));
        }
    }
    for marker in ["/installdir=", "/datadir=", "/extract="] {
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
    args.iter().any(|a| {
        matches!(
            classify(a),
            Some((n, None)) if matches!(n.as_str(), "quiet" | "q" | "silent")
        )
    })
}

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut out = Args::default();
    for arg in args {
        if let Some((name, value)) = classify(arg) {
            match (name.as_str(), value) {
                ("quiet" | "q" | "silent", None) => out.quiet = true,
                ("uninstall", None) => out.uninstall = true,
                ("keepdata", None) => out.keep_data = true,
                ("installdir", Some(v)) if !v.is_empty() => out.install_dir = Some(v.into()),
                ("datadir", Some(v)) if !v.is_empty() => out.data_dir = Some(v.into()),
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
                let key = key.to_ascii_uppercase();
                if !OVERRIDE_KEYS.contains(&key.as_str()) {
                    return Err(format!(
                        "unknown variable: {}",
                        key.chars().take(32).collect::<String>()
                    ));
                }
                match key.as_str() {
                    "LAUNCH" => {
                        if !matches!(value, "0" | "1") {
                            return Err(format!("LAUNCH must be 0 or 1, got {value}"));
                        }
                    }
                    "ADVERTISE_ADDR" => {}
                    _ if value.trim().is_empty() => {
                        return Err(format!("{key} must not be empty"));
                    }
                    _ => {}
                }
                out.overrides.push((key, value.to_string()));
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
        for form in ["/quiet", "--quiet", "-quiet", "/QUIET", "/q", "/silent"] {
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
            "C:/Program Files/Git/uninstall",
            "C:/Program Files/Git/keepdata",
        ] {
            let a = p(&[form]).unwrap();
            if form.to_ascii_lowercase().contains("uninstall") {
                assert!(a.uninstall, "{form}");
            } else if form.to_ascii_lowercase().contains("keepdata") {
                assert!(a.keep_data, "{form}");
            } else {
                assert!(a.quiet, "{form}");
                assert!(wants_quiet(&v(&[form])), "{form}");
            }
        }
    }

    #[test]
    fn msys_mangled_valued_options_are_recognised() {
        let a = p(&[
            "C:/Program Files/Git/installdir=C:/Platform",
            "C:/Program Files/Git/extract=D:/out",
            "C:/Program Files/Git/datadir=D:/data",
        ])
        .unwrap();
        assert_eq!(a.install_dir, Some(PathBuf::from("C:/Platform")));
        assert_eq!(a.extract, Some(PathBuf::from("D:/out")));
        assert_eq!(a.data_dir, Some(PathBuf::from("D:/data")));
    }

    #[test]
    fn dashed_valued_options_and_uninstall() {
        let a = p(&[
            "--installdir=C:\\Platform",
            "-extract=/tmp/x",
            "--datadir=C:\\Data",
            "--uninstall",
            "-keepdata",
        ])
        .unwrap();
        assert_eq!(a.install_dir, Some(PathBuf::from("C:\\Platform")));
        assert_eq!(a.extract, Some(PathBuf::from("/tmp/x")));
        assert_eq!(a.data_dir, Some(PathBuf::from("C:\\Data")));
        assert!(a.uninstall);
        assert!(a.keep_data);
    }

    #[test]
    fn parses_overrides_with_equals_and_hash_in_value() {
        let a = p(&[
            "/quiet",
            "HTTP_ADDR=127.0.0.1:9090",
            "grpc_addr=0.0.0.0:9443",
            "INSTALL_DIR=C:\\Platform",
            "DATA_DIR=C:\\ProgramData\\SQL Audit Platform",
            "ADVERTISE_ADDR=https://host:9443",
            "LAUNCH=1",
        ])
        .unwrap();
        assert_eq!(
            a.overrides,
            vec![
                ("HTTP_ADDR".into(), "127.0.0.1:9090".into()),
                ("GRPC_ADDR".into(), "0.0.0.0:9443".into()),
                ("INSTALL_DIR".into(), "C:\\Platform".into()),
                (
                    "DATA_DIR".into(),
                    "C:\\ProgramData\\SQL Audit Platform".into()
                ),
                ("ADVERTISE_ADDR".into(), "https://host:9443".into()),
                ("LAUNCH".into(), "1".into()),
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
            &["/datadir="],
            &["nonsense"],
            &["BAD KEY=1"],
            &["/quiet", "stray"],
            &["UNKNOWN_KEY=1"],
            &["LAUNCH=2"],
            &["LAUNCH=yes"],
            &["HTTP_ADDR="],
            &["/uninstall=1"],
            &["/keepdata=1"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }
}
