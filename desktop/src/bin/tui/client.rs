//! Thin I/O around the shared API client. Everything is mapped to a
//! plain-language Spanish message for the connection screen.

use sql_audit_desktop::api::{self, FetchError, Overview, TlsConfig};

/// Calls `GET /api/overview` with the given connection.
pub fn probe_overview(base: &str, token: &str, tls: &TlsConfig) -> Result<Overview, String> {
    api::fetch_overview(base, token, tls).map_err(plain_error)
}

pub fn plain_error(error: FetchError) -> String {
    match error {
        FetchError::Unauthorized => "No autorizado: revisa el token de administrador.".to_string(),
        FetchError::Other(message) => format!("No se pudo conectar: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_plain_spanish_and_never_echo_a_token() {
        assert_eq!(
            plain_error(FetchError::Unauthorized),
            "No autorizado: revisa el token de administrador."
        );
        assert_eq!(
            plain_error(FetchError::Other("sin conexión".into())),
            "No se pudo conectar: sin conexión"
        );
    }
}
