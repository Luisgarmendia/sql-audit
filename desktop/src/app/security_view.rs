//! Ajustes → "Seguridad": scoped API tokens, active sessions and the admin
//! action audit trail. Pure state and validation live in `security_model`;
//! this file routes keys, spawns the blocking calls and renders the section.

use super::security_model::{self as model, Level, MfaPhase, SecurityConfirm, TokenState};
use super::*;

const NAME_WIDTH: f32 = 250.0;
const EXPIRY_WIDTH: f32 = 90.0;

fn level_color(level: Level) -> u32 {
    match level {
        Level::Ok => theme().success,
        Level::Warn => theme().warn,
        Level::Bad => theme().danger,
        Level::Muted => theme().muted,
    }
}

fn status_line(text: String, color: u32) -> Div {
    div()
        .pt(px(4.0))
        .text_size(px(11.0))
        .text_color(rgb(color))
        .whitespace_normal()
        .child(text)
}

fn note(text: String) -> Div {
    div()
        .pt(px(2.0))
        .text_size(px(10.5))
        .text_color(rgb(theme().faint))
        .whitespace_normal()
        .child(text)
}

fn subsection_title(text: &str) -> Div {
    div()
        .pt(px(10.0))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme().muted))
        .child(text.to_string())
}

fn field_block(label: &str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme().muted))
                .child(label.to_string()),
        )
        .child(control)
}

fn choice_button(
    editable: bool,
    selected: bool,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let color = if selected {
        theme().success
    } else {
        theme().text
    };
    if editable && selected {
        action_button(id, label, color)
    } else {
        gated_button(editable, id, label, color)
    }
}

fn table_header(cells: Vec<Div>) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(2.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .text_size(px(10.0))
        .text_color(rgb(theme().faint));
    for cell in cells {
        row = row.child(cell);
    }
    row
}

fn table_row(cells: Vec<Div>) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(3.0))
        .border_b_1()
        .border_color(rgb(theme().line))
        .text_size(px(11.0));
    for cell in cells {
        row = row.child(cell);
    }
    row
}

fn text_cell(width: f32, text: String, color: u32) -> Div {
    div()
        .flex_none()
        .w(px(width))
        .truncate()
        .text_color(rgb(color))
        .child(text)
}

impl ControlPlane {
    /// Admin endpoints are only requested when the role is not a known
    /// viewer (the server still answers 403 and the section locks itself).
    fn security_allowed(&self) -> bool {
        self.startup_error.is_none()
            && !self.unauthorized
            && auth::can_mutate(self.session.as_ref())
            && self.token.is_some()
            && !self.security.denied
    }

    /// Loads tokens, sessions and the first audit page (admin only).
    pub(super) fn refresh_security(&mut self, cx: &mut Context<Self>) {
        self.refresh_security_tokens(cx);
        self.refresh_security_sessions(cx);
        self.refresh_security_audit(cx);
        self.refresh_security_mfa(cx);
    }

    pub(super) fn refresh_security_tokens(&mut self, cx: &mut Context<Self>) {
        if !self.security_allowed() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.security.start_tokens_load();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_auth_tokens(&api_base, &token, &tls).map(|list| list.tokens)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(tokens) => this.security.finish_tokens_load(generation, Ok(tokens)),
                    Err(api::FetchError::Unauthorized) => {
                        this.security.abort_tokens_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.security.finish_tokens_load(generation, Err(error))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_security_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.security_allowed() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.security.start_sessions_load();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_auth_sessions(&api_base, &token, &tls).map(|list| list.sessions)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(sessions) => this.security.finish_sessions_load(generation, Ok(sessions)),
                    Err(api::FetchError::Unauthorized) => {
                        this.security.abort_sessions_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.security.finish_sessions_load(generation, Err(error))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_security_audit(&mut self, cx: &mut Context<Self>) {
        if !self.security_allowed() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.security.start_audit_refresh();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_auth_audit(&api_base, &token, &tls, api::AUTH_AUDIT_LIMIT, None)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(page) => this.security.finish_audit_refresh(generation, Ok(page)),
                    Err(api::FetchError::Unauthorized) => {
                        this.security.abort_audit_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.security.finish_audit_refresh(generation, Err(error))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_more_security_audit(&mut self, cx: &mut Context<Self>) {
        if !self.security_allowed() || !self.security.audit_has_more || self.security.audit_loading
        {
            return;
        }
        let Some(before) = self.security.audit_before_id() else {
            self.refresh_security_audit(cx);
            return;
        };
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.security.start_audit_more() else {
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_auth_audit(
                        &api_base,
                        &token,
                        &tls,
                        api::AUTH_AUDIT_LIMIT,
                        Some(&before),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(page) => this.security.finish_audit_more(generation, Ok(page)),
                    Err(api::FetchError::Unauthorized) => {
                        this.security.abort_audit_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => {
                        this.security.finish_audit_more(generation, Err(error))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh_security_mfa(&mut self, cx: &mut Context<Self>) {
        if !self.security_allowed() {
            return;
        }
        let is_ldap = self
            .session
            .as_ref()
            .is_some_and(|session| model::mfa_available(session.method));
        if !is_ldap {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.security.mfa.start_status_load();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_auth_mfa(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(status) => this
                        .security
                        .mfa
                        .finish_status_load(generation, Ok(status)),
                    Err(api::FetchError::Unauthorized) => {
                        this.security.mfa.abort_status_load(generation);
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(error)) => this
                        .security
                        .mfa
                        .finish_status_load(generation, Err(error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn security_gate(&self) -> bool {
        self.session_is_admin() && self.token.is_some() && !self.security.denied
    }

    fn security_click_field(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() {
            return;
        }
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.zone.close();
        self.backup_schedule.blur();
        self.backup_form = None;
        self.security.focus_field(Some(slot));
        cx.notify();
    }

    /// True when the token form owns the keyboard and no other Settings
    /// section is focused.
    pub(super) fn security_focused(&self) -> bool {
        self.view == View::Settings
            && self.security.focused_field.is_some()
            && !self.unauthorized
            && !self.security.denied
            && self.session_is_admin()
            && self.backup_form.is_none()
            && !self.retention_focused
            && !self.zone.focused
            && !self.smtp.focused
            && !self.ldap.focused
            && !self.archive.focused
            && !self.channels.focused
            && self.backup_schedule.focused_field.is_none()
    }

    pub(super) fn security_edited(&mut self, slot: usize) {
        self.security.edited(slot);
    }

    /// Key press while a token field owns the keyboard. Editing keys were
    /// already consumed by the text field layer; Enter creates, Escape blurs
    /// and Tab cycles the two inputs.
    pub(super) fn security_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && matches!(key.as_str(), "enter" | "escape" | "tab") {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        match key.as_str() {
            "escape" => {
                self.security.blur();
                self.security.clear_confirm();
                cx.notify();
            }
            "enter" if !event.is_held => {
                if matches!(
                    self.security.focused_field,
                    Some(model::MFA_CODE_FIELD) | Some(model::MFA_PASSWORD_FIELD)
                ) {
                    self.mfa_primary_action(cx);
                } else {
                    self.create_security_token(cx);
                }
            }
            "tab" => {
                let current = self.security.focused_field.unwrap_or(0);
                let has_mfa = self.security.mfa.input_visible();
                let next = match (current, modifiers.shift, has_mfa) {
                    (0, true, true) => model::MFA_PASSWORD_FIELD,
                    (0, true, false) => 1,
                    (0, false, _) => 1,
                    (1, true, _) => 0,
                    (1, false, true) => model::MFA_CODE_FIELD,
                    (1, false, false) => 0,
                    (model::MFA_CODE_FIELD, true, _) => 1,
                    (model::MFA_CODE_FIELD, false, _) => model::MFA_PASSWORD_FIELD,
                    (model::MFA_PASSWORD_FIELD, true, _) => model::MFA_CODE_FIELD,
                    (model::MFA_PASSWORD_FIELD, false, _) => 0,
                    _ => 0,
                };
                self.security.focus_field(Some(next));
                cx.notify();
            }
            _ => {}
        }
    }

    fn security_set_scope(&mut self, scope: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() {
            return;
        }
        self.security.set_scope(scope);
        cx.notify();
    }

    fn cancel_security_confirm(&mut self, cx: &mut Context<Self>) {
        self.security.clear_confirm();
        cx.notify();
    }

    fn security_confirm_action(&mut self, confirm: SecurityConfirm, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() {
            return;
        }
        if !self.security.take_confirm_if(&confirm) {
            self.security.request_confirm(confirm);
            cx.notify();
            return;
        }
        match confirm {
            SecurityConfirm::RotateToken(id) => self.rotate_security_token(id, cx),
            SecurityConfirm::RevokeToken(id) => self.revoke_security_token(id, cx),
            SecurityConfirm::RevokeSession(id) => self.revoke_security_session(id, cx),
        }
    }

    fn create_security_token(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() {
            return;
        }
        if self.security.creating || self.security.action_busy {
            return;
        }
        let payload = model::build_token_payload(&self.security.form, Utc::now());
        self.security.apply_form_errors(payload.errors);
        if !payload.ok {
            cx.notify();
            return;
        }
        let Some(token) = self.token.clone() else {
            self.security.message = Some(model::SecurityMessage {
                ok: false,
                text: api::unauthorized_message().to_string(),
            });
            cx.notify();
            return;
        };
        let Some(generation) = self.security.start_create() else {
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let body = payload.body;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::create_auth_token(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.abort_create(generation);
                    this.on_unauthorized();
                } else if this.security.finish_create(generation, result) {
                    this.refresh_security_tokens(cx);
                    this.refresh_security_audit(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rotate_security_token(&mut self, id: String, cx: &mut Context<Self>) {
        if self.security.action_busy || self.security.creating {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.security.start_action() else {
            return;
        };
        cx.notify();
        let target = id;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let request_id = target.clone();
            let result = executor
                .spawn(async move { api::rotate_auth_token(&api_base, &token, &tls, &request_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.finish_rotate(generation, result, &target) {
                    this.refresh_security_tokens(cx);
                    this.refresh_security_audit(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn revoke_security_token(&mut self, id: String, cx: &mut Context<Self>) {
        if self.security.action_busy || self.security.creating {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.security.start_action() else {
            return;
        };
        cx.notify();
        let target = id;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let request_id = target.clone();
            let result = executor
                .spawn(async move { api::revoke_auth_token(&api_base, &token, &tls, &request_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.finish_revoke_token(generation, result, &target) {
                    this.refresh_security_tokens(cx);
                    this.refresh_security_audit(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn revoke_security_session(&mut self, id: String, cx: &mut Context<Self>) {
        if self.security.action_busy || self.security.creating {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(generation) = self.security.start_action() else {
            return;
        };
        cx.notify();
        let target = id;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let request_id = target.clone();
            let result = executor
                .spawn(async move {
                    api::revoke_auth_session(&api_base, &token, &tls, &request_id)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.finish_revoke_session(generation, result, &target) {
                    this.refresh_security_sessions(cx);
                    this.refresh_security_audit(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn mfa_primary_action(&mut self, cx: &mut Context<Self>) {
        match self.security.mfa.phase() {
            MfaPhase::Pending => self.confirm_security_mfa(cx),
            MfaPhase::Enrolled => self.disable_security_mfa(cx),
            _ => {}
        }
    }

    fn mfa_session_ready(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| model::mfa_available(session.method))
    }

    /// MFA changes invalidate every server session: drop the local session
    /// and show the reason on the sign-in screen.
    fn end_session_after_mfa_change(&mut self, cx: &mut Context<Self>) {
        self.on_unauthorized();
        self.login
            .set_info(model::mfa_session_changed_notice().to_string());
        cx.notify();
    }

    fn enroll_security_mfa(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() || !self.mfa_session_ready() {
            return;
        }
        let Some(generation) = self.security.mfa.start_enroll() else {
            cx.notify();
            return;
        };
        let Some(token) = self.token.clone() else {
            self.security.mfa.abort_action(generation);
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::enroll_auth_mfa(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.mfa.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.mfa.finish_enroll(generation, result) {
                    this.refresh_security_audit(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_security_mfa(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() || !self.mfa_session_ready() {
            return;
        }
        let (generation, mut code, mut password) = match self.security.mfa.prepare_confirm() {
            Ok(Some(prepared)) => prepared,
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(key) => {
                self.security.mfa.set_code_error(key);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            backup::wipe(&mut code);
            backup::wipe(&mut password);
            self.security.mfa.abort_action(generation);
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let result = api::confirm_auth_mfa(&api_base, &token, &tls, &code, &password);
                    backup::wipe(&mut code);
                    backup::wipe(&mut password);
                    result
                })
                .await;
            let ends_session = model::mfa_confirm_ends_session(&result);
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.mfa.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.mfa.finish_confirm(generation, result) {
                    if ends_session {
                        this.end_session_after_mfa_change(cx);
                    } else {
                        this.refresh_security_audit(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn disable_security_mfa(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || !self.security_gate() || !self.mfa_session_ready() {
            return;
        }
        let (generation, mut code, mut password) = match self.security.mfa.prepare_disable() {
            Ok(Some(prepared)) => prepared,
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(key) => {
                self.security.mfa.set_code_error(key);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            backup::wipe(&mut code);
            backup::wipe(&mut password);
            self.security.mfa.abort_action(generation);
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    let result = api::disable_auth_mfa(&api_base, &token, &tls, &code, &password);
                    backup::wipe(&mut code);
                    backup::wipe(&mut password);
                    result
                })
                .await;
            let ends_session = model::mfa_disable_ends_session(&result);
            let _ = this.update(cx, |this, cx| {
                let unauthorized = result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error == api::unauthorized_message());
                if unauthorized {
                    this.security.mfa.abort_action(generation);
                    this.on_unauthorized();
                } else if this.security.mfa.finish_disable(generation, result) {
                    if ends_session {
                        this.end_session_after_mfa_change(cx);
                    } else {
                        this.refresh_security_audit(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- rendering -----------------------------------------------------

    fn security_section_frame(&self, title: &str) -> (Div, bool, bool) {
        let state = &self.security;
        let known_admin = self.session_is_admin();
        let denied = !self.can_mutate() || state.denied;
        let editable = known_admin && !self.unauthorized && !state.denied;
        let waiting = !known_admin && self.can_mutate() && !self.unauthorized;
        let loading = state.tokens_loading || state.sessions_loading || state.audit_loading;
        let hint = if denied {
            i18n::t("security.admin_hint")
        } else if waiting || loading {
            i18n::t("security.loading")
        } else {
            i18n::t("security.hint")
        };
        let mut section = dash_section_focus(
            title,
            hint.to_string(),
            self.security_focused(),
        );
        if denied {
            section = section.child(status_line(
                i18n::t("security.admin_hint").to_string(),
                theme().warn,
            ));
        } else if waiting {
            section = section.child(status_line(
                i18n::t("security.loading").to_string(),
                theme().muted,
            ));
        } else {
            if let Some(message) = &state.message {
                section = section.child(status_line(
                    message.text.clone(),
                    if message.ok {
                        theme().success
                    } else {
                        theme().danger
                    },
                ));
            }
            if state.action_busy {
                section = section.child(status_line(
                    i18n::t("security.token_action_busy").to_string(),
                    theme().muted,
                ));
            }
        }
        (section, editable, denied)
    }

    pub(super) fn render_security_tokens_section(&self, cx: &mut Context<Self>) -> Div {
        let (section, editable, denied) =
            self.security_section_frame(i18n::t("security.tokens_title"));
        section.child(self.render_security_tokens(editable, denied, true, cx))
    }

    pub(super) fn render_security_sessions_section(&self, cx: &mut Context<Self>) -> Div {
        let (section, editable, denied) =
            self.security_section_frame(i18n::t("security.sessions_title"));
        section.child(self.render_security_sessions(editable, denied, true, cx))
    }

    pub(super) fn render_security_audit_section(&self, cx: &mut Context<Self>) -> Div {
        let (section, editable, denied) =
            self.security_section_frame(i18n::t("security.audit_title"));
        section.child(self.render_security_audit(editable, denied, true, cx))
    }

    pub(super) fn render_security_mfa_section(&self, cx: &mut Context<Self>) -> Div {
        let (section, editable, denied) =
            self.security_section_frame(i18n::t("security.mfa_title"));
        section.child(self.render_security_mfa(editable, denied, true, cx))
    }

    fn security_input(
        &self,
        slot: usize,
        width: f32,
        editable: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let state = &self.security;
        let active = editable && self.security_focused() && state.focused_field == Some(slot);
        let (value, placeholder) = match slot {
            model::NAME_FIELD => (
                state.form.name.clone(),
                i18n::t("security.token_name_placeholder"),
            ),
            _ => (
                state.form.expiry_days.clone(),
                i18n::t("security.token_expiry_placeholder"),
            ),
        };
        let field = div()
            .id(SharedString::from(format!("security-field-{slot}")))
            .flex()
            .flex_none()
            .items_center()
            .h(px(30.0))
            .w(px(width))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg2
            }))
            .text_size(px(12.0))
            .text_color(rgb(if editable {
                theme().text
            } else {
                theme().faint
            }));
        if editable {
            field
                .cursor_pointer()
                .child(
                    self.text_field(FieldId::Security(slot), placeholder, cx)
                        .text_size(px(12.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.security_click_field(slot, cx);
                }))
                .hover(|style| {
                    style
                        .border_color(rgb(theme().sel_bar))
                        .bg(rgb(theme().bg3))
                })
        } else {
            field.child(if value.trim().is_empty() {
                placeholder.to_string()
            } else {
                value
            })
        }
    }

    fn render_security_tokens(
        &self,
        editable: bool,
        denied: bool,
        standalone: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.security;
        let mut block = div().flex().flex_col().gap(px(4.0));
        if !standalone {
            block = block
                .pt(px(10.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .child(subsection_title(i18n::t("security.tokens_title")));
        }
        block = block.child(note(i18n::t("security.tokens_hint").to_string()));

        block = block.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    gated_button(
                        editable && !state.tokens_loading,
                        "security-tokens-refresh",
                        if state.tokens_loading {
                            i18n::t("security.refreshing")
                        } else {
                            i18n::t("security.refresh")
                        },
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_security_tokens(cx))),
                ),
        );

        let form_editable = editable && !state.creating && !state.action_busy;
        let scope_buttons = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                choice_button(
                    form_editable,
                    state.form.scope == "read",
                    "security-scope-read",
                    model::scope_label("read"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.security_set_scope("read", cx))),
            )
            .child(
                choice_button(
                    form_editable,
                    state.form.scope == "admin",
                    "security-scope-admin",
                    model::scope_label("admin"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.security_set_scope("admin", cx))),
            );

        block = block
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap(px(8.0))
                    .pt(px(2.0))
                    .child(field_block(
                        i18n::t("security.token_name"),
                        self.security_input(model::NAME_FIELD, NAME_WIDTH, form_editable, cx),
                    ))
                    .child(field_block(
                        i18n::t("security.token_scope"),
                        scope_buttons,
                    ))
                    .child(field_block(
                        i18n::t("security.token_expiry"),
                        self.security_input(model::EXPIRY_FIELD, EXPIRY_WIDTH, form_editable, cx),
                    ))
                    .child(
                        div().pb(px(4.0)).child(
                            gated_button(
                                form_editable,
                                "security-token-create",
                                if state.creating {
                                    i18n::t("security.token_creating")
                                } else {
                                    i18n::t("security.token_create")
                                },
                                theme().success,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_security_token(cx)
                            })),
                        ),
                    ),
            )
            .child(note(i18n::t("security.token_expiry_note").to_string()));
        for error in [
            state.form_errors.name,
            state.form_errors.scope,
            state.form_errors.expiry_days,
        ]
        .into_iter()
        .flatten()
        {
            block = block.child(status_line(
                i18n::t(error).to_string(),
                theme().danger,
            ));
        }

        if let Some(secret) = self.security.secret().filter(|_| editable) {
            let secret_value = secret.secret.clone();
            block = block.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .mt(px(4.0))
                    .p(px(8.0))
                    .border_1()
                    .border_color(rgb(theme().warn))
                    .rounded_sm()
                    .bg(rgb(theme().bg2))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().warn))
                            .child(i18n::t("security.secret_title")),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(i18n::t_fmt(
                                "security.secret_name",
                                &[("name", &secret.name)],
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(theme().accent))
                            .child(secret.secret.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().warn))
                            .whitespace_normal()
                            .child(i18n::t("security.secret_warning")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                action_button(
                                    "security-secret-copy",
                                    if secret.copied {
                                        i18n::t("security.secret_copied")
                                    } else {
                                        i18n::t("security.secret_copy")
                                    },
                                    theme().accent,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        secret_value.clone(),
                                    ));
                                    this.security.mark_secret_copied();
                                    cx.notify();
                                })),
                            )
                            .child(
                                action_button(
                                    "security-secret-dismiss",
                                    i18n::t("security.secret_dismiss"),
                                    theme().text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.security.dismiss_secret();
                                    cx.notify();
                                })),
                            ),
                    ),
            );
        }

        if denied {
            return block;
        }

        if let Some(error) = &state.tokens_error {
            block = block.child(status_line(
                i18n::t_fmt("security.tokens_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        match &state.tokens {
            Some(tokens) => {
                if tokens.is_empty() {
                    block = block.child(dash_empty(i18n::t("security.token_empty")));
                } else {
                    block = block.child(table_header(vec![
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .child(i18n::t("security.token_col_name")),
                        text_cell(
                            90.0,
                            i18n::t("security.token_col_scope").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.token_col_created").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.token_col_expires").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.token_col_last_used").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            80.0,
                            i18n::t("security.token_col_state").to_string(),
                            theme().faint,
                        ),
                        div()
                            .flex_none()
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("security.token_col_actions")),
                    ]));
                    let now = Utc::now();
                    for token in tokens {
                        let row = model::token_row(token, now);
                        let busy = state.action_busy || state.creating;
                        let revoked = row.state == TokenState::Revoked;
                        let can_rotate = editable && !busy && !revoked;
                        let can_revoke = editable && !busy && !revoked;
                        let rotate_id = token.id.clone();
                        let revoke_id = token.id.clone();
                        let rotate_confirm =
                            state.confirm_matches(&SecurityConfirm::RotateToken(rotate_id.clone()));
                        let revoke_confirm =
                            state.confirm_matches(&SecurityConfirm::RevokeToken(revoke_id.clone()));
                        let mut actions = div().flex_none().flex().items_center().gap(px(6.0));
                        if rotate_confirm {
                            actions = actions.child(
                                gated_button(
                                    can_rotate,
                                    SharedString::from(format!(
                                        "security-token-cancel-{}",
                                        token.id
                                    )),
                                    i18n::t("security.cancel"),
                                    theme().text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_security_confirm(cx)
                                })),
                            );
                        }
                        if revoke_confirm {
                            actions = actions.child(
                                gated_button(
                                    can_revoke,
                                    SharedString::from(format!(
                                        "security-token-cancel-{}",
                                        token.id
                                    )),
                                    i18n::t("security.cancel"),
                                    theme().text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_security_confirm(cx)
                                })),
                            );
                        }
                        actions = actions
                            .child(
                                gated_button(
                                    can_rotate,
                                    SharedString::from(format!(
                                        "security-token-rotate-{}",
                                        token.id
                                    )),
                                    if rotate_confirm {
                                        i18n::t("security.token_confirm_rotate")
                                    } else {
                                        i18n::t("security.token_rotate")
                                    },
                                    if rotate_confirm {
                                        theme().warn
                                    } else {
                                        theme().accent
                                    },
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.security_confirm_action(
                                        SecurityConfirm::RotateToken(rotate_id.clone()),
                                        cx,
                                    )
                                })),
                            )
                            .child(
                                gated_button(
                                    can_revoke,
                                    SharedString::from(format!(
                                        "security-token-revoke-{}",
                                        token.id
                                    )),
                                    if revoke_confirm {
                                        i18n::t("security.token_confirm_revoke")
                                    } else {
                                        i18n::t("security.token_revoke")
                                    },
                                    if revoke_confirm {
                                        theme().warn
                                    } else {
                                        theme().danger
                                    },
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.security_confirm_action(
                                        SecurityConfirm::RevokeToken(revoke_id.clone()),
                                        cx,
                                    )
                                })),
                            );
                        block = block.child(table_row(vec![
                            div()
                                .flex_1()
                                .min_w(px(120.0))
                                .truncate()
                                .text_color(rgb(theme().text))
                                .child(row.name),
                            text_cell(90.0, row.scope, theme().muted),
                            text_cell(150.0, row.created, theme().muted),
                            text_cell(150.0, row.expires, theme().muted),
                            text_cell(150.0, row.last_used, theme().muted),
                            div()
                                .flex_none()
                                .w(px(80.0))
                                .text_color(rgb(level_color(row.state.level())))
                                .child(row.state_label),
                            actions,
                        ]));
                    }
                }
            }
            None if state.tokens_loading || editable => {
                block = block.child(status_line(
                    i18n::t("security.loading").to_string(),
                    theme().muted,
                ));
            }
            None => {}
        }

        let token_confirm = match state.confirm {
            Some(SecurityConfirm::RotateToken(_)) | Some(SecurityConfirm::RevokeToken(_)) => {
                state.confirm_prompt()
            }
            _ => None,
        };
        if let Some(prompt) = token_confirm {
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(status_line(prompt, theme().warn))
                    .child(
                        gated_button(
                            editable,
                            "security-token-confirm-cancel",
                            i18n::t("security.cancel"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_security_confirm(cx))),
                    ),
            );
        }
        block
    }

    fn render_security_sessions(
        &self,
        editable: bool,
        denied: bool,
        standalone: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.security;
        let mut block = div().flex().flex_col().gap(px(4.0));
        if !standalone {
            block = block
                .pt(px(10.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .child(subsection_title(i18n::t("security.sessions_title")));
        }
        block = block
            .child(note(i18n::t("security.sessions_hint").to_string()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        gated_button(
                            editable && !state.sessions_loading,
                            "security-sessions-refresh",
                            if state.sessions_loading {
                                i18n::t("security.refreshing")
                            } else {
                                i18n::t("security.refresh")
                            },
                            theme().text,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.refresh_security_sessions(cx)),
                        ),
                    ),
            );
        if denied {
            return block;
        }
        if let Some(error) = &state.sessions_error {
            block = block.child(status_line(
                i18n::t_fmt("security.sessions_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        match &state.sessions {
            Some(sessions) => {
                if sessions.is_empty() {
                    block = block.child(dash_empty(i18n::t("security.session_empty")));
                } else {
                    block = block.child(table_header(vec![
                        div()
                            .flex_1()
                            .min_w(px(130.0))
                            .child(i18n::t("security.session_col_user")),
                        text_cell(
                            100.0,
                            i18n::t("security.session_col_role").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.session_col_created").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.session_col_expires").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            150.0,
                            i18n::t("security.session_col_last_seen").to_string(),
                            theme().faint,
                        ),
                        div()
                            .flex_none()
                            .text_color(rgb(theme().faint))
                            .child(i18n::t("security.session_col_actions")),
                    ]));
                    for session in sessions {
                        let row = model::session_row(session);
                        let can_revoke = editable && !state.action_busy && !state.creating;
                        let id = session.id.clone();
                        let confirming =
                            state.confirm_matches(&SecurityConfirm::RevokeSession(id.clone()));
                        let mut user_cell = div()
                            .flex_1()
                            .min_w(px(130.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(rgb(theme().text))
                                    .child(row.user),
                            );
                        if row.current {
                            user_cell = user_cell.child(
                                div()
                                    .flex_none()
                                    .px(px(5.0))
                                    .rounded_sm()
                                    .bg(rgb(theme().accent_soft))
                                    .text_size(px(9.5))
                                    .text_color(rgb(theme().accent))
                                    .child(i18n::t("security.session_current")),
                            );
                        }
                        let mut actions = div().flex_none().flex().items_center().gap(px(6.0));
                        if confirming {
                            actions = actions.child(
                                gated_button(
                                    can_revoke,
                                    SharedString::from(format!("security-session-cancel-{}", id)),
                                    i18n::t("security.cancel"),
                                    theme().text,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_security_confirm(cx)
                                })),
                            );
                        }
                        actions = actions.child(
                            gated_button(
                                can_revoke,
                                SharedString::from(format!("security-session-revoke-{}", id)),
                                if confirming {
                                    i18n::t("security.session_confirm_revoke")
                                } else {
                                    i18n::t("security.session_revoke")
                                },
                                if confirming {
                                    theme().warn
                                } else {
                                    theme().danger
                                },
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.security_confirm_action(
                                    SecurityConfirm::RevokeSession(id.clone()),
                                    cx,
                                )
                            })),
                        );
                        block = block.child(table_row(vec![
                            user_cell,
                            text_cell(100.0, row.role, theme().muted),
                            text_cell(150.0, row.created, theme().muted),
                            text_cell(150.0, row.expires, theme().muted),
                            text_cell(150.0, row.last_seen, theme().muted),
                            actions,
                        ]));
                    }
                }
            }
            None if state.sessions_loading || editable => {
                block = block.child(status_line(
                    i18n::t("security.loading").to_string(),
                    theme().muted,
                ));
            }
            None => {}
        }

        let session_confirm = match state.confirm {
            Some(SecurityConfirm::RevokeSession(_)) => state.confirm_prompt(),
            _ => None,
        };
        if let Some(prompt) = session_confirm {
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(status_line(prompt, theme().warn))
                    .child(
                        gated_button(
                            editable,
                            "security-session-confirm-cancel",
                            i18n::t("security.cancel"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_security_confirm(cx))),
                    ),
            );
        }
        block
    }

    fn render_security_audit(
        &self,
        editable: bool,
        denied: bool,
        standalone: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.security;
        let mut block = div().flex().flex_col().gap(px(4.0));
        if !standalone {
            block = block
                .pt(px(10.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .child(subsection_title(i18n::t("security.audit_title")));
        }
        block = block
            .child(note(i18n::t("security.audit_hint").to_string()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        gated_button(
                            editable && !state.audit_loading,
                            "security-audit-refresh",
                            if state.audit_loading {
                                i18n::t("security.refreshing")
                            } else {
                                i18n::t("security.refresh")
                            },
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_security_audit(cx))),
                    )
                    .child(
                        gated_button(
                            editable && state.audit_has_more && !state.audit_loading,
                            "security-audit-more",
                            if state.audit_loading && state.audit_has_more {
                                i18n::t("security.audit_loading_more")
                            } else {
                                i18n::t("security.audit_load_more")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.load_more_security_audit(cx))),
                    ),
            );
        if denied {
            return block;
        }
        if let Some(error) = &state.audit_error {
            block = block.child(status_line(
                i18n::t_fmt("security.audit_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        match &state.audit {
            Some(entries) => {
                if entries.is_empty() {
                    block = block.child(dash_empty(i18n::t("security.audit_empty")));
                } else {
                    block = block.child(table_header(vec![
                        text_cell(
                            190.0,
                            i18n::t("security.audit_col_at").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            140.0,
                            i18n::t("security.audit_col_actor").to_string(),
                            theme().faint,
                        ),
                        text_cell(
                            60.0,
                            i18n::t("security.audit_col_method").to_string(),
                            theme().faint,
                        ),
                        div()
                            .flex_1()
                            .min_w(px(160.0))
                            .child(i18n::t("security.audit_col_path")),
                        text_cell(
                            50.0,
                            i18n::t("security.audit_col_status").to_string(),
                            theme().faint,
                        ),
                    ]));
                    for entry in entries {
                        let row = model::audit_row(entry);
                        block = block.child(table_row(vec![
                            text_cell(190.0, row.at, theme().muted),
                            text_cell(140.0, row.actor, theme().muted),
                            text_cell(60.0, row.method, theme().text),
                            div()
                                .flex_1()
                                .min_w(px(160.0))
                                .truncate()
                                .text_color(rgb(theme().text))
                                .child(row.path),
                            text_cell(
                                50.0,
                                row.status,
                                level_color(model::status_level(entry.status)),
                            ),
                        ]));
                    }
                }
            }
            None if state.audit_loading || editable => {
                block = block.child(status_line(
                    i18n::t("security.loading").to_string(),
                    theme().muted,
                ));
            }
            None => {}
        }
        block
    }

    fn security_mfa_input(&self, editable: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mfa = &self.security.mfa;
        let active = editable
            && self.security_focused()
            && self.security.focused_field == Some(model::MFA_CODE_FIELD);
        let placeholder = i18n::t("security.mfa_code_placeholder");
        let field = div()
            .id("security-mfa-code")
            .flex()
            .items_center()
            .h(px(30.0))
            .w(px(260.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg2
            }))
            .text_size(px(12.0))
            .text_color(rgb(if editable {
                theme().text
            } else {
                theme().faint
            }));
        if editable {
            field
                .cursor_pointer()
                .child(
                    self.text_field(FieldId::Security(model::MFA_CODE_FIELD), placeholder, cx)
                        .text_size(px(12.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.security_click_field(model::MFA_CODE_FIELD, cx);
                }))
                .hover(|style| {
                    style
                        .border_color(rgb(theme().sel_bar))
                        .bg(rgb(theme().bg3))
                })
        } else {
            field.child(if mfa.code.trim().is_empty() {
                placeholder.to_string()
            } else {
                mfa.code.clone()
            })
        }
    }

    fn security_mfa_password_input(&self, editable: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mfa = &self.security.mfa;
        let active = editable
            && self.security_focused()
            && self.security.focused_field == Some(model::MFA_PASSWORD_FIELD);
        let placeholder = i18n::t("auth.field_password");
        let field = div()
            .id("security-mfa-password")
            .flex()
            .items_center()
            .h(px(30.0))
            .w(px(260.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if active {
                theme().sel_bar
            } else {
                theme().line2
            }))
            .rounded_sm()
            .bg(rgb(if active {
                theme().selection
            } else {
                theme().bg2
            }))
            .text_size(px(12.0))
            .text_color(rgb(if editable {
                theme().text
            } else {
                theme().faint
            }));
        if editable {
            field
                .cursor_pointer()
                .child(
                    self.text_field(FieldId::Security(model::MFA_PASSWORD_FIELD), placeholder, cx)
                        .text_size(px(12.0)),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.security_click_field(model::MFA_PASSWORD_FIELD, cx);
                }))
                .hover(|style| {
                    style
                        .border_color(rgb(theme().sel_bar))
                        .bg(rgb(theme().bg3))
                })
        } else {
            field.child(if mfa.password.is_empty() {
                placeholder.to_string()
            } else {
                crate::text_edit::masked(&mfa.password)
            })
        }
    }

    fn render_security_mfa_reveal(
        &self,
        editable: bool,
        reveal: &model::MfaEnrollmentReveal,
        cx: &mut Context<Self>,
    ) -> Div {
        let secret_value = reveal.secret.clone();
        let uri_value = reveal.otpauth_uri.clone();
        let codes_value = reveal.recovery_codes_text();
        let mut codes = div().flex().flex_wrap().gap(px(6.0));
        for code in &reveal.recovery_codes {
            codes = codes.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_sm()
                    .bg(rgb(theme().bg3))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().accent))
                    .child(code.clone()),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .mt(px(4.0))
            .p(px(8.0))
            .border_1()
            .border_color(rgb(theme().warn))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().warn))
                    .child(i18n::t("security.mfa_secret_title")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("security.mfa_secret_label")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(theme().accent))
                    .whitespace_normal()
                    .child(reveal.secret.clone()),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("security.mfa_uri_label")),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().accent))
                    .whitespace_normal()
                    .child(reveal.otpauth_uri.clone()),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().warn))
                    .child(i18n::t("security.mfa_recovery_title")),
            )
            .child(codes)
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(i18n::t("security.mfa_recovery_warning")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        action_button(
                            "security-mfa-copy-secret",
                            if reveal.secret_copied {
                                i18n::t("security.mfa_copied")
                            } else {
                                i18n::t("security.mfa_copy_secret")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                secret_value.clone(),
                            ));
                            this.security.mfa.mark_secret_copied();
                            cx.notify();
                        })),
                    )
                    .child(
                        action_button(
                            "security-mfa-copy-uri",
                            if reveal.uri_copied {
                                i18n::t("security.mfa_copied")
                            } else {
                                i18n::t("security.mfa_copy_uri")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(uri_value.clone()));
                            this.security.mfa.mark_uri_copied();
                            cx.notify();
                        })),
                    )
                    .child(
                        action_button(
                            "security-mfa-copy-codes",
                            if reveal.codes_copied {
                                i18n::t("security.mfa_copied")
                            } else {
                                i18n::t("security.mfa_copy_codes")
                            },
                            theme().accent,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(codes_value.clone()));
                            this.security.mfa.mark_codes_copied();
                            cx.notify();
                        })),
                    )
                    .child(
                        gated_button(
                            editable,
                            "security-mfa-dismiss-reveal",
                            i18n::t("security.mfa_dismiss_reveal"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.security.mfa.dismiss_reveal();
                            cx.notify();
                        })),
                    ),
            )
    }

    fn render_security_mfa(
        &self,
        editable: bool,
        denied: bool,
        standalone: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.security;
        let mfa = &state.mfa;
        let mut block = div().flex().flex_col().gap(px(4.0));
        if !standalone {
            block = block
                .pt(px(10.0))
                .border_t_1()
                .border_color(rgb(theme().line))
                .child(subsection_title(i18n::t("security.mfa_title")));
        }
        block = block.child(note(i18n::t("security.mfa_hint").to_string()));
        if denied {
            return block;
        }
        let is_ldap = self
            .session
            .as_ref()
            .is_some_and(|session| model::mfa_available(session.method));
        if !is_ldap {
            if self.session.is_some() {
                block = block.child(status_line(
                    i18n::t("security.mfa_unavailable").to_string(),
                    theme().warn,
                ));
            }
            return block;
        }
        let busy = mfa.busy || mfa.loading;
        block = block.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    gated_button(
                        editable && !busy,
                        "security-mfa-refresh",
                        if mfa.loading {
                            i18n::t("security.refreshing")
                        } else {
                            i18n::t("security.refresh")
                        },
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_security_mfa(cx))),
                ),
        );
        if let Some(error) = &mfa.error {
            block = block.child(status_line(
                i18n::t_fmt("security.mfa_load_failed", &[("error", error)]),
                theme().danger,
            ));
        }
        if let Some(message) = &mfa.message {
            block = block.child(status_line(
                message.text.clone(),
                if message.ok {
                    theme().success
                } else {
                    theme().danger
                },
            ));
        }
        match mfa.phase() {
            MfaPhase::Unknown => {
                if mfa.loading {
                    block = block.child(status_line(
                        i18n::t("security.loading").to_string(),
                        theme().muted,
                    ));
                }
            }
            MfaPhase::NotEnrolled => {
                block = block.child(status_line(
                    i18n::t("security.mfa_status_not_enrolled").to_string(),
                    theme().muted,
                ));
                block = block.child(
                    div().flex().items_center().gap(px(8.0)).child(
                        gated_button(
                            editable && !busy,
                            "security-mfa-enroll",
                            if mfa.busy {
                                i18n::t("security.mfa_enrolling")
                            } else {
                                i18n::t("security.mfa_enroll")
                            },
                            theme().success,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.enroll_security_mfa(cx))),
                    ),
                );
            }
            MfaPhase::Pending => {
                block = block.child(status_line(
                    i18n::t("security.mfa_status_pending").to_string(),
                    theme().warn,
                ));
                match &mfa.reveal {
                    Some(reveal) => {
                        block = block.child(self.render_security_mfa_reveal(
                            editable && !busy,
                            reveal,
                            cx,
                        ));
                    }
                    None => {
                        block = block.child(note(i18n::t("security.mfa_pending_note").to_string()));
                    }
                }
                block = block.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(8.0))
                        .pt(px(2.0))
                        .child(field_block(
                            i18n::t("security.mfa_code_label"),
                            self.security_mfa_input(editable && !busy, cx),
                        ))
                        .child(field_block(
                            i18n::t("auth.field_password"),
                            self.security_mfa_password_input(editable && !busy, cx),
                        ))
                        .child(
                            div().pb(px(4.0)).child(
                                gated_button(
                                    editable && !busy,
                                    "security-mfa-confirm",
                                    if mfa.busy {
                                        i18n::t("security.mfa_confirming")
                                    } else {
                                        i18n::t("security.mfa_confirm")
                                    },
                                    theme().success,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_security_mfa(cx)
                                })),
                            ),
                        ),
                );
                block = block.child(note(i18n::t("security.mfa_code_hint").to_string()));
            }
            MfaPhase::Enrolled => {
                block = block.child(status_line(
                    i18n::t("security.mfa_status_enrolled").to_string(),
                    theme().success,
                ));
                block = block.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap(px(8.0))
                        .pt(px(2.0))
                        .child(field_block(
                            i18n::t("security.mfa_code_label"),
                            self.security_mfa_input(editable && !busy, cx),
                        ))
                        .child(field_block(
                            i18n::t("auth.field_password"),
                            self.security_mfa_password_input(editable && !busy, cx),
                        ))
                        .child(
                            div().pb(px(4.0)).child(
                                gated_button(
                                    editable && !busy,
                                    "security-mfa-disable",
                                    if mfa.busy {
                                        i18n::t("security.mfa_disabling")
                                    } else {
                                        i18n::t("security.mfa_disable")
                                    },
                                    theme().danger,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.disable_security_mfa(cx)
                                })),
                            ),
                        ),
                );
                block = block.child(note(i18n::t("security.mfa_code_hint").to_string()));
            }
        }
        block
    }
}
