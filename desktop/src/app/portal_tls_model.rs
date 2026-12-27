//! Pure state of the Settings › Servidor "Certificado del portal" section.
//! No GPUI types live here: the load / update transitions are unit tested.

use crate::api;
use crate::i18n;
use crate::text_edit::EditState;

pub(super) const CERT_FIELD: usize = 0;
pub(super) const KEY_FIELD: usize = 1;
pub(super) const EXPIRY_WARNING_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PortalTlsStatus {
    Loading,
    Managed(api::PortalTlsManaged),
    NotManaged { reason: String },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PortalTlsMessage {
    pub text: String,
    pub ok: bool,
}

#[derive(Debug, Clone)]
pub(super) struct PortalTlsState {
    pub status: PortalTlsStatus,
    pub cert_path: String,
    pub cert_edit: EditState,
    pub key_path: String,
    pub key_edit: EditState,
    pub focused: Option<usize>,
    pub loading: bool,
    pub updating: bool,
    pub message: Option<PortalTlsMessage>,
    generation: u64,
}

impl PortalTlsState {
    pub(super) fn new() -> Self {
        Self {
            status: PortalTlsStatus::Loading,
            cert_path: String::new(),
            cert_edit: EditState::default(),
            key_path: String::new(),
            key_edit: EditState::default(),
            focused: None,
            loading: false,
            updating: false,
            message: None,
            generation: 0,
        }
    }

    pub(super) fn close(&mut self) {
        self.cert_path.clear();
        self.key_path.clear();
        self.cert_edit = EditState::default();
        self.key_edit = EditState::default();
        self.focused = None;
        self.message = None;
    }

    pub(super) fn reset(&mut self) {
        let generation = self.generation.wrapping_add(1);
        *self = Self::new();
        self.generation = generation;
    }

    pub(super) fn blur(&mut self) {
        self.focused = None;
    }

    pub(super) fn focus_field(&mut self, index: usize) {
        self.focused = Some(index.min(KEY_FIELD));
    }

    pub(super) fn toggle_focus(&mut self) {
        self.focused = match self.focused {
            Some(CERT_FIELD) => Some(KEY_FIELD),
            Some(KEY_FIELD) => Some(CERT_FIELD),
            _ => Some(CERT_FIELD),
        };
    }

    pub(super) fn start_load(&mut self) -> Option<u64> {
        if self.updating {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        if matches!(self.status, PortalTlsStatus::Error(_)) {
            self.status = PortalTlsStatus::Loading;
        }
        Some(self.generation)
    }

    pub(super) fn finish_load(
        &mut self,
        generation: u64,
        result: Result<api::PortalTlsSettings, String>,
    ) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        self.status = match result {
            Ok(api::PortalTlsSettings::Managed(managed)) => PortalTlsStatus::Managed(managed),
            Ok(api::PortalTlsSettings::NotManaged { reason }) => {
                PortalTlsStatus::NotManaged { reason }
            }
            Err(error) => PortalTlsStatus::Error(error),
        };
    }

    pub(super) fn begin_update(&mut self) -> Option<(String, String)> {
        if self.updating {
            return None;
        }
        let cert_path = self.cert_path.trim().to_string();
        let key_path = self.key_path.trim().to_string();
        if let Err(text) = api::validate_portal_tls_paths(&cert_path, &key_path) {
            self.message = Some(PortalTlsMessage { text, ok: false });
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.updating = true;
        self.message = None;
        Some((cert_path, key_path))
    }

    pub(super) fn finish_update(&mut self, result: Result<api::PortalTlsManaged, String>) -> bool {
        self.updating = false;
        match result {
            Ok(managed) => {
                self.status = PortalTlsStatus::Managed(managed);
                self.cert_path.clear();
                self.key_path.clear();
                self.cert_edit = EditState::default();
                self.key_edit = EditState::default();
                self.focused = None;
                self.loading = false;
                self.message = Some(PortalTlsMessage {
                    text: i18n::t("app.portal_tls.update_ok").to_string(),
                    ok: true,
                });
                true
            }
            Err(text) => {
                self.message = Some(PortalTlsMessage { text, ok: false });
                false
            }
        }
    }

    pub(super) fn edited(&mut self) {
        self.message = None;
    }

    pub(super) fn set_error(&mut self, text: impl Into<String>) {
        self.message = Some(PortalTlsMessage {
            text: text.into(),
            ok: false,
        });
    }
}

pub(super) fn expiry_warning(days_remaining: i64) -> bool {
    days_remaining <= EXPIRY_WARNING_DAYS
}

pub(super) fn dns_names_text(names: &[String]) -> String {
    let joined = names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if joined.is_empty() {
        i18n::t("app.server.none").to_string()
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn managed(days_remaining: i64, host_matches: bool) -> api::PortalTlsManaged {
        api::PortalTlsManaged {
            host_matches,
            certificate: api::PortalTlsCertificate {
                subject: "CN=portal.example".into(),
                issuer: "CN=Test CA".into(),
                dns_names: vec!["portal.example".into()],
                not_before: "2026-01-01T00:00:00Z".into(),
                not_after: "2026-04-01T00:00:00Z".into(),
                fingerprint_sha256: "aa:bb".into(),
                days_remaining,
            },
        }
    }

    #[test]
    fn state_starts_loading_and_transitions_between_all_four_states() {
        let mut state = PortalTlsState::new();
        assert_eq!(state.status, PortalTlsStatus::Loading);

        let first = state.start_load().unwrap();
        assert!(state.loading);
        let certificate = managed(12, true);
        state.finish_load(first, Ok(api::PortalTlsSettings::Managed(certificate.clone())));
        assert!(!state.loading);
        assert_eq!(state.status, PortalTlsStatus::Managed(certificate));

        // A stale answer never overwrites a newer load.
        let stale = state.start_load().unwrap();
        let fresh = state.start_load().unwrap();
        assert_ne!(stale, fresh);
        state.finish_load(
            stale,
            Ok(api::PortalTlsSettings::NotManaged {
                reason: "stale".into(),
            }),
        );
        assert!(matches!(state.status, PortalTlsStatus::Managed(_)));
        state.finish_load(
            fresh,
            Ok(api::PortalTlsSettings::NotManaged {
                reason: "controld does not terminate TLS".into(),
            }),
        );
        assert_eq!(
            state.status,
            PortalTlsStatus::NotManaged {
                reason: "controld does not terminate TLS".into()
            }
        );

        let failed = state.start_load().unwrap();
        state.finish_load(failed, Err("HTTP 500".into()));
        assert_eq!(state.status, PortalTlsStatus::Error("HTTP 500".into()));

        let retry = state.start_load().unwrap();
        assert_eq!(
            state.status,
            PortalTlsStatus::Loading,
            "retrying an error shows loading again"
        );
        state.finish_load(retry, Ok(api::PortalTlsSettings::NotManaged { reason: "x".into() }));
        assert_eq!(
            state.status,
            PortalTlsStatus::NotManaged { reason: "x".into() }
        );
    }

    #[test]
    fn update_validates_both_paths_before_starting() {
        let mut state = PortalTlsState::new();
        assert!(state.begin_update().is_none());
        assert!(!state.updating);
        assert_eq!(
            state.message.as_ref().unwrap().text,
            i18n::t("api.tls_cert_path_required")
        );

        state.cert_path = "  cert.pem  ".into();
        assert!(state.begin_update().is_none());
        assert_eq!(
            state.message.as_ref().unwrap().text,
            i18n::t("api.tls_key_path_required")
        );
        assert!(!state.updating);

        state.key_path = "  key.pem  ".into();
        let (cert, key) = state.begin_update().unwrap();
        assert_eq!(cert, "cert.pem");
        assert_eq!(key, "key.pem");
        assert!(state.updating);
        assert!(state.message.is_none());
        assert!(state.begin_update().is_none(), "double click is ignored");
    }

    #[test]
    fn successful_update_applies_the_certificate_and_clears_paths_and_failure_keeps_them() {
        let mut state = PortalTlsState::new();
        state.cert_path = "cert.pem".into();
        state.key_path = "key.pem".into();
        state.focus_field(1);
        assert!(state.begin_update().is_some());

        let certificate = managed(20, false);
        assert!(state.finish_update(Ok(certificate.clone())));
        assert!(!state.updating);
        assert_eq!(state.status, PortalTlsStatus::Managed(certificate));
        assert!(state.cert_path.is_empty());
        assert!(state.key_path.is_empty());
        assert_eq!(state.focused, None);
        assert!(state.cert_edit.cursor("") == 0);
        let message = state.message.as_ref().unwrap();
        assert!(message.ok);
        assert_eq!(message.text, i18n::t("app.portal_tls.update_ok"));

        state.cert_path = "cert.pem".into();
        state.key_path = "key.pem".into();
        assert!(state.begin_update().is_some());
        assert!(!state.finish_update(Err("El certificado está vencido".into())));
        assert!(!state.updating);
        assert_eq!(state.cert_path, "cert.pem");
        assert_eq!(state.key_path, "key.pem");
        let message = state.message.as_ref().unwrap();
        assert!(!message.ok);
        assert_eq!(message.text, "El certificado está vencido");
        assert!(matches!(state.status, PortalTlsStatus::Managed(_)));

        state.edited();
        assert!(state.message.is_none());
    }

    #[test]
    fn expiry_warning_and_dns_names_are_formatted_for_display() {
        assert!(expiry_warning(EXPIRY_WARNING_DAYS));
        assert!(expiry_warning(0));
        assert!(expiry_warning(-5));
        assert!(!expiry_warning(EXPIRY_WARNING_DAYS + 1));
        assert_eq!(dns_names_text(&[]), i18n::t("app.server.none"));
        assert_eq!(dns_names_text(&[" ".into(), "".into()]), i18n::t("app.server.none"));
        assert_eq!(
            dns_names_text(&[" portal.example ".into(), "www.portal.example".into()]),
            "portal.example, www.portal.example"
        );
    }

    #[test]
    fn focus_blur_close_and_reset_clear_transient_state() {
        let mut state = PortalTlsState::new();
        let cert = managed(90, true);
        let generation = state.start_load().unwrap();
        state.finish_load(generation, Ok(api::PortalTlsSettings::Managed(cert.clone())));
        state.cert_path = "cert.pem".into();
        state.key_path = "key.pem".into();
        state.message = Some(PortalTlsMessage {
            text: "old".into(),
            ok: true,
        });

        state.focus_field(1);
        assert_eq!(state.focused, Some(1));
        state.toggle_focus();
        assert_eq!(state.focused, Some(0));
        state.blur();
        assert_eq!(state.focused, None);

        state.focus_field(9);
        assert_eq!(state.focused, Some(1));

        state.close();
        assert!(state.cert_path.is_empty());
        assert!(state.key_path.is_empty());
        assert_eq!(state.focused, None);
        assert!(state.message.is_none());
        assert_eq!(state.status, PortalTlsStatus::Managed(cert));

        state.reset();
        assert_eq!(state.status, PortalTlsStatus::Loading);
        assert!(state.cert_path.is_empty());
        assert!(state.key_path.is_empty());
        assert!(!state.updating);
        assert!(!state.loading);
    }

    #[test]
    fn app_portal_tls_i18n_keys_exist_in_both_locales() {
        fn value<'a>(table: &'a [(&str, &str)], key: &str) -> Option<&'a str> {
            table
                .iter()
                .find(|(entry, _)| *entry == key)
                .map(|(_, text)| *text)
        }
        for key in [
            "app.portal_tls.title",
            "app.portal_tls.hint",
            "app.portal_tls.loading",
            "app.portal_tls.refresh",
            "app.portal_tls.refreshing",
            "app.portal_tls.refresh_error",
            "app.portal_tls.not_managed",
            "app.portal_tls.subject",
            "app.portal_tls.issuer",
            "app.portal_tls.dns_names",
            "app.portal_tls.not_before",
            "app.portal_tls.not_after",
            "app.portal_tls.days_remaining",
            "app.portal_tls.expiring_badge",
            "app.portal_tls.fingerprint",
            "app.portal_tls.host_mismatch",
            "app.portal_tls.update_heading",
            "app.portal_tls.update_helper",
            "app.portal_tls.cert_label",
            "app.portal_tls.key_label",
            "app.portal_tls.cert_placeholder",
            "app.portal_tls.key_placeholder",
            "app.portal_tls.cert_info",
            "app.portal_tls.key_info",
            "app.portal_tls.update_button",
            "app.portal_tls.updating",
            "app.portal_tls.update_ok",
        ] {
            assert!(
                value(crate::i18n::tables::app::ES, key).is_some_and(|text| !text.trim().is_empty()),
                "missing ES key {key}"
            );
            assert!(
                value(crate::i18n::tables::app::EN, key).is_some_and(|text| !text.trim().is_empty()),
                "missing EN key {key}"
            );
        }
        assert_eq!(
            value(crate::i18n::tables::app::ES, "app.portal_tls.title"),
            Some("Certificado del portal")
        );
        assert_eq!(
            value(crate::i18n::tables::app::EN, "app.portal_tls.title"),
            Some("Portal TLS certificate")
        );
    }
}
