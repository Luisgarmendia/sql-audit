//! Non-interactive flags for scripts: `--help`, `--version`, `--print-config`
//! and `--check-config`. They never touch the terminal, so they work without
//! a TTY; `main` only decides when to call them.

use sql_audit_desktop::api::{self, Overview};
use sql_audit_desktop::i18n;

use crate::profile::{self, Settings};

/// `--help` text: every flag and environment variable the binary understands.
pub fn usage() -> &'static str {
    i18n::t("tui.usage.text")
}

pub fn version_line() -> String {
    format!("sqlaudit-tui {}", env!("CARGO_PKG_VERSION"))
}

/// Resolved configuration with the token masked, never in clear text.
pub fn config_lines(settings: &Settings) -> String {
    format!(
        "url={}\ntoken={}\n",
        settings.url,
        profile::masked_token(&settings.token)
    )
}

/// `--check-config`: line to print and the exit code (0 when the control
/// plane answered, 1 with the plain-language error when it did not).
pub fn check_config(probe: impl FnOnce() -> Result<Overview, String>) -> (String, i32) {
    match probe() {
        Ok(overview) => (
            format!(
                "ok: {}",
                api::control_plane_version_line(overview.version.as_deref())
            ),
            0,
        ),
        Err(error) => (format!("error: {error}"), 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_lists_every_flag_and_environment_variable() {
        let usage = usage();
        for expected in [
            "--url",
            "--token-file",
            "--ca-cert",
            "--insecure",
            "--view",
            "--incident",
            "--lang",
            "--help",
            "--version",
            "--print-config",
            "--check-config",
            "SQLAUDIT_URL",
            "SQLAUDIT_TOKEN_FILE",
            "SQLAUDIT_CA_CERT",
            "SQLAUDIT_LANG",
            "L idioma",
        ] {
            assert!(usage.contains(expected), "falta {expected} en:\n{usage}");
        }
    }

    #[test]
    fn version_line_names_the_binary_and_its_version() {
        assert_eq!(
            version_line(),
            format!("sqlaudit-tui {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn print_config_shows_the_url_and_masks_the_token() {
        let settings = Settings {
            url: "http://cp:8080".into(),
            token: "super-secreto".into(),
            ca_cert: None,
            insecure: false,
        };
        let text = config_lines(&settings);
        assert!(text.contains("url=http://cp:8080"), "{text}");
        assert!(text.contains("token=••••••"), "{text}");
        assert!(!text.contains("super-secreto"), "{text}");

        let empty = config_lines(&Settings {
            url: String::new(),
            token: String::new(),
            ca_cert: None,
            insecure: false,
        });
        assert!(empty.contains("token=(sin token)"), "{empty}");
    }

    #[test]
    fn check_config_reports_ok_with_the_version_or_the_spanish_error() {
        let (line, code) = check_config(|| {
            Ok(Overview {
                version: Some("1.2.3".into()),
                ..Overview::default()
            })
        });
        assert_eq!(line, "ok: plano de control v1.2.3");
        assert_eq!(code, 0);

        let (line, code) = check_config(|| Err("No se pudo conectar: sin ruta".into()));
        assert_eq!(line, "error: No se pudo conectar: sin ruta");
        assert_eq!(code, 1);
    }
}
