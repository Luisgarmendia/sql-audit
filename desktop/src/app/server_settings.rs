//! Settings › Servidor: local desktop connection configuration. The URL and
//! optional CA PEM are validated before anything is written; the server
//! configuration itself lives in `server.conf` next to the imported CA.

use super::*;

/// Editable state of the server connection fields.
pub(super) struct ServerSettingsState {
    pub(super) url_draft: String,
    pub(super) url_edit: EditState,
    pub(super) ca_draft: String,
    pub(super) ca_edit: EditState,
    /// 0 = URL field, 1 = CA path field.
    pub(super) focused: Option<usize>,
    pub(super) probing: bool,
    /// `(succeeded, text)` of the last connection probe.
    pub(super) probe_status: Option<(bool, String)>,
    pub(super) save_error: Option<String>,
    /// Persistent notice shown after saving until the console restarts.
    pub(super) restart_required: bool,
    pub(super) effective_ca: String,
}

impl ServerSettingsState {
    /// Loads the saved `server.conf` values (or the current effective values)
    /// as the initial drafts.
    pub(super) fn load(
        api_base: &str,
        effective_ca: Option<&str>,
    ) -> Self {
        let config_path = api::server_config_path_from_env();
        let saved = config_path
            .as_deref()
            .and_then(api::read_server_config);
        let url_draft = saved
            .as_ref()
            .and_then(|config| config.url.clone())
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| api_base.to_string());
        let saved_ca = match (saved.as_ref(), config_path.as_deref()) {
            (Some(config), Some(path)) => api::saved_ca_cert_path(config, path),
            (Some(config), None) => config.ca_cert.clone(),
            _ => None,
        };
        let effective_ca = saved_ca
            .or_else(|| effective_ca.map(str::trim).filter(|ca| !ca.is_empty()).map(str::to_string))
            .unwrap_or_default();
        Self {
            url_draft,
            url_edit: EditState::default(),
            ca_draft: effective_ca.clone(),
            ca_edit: EditState::default(),
            focused: None,
            probing: false,
            probe_status: None,
            save_error: None,
            restart_required: false,
            effective_ca,
        }
    }

    pub(super) fn blur(&mut self) {
        self.focused = None;
    }

    pub(super) fn focus_field(&mut self, index: usize) {
        self.focused = Some(index.min(1));
    }

    pub(super) fn toggle_focus(&mut self) {
        self.focused = match self.focused {
            Some(0) => Some(1),
            Some(1) => Some(0),
            _ => Some(0),
        };
    }
}

pub(super) fn source_label(source: api::ApiBaseSource) -> &'static str {
    match source {
        api::ApiBaseSource::Flag => i18n::t("app.server.source_flag"),
        api::ApiBaseSource::Env => i18n::t("app.server.source_env"),
        api::ApiBaseSource::ServerConfig => i18n::t("app.server.source_config"),
        api::ApiBaseSource::Installer => i18n::t("app.server.source_installer"),
        api::ApiBaseSource::Default => i18n::t("app.server.source_default"),
    }
}

pub(super) fn probe_success_text(url: &str, probe: &api::ConnectionProbe) -> String {
    let status = probe.status.to_string();
    match probe.version.as_deref().filter(|version| !version.trim().is_empty()) {
        Some(version) => i18n::t_fmt(
            "app.server.probe_ok_version",
            &[
                ("url", url),
                ("status", &status),
                ("version", &api::version_label(version)),
            ],
        ),
        None => i18n::t_fmt(
            "app.server.probe_ok",
            &[("url", url), ("status", &status)],
        ),
    }
}

/// Arguments forwarded to the relaunched console, dropping connection
/// overrides so the saved `server.conf` takes effect.
pub(super) fn relaunch_args_without_connection_overrides(args: &[String]) -> Vec<String> {
    let mut forwarded = Vec::new();
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--api" || arg == "--ca-cert" {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with("--api=") || arg.starts_with("--ca-cert=") {
            continue;
        }
        forwarded.push(arg.clone());
    }
    forwarded
}

impl ControlPlane {
    pub(super) fn server_focus_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.zone.focused = false;
        self.backup_schedule.blur();
        self.security.blur();
        self.portal_tls.blur();
        self.server.focus_field(index);
        cx.notify();
    }

    /// Keys of the focused server connection field; editing keys were
    /// already handled by the shared text field layer.
    pub(super) fn server_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.is_held && matches!(key, "enter" | "escape" | "tab") {
            return;
        }
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        match key {
            "escape" => {
                self.server.blur();
                cx.notify();
            }
            "tab" => {
                self.server.toggle_focus();
                cx.notify();
            }
            "enter" => self.server_probe(cx),
            _ => {}
        }
    }

    pub(super) fn server_probe(&mut self, cx: &mut Context<Self>) {
        if self.server.probing {
            return;
        }
        let url = match api::validate_api_base(&self.server.url_draft) {
            Ok(url) => url,
            Err(error) => {
                self.server.probe_status = Some((false, error));
                cx.notify();
                return;
            }
        };
        let ca_cert = self.server.ca_draft.trim().to_string();
        // Resolve the token for the candidate URL so a loopback admin.token is
        // never sent to a remote host typed in the form.
        let args: Vec<String> = std::env::args().collect();
        let token = api::resolve_token_for_connection(
            &args,
            &url,
            |name| std::env::var(name).ok(),
            |path| std::fs::read_to_string(path).ok(),
        )
        .unwrap_or_default();
        self.server.probing = true;
        self.server.probe_status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let probe_url = url.clone();
            let result = executor
                .spawn(async move { api::probe_server_settings(&probe_url, &ca_cert, &token) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.server.probing = false;
                this.server.probe_status = Some(match result {
                    Ok(probe) => (true, probe_success_text(&url, &probe)),
                    Err(error) => (false, error),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn server_save(&mut self, cx: &mut Context<Self>) {
        let Some(config_path) = api::server_config_path_from_env() else {
            self.server.save_error = Some(i18n::t("app.server.config_dir_missing").to_string());
            cx.notify();
            return;
        };
        match api::save_server_settings(
            &config_path,
            &self.server.url_draft,
            &self.server.ca_draft,
        ) {
            Ok(config) => {
                self.server.url_draft = config.url.clone().unwrap_or_default();
                self.server.url_edit = EditState::default();
                let saved_ca = api::saved_ca_cert_path(&config, &config_path).unwrap_or_default();
                self.server.ca_draft = saved_ca.clone();
                self.server.effective_ca = saved_ca;
                self.server.ca_edit = EditState::default();
                self.server.probe_status = None;
                self.server.save_error = None;
                self.server.restart_required = true;
            }
            Err(error) => {
                self.server.save_error = Some(error);
            }
        }
        cx.notify();
    }

    /// Relaunches the console so the saved connection configuration applies.
    pub(super) fn restart_console(&mut self, cx: &mut Context<Self>) {
        let args: Vec<String> = std::env::args().collect();
        let forwarded = relaunch_args_without_connection_overrides(&args);
        let result = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe)
                .args(&forwarded)
                .spawn()
                .map(|_| ())
        });
        match result {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.server.save_error = Some(i18n::t_fmt(
                    "app.server.restart_failed",
                    &[("error", &error.to_string())],
                ));
                cx.notify();
            }
        }
    }

    /// Editable URL/CA fields, probe/save actions and the restart notice of
    /// the Settings › Servidor section.
    pub(super) fn render_server_fields(&self, cx: &mut Context<Self>) -> Div {
        let url_focused = self.server.focused == Some(0);
        let ca_focused = self.server.focused == Some(1);
        let url_field = self.text_field(
            FieldId::Backup(super::SERVER_URL_FIELD_INDEX),
            i18n::t("app.server.url_placeholder"),
            cx,
        );
        let ca_field = self.text_field(
            FieldId::Backup(super::SERVER_CA_FIELD_INDEX),
            i18n::t("app.server.ca_placeholder"),
            cx,
        );
        let input_row = |label: &str,
                         id: &'static str,
                         focused: bool,
                         field: Div,
                         index: usize,
                         cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .py(px(4.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(220.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(label.to_string()),
                )
                .child(
                    input_box(id, "", focused, field)
                        .flex_1()
                        .min_w_0()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.server_focus_field(index, cx);
                        })),
                )
        };
        let ca_shown = if self.server.effective_ca.trim().is_empty() {
            i18n::t("app.server.none").to_string()
        } else {
            self.server.effective_ca.clone()
        };
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pt(px(6.0))
            .child(settings_row(
                i18n::t("app.server.effective"),
                self.api_base.clone(),
            ))
            .child(settings_row(
                i18n::t("app.server.source"),
                source_label(self.api_source).to_string(),
            ))
            .child(settings_row(i18n::t("app.server.effective_ca"), ca_shown))
            .child(
                div()
                    .pt(px(6.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("app.server.helper")),
            )
            .child(input_row(
                i18n::t("app.server.url_label"),
                "settings-server-url",
                url_focused,
                url_field,
                0,
                cx,
            ))
            .child(input_row(
                i18n::t("app.server.ca_label"),
                "settings-server-ca",
                ca_focused,
                ca_field,
                1,
                cx,
            ));
        let probe_label = if self.server.probing {
            i18n::t("app.server.probing")
        } else {
            i18n::t("app.server.probe")
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .pt(px(8.0))
            .child(
                action_button("settings-server-probe", probe_label, theme().accent).on_click(
                    cx.listener(|this, _, _, cx| this.server_probe(cx)),
                ),
            )
            .child(
                action_button(
                    "settings-server-save",
                    i18n::t("app.common.save"),
                    theme().success,
                )
                .on_click(cx.listener(|this, _, _, cx| this.server_save(cx))),
            );
        if self.server.restart_required {
            actions = actions.child(
                action_button(
                    "settings-server-restart",
                    i18n::t("app.server.restart"),
                    theme().warn,
                )
                .on_click(cx.listener(|this, _, _, cx| this.restart_console(cx))),
            );
        }
        section = section.child(actions);
        if let Some((ok, text)) = &self.server.probe_status {
            section = section.child(note_line(
                text.clone(),
                if *ok { theme().success } else { theme().danger },
            ));
        }
        if let Some(error) = &self.server.save_error {
            section = section.child(note_line(error.clone(), theme().danger));
        }
        if self.server.restart_required {
            section = section.child(note_line(
                i18n::t("app.server.restart_notice"),
                theme().warn,
            ));
        }
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_forwarding_drops_connection_overrides_and_keeps_other_flags() {
        let args: Vec<String> = [
            "sql-audit-desktop.exe",
            "--api",
            "https://old.example:8443",
            "--lang",
            "en",
            "--ca-cert=/tmp/ca.pem",
            "--api=https://other.example",
            "--ca-cert",
            "/tmp/other.pem",
        ]
        .iter()
        .map(|value| value.to_string())
        .collect();
        assert_eq!(
            relaunch_args_without_connection_overrides(&args),
            vec!["--lang".to_string(), "en".to_string()]
        );
    }

    #[test]
    fn probe_success_text_names_the_url_status_and_version() {
        let with_version = api::ConnectionProbe {
            status: 200,
            version: Some("0.1.73".into()),
        };
        let text = probe_success_text("https://cp.example:8443", &with_version);
        assert!(text.contains("https://cp.example:8443"), "{text}");
        assert!(text.contains("200"), "{text}");
        assert!(text.contains("v0.1.73"), "{text}");
        let without = api::ConnectionProbe {
            status: 401,
            version: None,
        };
        let text = probe_success_text("https://cp.example:8443", &without);
        assert!(text.contains("401"), "{text}");
        assert!(!text.contains("v—"), "{text}");
    }
}
