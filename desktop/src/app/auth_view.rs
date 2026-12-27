//! Login screen, session handling, user menu and viewer gating. State and
//! rules live in `crate::auth` (pure, unit tested); this file renders them and
//! spawns the blocking calls. The session token is kept in `self.token` only,
//! in memory: nothing here writes it to disk.

use super::*;
use crate::auth::LoginAction;

const CARD_WIDTH: f32 = 380.0;

impl ControlPlane {
    /// The login screen replaces the console while there is no valid token
    /// (a broken CA bundle shows its own error instead).
    pub(super) fn needs_login(&self) -> bool {
        self.startup_error.is_none() && (self.token.is_none() || self.unauthorized)
    }

    /// Settings under `/api/settings/*` answer 403 to viewers (GET too): they
    /// are only requested once `/api/auth/me` has confirmed an admin.
    pub(super) fn session_is_admin(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.user.role == auth::Role::Admin)
    }
    pub(super) fn active_admin(&self) -> bool {
        let admin = self.session_is_admin();
        certificates::show_panel(admin, self.unauthorized, self.token.is_some())
    }

    /// False for a known viewer: mutating buttons then look disabled.
    pub(super) fn can_mutate(&self) -> bool {
        auth::can_mutate(self.session.as_ref())
    }

    /// Viewers cannot change anything: shows the hint and returns true so the
    /// caller stops. Also guards the shortcuts, not only the buttons.
    pub(super) fn deny_viewer(&mut self, cx: &mut Context<Self>) -> bool {
        if auth::can_mutate(self.session.as_ref()) {
            return false;
        }
        self.transient_notice(auth::viewer_hint(), theme().warn, cx);
        true
    }

    /// A request answered 401: the token (admin or session) is no longer
    /// valid, so it is dropped and the login screen comes back.
    pub(super) fn on_unauthorized(&mut self) {
        self.unauthorized = true;
        if self.token.is_none() {
            return;
        }
        let message = match &self.session {
            Some(session) if session.method == auth::Method::Ldap => auth::session_expired(),
            _ => auth::token_rejected(),
        };
        self.drop_session(Some(message));
    }

    /// Forgets the token, the user and everything loaded with them. The
    /// password of an earlier attempt is already gone from the login form.
    fn drop_session(&mut self, message: Option<&str>) {
        self.stop_stream();
        self.token = None;
        self.session = None;
        self.unauthorized = true;
        self.me_generation = self.me_generation.wrapping_add(1);
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        self.dashboard_generation = self.dashboard_generation.wrapping_add(1);
        self.storage_generation = self.storage_generation.wrapping_add(1);
        self.update_generation = self.update_generation.wrapping_add(1);
        self.update_apply = UpdateApplyState::default();
        self.notes_panel = None;
        self.installer_save = InstallerSaveState::default();
        self.snapshot = None;
        self.dashboard = None;
        self.storage = None;
        self.update_status = None;
        self.update_loading = false;
        self.update_error = None;
        self.alarm_incidents = None;
        self.loading = false;
        self.last_updated = None;
        self.form = None;
        self.revoke_form = None;
        self.certificate_panel = None;
        self.remote_panel = None;
        self.remote_supported = None;
        self.scripts = None;
        self.backup_form = None;
        self.pending_prepare = None;
        self.confirm_delete = None;
        self.notice = None;
        self.retention_focused = false;
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        self.dropdown.close();
        self.smtp = smtp::SmtpForm::default();
        self.portal_tls.reset();
        self.ldap.reset();
        self.archive = archive_view::ArchiveState::new();
        self.set_statement_draft(String::new());
        self.noise = noise_view::NoiseState::new();
        self.integrity = integrity_view::IntegrityState::new();
        self.tables.reset_view();
        self.login.back_from_mfa();
        self.login.clear_password();
        match message {
            Some(text) => self.login.set_info(text),
            None => self.login.message = None,
        }
    }

    /// Called every second: an expired session goes back to the login screen.
    pub(super) fn expire_session_if_due(&mut self) {
        let expired = self
            .session
            .as_ref()
            .is_some_and(|session| session.is_expired(Utc::now()));
        if expired && self.token.is_some() {
            self.drop_session(Some(auth::session_expired()));
        }
    }

    /// Adopts the session and loads what only an admin may read.
    fn set_session(&mut self, session: auth::Session, cx: &mut Context<Self>) {
        self.session = Some(session);
        self.ensure_stream(cx);
        if self.view == View::Settings {
            self.refresh_smtp(cx);
            self.refresh_ldap(cx);
            self.refresh_security_mfa(cx);
            self.refresh_portal_tls(cx);
        }
    }

    /// `GET /api/auth/me`: who the token belongs to. A server without the
    /// endpoint (404) means a plain admin token.
    pub(super) fn refresh_me(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.me_generation = self.me_generation.wrapping_add(1);
        let generation = self.me_generation;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { auth::fetch_me(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.me_generation != generation {
                    return;
                }
                match result {
                    Ok(session) => this.set_session(session, cx),
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        if message.contains("HTTP 404") && this.session.is_none() {
                            this.set_session(auth::Session::admin_token(), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn login_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        if event.is_held && key.as_str() == "enter" {
            return;
        }
        let (primary, alt) = super::key_modifiers(&event.keystroke);
        let action = self
            .login
            .handle_key(key, modifiers.shift, primary, alt, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            });
        match action {
            LoginAction::Ignored => {}
            LoginAction::Changed => cx.notify(),
            LoginAction::Submit => self.login_submit(cx),
            LoginAction::SubmitMfa => self.login_submit_mfa(cx),
            LoginAction::UseToken => self.use_admin_token(cx),
        }
    }

    fn login_click_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.login.form.set_active(index);
        cx.notify();
    }

    pub(super) fn login_submit(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        if let Err(text) = auth::login_body(
            self.login.form.value(auth::USER),
            self.login.form.value(auth::PASSWORD),
        )
        .map(|mut body| auth::wipe_passwords(&mut body))
        {
            self.login.set_error(text);
            cx.notify();
            return;
        }
        let (username, password) = self.login.begin();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let (username, mut password, result) = executor
                .spawn(async move {
                    let result = auth::login_with_code(&api_base, &tls, &username, &password, None);
                    (username, password, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(auth::LoginResult::Success { token, session }) => {
                        crate::backup::wipe(&mut password);
                        this.login.succeed();
                        this.token = Some(token);
                        this.session = Some(session);
                        this.unauthorized = false;
                        this.error = None;
                        this.ensure_stream(cx);
                        this.refresh(cx);
                        this.refresh_update(cx);
                        this.refresh_me(cx);
                    }
                    Ok(auth::LoginResult::MfaRequired) => {
                        this.login.enter_mfa(username, password);
                    }
                    Ok(auth::LoginResult::MfaInvalid) => {
                        this.login.enter_mfa(username, password);
                        this.login.set_error(auth::mfa_invalid());
                    }
                    Err(message) => {
                        crate::backup::wipe(&mut password);
                        let hint = message == auth::not_configured();
                        this.login.fail(message);
                        if let Some(shown) = this.login.message.as_mut() {
                            // Not an error of the user: points to the token.
                            shown.error = !hint;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn login_submit_mfa(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        let Some((username, password, code)) = self.login.begin_mfa() else {
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let (username, mut password, result) = executor
                .spawn(async move {
                    let mut code = code;
                    let result = auth::login_with_code(
                        &api_base,
                        &tls,
                        &username,
                        &password,
                        Some(&code),
                    );
                    crate::backup::wipe(&mut code);
                    (username, password, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(auth::LoginResult::Success { token, session }) => {
                        crate::backup::wipe(&mut password);
                        this.login.succeed();
                        this.token = Some(token);
                        this.session = Some(session);
                        this.unauthorized = false;
                        this.error = None;
                        this.ensure_stream(cx);
                        this.refresh(cx);
                        this.refresh_update(cx);
                        this.refresh_me(cx);
                    }
                    Ok(auth::LoginResult::MfaInvalid) => {
                        this.login
                            .mfa_failed(username, password, auth::mfa_invalid());
                    }
                    Ok(auth::LoginResult::MfaRequired) => {
                        this.login.mfa_failed(username, password, auth::mfa_required());
                    }
                    Err(message) => {
                        this.login.mfa_failed(username, password, message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn login_cancel_mfa(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        self.login.back_from_mfa();
        cx.notify();
    }

    /// "Usar token de administrador": reads the token like at startup
    /// (flag, environment, admin.token file) and uses it.
    pub(super) fn use_admin_token(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        let args: Vec<String> = std::env::args().collect();
        let token = api::resolve_token_for_connection(
            &args,
            &self.api_base,
            |name| std::env::var(name).ok(),
            |path| std::fs::read_to_string(path).ok(),
        );
        match token {
            Some(token) => {
                self.login.clear();
                self.token = Some(token);
                self.session = None;
                self.unauthorized = false;
                self.error = None;
                self.login.message = None;
                self.ensure_stream(cx);
                self.refresh(cx);
                self.refresh_update(cx);
            }
            None => {
                let paths = api::token_search_paths_for_base(&self.api_base).join(", ");
                self.login.set_error(i18n::t_fmt(
                    "auth_view.token_not_found_paths",
                    &[("message", auth::token_not_found()), ("paths", &paths)],
                ));
                cx.notify();
            }
        }
    }

    /// "Cerrar sesión": revokes a directory session on the server (best
    /// effort) and returns to the login screen.
    pub(super) fn logout(&mut self, cx: &mut Context<Self>) {
        let revoke = self
            .session
            .as_ref()
            .is_some_and(|session| session.method == auth::Method::Ldap);
        if let (true, Some(token)) = (revoke, self.token.clone()) {
            let api_base = self.api_base.clone();
            let tls = self.tls.clone();
            cx.background_executor()
                .spawn(async move {
                    let _ = auth::logout(&api_base, &token, &tls);
                })
                .detach();
        }
        self.drop_session(None);
        cx.notify();
    }

    // ---- rendering -----------------------------------------------------

    fn login_input(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.login.form.active == index;
        let placeholder = if index == auth::CODE {
            i18n::t("security.mfa_code_placeholder")
        } else {
            ""
        };
        div()
            .id(SharedString::from(format!("login-field-{index}")))
            .flex()
            .items_center()
            .h(px(32.0))
            .w_full()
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
            .cursor_pointer()
            .text_size(px(12.5))
            .text_color(rgb(theme().text))
            .child(self.text_field(FieldId::Login(index), placeholder, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.login_click_field(index, cx);
            }))
    }

    fn login_label(&self, index: usize) -> Div {
        let active = self.login.form.active == index;
        div()
            .text_size(px(11.0))
            .text_color(rgb(if active { theme().text } else { theme().muted }))
            .child(self.login.form.fields[index].label.clone())
    }

    /// Replaces the whole console while there is no valid token.
    pub(super) fn render_login_screen(&self, cx: &mut Context<Self>) -> Div {
        if self.login.is_mfa() {
            return self.render_login_mfa(cx);
        }
        let busy = self.login.busy;
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(CARD_WIDTH))
            .p(px(20.0))
            .border_1()
            .border_color(rgb(theme().line))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().text))
                    .child(i18n::t("auth_view.login_title")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("auth_view.account_hint")),
            )
            .child(self.login_label(auth::USER))
            .child(self.login_input(auth::USER, cx));
        if let Some(account) = auth::normalized_hint(self.login.form.value(auth::USER)) {
            card = card.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t_fmt("auth_view.account_lookup", &[("account", &account)])),
            );
        }
        card = card
            .child(self.login_label(auth::PASSWORD))
            .child(self.login_input(auth::PASSWORD, cx));
        if let Some(message) = &self.login.message {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(if message.error {
                        theme().danger
                    } else {
                        theme().warn
                    }))
                    .whitespace_normal()
                    .child(message.text.clone()),
            );
        }
        card = card
            .child(
                div().pt(px(4.0)).child(
                    action_button(
                        "login-submit",
                        if busy {
                            i18n::t("auth_view.entering")
                        } else {
                            i18n::t("auth_view.submit")
                        },
                        theme().success,
                    )
                    .w_full()
                    .h(px(28.0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.login_submit(cx);
                    })),
                ),
            )
            .child(
                div().flex().justify_center().child(
                    action_button(
                        "login-use-token",
                        i18n::t("auth_view.use_admin_token"),
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.use_admin_token(cx);
                    })),
                ),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("auth_view.login_hints")),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(card)
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .truncate()
                    .child(self.api_base.clone()),
            )
    }

    /// MFA verification step of the directory login: the account is verified
    /// with a TOTP code or a recovery code; the password stays in memory only.
    fn render_login_mfa(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.login.busy;
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(CARD_WIDTH))
            .p(px(20.0))
            .border_1()
            .border_color(rgb(theme().line))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().text))
                    .child(i18n::t("security.mfa_login_title")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("security.mfa_login_hint")),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t_fmt(
                        "security.mfa_login_account",
                        &[("account", self.login.mfa_account())],
                    )),
            )
            .child(self.login_label(auth::CODE))
            .child(self.login_input(auth::CODE, cx))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("security.mfa_code_hint")),
            );
        if let Some(message) = &self.login.message {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(if message.error {
                        theme().danger
                    } else {
                        theme().warn
                    }))
                    .whitespace_normal()
                    .child(message.text.clone()),
            );
        }
        card = card
            .child(
                div().pt(px(4.0)).child(
                    action_button(
                        "login-submit",
                        if busy {
                            i18n::t("security.mfa_login_verifying")
                        } else {
                            i18n::t("security.mfa_login_verify")
                        },
                        theme().success,
                    )
                    .w_full()
                    .h(px(28.0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.login_submit_mfa(cx);
                    })),
                ),
            )
            .child(
                div().flex().justify_center().child(
                    action_button(
                        "login-mfa-back",
                        i18n::t("security.mfa_login_back"),
                        theme().text,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.login_cancel_mfa(cx);
                    })),
                ),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(card)
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .truncate()
                    .child(self.api_base.clone()),
            )
    }

    /// Compact account row (name + role badge); activating it opens a menu
    /// with the login method, the theme toggle and "Cerrar sesión".
    pub(super) fn render_user_menu(&self, cx: &mut Context<Self>) -> Option<Div> {
        let session = self.session.as_ref()?;
        let mut root = div().flex().flex_col().gap(px(4.0));
        if self.account_menu_open {
            let menu = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(6.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme().line2))
                .bg(rgb(theme().bg3))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .whitespace_normal()
                        .child(session.method_line()),
                )
                .child(
                    action_button("sidebar-theme", theme_toggle_label(), theme().accent)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
                )
                .child(
                    action_button("sidebar-logout", i18n::t("auth_view.logout"), theme().warn)
                        .on_click(
                        cx.listener(|this, _, _, cx| {
                            this.account_menu_open = false;
                            this.logout(cx);
                        }),
                    ),
                );
            // The collapsed rail is too narrow: float the menu beside it.
            root = if self.sidebar_collapsed {
                root.relative().child(deferred(
                    menu.absolute()
                        .bottom_0()
                        .left(px(46.0))
                        .w(px(210.0))
                        .occlude(),
                ))
            } else {
                root.child(menu)
            };
        }
        if self.sidebar_collapsed {
            let initial = session
                .user
                .shown_name()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_default();
            return Some(
                root.child(
                    div()
                        .id("sidebar-account")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.0))
                        .mx_auto()
                        .rounded_full()
                        .bg(rgb(theme().accent_soft))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().accent))
                        .cursor_pointer()
                        .tooltip(super::sidebar::tooltip(
                            session.user.shown_name().to_string(),
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.account_menu_open = !this.account_menu_open;
                            cx.notify();
                        }))
                        .child(initial),
                ),
            );
        }
        Some(
            root.child(
                div()
                    .id("sidebar-account")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(6.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme().hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.account_menu_open = !this.account_menu_open;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme().text))
                            .child(session.user.shown_name().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.0))
                            .rounded_sm()
                            .bg(rgb(theme().accent_soft))
                            .text_size(px(10.0))
                            .text_color(rgb(theme().accent))
                            .child(session.user.role.label()),
                    ),
            ),
        )
    }

    /// Settings sections a viewer cannot open.
    pub(super) fn render_admin_only_section(&self) -> Div {
        dash_section(
            i18n::t("auth_view.admin_only_title"),
            i18n::t("auth_view.admin_only_subtitle").to_string(),
        )
        .child(
            div()
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().warn))
                .child(auth::viewer_hint()),
        )
    }
}
