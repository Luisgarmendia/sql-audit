//! Non-interactive flags for scripts: `--help`, `--version`, `--print-config`
//! and `--check-config`. They never touch the terminal, so they work without
//! a TTY; `main` only decides when to call them.

use sql_audit_desktop::api::{self, Overview};

use crate::profile::{self, Settings};

/// `--help` text: every flag and environment variable the binary understands.
pub const USAGE: &str = "\
sqlaudit-tui: consola de terminal del plano de control SQL Audit

USO:
  sqlaudit-tui [opciones]

CONEXION:
  --url <URL>          URL del plano de control (p. ej. https://cp:8443)
  --token-file <RUTA>  fichero con el token de administrador
  --insecure           acepta un certificado TLS no valido (solo pruebas)
  --view <VISTA>       pantalla inicial: panel, audit, alarms o agents
  --incident <ID>      abre el audit log en esa incidencia

AUTOMATIZACION (sin terminal interactiva):
  --help               muestra esta ayuda y sale
  --version            muestra la version y sale
  --print-config       imprime la URL y el token enmascarado
  --check-config       prueba el plano de control: imprime ok o el error (sale 0/1)

ENTORNO:
  SQLAUDIT_URL         igual que --url
  SQLAUDIT_TOKEN_FILE  igual que --token-file

PERFIL:
  ~/.config/sql-audit/tui.conf  (Windows: %APPDATA%\\SQL Audit Platform\\tui.conf)
  Los flags mandan sobre el entorno, y el entorno sobre el perfil.

TECLAS:
  1-4 cambiar de pantalla - ? ayuda - r actualizar - q salir
";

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
        for expected in [
            "--url",
            "--token-file",
            "--insecure",
            "--view",
            "--incident",
            "--help",
            "--version",
            "--print-config",
            "--check-config",
            "SQLAUDIT_URL",
            "SQLAUDIT_TOKEN_FILE",
        ] {
            assert!(USAGE.contains(expected), "falta {expected} en:\n{USAGE}");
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
            insecure: false,
        };
        let text = config_lines(&settings);
        assert!(text.contains("url=http://cp:8080"), "{text}");
        assert!(text.contains("token=••••••"), "{text}");
        assert!(!text.contains("super-secreto"), "{text}");

        let empty = config_lines(&Settings {
            url: String::new(),
            token: String::new(),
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
