//! Connection settings for the TUI: command-line flags, environment and the
//! saved profile. The token is never shown or logged.

use std::fs;
use std::path::{Path, PathBuf};

/// What the user typed on the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    pub url: Option<String>,
    pub token_file: Option<String>,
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
}

/// Parses `--url`, `--token-file` and `--insecure` (both `--flag value` and
/// `--flag=value`). The program name is skipped.
pub fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut iter = args.iter().skip(1);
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
        } else if arg == "--token-file" {
            cli.token_file = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--token-file=") {
            cli.token_file = Some(required_value("--token-file", Some(value))?);
        } else if arg == "--view" {
            cli.view = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--view=") {
            cli.view = Some(required_value("--view", Some(value))?);
        } else if arg == "--incident" {
            cli.incident = Some(required_value(arg, iter.next().map(String::as_str))?);
        } else if let Some(value) = arg.strip_prefix("--incident=") {
            cli.incident = Some(required_value("--incident", Some(value))?);
        } else {
            return Err(format!("opción desconocida: {arg}"));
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
        None => Err(format!("falta el valor de {flag}")),
    }
}

/// The saved connection profile. `Debug` masks the token.
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionProfile {
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for ConnectionProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectionProfile")
            .field("url", &self.url)
            .field("token", &masked_token(&self.token))
            .finish()
    }
}

impl ConnectionProfile {
    pub fn new(url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            url: normalize_url(&url.into()),
            token: token.into().trim().to_string(),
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
        "(sin token)"
    } else {
        "••••••"
    }
}

/// Parses the `key=value` profile file. Unknown keys are ignored, blank lines
/// and `#` comments skipped, and the last value of a key wins.
pub fn parse_profile(text: &str) -> ConnectionProfile {
    let mut url = String::new();
    let mut token = String::new();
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
            _ => {}
        }
    }
    ConnectionProfile { url, token }
}

/// Contents written to the profile file. Callers never print this.
pub fn profile_contents(profile: &ConnectionProfile) -> String {
    format!("url={}\ntoken={}\n", profile.url, profile.token)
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

/// Reads the profile; a missing file is `None`, a broken one is an error.
pub fn load_profile(path: &Path) -> Result<Option<ConnectionProfile>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(parse_profile(&text))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "no se pudo leer el perfil {}: {error}",
            path.display()
        )),
    }
}

/// Writes the profile with owner-only permissions (0600 on Unix).
pub fn save_profile(path: &Path, profile: &ConnectionProfile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "no se pudo crear la carpeta del perfil {}: {error}",
                parent.display()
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
    let mut file = options
        .open(path)
        .map_err(|error| format!("no se pudo escribir {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("no se pudo proteger {}: {error}", path.display()))?;
    }
    file.write_all(contents.as_bytes())
        .map_err(|error| format!("no se pudo escribir {}: {error}", path.display()))
}

/// Reads a token file, trimming whitespace. The value is never printed.
pub fn read_token_file(path: &Path) -> Result<String, String> {
    let token = fs::read_to_string(path)
        .map_err(|error| format!("no se pudo leer el token {}: {error}", path.display()))?;
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(format!("el token de {} está vacío", path.display()));
    }
    Ok(token)
}

/// Resolved connection settings. `Debug` masks the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub url: String,
    pub token: String,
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

/// Flags beat environment, environment beats the saved profile.
pub fn resolve_settings(
    cli: &Cli,
    env_url: Option<String>,
    env_token_file: Option<String>,
    profile: Option<&ConnectionProfile>,
    read_token: impl Fn(&str) -> Result<String, String>,
) -> Result<Settings, String> {
    let url = cli
        .url
        .clone()
        .or(env_url)
        .or_else(|| profile.map(|profile| profile.url.clone()))
        .map(|url| normalize_url(&url))
        .unwrap_or_default();
    let token_file = cli.token_file.clone().or(env_token_file);
    let token = match token_file {
        Some(path) if !path.trim().is_empty() => read_token(&path)?,
        _ => profile
            .map(|profile| profile.token.clone())
            .unwrap_or_default(),
    };
    Ok(Settings {
        url,
        token,
        insecure: cli.insecure,
    })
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
        let profile = ConnectionProfile::new("http://perfil:8080", "token-perfil");
        let settings = resolve_settings(
            &Cli {
                url: Some("http://flag:9000/".into()),
                token_file: Some("/run/token".into()),
                insecure: true,
                ..Cli::default()
            },
            Some("http://env:8080".into()),
            Some("/run/env-token".into()),
            Some(&profile),
            |path| Ok(format!("token-de-{path}")),
        )
        .unwrap();
        assert_eq!(
            settings,
            Settings {
                url: "http://flag:9000".into(),
                token: "token-de-/run/token".into(),
                insecure: true,
            }
        );

        let settings = resolve_settings(
            &Cli::default(),
            Some("http://env:8080/".into()),
            None,
            Some(&profile),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(settings.url, "http://env:8080");
        assert_eq!(settings.token, "token-perfil");
    }

    #[test]
    fn token_file_errors_are_reported_without_the_token() {
        let cli = Cli {
            token_file: Some("/run/token".into()),
            ..Cli::default()
        };
        let result = resolve_settings(&cli, None, None, None, |path| {
            Err(format!("no se pudo leer el token {path}: denegado"))
        });
        assert_eq!(
            result,
            Err("no se pudo leer el token /run/token: denegado".to_string())
        );
        assert_eq!(
            resolve_settings(&Cli::default(), None, None, None, |_| unreachable!())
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
    fn empty_token_file_is_an_error() {
        let path =
            std::env::temp_dir().join(format!("sqlaudit-tui-empty-token-{}", std::process::id()));
        fs::write(&path, "  \n").unwrap();
        assert!(read_token_file(&path).is_err());
        fs::remove_file(&path).unwrap();
    }
}
