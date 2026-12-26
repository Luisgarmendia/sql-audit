//! Remote agent actions: the panel that orders a restart or an inventory read,
//! follows the order as the server reports it and shows the manual command.

use super::*;
use crate::api::{ActionAvailability, Agent, AgentOrder, AgentOrders};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RemoteAction {
    Restart,
    ReadInventory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PanelKey {
    Ignore,
    Ask(RemoteAction),
    Confirm,
    Back,
    Refresh,
    Copy(usize),
}

impl RemoteAction {
    fn wire(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::ReadInventory => "read_inventory",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Restart => i18n::t("remote_view.action_restart"),
            Self::ReadInventory => i18n::t("remote_view.action_read_inventory"),
        }
    }

    /// What confirming does and how long it usually takes.
    fn explanation(self) -> &'static str {
        match self {
            Self::Restart => i18n::t("remote_view.explain_restart"),
            Self::ReadInventory => i18n::t("remote_view.explain_read_inventory"),
        }
    }

    fn availability(self, orders: &AgentOrders) -> &ActionAvailability {
        match self {
            Self::Restart => &orders.actions.restart,
            Self::ReadInventory => &orders.actions.read_inventory,
        }
    }
}

pub(super) fn panel_key(key: &str, confirming: bool) -> PanelKey {
    match key {
        "i" => PanelKey::Ask(RemoteAction::Restart),
        "l" => PanelKey::Ask(RemoteAction::ReadInventory),
        "enter" if confirming => PanelKey::Confirm,
        "escape" => PanelKey::Back,
        "r" => PanelKey::Refresh,
        "c" => PanelKey::Copy(0),
        "x" => PanelKey::Copy(1),
        _ => PanelKey::Ignore,
    }
}

/// Localized key of a structured restart blocker; `None` when unknown.
fn blocker_key(blocker: &str) -> Option<&'static str> {
    match blocker {
        "not_a_service" => Some("remote_view.block_not_a_service"),
        "recovery_not_configured" => Some("remote_view.block_recovery_not_configured"),
        "recovery_unverified" => Some("remote_view.block_recovery_unverified"),
        _ => None,
    }
}

pub(super) fn block_reason(code: &str, message: &str, restart_blocker: Option<&str>) -> String {
    // Newer servers send the structured blocker; older ones only the English
    // message, which is parsed as a fallback below.
    if let Some(key) = restart_blocker.and_then(blocker_key) {
        return i18n::t(key).to_string();
    }
    match code {
        "agent_offline" => i18n::t("remote_view.block_agent_offline"),
        "agent_unsupported" => i18n::t("remote_view.block_agent_unsupported"),
        // The server's message carries which reason it is; a refused request
        // wraps it in the HTTP error text.
        "restart_not_supported" => {
            let reason = message
                .split_once("/orders: ")
                .map_or(message, |(_, detail)| detail);
            return i18n::t_fmt(
                "remote_view.block_restart_not_supported",
                &[("reason", reason)],
            );
        }
        "inventory_not_supported" => i18n::t("remote_view.block_inventory_not_supported"),
        "order_pending" => i18n::t("remote_view.block_order_pending"),
        "restart_too_soon" => i18n::t("remote_view.block_restart_too_soon"),
        "agent_revoked" => i18n::t("remote_view.block_agent_revoked"),
        _ => message,
    }
    .to_string()
}

fn at(value: Option<&str>) -> String {
    value.map_or_else(|| "—".to_string(), format::format_exact)
}

/// Where the order stands, only as far as the server has said.
pub(super) fn progress_line(order: &AgentOrder) -> String {
    let restart = order.action == "restart";
    match order.state.as_str() {
        "requested" => i18n::t("remote_view.progress_requested").to_string(),
        "received" => i18n::t_fmt(
            "remote_view.progress_received",
            &[
                ("at", &at(order.received_at.as_deref())),
                (
                    "detail",
                    if restart {
                        i18n::t("remote_view.wait_restart")
                    } else {
                        i18n::t("remote_view.wait_read")
                    },
                ),
            ],
        ),
        "done" if restart => i18n::t_fmt(
            "remote_view.progress_done_restart",
            &[("at", &at(order.agent_started_at.as_deref()))],
        ),
        "done" => i18n::t_fmt(
            "remote_view.progress_done_read",
            &[("at", &at(order.completed_at.as_deref()))],
        ),
        "expired" if order.received_at.is_some() => {
            i18n::t("remote_view.progress_expired_received").to_string()
        }
        "expired" => i18n::t("remote_view.progress_expired").to_string(),
        "not_possible" => i18n::t("remote_view.progress_not_possible").to_string(),
        "cancelled" => i18n::t("remote_view.progress_cancelled").to_string(),
        other => i18n::t_fmt("remote_view.progress_unknown", &[("state", other)]),
    }
}

pub(super) fn requested_line(order: &AgentOrder) -> String {
    let action = match order.action.as_str() {
        "restart" => RemoteAction::Restart.label(),
        "read_inventory" => RemoteAction::ReadInventory.label(),
        other => other,
    };
    i18n::t_fmt(
        "remote_view.requested_line",
        &[
            ("action", action),
            ("user", &order.requested_by),
            ("time", &format::format_exact(&order.requested_at)),
        ],
    )
}

/// The agent that serves an instance: not revoked, online first.
pub(super) fn agent_for_instance<'a>(agents: &'a [Agent], instance: &str) -> Option<&'a Agent> {
    agents
        .iter()
        .filter(|agent| agent.instance_id == instance && !agent.revoked)
        .min_by_key(|agent| !agent.online)
}

/// Whether this refresh asks the server again for remote actions.
fn needs_probe(supported: Option<bool>) -> bool {
    supported != Some(true)
}

/// What the confirmation of `action` says.
fn confirmation(action: RemoteAction, orders: &AgentOrders) -> String {
    let mut text = action.explanation().to_string();
    let pending_read = orders.orders.iter().any(|order| {
        order.action == "read_inventory" && matches!(order.state.as_str(), "requested" | "received")
    });
    if action == RemoteAction::Restart && pending_read {
        text.push_str(i18n::t("remote_view.restart_replaces_read"));
    }
    text
}

/// Why a pending self-update waits and what to do, when the agent holds it.
pub(super) fn update_wait_line(agent: &Agent) -> Option<String> {
    let why = match agent.update_blocked.as_str() {
        "" => return None,
        "not_a_service" => i18n::t("remote_view.wait_not_a_service").to_string(),
        "recovery_not_configured" => {
            i18n::t("remote_view.wait_recovery_not_configured").to_string()
        }
        "recovery_unverified" => i18n::t("remote_view.wait_recovery_unverified").to_string(),
        other => i18n::t_fmt("remote_view.wait_other", &[("other", other)]),
    };
    Some(match agent.pending_target() {
        Some(target) => i18n::t_fmt(
            "remote_view.update_wait_target",
            &[("version", &api::version_label(target)), ("why", &why)],
        ),
        None => i18n::t_fmt("remote_view.update_wait", &[("why", &why)]),
    })
}

pub(super) struct RemotePanel {
    agent_id: String,
    instance_id: String,
    data: Option<AgentOrders>,
    /// Why the last order was refused.
    error: Option<String>,
    /// Why the last read of the orders failed; the data shown is older.
    fetch_error: Option<String>,
    confirm: Option<RemoteAction>,
    sending: bool,
    seq: u64,
}

impl RemotePanel {
    /// The action waiting for confirmation, once the server says it is
    /// possible.
    fn confirming(&self) -> Option<RemoteAction> {
        let data = self.data.as_ref()?;
        self.confirm
            .filter(|action| action.availability(data).available)
    }
}

impl ControlPlane {
    pub(super) fn remote_open(&self) -> bool {
        self.remote_panel.is_some()
    }

    /// Asks whether this control plane has remote actions, so an older one
    /// shows none of them. Asked again until it has: it may be upgraded while
    /// the console is open.
    pub(super) fn probe_remote(&mut self, cx: &mut Context<Self>) {
        if !needs_probe(self.remote_supported) {
            return;
        }
        let (Some(token), Some(agent_id)) = (
            self.token.clone(),
            self.snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.agents.first())
                .map(|agent| agent.id.clone()),
        ) else {
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_agent_orders(&api_base, &token, &tls, &agent_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(orders) = result {
                    this.remote_supported = Some(orders.is_some());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_remote(
        &mut self,
        agent_id: String,
        instance_id: String,
        confirm: Option<RemoteAction>,
        cx: &mut Context<Self>,
    ) {
        self.notice = None;
        self.dropdown.close();
        self.tables.blur_search();
        self.certificate_panel = None;
        self.remote_seq = self.remote_seq.wrapping_add(1);
        self.remote_panel = Some(RemotePanel {
            agent_id,
            instance_id,
            data: None,
            error: None,
            fetch_error: None,
            confirm: confirm.filter(|_| self.can_mutate()),
            sending: false,
            seq: self.remote_seq,
        });
        self.load_remote(cx);
        cx.notify();
    }

    /// Opens the actions of the selected agent, optionally asking to confirm.
    pub(super) fn open_remote_selected(
        &mut self,
        confirm: Option<RemoteAction>,
        cx: &mut Context<Self>,
    ) {
        if self.remote_supported != Some(true) {
            return;
        }
        if confirm.is_some() && self.deny_viewer(cx) {
            return;
        }
        let visible = self.visible_agents();
        let index = self.selected[View::Agents.index()].min(visible.len().saturating_sub(1));
        let Some((agent_id, instance_id)) = visible
            .get(index)
            .map(|agent| (agent.id.clone(), agent.instance_id.clone()))
        else {
            self.transient_notice(i18n::t("remote_view.select_agent"), theme().warn, cx);
            return;
        };
        self.open_remote(agent_id, instance_id, confirm, cx);
    }

    /// "Leer bases ahora" from the Databases view.
    pub(super) fn open_read_databases(&mut self, instance_id: &str, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(agent_id) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| agent_for_instance(&snapshot.agents, instance_id))
            .map(|agent| agent.id.clone())
        else {
            self.transient_notice(i18n::t("remote_view.no_agent"), theme().warn, cx);
            return;
        };
        self.open_remote(
            agent_id,
            instance_id.to_string(),
            Some(RemoteAction::ReadInventory),
            cx,
        );
    }

    fn close_remote(&mut self, cx: &mut Context<Self>) {
        self.remote_panel = None;
        if self.view == View::Databases {
            self.refresh_databases_view(cx);
        }
        cx.notify();
    }

    /// Reads the orders again, so progress is what the server knows now.
    pub(super) fn load_remote(&mut self, cx: &mut Context<Self>) {
        let (Some(panel), Some(token)) = (self.remote_panel.as_ref(), self.token.clone()) else {
            return;
        };
        let (agent_id, seq) = (panel.agent_id.clone(), panel.seq);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_agent_orders(&api_base, &token, &tls, &agent_id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = this.remote_panel.as_mut().filter(|panel| panel.seq == seq)
                else {
                    return;
                };
                match result {
                    Ok(Some(data)) => {
                        this.remote_supported = Some(true);
                        // A refused confirmation is dropped, not kept waiting.
                        if panel
                            .confirm
                            .is_some_and(|action| !action.availability(&data).available)
                        {
                            panel.confirm = None;
                        }
                        panel.fetch_error = None;
                        panel.data = Some(data);
                    }
                    Ok(None) => {
                        this.remote_supported = Some(false);
                        this.remote_panel = None;
                        this.transient_notice(
                            i18n::t("remote_view.not_supported"),
                            theme().warn,
                            cx,
                        );
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => panel.fetch_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_remote(&mut self, action: RemoteAction, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(panel) = self.remote_panel.as_mut() else {
            return;
        };
        let possible = panel
            .data
            .as_ref()
            .is_some_and(|data| action.availability(data).available);
        if possible && !panel.sending {
            panel.confirm = Some(action);
            panel.error = None;
            cx.notify();
        }
    }

    fn send_remote(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        let Some(panel) = self.remote_panel.as_mut().filter(|panel| !panel.sending) else {
            return;
        };
        let Some(action) = panel.confirming() else {
            return;
        };
        panel.sending = true;
        panel.error = None;
        let (agent_id, seq) = (panel.agent_id.clone(), panel.seq);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::request_agent_order(&api_base, &token, &tls, &agent_id, action.wire())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = this.remote_panel.as_mut().filter(|panel| panel.seq == seq)
                else {
                    return;
                };
                panel.sending = false;
                panel.confirm = None;
                match result {
                    Ok(_) => {}
                    Err(refusal) if refusal.error.message == api::unauthorized_message() => {
                        this.on_unauthorized();
                        cx.notify();
                        return;
                    }
                    Err(refusal) => {
                        panel.error = Some(block_reason(
                            refusal.error.code.as_deref().unwrap_or(""),
                            &refusal.error.message,
                            refusal.restart_blocker.as_deref(),
                        ));
                    }
                }
                this.load_remote(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_manual_command(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.can_mutate() {
            return;
        }
        let Some(command) = self
            .remote_panel
            .as_ref()
            .and_then(|panel| panel.data.as_ref())
            .and_then(|data| data.manual_commands.get(index))
            .map(|manual| manual.command.clone())
        else {
            return;
        };
        self.copy_text(i18n::t("remote_view.manual_command_label"), command, cx);
    }

    pub(super) fn remote_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt || event.is_held {
            return;
        }
        let confirming = self
            .remote_panel
            .as_ref()
            .is_some_and(|panel| panel.confirming().is_some());
        match panel_key(event.keystroke.key.as_str(), confirming) {
            PanelKey::Ignore => {}
            PanelKey::Ask(action) => self.ask_remote(action, cx),
            PanelKey::Confirm => self.send_remote(cx),
            PanelKey::Back if confirming => self.cancel_remote(cx),
            PanelKey::Back => self.close_remote(cx),
            PanelKey::Refresh => self.refresh(cx),
            PanelKey::Copy(index) => self.copy_manual_command(index, cx),
        }
    }

    fn cancel_remote(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.remote_panel.as_mut() {
            panel.confirm = None;
            cx.notify();
        }
    }

    pub(super) fn render_remote_panel(&self, cx: &mut Context<Self>) -> Div {
        let Some(panel) = self.remote_panel.as_ref() else {
            return div();
        };
        let line = |text: String, color: u32| {
            div()
                .text_size(px(11.5))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(text)
        };
        let header = view_header(
            i18n::t("remote_view.title"),
            i18n::t_fmt(
                "remote_view.subtitle",
                &[
                    ("agent", &panel.agent_id),
                    ("instance", &panel.instance_id),
                    ("zone", &format::zone_label()),
                ],
            ),
            i18n::t("remote_view.hints"),
        );
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(
                action_button("remote-close", i18n::t("remote_view.back"), theme().muted)
                    .on_click(cx.listener(|this, _, _, cx| this.close_remote(cx))),
            )
            .child(
                action_button("remote-refresh", i18n::t("remote_view.refresh"), theme().muted)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );
        let mut body = div()
            .id("remote-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(8.0));
        for error in [&panel.error, &panel.fetch_error].into_iter().flatten() {
            body = body.child(line(error.clone(), theme().danger));
        }
        let root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(toolbar);
        let Some(data) = &panel.data else {
            if panel.fetch_error.is_none() {
                body = body.child(line(
                    i18n::t("remote_view.asking_server").to_string(),
                    theme().muted,
                ));
            }
            return root.child(body);
        };
        // Viewers get the history only.
        if self.can_mutate() {
            if let Some(action) = panel.confirming() {
                let send_label = if panel.sending {
                    i18n::t("remote_view.sending").to_string()
                } else {
                    i18n::t_fmt("remote_view.confirm_action", &[("action", action.label())])
                };
                body = body
                    .child(line(confirmation(action, data), theme().warn))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                action_button("remote-confirm", send_label, theme().danger)
                                    .on_click(cx.listener(|this, _, _, cx| this.send_remote(cx))),
                            )
                            .child(
                                action_button(
                                    "remote-cancel",
                                    i18n::t("remote_view.cancel"),
                                    theme().muted,
                                )
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_remote(cx))),
                            ),
                    );
            } else {
                let mut buttons = div().flex().flex_wrap().gap(px(8.0));
                for (action, key) in [
                    (RemoteAction::Restart, "i"),
                    (RemoteAction::ReadInventory, "l"),
                ] {
                    let available = action.availability(data).available;
                    buttons = buttons.child(
                        gated_button(
                            available,
                            format!("remote-ask-{}", action.wire()),
                            format!("{} ({key})", action.label()),
                            theme().text,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_remote(action, cx))),
                    );
                }
                body = body.child(buttons);
            }
            let mut blocked = false;
            for action in [RemoteAction::Restart, RemoteAction::ReadInventory] {
                let availability = action.availability(data);
                if availability.available {
                    continue;
                }
                blocked = true;
                body = body.child(line(
                    format!(
                        "{}: {}",
                        action.label(),
                        block_reason(
                            &availability.code,
                            &availability.message,
                            availability.restart_blocker.as_deref()
                        )
                    ),
                    theme().warn,
                ));
            }
            if blocked && !data.manual_commands.is_empty() {
                body = body.child(line(
                    i18n::t("remote_view.manual_restart_hint").to_string(),
                    theme().muted,
                ));
                for (index, manual) in data.manual_commands.iter().enumerate() {
                    let key = if index == 0 { "c" } else { "x" };
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                line(format!("{}: {}", manual.os, manual.command), theme().text)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                action_button(
                                    format!("remote-copy-{index}"),
                                    i18n::t_fmt("remote_view.copy_key", &[("key", key)]),
                                    theme().accent,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.copy_manual_command(index, cx),
                                )),
                            ),
                    );
                }
            }
        }
        body = body.child(line(
            i18n::t("remote_view.history").to_string(),
            theme().faint,
        ));
        if data.orders.is_empty() {
            body = body.child(line(
                i18n::t("remote_view.no_orders").to_string(),
                theme().muted,
            ));
        }
        for order in &data.orders {
            let color = match order.state.as_str() {
                "requested" | "received" => theme().accent,
                "done" => theme().success,
                "expired" | "not_possible" => theme().danger,
                _ => theme().muted,
            };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .pb(px(4.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(line(requested_line(order), theme().text))
                    .child(line(progress_line(order), color)),
            );
        }
        root.child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(action: &str, state: &str) -> AgentOrder {
        AgentOrder {
            action: action.into(),
            state: state.into(),
            requested_by: "ana".into(),
            requested_at: "2026-05-01T10:00:00Z".into(),
            ..AgentOrder::default()
        }
    }

    #[test]
    fn progress_is_said_in_plain_words_and_done_only_when_the_server_says_so() {
        let requested = progress_line(&order("restart", "requested"));
        assert!(requested.starts_with("Pedido"), "{requested}");
        let mut received = order("restart", "received");
        received.received_at = Some("2026-05-01T10:00:20Z".into());
        let line = progress_line(&received);
        assert!(line.starts_with("Recibido"), "{line}");
        assert!(line.contains("10:00:20") && !line.contains("Listo"));
        let mut done = order("restart", "done");
        done.agent_started_at = Some("2026-05-01T10:00:40Z".into());
        let line = progress_line(&done);
        assert!(
            line.starts_with("Listo") && line.contains("10:00:40"),
            "{line}"
        );
        let mut read = order("read_inventory", "done");
        read.completed_at = Some("2026-05-01T10:01:00Z".into());
        let line = progress_line(&read);
        assert!(
            line.starts_with("Listo") && line.contains("10:01:00"),
            "{line}"
        );
        let line = progress_line(&order("restart", "expired"));
        assert!(
            line.starts_with("Vencido") && line.contains("no lo recogió"),
            "{line}"
        );
        let mut late = order("read_inventory", "expired");
        late.received_at = received.received_at.clone();
        assert!(progress_line(&late).contains("lo recibió"));
        let who = requested_line(&received);
        assert!(
            who.contains("Reiniciar agente")
                && who.contains("ana")
                && who.contains("2026-05-01 10:00:00"),
            "{who}"
        );
        assert!(requested_line(&read).starts_with("Leer bases ahora"));
    }

    #[test]
    fn every_refusal_says_why() {
        for (code, word) in [
            ("agent_offline", "desconectado"),
            ("agent_unsupported", "antiguo"),
            ("inventory_not_supported", "inventario"),
            ("order_pending", "en curso"),
            ("restart_too_soon", "5 minutos"),
            ("agent_revoked", "revocada"),
        ] {
            assert!(block_reason(code, "x", None).contains(word), "{code}");
        }
        assert_eq!(block_reason("other", "server words", None), "server words");
    }

    #[test]
    fn a_refused_restart_shows_the_servers_reason() {
        let why = "the agent could not verify that its service manager would start it again";
        let line = block_reason("restart_not_supported", why, None);
        assert!(
            line.contains(why) && line.contains("volvería a arrancar"),
            "{line}"
        );
        let sent =
            format!("El plano de control devolvió HTTP 409 para /api/agents/1/orders: {why}");
        assert_eq!(block_reason("restart_not_supported", &sent, None), line);
    }

    #[test]
    fn a_structured_restart_blocker_is_localized_without_the_message() {
        assert_eq!(
            block_reason("restart_not_supported", "", Some("not_a_service")),
            "El agente no se ejecuta como servicio, así que no puede reiniciarse solo."
        );
        assert_eq!(
            block_reason("restart_not_supported", "", Some("recovery_not_configured")),
            "El gestor de servicios no volvería a arrancar el agente (recuperación sin configurar o incompleta). Corrígela o reinícialo en el servidor."
        );
        assert_eq!(
            block_reason("restart_not_supported", "", Some("recovery_unverified")),
            "El agente no pudo comprobar que su gestor de servicios lo arrancaría de nuevo. Reinícialo en el servidor."
        );
        // A blocker this console does not know keeps the legacy message parsing.
        let why = "the agent could not verify that its service manager would start it again";
        let legacy = block_reason("restart_not_supported", why, Some("future_blocker"));
        assert!(legacy.contains(why) && legacy.contains("volvería a arrancar"), "{legacy}");
    }

    #[test]
    fn the_newer_final_states_are_said_in_words_and_unknown_ones_neutrally() {
        let line = progress_line(&order("restart", "not_possible"));
        assert!(
            line.starts_with("No fue posible") && line.contains("siguió en marcha"),
            "{line}"
        );
        let line = progress_line(&order("read_inventory", "cancelled"));
        assert!(
            line.starts_with("Cancelado") && line.contains("reinicio"),
            "{line}"
        );
        let line = progress_line(&order("restart", "paused"));
        assert!(
            line.contains("no reconoce") && line.contains("paused"),
            "{line}"
        );
    }

    #[test]
    fn a_restart_says_it_replaces_a_pending_read() {
        let with = |state: &str| AgentOrders {
            orders: vec![order("read_inventory", state)],
            ..AgentOrders::default()
        };
        for state in ["requested", "received"] {
            let text = confirmation(RemoteAction::Restart, &with(state));
            assert!(text.contains("reemplaza la lectura"), "{state}: {text}");
        }
        let text = confirmation(RemoteAction::Restart, &with("done"));
        assert!(!text.contains("reemplaza"), "{text}");
        assert!(text.starts_with("El agente se detendrá"));
    }

    #[test]
    fn a_held_update_says_why_and_what_to_do() {
        let agent = |blocked: &str, target: &str| -> Agent {
            serde_json::from_value(serde_json::json!({
                "id": "1", "instance_id": "a", "version": "1", "status": "", "online": true,
                "update_target": target, "update_blocked": blocked,
            }))
            .unwrap()
        };
        for (code, why, what) in [
            (
                "not_a_service",
                "no se ejecuta como servicio",
                "como servicio",
            ),
            (
                "recovery_not_configured",
                "no lo volvería a arrancar",
                "sc.exe failureflag",
            ),
            (
                "recovery_unverified",
                "no pudo leer",
                "Registros de agentes",
            ),
            ("new_reason", "new_reason", "Registros de agentes"),
        ] {
            let line = update_wait_line(&agent(code, "2.0")).unwrap_or_default();
            assert!(line.contains("v2.0 espera"), "{code}: {line}");
            assert!(line.contains(why) && line.contains(what), "{code}: {line}");
        }
        assert_eq!(update_wait_line(&agent("", "2.0")), None);
    }

    #[test]
    fn support_is_asked_again_until_the_server_has_it() {
        assert!(needs_probe(None));
        assert!(needs_probe(Some(false)));
        assert!(!needs_probe(Some(true)));
    }

    #[test]
    fn panel_keys_need_a_confirmation_before_anything_is_sent() {
        use RemoteAction::*;
        assert_eq!(panel_key("i", false), PanelKey::Ask(Restart));
        assert_eq!(panel_key("l", false), PanelKey::Ask(ReadInventory));
        assert_eq!(panel_key("enter", false), PanelKey::Ignore);
        assert_eq!(panel_key("enter", true), PanelKey::Confirm);
        assert_eq!(panel_key("escape", true), PanelKey::Back);
        assert_eq!(panel_key("r", false), PanelKey::Refresh);
        assert_eq!(panel_key("c", false), PanelKey::Copy(0));
        assert_eq!(panel_key("x", false), PanelKey::Copy(1));
        assert_eq!(panel_key("q", false), PanelKey::Ignore);
    }

    #[test]
    fn an_instance_is_served_by_its_live_agent() {
        let agent = |id: &str, online: bool, revoked: bool| -> Agent {
            serde_json::from_value(serde_json::json!({
                "id": id, "instance_id": "a", "version": "1", "status": "",
                "online": online, "revoked": revoked,
            }))
            .unwrap()
        };
        let agents = [
            agent("gone", true, true),
            agent("off", false, false),
            agent("on", true, false),
        ];
        assert_eq!(
            agent_for_instance(&agents, "a").map(|a| a.id.as_str()),
            Some("on")
        );
        assert_eq!(
            agent_for_instance(&agents[..2], "a").map(|a| a.id.as_str()),
            Some("off")
        );
        assert!(agent_for_instance(&agents, "b").is_none());
    }
}
