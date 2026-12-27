//! Connection settings for the TUI: command-line flags, environment and the
//! saved profile. The token is never shown or logged.

use std::fs;
use std::path::{Path, PathBuf};

use sql_audit_desktop::api;
use sql_audit_desktop::i18n::{self, Lang};

/// What the user typed on the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    pub url: Option<String>,
    /// Legacy `--token` value; still accepted, prints a deprecation notice.
    pub token: Option<String>,
    pub token_file: Option<String>,
    /// Extra CA certificate bundle path (`--ca-cert`).
    pub ca_cert: Option<String>,
    pub insecure: bool,
    /// `--view panel|audit|alarms|agents`
    pub view: Option<String>,
    /// `--incident <id>`: opens the audit log on that incident.
    pub incident: Option<String>,
    /// `--help`: prints the usage and exits.
    pub help: bool,
    /// `--version`: prints the version and exits.
    pub version: bool,
    /// `--print-config`: prints the URL and the masked token and exits.
    pub print_config: bool,
    /// `--check-config`: probes the control plane and exits 0/1.
    pub check_config: bool,
    /// `--lang es|en`: interface language override.
    pub lang: Option<String>,
}

/// Parses `--url`, `--token`, `--token-file` and `--insecure` (both
/// `--flag value` and `--flag=value`). The program name is skipped.
pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut iter = args.iter().skip(1).peekable();
    while let Some(arg) = iter.next() {
        if arg == "--insecure" {
            cli.insecure = true;
        } else if arg == "--help" {
            cli.help = true;
        } else if arg == "--version" {
            cli.version = true;
        } else if arg == "--print-config" {
            cli.print_config = true;
        } else if arg == "--check-config" {
            cli.check_config = true;
        } else if arg == "--url" {
            cli.url = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--url=") {
            cli.url = Some(required_value("--url", Some(value))?);
        } else if arg == "--token" {
            cli.token = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--token=") {
            cli.token = Some(required_value("--token", Some(value))?);
        } else if arg == "--token-file" {
            cli.token_file = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--token-file=") {
            cli.token_file = Some(required_value("--token-file", Some(value))?);
        } else if arg == "--ca-cert" {
            cli.ca_cert = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--ca-cert=") {
            cli.ca_cert = Some(required_value("--ca-cert", Some(value))?);
        } else if arg == "--view" {
            cli.view = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--view=") {
            cli.view = Some(required_value("--view", Some(value))?);
        } else if arg == "--incident" {
            cli.incident = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--incident=") {
            cli.incident = Some(required_value("--incident", Some(value))?);
        } else if arg == "--lang" {
            if let Some(next) = iter.peek().copied() {
                if !next.starts_with("--") {
                    iter.next();
                    let value = next.trim();
                    if !value.is_empty() {
                        cli.lang = Some(value.to_string());
                    }
                }
            }
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            let value = value.trim();
            if !value.is_empty() {
                cli.lang = Some(value.to_string());
            }
        } else {
            return Err(i18n::t_fmt(
                "tui.profile.unknown_option",
                &[("arg", arg)],
            ));
        }
    }
    Ok(cli)
}

fn required_value(flag: &str, value: Option<&str>) -> Result<String, String> {
    match value
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        Some(value) => Ok(value.to_string()),
        None => Err(i18n::t_fmt(
            "tui.profile.missing_value",
            &[("flag", flag)],
        )),
    }
}

/// The saved connection profile. `Debug` masks the token.
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub url: String,
    pub token: String,
    pub ca_cert: Option<String>,
    pub lang: Option<Lang>,
}

impl std::fmt::Debug for ConnectionProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectionProfile")
            .field("url", &self.url)
            .field("token", &masked_token(&self.token))
            .field("lang", &self.lang)
            .finish()
    }
}

impl ConnectionProfile {
    pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            url: normalize_url(&url.into()),
            token: token.into().trim().to_string(),
            ca_cert: None,
            lang: None,
        }
    }

    pub fn is_complete(&self) -> bool {
        !self.url.is_empty() && !self.token.is_empty()
    }
}

/// Trimmed URL with a scheme and no trailing slash.
pub fn normalize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    with_scheme.trim_end_matches('/').to_string()
}

/// What is shown wherever the token would otherwise appear.
pub fn masked_token(token: &str) -> &'static str {
    if token.trim().is_empty() {
        i18n::t("tui.profile.no_token")
    } else {
        "••••••"
    }
}

/// Parses the `key=value` profile file. Unknown keys are ignored, blank lines
/// and `#` comments skipped, and the last value of a key wins.
pub fn parse_profile(text: &str) -> ConnectionProfile {
    let mut url = String::new();
    let mut token = String::new();
    let mut ca_cert = None;
    let mut lang = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "url" => url = normalize_url(value),
            "token" => token = value.trim().to_string(),
            "ca" => {
                ca_cert = Some(value.trim().to_string()).filter(|ca| !ca.is_empty());
            }
            "lang" => lang = Lang::parse(value),
            _ => {}
        }
    }
    ConnectionProfile {
        url,
        token,
        ca_cert,
        lang,
    }
}

/// Contents written to the profile file. Callers never print this.
pub fn profile_contents(profile: &ConnectionProfile) -> String {
    let mut contents = format!("url={}\ntoken={}\n", profile.url, profile.token);
    if let Some(ca_cert) = profile.ca_cert.as_deref().map(str::trim).filter(|ca| !ca.is_empty()) {
        contents.push_str(&format!("ca={ca_cert}\n"));
    }
    if let Some(lang) = profile.lang {
        contents.push_str(&format!("lang={}\n", lang.as_str()));
    }
    contents
}

/// Platform-specific profile location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Both variants are exercised by tests; one exists per OS.
pub enum ProfilePlatform {
    Unix,
    Windows,
}

/// `~/.config/sql-audit/tui.conf` on Unix and
/// `%APPDATA%\SQL Audit Platform\tui.conf` on Windows.
pub fn profile_path_for(
    platform: ProfilePlatform,
    home: Option<&Path>,
    appdata: Option<&Path>,
) -> Option<PathBuf> {
    match platform {
        ProfilePlatform::Unix => {
            home.map(|home| home.join(".config").join("sql-audit").join("tui.conf"))
        }
        ProfilePlatform::Windows => {
            appdata.map(|appdata| appdata.join("SQL Audit Platform").join("tui.conf"))
        }
    }
}

/// Profile location from the current environment.
pub fn profile_path_from_env() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(windows)]
    let platform = ProfilePlatform::Windows;
    #[cfg(not(windows))]
    let platform = ProfilePlatform::Unix;
    profile_path_for(platform, home.as_deref(), appdata.as_deref())
}

/// Resolves the interface language from flag, environment and saved profile.
pub fn resolve_language(
    cli: &Cli,
    env: Option<&str>,
    profile: Option<&ConnectionProfile>,
) -> Lang {
    let saved = profile.and_then(|profile| profile.lang).map(Lang::as_str);
    i18n::resolve(cli.lang.as_deref(), env, saved)
}

/// Persists the language in `tui.conf`, keeping the saved connection keys.
pub fn save_language(path: &Path, lang: Lang) -> Result<(), String> {
    let mut profile = match load_profile(path)? {
        Some(profile) => profile,
        None => ConnectionProfile::new("", ""),
    };
    profile.lang = Some(lang);
    save_profile(path, &profile)
}

/// Reads the profile; a missing file is `None`, a broken one is an error.
pub fn load_profile(path: &Path) -> Result<Option<ConnectionProfile>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(parse_profile(&text))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(i18n::t_fmt(
            "tui.profile.load_error",
            &[("path", &path.display().to_string()), ("error", &error.to_string())],
        )),
    }
}

/// Writes the profile with owner-only permissions (0600 on Unix).
pub fn save_profile(path: &Path, profile: &ConnectionProfile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            i18n::t_fmt(
                "tui.profile.create_dir_error",
                &[("path", &parent.display().to_string()), ("error", &error.to_string())],
            )
        })?;
    }
    write_private(path, &profile_contents(profile))
}

/// Writes a file only the owner can read (0600 on Unix).
pub fn write_private(path: &Path, contents: &str) -> Result<(), String> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|error| {
        i18n::t_fmt(
            "tui.profile.write_error",
            &[("path", &path.display().to_string()), ("error", &error.to_string())],
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| {
                i18n::t_fmt(
                    "tui.profile.protect_error",
                    &[("path", &path.display().to_string()), ("error", &error.to_string())],
                )
            })?;
    }
    file.write_all(contents.as_bytes()).map_err(|error| {
        i18n::t_fmt(
            "tui.profile.write_error",
            &[("path", &path.display().to_string()), ("error", &error.to_string())],
        )
    })
}

/// Reads a token file, trimming whitespace. The value is never printed.
pub fn read_token_file(path: &Path) -> Result<String, String> {
    let token = fs::read_to_string(path).map_err(|error| {
        i18n::t_fmt(
            "tui.profile.token_read_error",
            &[("path", &path.display().to_string()), ("error", &error.to_string())],
        )
    })?;
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(i18n::t_fmt(
            "tui.profile.token_empty",
            &[("path", &path.display().to_string())],
        ));
    }
    Ok(token)
}

/// Resolved connection settings. `Debug` masks the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub url: String,
    pub token: String,
    pub ca_cert: Option<String>,
    pub insecure: bool,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Settings")
            .field("url", &self.url)
            .field("token", &masked_token(&self.token))
            .field("insecure", &self.insecure)
            .finish()
    }
}

/// Flags beat environment, environment beats the saved profile, then the
/// installer-written API base and finally the desktop `server.conf`.
pub fn resolve_settings(
    cli: &Cli,
    env_url: Option<String>,
    env_token_file: Option<String>,
    profile: Option<&ConnectionProfile>,
    read_token: impl Fn(&str) -> Result<String, String>,
) -> Result<Settings, String> {
    let installer_url = api::api_base_config_path_from_env()
        .as_deref()
        .and_then(api::read_api_base_config);
    let server_config_path = api::server_config_path_from_env();
    let server_config = server_config_path
        .as_deref()
        .and_then(api::read_server_config);
    resolve_settings_with_config(
        cli,
        env_url,
        env_token_file,
        std::env::var("SQLAUDIT_CA_CERT").ok(),
        profile,
        installer_url.as_deref(),
        server_config.as_ref(),
        server_config_path.as_deref(),
        read_token,
    )
}

/// Resolution with the installer config URL injected for deterministic tests.
#[allow(dead_code)]
pub fn resolve_settings_with_installer(
    cli: &Cli,
    env_url: Option<String>,
    env_token_file: Option<String>,
    profile: Option<&ConnectionProfile>,
    installer_url: Option<&str>,
    read_token: impl Fn(&str) -> Result<String, String>,
) -> Result<Settings, String> {
    resolve_settings_with_config(
        cli,
        env_url,
        env_token_file,
        None,
        profile,
        installer_url,
        None,
        None,
        read_token,
    )
}

/// Resolution with installer URL, desktop `server.conf` and CA sources
/// injected so precedence is deterministic.
#[allow(clippy::too_many_arguments)]
pub fn resolve_settings_with_config(
    cli: &Cli,
    env_url: Option<String>,
    env_token_file: Option<String>,
    env_ca: Option<String>,
    profile: Option<&ConnectionProfile>,
    installer_url: Option<&str>,
    server_config: Option<&api::ServerConfig>,
    server_config_path: Option<&Path>,
    read_token: impl Fn(&str) -> Result<String, String>,
) -> Result<Settings, String> {
    let non_blank = |value: Option<String>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let saved_url = server_config
        .and_then(|config| config.url.clone())
        .and_then(|url| api::validate_api_base(&url).ok());
    let url = non_blank(cli.url.clone())
        .or_else(|| non_blank(env_url))
        .or_else(|| non_blank(profile.map(|profile| profile.url.clone())))
        .or_else(|| non_blank(installer_url.map(str::to_string)))
        .or_else(|| saved_url)
        .map(|url| normalize_url(&url))
        .unwrap_or_default();
    let token = match cli.token.clone().filter(|token| !token.trim().is_empty()) {
        Some(token) => token,
        None => {
            let token_file = cli.token_file.clone().or(env_token_file);
            match token_file {
                Some(path) if !path.trim().is_empty() => read_token(&path)?,
                _ => profile
                    .map(|profile| profile.token.clone())
                    .unwrap_or_default(),
            }
        }
    };
    let ca_cert = non_blank(cli.ca_cert.clone())
        .or_else(|| non_blank(env_ca))
        .or_else(|| profile.and_then(|profile| non_blank(profile.ca_cert.clone())))
        .or_else(|| match server_config {
            Some(saved) => match server_config_path {
                Some(path) => api::saved_ca_cert_path(saved, path),
                None => saved.ca_cert.clone().filter(|ca| !ca.trim().is_empty()),
            },
            None => None,
        });
    let settings = Settings {
        url,
        token,
        ca_cert,
        insecure: cli.insecure,
    };
    api::report_token_transport(&settings.url, &settings.token)?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        std::iter::once("sqlaudit-tui")
            .chain(items.iter().copied())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn parses_flags_with_and_without_equals() {
        assert_eq!(
            parse_args(&args(&[
                "--url",
                "https://cp:8443/",
                "--token-file=/tmp/token",
                "--insecure"
            ])),
            Ok(Cli {
                url: Some("https://cp:8443/".into()),
                token_file: Some("/tmp/token".into()),
                insecure: true,
                ..Cli::default()
            })
        );
    }

    #[test]
    fn parses_the_view_and_incident_start_options() {
        let cli = parse_args(&args(&["--view", "audit", "--incident=inc-7"])).unwrap();
        assert_eq!(cli.view.as_deref(), Some("audit"));
        assert_eq!(cli.incident.as_deref(), Some("inc-7"));
        assert_eq!(
            parse_args(&args(&["--view"])).unwrap_err(),
            "falta el valor de --view"
        );
    }

    #[test]
    fn parses_the_automation_flags() {
        let cli = parse_args(&args(&[
            "--help",
            "--version",
            "--print-config",
            "--check-config",
        ]))
        .unwrap();
        assert!(cli.help);
        assert!(cli.version);
        assert!(cli.print_config);
        assert!(cli.check_config);
        assert_eq!(parse_args(&args(&[])).unwrap(), Cli::default());
    }

    #[test]
    fn rejects_unknown_flags_and_missing_values() {
        assert_eq!(
            parse_args(&args(&["--nope"])),
            Err("opción desconocida: --nope".to_string())
        );
        assert_eq!(
            parse_args(&args(&["--url"])),
            Err("falta el valor de --url".to_string())
        );
        assert_eq!(
            parse_args(&args(&["--url="])),
            Err("falta el valor de --url".to_string())
        );
    }

    #[test]
    fn normalizes_url_scheme_and_trailing_slashes() {
        assert_eq!(
            normalize_url("  http://127.0.0.1:8080/  "),
            "http://127.0.0.1:8080"
        );
        assert_eq!(normalize_url("cp.example:8443"), "http://cp.example:8443");
        assert_eq!(normalize_url("https://cp.example/"), "https://cp.example");
        assert_eq!(normalize_url("   "), "");
    }

    #[test]
    fn parses_key_value_profile_and_ignores_noise() {
        let profile = parse_profile(
            "# perfil\n\nurl = http://cp:8080/\ntoken= secreto \nunknown=1\nurl=https://otro\n",
        );
        assert_eq!(profile, ConnectionProfile::new("https://otro", "secreto"));
    }

    #[test]
    fn profile_contents_round_trip() {
        let profile = ConnectionProfile::new("http://cp:8080", "abc123");
        assert_eq!(
            profile_contents(&profile),
            "url=http://cp:8080\ntoken=abc123\n"
        );
        assert_eq!(parse_profile(&profile_contents(&profile)), profile);
    }

    #[test]
    fn token_is_masked_in_debug() {
        let profile = ConnectionProfile::new("http://cp:8080", "super-secreto");
        assert_eq!(masked_token("super-secreto"), "••••••");
        assert_eq!(masked_token("  "), "(sin token)");
        let debug = format!("{profile:?}");
        assert!(!debug.contains("super-secreto"), "{debug}");
        assert!(debug.contains("••••••"), "{debug}");

        let settings = Settings {
            url: "http://cp:8080".into(),
            token: "super-secreto".into(),
            ca_cert: None,
            insecure: false,
        };
        let debug = format!("{settings:?}");
        assert!(!debug.contains("super-secreto"), "{debug}");
        assert!(debug.contains("••••••"), "{debug}");
    }

    #[test]
    fn profile_path_uses_the_platform_convention() {
        let home = Path::new("/home/ana");
        let appdata = Path::new("C:/Users/ana/AppData/Roaming");
        assert_eq!(
            profile_path_for(ProfilePlatform::Unix, Some(home), Some(appdata)),
            Some(home.join(".config/sql-audit/tui.conf"))
        );
        assert_eq!(
            profile_path_for(ProfilePlatform::Windows, Some(home), Some(appdata)),
            Some(appdata.join("SQL Audit Platform/tui.conf"))
        );
        assert_eq!(profile_path_for(ProfilePlatform::Unix, None, None), None);
    }

    #[test]
    fn flags_beat_environment_which_beats_the_profile() {
        let profile = ConnectionProfile::new("https://perfil:8080", "token-perfil");
        let settings = resolve_settings_with_installer(
            &Cli {
                url: Some("https://flag:9000/".into()),
                token_file: Some("/run/token".into()),
                insecure: true,
                ..Cli::default()
            },
            Some("https://env:8080".into()),
            Some("/run/env-token".into()),
            Some(&profile),
            None,
            |path| Ok(format!("token-de-{path}")),
        )
        .unwrap();
        assert_eq!(
            settings,
            Settings {
                url: "https://flag:9000".into(),
                token: "token-de-/run/token".into(),
                ca_cert: None,
                insecure: true,
            }
        );

        let settings = resolve_settings_with_installer(
            &Cli::default(),
            Some("https://env:8080/".into()),
            None,
            Some(&profile),
            None,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://env:8080");
        assert_eq!(settings.token, "token-perfil");
    }

    #[test]
    fn installer_config_prefills_the_url_after_flag_env_and_profile() {
        let installer = Some("http://127.0.0.1:8080");
        let settings = resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            None,
            installer,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "http://127.0.0.1:8080");

        let profile = ConnectionProfile::new("https://perfil:8080", "token");
        let settings = resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            Some(&profile),
            installer,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://perfil:8080");

        let settings = resolve_settings_with_installer(
            &Cli::default(),
            Some("https://env:8080".into()),
            None,
            None,
            installer,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://env:8080");

        let settings = resolve_settings_with_installer(
            &Cli {
                url: Some("https://flag:9000/".into()),
                ..Cli::default()
            },
            Some("https://env:8080".into()),
            None,
            Some(&profile),
            installer,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://flag:9000");

        let empty_profile = ConnectionProfile::new("", "token");
        let settings = resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            Some(&empty_profile),
            installer,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "http://127.0.0.1:8080");

        let settings = resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            None,
            Some("   "),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "");
    }

    #[test]
    fn token_file_errors_are_reported_without_the_token() {
        let cli = Cli {
            token_file: Some("/run/token".into()),
            ..Cli::default()
        };
        let result = resolve_settings_with_installer(&cli, None, None, None, None, |path| {
            Err(format!("no se pudo leer el token {path}: denegado"))
        });
        assert_eq!(
            result,
            Err("no se pudo leer el token /run/token: denegado".to_string())
        );
        assert_eq!(
            resolve_settings_with_installer(
                &Cli::default(),
                None,
                None,
                None,
                None,
                |_| unreachable!(),
            )
            .unwrap()
            .token,
            ""
        );
    }

    #[test]
    fn saved_profile_round_trips_and_sets_owner_only_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-tui-profile-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("tui.conf");
        let profile = ConnectionProfile::new("http://cp:8080", "secreto");
        save_profile(&path, &profile).unwrap();
        assert_eq!(load_profile(&path).unwrap(), Some(profile));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(load_profile(&path).unwrap(), None);
    }

    #[test]
    fn parses_the_language_flag() {
        let cli = parse_args(&args(&["--lang", "en"])).unwrap();
        assert_eq!(cli.lang.as_deref(), Some("en"));
        let cli = parse_args(&args(&["--lang=es"])).unwrap();
        assert_eq!(cli.lang.as_deref(), Some("es"));
        let cli = parse_args(&args(&["--lang=fr"])).unwrap();
        assert_eq!(cli.lang.as_deref(), Some("fr"));
        assert_eq!(parse_args(&args(&["--lang"])).unwrap().lang, None);
        let cli = parse_args(&args(&["--lang", "--url", "http://cp:8080"])).unwrap();
        assert_eq!(cli.lang, None);
        assert_eq!(cli.url.as_deref(), Some("http://cp:8080"));
    }

    #[test]
    fn profile_lang_round_trips_preserving_url_and_token() {
        let text = "# perfil\nurl=http://cp:8080\ntoken=secreto\nlang=en\nunknown=1\n";
        let profile = parse_profile(text);
        assert_eq!(profile.url, "http://cp:8080");
        assert_eq!(profile.token, "secreto");
        assert_eq!(profile.lang, Some(Lang::En));
        let contents = profile_contents(&profile);
        assert!(contents.contains("url=http://cp:8080"), "{contents}");
        assert!(contents.contains("token=secreto"), "{contents}");
        assert!(contents.contains("lang=en"), "{contents}");
        assert_eq!(parse_profile(&contents).lang, Some(Lang::En));
        assert_eq!(parse_profile("lang=fr\nurl=http://cp").lang, None);
    }

    #[test]
    fn resolution_prefers_flag_then_env_then_profile_then_default() {
        let profile = ConnectionProfile {
            lang: Some(Lang::En),
            ..ConnectionProfile::new("http://cp", "token")
        };
        let cli = |lang: Option<&str>| Cli {
            lang: lang.map(str::to_string),
            ..Cli::default()
        };
        assert_eq!(
            resolve_language(&cli(Some("es")), Some("en"), Some(&profile)),
            Lang::Es
        );
        assert_eq!(
            resolve_language(&cli(None), Some("es"), Some(&profile)),
            Lang::Es
        );
        assert_eq!(
            resolve_language(&cli(None), Some("en"), Some(&profile)),
            Lang::En
        );
        assert_eq!(
            resolve_language(&cli(None), None, Some(&profile)),
            Lang::En
        );
        assert_eq!(resolve_language(&cli(None), None, None), Lang::Es);
        assert_eq!(
            resolve_language(&cli(Some("fr")), Some("en"), Some(&profile)),
            Lang::En
        );
        assert_eq!(
            resolve_language(&cli(Some("fr")), Some("fr"), Some(&profile)),
            Lang::En
        );
        assert_eq!(
            resolve_language(&cli(Some("fr")), Some("fr"), None),
            Lang::Es
        );
    }

    #[test]
    fn save_language_preserves_the_connection_and_sets_owner_only_mode() {
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-tui-lang-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = dir.join("tui.conf");
        let profile = ConnectionProfile {
            lang: Some(Lang::Es),
            ..ConnectionProfile::new("http://cp:8080", "secreto")
        };
        save_profile(&path, &profile).unwrap();
        save_language(&path, Lang::En).unwrap();
        let loaded = load_profile(&path).unwrap().unwrap();
        assert_eq!(loaded.url, "http://cp:8080");
        assert_eq!(loaded.token, "secreto");
        assert_eq!(loaded.lang, Some(Lang::En));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();

        let fresh_dir = std::env::temp_dir().join(format!(
            "sqlaudit-tui-lang-fresh-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let fresh = fresh_dir.join("tui.conf");
        save_language(&fresh, Lang::En).unwrap();
        assert_eq!(load_profile(&fresh).unwrap().unwrap().lang, Some(Lang::En));
        fs::remove_dir_all(&fresh_dir).unwrap();
    }

    #[test]
    fn token_flag_is_accepted_for_compatibility_and_resolves_the_token() {
        let cli = parse_args(&args(&["--token", "legacy"])).unwrap();
        assert_eq!(cli.token.as_deref(), Some("legacy"));
        let cli = parse_args(&args(&["--token=legacy"])).unwrap();
        assert_eq!(cli.token.as_deref(), Some("legacy"));
        assert_eq!(
            parse_args(&args(&["--token"])).unwrap_err(),
            "falta el valor de --token"
        );
        let settings = resolve_settings_with_installer(
            &Cli {
                token: Some("legacy".into()),
                ..Cli::default()
            },
            Some("https://cp:8443".into()),
            None,
            None,
            None,
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.token, "legacy");
        assert_eq!(
            resolve_settings_with_installer(
                &Cli {
                    token: Some("legacy".into()),
                    token_file: Some("/run/token".into()),
                    ..Cli::default()
                },
                Some("https://cp:8443".into()),
                None,
                None,
                None,
                |_| Ok("from-file".into()),
            )
            .unwrap()
            .token,
            "legacy"
        );
    }

    #[test]
    fn plaintext_http_to_non_loopback_is_refused_for_a_token_connection() {
        let remote = ConnectionProfile::new("http://192.0.2.1:8080", "tok");
        let error = resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            Some(&remote),
            None,
            |_| unreachable!(),
        )
        .unwrap_err();
        assert!(error.contains("plaintext"), "{error}");
        assert!(error.contains("192.0.2.1"), "{error}");

        let loopback = ConnectionProfile::new("http://127.0.0.1:8080", "tok");
        assert!(resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            Some(&loopback),
            None,
            |_| unreachable!(),
        )
        .is_ok());

        let no_token = ConnectionProfile::new("http://192.0.2.1:8080", "");
        assert!(resolve_settings_with_installer(
            &Cli::default(),
            None,
            None,
            Some(&no_token),
            None,
            |_| unreachable!(),
        )
        .is_ok());
    }

    #[test]
    fn empty_token_file_is_an_error() {
        let path =
            std::env::temp_dir().join(format!("sqlaudit-tui-empty-token-{}", std::process::id()));
        fs::write(&path, "  \n").unwrap();
        assert!(read_token_file(&path).is_err());
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn parses_ca_cert_flag_and_profile_ca_round_trip() {
        let cli = parse_args(&args(&["--ca-cert", " /tmp/ca.pem "])).unwrap();
        assert_eq!(cli.ca_cert.as_deref(), Some("/tmp/ca.pem"));
        let cli = parse_args(&args(&["--ca-cert=/tmp/other.pem"])).unwrap();
        assert_eq!(cli.ca_cert.as_deref(), Some("/tmp/other.pem"));
        assert!(parse_args(&args(&["--ca-cert"])).is_err());

        let profile = parse_profile("url=https://cp:8443\ntoken=t\nca=/etc/ca.pem\n");
        assert_eq!(profile.ca_cert.as_deref(), Some("/etc/ca.pem"));
        let contents = profile_contents(&profile);
        assert!(contents.contains("ca=/etc/ca.pem\n"), "{contents}");
        assert_eq!(parse_profile(&contents).ca_cert.as_deref(), Some("/etc/ca.pem"));
        let cleared = parse_profile("ca=/etc/ca.pem\nca=\n");
        assert_eq!(cleared.ca_cert, None);
    }

    #[test]
    fn ca_precedence_is_flag_env_profile_then_server_config_and_url_falls_back() {
        let profile = ConnectionProfile {
            ca_cert: Some("/profile/ca.pem".into()),
            ..ConnectionProfile::new("https://profile:8443", "tok")
        };
        let server_config = api::ServerConfig {
            url: Some("https://saved.example:8443/".into()),
            ca_cert: Some("server-ca.pem".into()),
        };
        let config_path = Path::new("/cfg/sql-audit/server.conf");
        let resolve = |cli: Cli,
                       env_url: Option<&str>,
                       env_ca: Option<&str>,
                       profile: Option<&ConnectionProfile>|
         -> Settings {
            resolve_settings_with_config(
                &cli,
                env_url.map(str::to_string),
                None,
                env_ca.map(str::to_string),
                profile,
                None,
                Some(&server_config),
                Some(config_path),
                |_| unreachable!(),
            )
            .unwrap()
        };
        let flag = resolve(
            Cli {
                ca_cert: Some("/flag/ca.pem".into()),
                ..Cli::default()
            },
            None,
            Some("/env/ca.pem"),
            Some(&profile),
        );
        assert_eq!(flag.ca_cert.as_deref(), Some("/flag/ca.pem"));

        let env = resolve(
            Cli::default(),
            None,
            Some("/env/ca.pem"),
            Some(&profile),
        );
        assert_eq!(env.ca_cert.as_deref(), Some("/env/ca.pem"));

        let from_profile = resolve(Cli::default(), None, None, Some(&profile));
        assert_eq!(from_profile.ca_cert.as_deref(), Some("/profile/ca.pem"));

        let from_server = resolve(Cli::default(), None, None, None);
        let expected_ca = Path::new("/cfg/sql-audit")
            .join("server-ca.pem")
            .display()
            .to_string();
        assert_eq!(from_server.ca_cert.as_deref(), Some(expected_ca.as_str()));
        assert_eq!(from_server.url, "https://saved.example:8443");

        // Installer URL still wins over the saved server.conf fallback.
        let settings = resolve_settings_with_config(
            &Cli::default(),
            None,
            None,
            None,
            None,
            Some("https://installer.example:8443"),
            Some(&server_config),
            Some(config_path),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://installer.example:8443");
        // But profile URL wins over both.
        let settings = resolve_settings_with_config(
            &Cli::default(),
            None,
            None,
            None,
            Some(&profile),
            Some("https://installer.example:8443"),
            Some(&server_config),
            Some(config_path),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "https://profile:8443");
    }
}
