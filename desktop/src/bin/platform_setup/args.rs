//! Command line: `/quiet [KEY=VALUE ...] [/installdir=<dir>] [/datadir=<dir>]
//! [/extract=<dir>] [/uninstall] [/keepdata]`.
//! `--quiet` and `-quiet` are equivalent spellings of `/quiet` (same for the others).

use std::path::{Path, PathBuf};

use sql_audit_desktop::i18n::{self, Lang};

use crate::plan::{InstallRole, PortalMode};

pub const OVERRIDE_KEYS: [&str; 18] = [
    "HTTP_ADDR",
    "GRPC_ADDR",
    "INSTALL_DIR",
    "DATA_DIR",
    "ADVERTISE_ADDR",
    "LAUNCH",
    "SERVER_URL",
    "CA_CERT",
    "PUBLIC_URL",
    "PORTAL_MODE",
    "IIS_SITE_NAME",
    "IIS_CERT_THUMBPRINT",
    "HTTP_TLS_CERT",
    "HTTP_TLS_KEY",
    "HTTP_TLS_HOSTS",
    "HTTP_HOSTS",
    "CLIENT_CA_CERT",
    "PLATFORM_TIMEZONE",
];

const KNOWN_OPTIONS: [&str; 14] = [
    "quiet",
    "q",
    "silent",
    "installdir",
    "extract",
    "datadir",
    "uninstall",
    "keepdata",
    "lang",
    "role",
    "server",
    "client",
    "help",
    "h",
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
    pub role: Option<InstallRole>,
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
    for flag in [
        "/quiet",
        "/q",
        "/silent",
        "/uninstall",
        "/keepdata",
        "/server",
        "/client",
    ] {
        if norm.len() > flag.len() && norm.ends_with(flag) {
            return Some((flag[1..].to_string(), None));
        }
    }
    for marker in [
        "/installdir=",
        "/datadir=",
        "/extract=",
        "/lang=",
        "/role=",
    ] {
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
        i18n::t("platform_setup.args.unrecognised")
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
    i18n::t("platform_setup.args.usage")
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
                    let has_inline = value.is_some()
                        || arg.split_once('=').is_some()
                        || arg.to_ascii_lowercase().contains("/lang=");
                    if !has_inline && args.get(i + 1).is_some_and(|next| !looks_like_option(next)) {
                        i += 1;
                    }
                }
                ("uninstall", None) => out.uninstall = true,
                ("keepdata", None) => out.keep_data = true,
                ("server", None) => out.role = Some(InstallRole::Server),
                ("client", None) => out.role = Some(InstallRole::Client),
                ("role", value) => {
                    let shown: String = value
                        .as_deref()
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(32)
                        .collect();
                    let role = value.as_deref().and_then(InstallRole::parse).ok_or_else(|| {
                        i18n::t_fmt("platform_setup.args.role_invalid", &[("value", &shown)])
                    })?;
                    out.role = Some(role);
                }
                ("installdir", Some(v)) if !v.is_empty() => out.install_dir = Some(v.into()),
                ("datadir", Some(v)) if !v.is_empty() => out.data_dir = Some(v.into()),
                ("extract", Some(v)) if !v.is_empty() => out.extract = Some(v.into()),
                _ => {
                    return Err(i18n::t_fmt(
                        "platform_setup.args.unknown_option",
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
                let key = key.to_ascii_uppercase();
                if key == "ROLE" {
                    let shown: String = value.trim().chars().take(32).collect();
                    let role = InstallRole::parse(value).ok_or_else(|| {
                        i18n::t_fmt("platform_setup.args.role_invalid", &[("value", &shown)])
                    })?;
                    out.role = Some(role);
                    i += 1;
                    continue;
                }
                if !OVERRIDE_KEYS.contains(&key.as_str()) {
                    let shown: String = key.chars().take(32).collect();
                    return Err(i18n::t_fmt(
                        "platform_setup.args.unknown_variable",
                        &[("key", &shown)],
                    ));
                }
                match key.as_str() {
                    "LAUNCH" => {
                        if !matches!(value, "0" | "1") {
                            return Err(i18n::t_fmt(
                                "platform_setup.args.launch_invalid",
                                &[("value", &value)],
                            ));
                        }
                    }
                    "PORTAL_MODE" => {
                        if PortalMode::parse(value).is_none() {
                            let shown: String = value.trim().chars().take(32).collect();
                            return Err(i18n::t_fmt(
                                "platform_setup.args.portal_mode_invalid",
                                &[("value", &shown)],
                            ));
                        }
                    }
                    "ADVERTISE_ADDR" | "IIS_CERT_THUMBPRINT" => {}
                    _ if value.trim().is_empty() => {
                        return Err(i18n::t_fmt(
                            "platform_setup.args.value_empty",
                            &[("key", &key)],
                        ));
                    }
                    _ => {}
                }
                out.overrides.push((key, value.to_string()));
            }
            _ => {
                let label = crate::log::arg_label(arg);
                return Err(i18n::t_fmt(
                    "platform_setup.args.unrecognised_argument",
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
        let parsed = p(&["--lang", "fr", "/quiet", "HTTP_ADDR=127.0.0.1:9090"]).unwrap();
        assert_eq!(parsed.lang, None);
        assert!(parsed.quiet);
        assert_eq!(
            parsed.overrides,
            vec![("HTTP_ADDR".into(), "127.0.0.1:9090".into())]
        );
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
            language_flag(&v(&["--lang=es", "/quiet"])),
            Some("es".into())
        );
        assert_eq!(language_flag(&v(&["--lang", "fr"])), Some("fr".into()));
        assert_eq!(language_flag(&v(&["--lang"])), None);
        assert_eq!(language_flag(&v(&["--lang", "/quiet"])), None);
        assert_eq!(language_flag(&v(&["/quiet"])), None);
    }

    #[test]
    fn role_flag_aliases_and_override_parse_last_wins() {
        assert_eq!(p(&[]).unwrap().role, None);
        assert_eq!(
            p(&["/role=server"]).unwrap().role,
            Some(crate::plan::InstallRole::Server)
        );
        assert_eq!(
            p(&["--role=client"]).unwrap().role,
            Some(crate::plan::InstallRole::Client)
        );
        assert_eq!(
            p(&["-role=FULL"]).unwrap().role,
            Some(crate::plan::InstallRole::Full)
        );
        assert_eq!(
            p(&["ROLE=server"]).unwrap().role,
            Some(crate::plan::InstallRole::Server)
        );
        assert_eq!(
            p(&["/server"]).unwrap().role,
            Some(crate::plan::InstallRole::Server)
        );
        assert_eq!(
            p(&["/client"]).unwrap().role,
            Some(crate::plan::InstallRole::Client)
        );
        assert_eq!(
            p(&["/role=server", "ROLE=client"]).unwrap().role,
            Some(crate::plan::InstallRole::Client)
        );
        assert_eq!(
            p(&["/client", "/role=full"]).unwrap().role,
            Some(crate::plan::InstallRole::Full)
        );
        let parsed = p(&["/quiet", "ROLE=client", "SERVER_URL=https://ctl.example:9443"])
            .unwrap();
        assert_eq!(parsed.role, Some(crate::plan::InstallRole::Client));
        assert!(parsed.overrides.contains(&(
            "SERVER_URL".to_string(),
            "https://ctl.example:9443".to_string()
        )));
    }

    #[test]
    fn role_invalid_and_missing_values_are_rejected() {
        for bad in [
            &["/role=bogus"][..],
            &["ROLE=manager"],
            &["/role"],
            &["/role="],
            &["ROLE="],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn portal_mode_and_iis_override_keys_parse_and_validate() {
        for (value, mode) in [
            ("local", crate::plan::PortalMode::Local),
            ("solo-local", crate::plan::PortalMode::Local),
            ("direct", crate::plan::PortalMode::Direct),
            ("directo", crate::plan::PortalMode::Direct),
            ("iis", crate::plan::PortalMode::Iis),
            ("IIS-PROXY", crate::plan::PortalMode::Iis),
        ] {
            let parsed = p(&["/quiet", &format!("PORTAL_MODE={value}")]).unwrap();
            assert_eq!(
                parsed.overrides,
                vec![("PORTAL_MODE".into(), value.into())]
            );
            assert_eq!(crate::plan::PortalMode::parse(value), Some(mode));
        }
        for bad in ["PORTAL_MODE=", "PORTAL_MODE=bogus", "PORTAL_MODE=reverse"] {
            assert!(p(&[bad]).is_err(), "{bad}");
        }
        let parsed = p(&[
            "/quiet",
            "PORTAL_MODE=iis",
            "PUBLIC_URL=https://portal.example",
            "IIS_SITE_NAME=SQL Audit Platform",
            "IIS_CERT_THUMBPRINT=",
        ])
        .unwrap();
        let keys: Vec<&str> = parsed.overrides.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["PORTAL_MODE", "PUBLIC_URL", "IIS_SITE_NAME", "IIS_CERT_THUMBPRINT"]);
        assert!(p(&["IIS_SITE_NAME="]).is_err());
        assert!(p(&["IIS_CERT_THUMBPRINT=nothex"]).is_ok());
    }

    #[test]
    fn help_usage_documents_portal_modes_and_iis_keys() {
        let _locale = crate::test_locale(Lang::Es);
        let spanish = usage();
        for needle in ["PORTAL_MODE", "IIS_SITE_NAME", "IIS_CERT_THUMBPRINT", "iis"] {
            assert!(spanish.contains(needle), "{spanish}");
        }
        crate::apply_language(Lang::En);
        let english = usage();
        for needle in ["PORTAL_MODE", "IIS_SITE_NAME", "IIS_CERT_THUMBPRINT", "iis"] {
            assert!(english.contains(needle), "{english}");
        }
    }

    #[test]
    fn client_and_tls_override_keys_are_accepted() {
        let a = p(&[
            "/quiet",
            "SERVER_URL=https://ctl.example:9443",
            "CA_CERT=C:\\certs\\ca.pem",
            "HTTP_TLS_CERT=C:\\certs\\http.crt",
            "HTTP_TLS_KEY=C:\\certs\\http.pem",
            "HTTP_TLS_HOSTS=ctl.example,10.0.0.5",
            "PUBLIC_URL=https://portal.example",
            "HTTP_HOSTS=portal.example",
            "CLIENT_CA_CERT=C:\\certs\\client-ca.pem",
            "PLATFORM_TIMEZONE=America/Tegucigalpa",
        ])
        .unwrap();
        let keys: Vec<&str> = a.overrides.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "SERVER_URL",
                "CA_CERT",
                "HTTP_TLS_CERT",
                "HTTP_TLS_KEY",
                "HTTP_TLS_HOSTS",
                "PUBLIC_URL",
                "HTTP_HOSTS",
                "CLIENT_CA_CERT",
                "PLATFORM_TIMEZONE"
            ]
        );
        for bad in [
            &["SERVER_URL="][..],
            &["CA_CERT=   "],
            &["HTTP_TLS_CERT="],
            &["HTTP_TLS_KEY="],
            &["HTTP_TLS_HOSTS="],
            &["PUBLIC_URL="],
            &["HTTP_HOSTS="],
            &["CLIENT_CA_CERT="],
            &["PLATFORM_TIMEZONE="],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn help_usage_documents_roles() {
        let _locale = crate::test_locale(Lang::Es);
        let spanish = usage();
        assert!(spanish.contains("/role=full|server|client"), "{spanish}");
        assert!(spanish.contains("SERVER_URL"), "{spanish}");
        assert!(spanish.contains("portal-tls.crt"), "{spanish}");
        assert!(spanish.contains("portal-tls.key"), "{spanish}");
        crate::apply_language(Lang::En);
        let english = usage();
        assert!(english.contains("/role=full|server|client"), "{english}");
        assert!(english.contains("SERVER_URL"), "{english}");
        assert!(english.contains("portal-tls.crt"), "{english}");
        assert!(english.contains("portal-tls.key"), "{english}");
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
