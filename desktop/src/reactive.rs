//! Pure reactive-console state: SSE event-to-refresh mapping, toast model,
//! live status, refresh debounce/coalescing and fallback poll decisions.
//! No GPUI types live here.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::Value;

use crate::event_stream::{SseFrame, StreamEvent};
use crate::i18n;

pub const REFRESH_DEBOUNCE_MS: u64 = 250;
pub const TOAST_TTL_MS: u64 = 8_000;
pub const MAX_TOASTS: usize = 4;
pub const LIVE_POLL_INTERVAL_SECS: u64 = 60;
pub const FALLBACK_POLL_INTERVAL_SECS: u64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefreshTarget {
    Dashboard,
    Audit,
    Alarms,
    Agents,
    Backups,
    Integrity,
    Archive,
    Reports,
    Settings,
    Security,
    All,
}

/// Maps an S2 event type to the views/data that need refreshing.
pub fn event_targets(event_type: &str) -> Vec<RefreshTarget> {
    match event_type.trim() {
        "audit.events" => vec![RefreshTarget::Audit, RefreshTarget::Dashboard],
        "incident.opened"
        | "incident.updated"
        | "incident.acknowledged"
        | "incident.closed" => vec![RefreshTarget::Alarms, RefreshTarget::Dashboard],
        "agent.status" => vec![RefreshTarget::Agents, RefreshTarget::Dashboard],
        "backup.started" | "backup.finished" | "backup.failed" => vec![RefreshTarget::Backups],
        "report.generated" => vec![RefreshTarget::Reports],
        "archive.updated" => vec![RefreshTarget::Archive],
        "integrity.seal_created" | "integrity.seal_failed" => vec![RefreshTarget::Integrity],
        "settings.changed" => vec![RefreshTarget::Settings],
        "security.changed" => vec![RefreshTarget::Security],
        "resync" => vec![RefreshTarget::All],
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastSeverity {
    Info,
    Success,
    Warn,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTarget {
    Alarms,
    Agents,
    Settings,
    Reports,
    Integrity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    IncidentOpened,
    IncidentClosed,
    BackupFailed,
    BackupFinished,
    AgentOffline,
    IntegritySealFailed,
    ReportGenerated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastSpec {
    pub kind: ToastKind,
    pub message_key: &'static str,
    pub args: Vec<(String, String)>,
    pub target: ToastTarget,
    pub severity: ToastSeverity,
    pub dedupe_key: String,
}

impl ToastSpec {
    pub fn render(&self) -> String {
        let args: Vec<(&str, &str)> = self
            .args
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        i18n::t_fmt(self.message_key, &args)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventEffect {
    pub targets: Vec<RefreshTarget>,
    pub toast: Option<ToastSpec>,
}

impl EventEffect {
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty() && self.toast.is_none()
    }
}

/// Computes refresh targets and an optional toast for one event frame.
/// Supports both the envelope `{id,type,ts,data}` and a direct payload.
pub fn event_effect(event_type: &str, data: &str) -> EventEffect {
    let parsed: Option<Value> = serde_json::from_str(data.trim()).ok();
    let json_type = parsed
        .as_ref()
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let event_type = if event_type.trim().is_empty() || event_type.trim() == "message" {
        json_type.trim()
    } else {
        event_type.trim()
    };
    let payload = match parsed.as_ref() {
        Some(value) => value.get("data").cloned().unwrap_or_else(|| value.clone()),
        None => Value::Null,
    };
    let targets = event_targets(event_type);
    let toast = toast_for_event(event_type, &payload);
    EventEffect { targets, toast }
}

fn toast_for_event(event_type: &str, payload: &Value) -> Option<ToastSpec> {
    let fallback = || "-".to_string();
    match event_type {
        "incident.opened" | "incident.closed" => {
            let opened = event_type == "incident.opened";
            let rule = payload_str(payload, &["rule_name", "rule_id", "incident_id"])
                .unwrap_or_else(fallback);
            let id = payload_str(payload, &["incident_id"]).unwrap_or_else(|| rule.clone());
            Some(ToastSpec {
                kind: if opened {
                    ToastKind::IncidentOpened
                } else {
                    ToastKind::IncidentClosed
                },
                message_key: if opened {
                    "reactive.toast.incident_opened"
                } else {
                    "reactive.toast.incident_closed"
                },
                args: vec![("rule".to_string(), rule)],
                target: ToastTarget::Alarms,
                severity: if opened {
                    ToastSeverity::Warn
                } else {
                    ToastSeverity::Success
                },
                dedupe_key: format!("{event_type}:{id}"),
            })
        }
        "backup.failed" => {
            let detail = payload_str(payload, &["error", "file", "status"])
                .unwrap_or_else(fallback);
            let key = payload_str(payload, &["file", "status"]).unwrap_or_else(fallback);
            Some(ToastSpec {
                kind: ToastKind::BackupFailed,
                message_key: "reactive.toast.backup_failed",
                args: vec![("detail".to_string(), detail)],
                target: ToastTarget::Settings,
                severity: ToastSeverity::Danger,
                dedupe_key: format!("backup.failed:{key}"),
            })
        }
        "backup.finished" => {
            let detail = payload_str(payload, &["file", "status", "last_run_at"])
                .unwrap_or_else(fallback);
            let key = payload_str(payload, &["file", "status"]).unwrap_or_else(fallback);
            Some(ToastSpec {
                kind: ToastKind::BackupFinished,
                message_key: "reactive.toast.backup_finished",
                args: vec![("detail".to_string(), detail)],
                target: ToastTarget::Settings,
                severity: ToastSeverity::Success,
                dedupe_key: format!("backup.finished:{key}"),
            })
        }
        "agent.status" => {
            let status = payload_str(payload, &["status"])
                .unwrap_or_default()
                .to_ascii_lowercase();
            if status != "offline" && status != "disconnected" {
                return None;
            }
            let agent = payload_str(payload, &["agent_id", "instance_id"])
                .unwrap_or_else(fallback);
            Some(ToastSpec {
                kind: ToastKind::AgentOffline,
                message_key: "reactive.toast.agent_offline",
                args: vec![("agent".to_string(), agent.clone())],
                target: ToastTarget::Agents,
                severity: ToastSeverity::Danger,
                dedupe_key: format!("agent.offline:{agent}"),
            })
        }
        "integrity.seal_failed" => {
            let detail = payload_str(payload, &["error", "instance_id", "hour"])
                .unwrap_or_else(fallback);
            let identity = payload_str(payload, &["instance_id", "hour"])
                .unwrap_or_else(fallback);
            Some(ToastSpec {
                kind: ToastKind::IntegritySealFailed,
                message_key: "reactive.toast.integrity_seal_failed",
                args: vec![("detail".to_string(), detail)],
                target: ToastTarget::Integrity,
                severity: ToastSeverity::Danger,
                dedupe_key: format!("integrity.seal_failed:{identity}"),
            })
        }
        "report.generated" => {
            let detail = payload_str(payload, &["report_id", "schedule_id", "format"])
                .unwrap_or_else(fallback);
            let identity = payload_str(payload, &["report_id", "schedule_id"])
                .unwrap_or_else(fallback);
            Some(ToastSpec {
                kind: ToastKind::ReportGenerated,
                message_key: "reactive.toast.report_generated",
                args: vec![("detail".to_string(), detail)],
                target: ToastTarget::Reports,
                severity: ToastSeverity::Info,
                dedupe_key: format!("report.generated:{identity}"),
            })
        }
        _ => None,
    }
}

pub fn frame_effect(frame: &SseFrame) -> EventEffect {
    event_effect(frame.event_type(), &frame.data)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub spec: ToastSpec,
    pub expires_ms: u64,
}

#[derive(Debug, Default)]
pub struct ToastCenter {
    toasts: Vec<Toast>,
    next_id: u64,
}

impl ToastCenter {
    pub fn push(&mut self, spec: ToastSpec, now_ms: u64) -> u64 {
        let expires_ms = now_ms.saturating_add(TOAST_TTL_MS);
        if let Some(existing) = self
            .toasts
            .iter_mut()
            .find(|toast| toast.spec.dedupe_key == spec.dedupe_key)
        {
            existing.spec = spec;
            existing.expires_ms = expires_ms;
            return existing.id;
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        self.toasts.push(Toast {
            id,
            spec,
            expires_ms,
        });
        if self.toasts.len() > MAX_TOASTS {
            let excess = self.toasts.len() - MAX_TOASTS;
            self.toasts.drain(0..excess);
        }
        id
    }

    pub fn expire(&mut self, now_ms: u64) {
        self.toasts.retain(|toast| toast.expires_ms > now_ms);
    }

    pub fn dismiss(&mut self, id: u64) -> bool {
        if let Some(position) = self.toasts.iter().position(|toast| toast.id == id) {
            self.toasts.remove(position);
            true
        } else {
            false
        }
    }

    pub fn dismiss_all(&mut self) -> usize {
        let count = self.toasts.len();
        self.toasts.clear();
        count
    }

    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    pub fn len(&self) -> usize {
        self.toasts.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreamStatus {
    #[default]
    Idle,
    Connecting,
    Live,
    Reconnecting,
}

impl StreamStatus {
    pub fn label_key(self) -> &'static str {
        match self {
            StreamStatus::Idle => "reactive.stream.idle",
            StreamStatus::Connecting => "reactive.stream.connecting",
            StreamStatus::Live => "reactive.stream.live",
            StreamStatus::Reconnecting => "reactive.stream.reconnecting",
        }
    }

    pub fn is_live(self) -> bool {
        self == StreamStatus::Live
    }

    pub fn apply_event(&mut self, event: &StreamEvent) {
        *self = match event {
            StreamEvent::Connected => StreamStatus::Live,
            StreamEvent::Frame(_) => StreamStatus::Live,
            StreamEvent::Reconnecting { .. } => StreamStatus::Reconnecting,
            StreamEvent::Stopped => StreamStatus::Idle,
        };
    }
}

/// Fallback polling interval: 60s while SSE is live, 15s when disconnected;
/// `None` when auto refresh is off.
pub fn poll_interval(live: bool, auto_refresh: bool) -> Option<Duration> {
    if !auto_refresh {
        return None;
    }
    Some(Duration::from_secs(if live {
        LIVE_POLL_INTERVAL_SECS
    } else {
        FALLBACK_POLL_INTERVAL_SECS
    }))
}

pub fn poll_due(elapsed: Duration, live: bool, auto_refresh: bool) -> bool {
    poll_interval(live, auto_refresh).is_some_and(|interval| elapsed >= interval)
}

#[derive(Debug, Default)]
pub struct RefreshQueue {
    pending: BTreeSet<RefreshTarget>,
    due_ms: Option<u64>,
}

impl RefreshQueue {
    pub fn push(&mut self, targets: impl IntoIterator<Item = RefreshTarget>, now_ms: u64) {
        let incoming: Vec<RefreshTarget> = targets.into_iter().collect();
        if incoming.is_empty() {
            return;
        }
        if incoming.contains(&RefreshTarget::All) {
            if !self.pending.contains(&RefreshTarget::All) {
                self.pending.clear();
                self.pending.insert(RefreshTarget::All);
                self.due_ms = Some(now_ms);
            }
            return;
        }
        if self.pending.contains(&RefreshTarget::All) {
            return;
        }
        for target in incoming {
            self.pending.insert(target);
        }
        self.due_ms = Some(now_ms.saturating_add(REFRESH_DEBOUNCE_MS));
    }

    pub fn take_due(&mut self, now_ms: u64) -> Vec<RefreshTarget> {
        let Some(due) = self.due_ms else {
            return Vec::new();
        };
        if now_ms < due {
            return Vec::new();
        }
        self.due_ms = None;
        let targets = self.pending.iter().copied().collect();
        self.pending.clear();
        targets
    }

    pub fn pending(&self) -> Vec<RefreshTarget> {
        self.pending.iter().copied().collect()
    }

    pub fn due_ms(&self) -> Option<u64> {
        self.due_ms
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.due_ms = None;
    }
}

#[derive(Debug, Default)]
pub struct ReactiveState {
    pub status: StreamStatus,
    pub queue: RefreshQueue,
    pub toasts: ToastCenter,
}

impl ReactiveState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one stream event to status, refresh queue and toasts.
    pub fn on_stream_event(&mut self, event: &StreamEvent, now_ms: u64) -> Option<EventEffect> {
        self.status.apply_event(event);
        let StreamEvent::Frame(frame) = event else {
            return None;
        };
        let effect = frame_effect(frame);
        if !effect.targets.is_empty() {
            self.queue
                .push(effect.targets.iter().copied(), now_ms);
        }
        if let Some(spec) = &effect.toast {
            self.toasts.push(spec.clone(), now_ms);
        }
        Some(effect)
    }

    pub fn take_due_refreshes(&mut self, now_ms: u64) -> Vec<RefreshTarget> {
        self.toasts.expire(now_ms);
        self.queue.take_due(now_ms)
    }

    pub fn dismiss_toast(&mut self, id: u64) -> bool {
        self.toasts.dismiss(id)
    }

    pub fn dismiss_all_toasts(&mut self) -> usize {
        self.toasts.dismiss_all()
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

fn payload_str(payload: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        payload.get(*key).and_then(|value| match value {
            Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event_stream::SseFrame;

    fn frame(event: &str, data: &str) -> SseFrame {
        SseFrame {
            event: Some(event.to_string()),
            data: data.to_string(),
            id: None,
            retry_ms: None,
        }
    }

    #[test]
    fn event_mapping_covers_every_s2_event_and_resync() {
        assert_eq!(
            event_targets("audit.events"),
            vec![RefreshTarget::Audit, RefreshTarget::Dashboard]
        );
        for event in [
            "incident.opened",
            "incident.updated",
            "incident.acknowledged",
            "incident.closed",
        ] {
            assert_eq!(
                event_targets(event),
                vec![RefreshTarget::Alarms, RefreshTarget::Dashboard],
                "{event}"
            );
        }
        assert_eq!(
            event_targets("agent.status"),
            vec![RefreshTarget::Agents, RefreshTarget::Dashboard]
        );
        for event in ["backup.started", "backup.finished", "backup.failed"] {
            assert_eq!(event_targets(event), vec![RefreshTarget::Backups], "{event}");
        }
        assert_eq!(event_targets("report.generated"), vec![RefreshTarget::Reports]);
        assert_eq!(event_targets("archive.updated"), vec![RefreshTarget::Archive]);
        for event in ["integrity.seal_created", "integrity.seal_failed"] {
            assert_eq!(event_targets(event), vec![RefreshTarget::Integrity], "{event}");
        }
        assert_eq!(event_targets("settings.changed"), vec![RefreshTarget::Settings]);
        assert_eq!(event_targets("security.changed"), vec![RefreshTarget::Security]);
        assert_eq!(event_targets("resync"), vec![RefreshTarget::All]);
        assert!(event_targets("ready").is_empty());
        assert!(event_targets("unknown.type").is_empty());
    }

    #[test]
    fn envelope_and_direct_payloads_produce_toasts_with_dedupe_keys_and_targets() {
        let effect = event_effect(
            "incident.opened",
            r#"{"id":3,"type":"incident.opened","ts":"2026-01-01T00:00:00Z","data":{"incident_id":"i1","rule_id":"r1","rule_name":"Rule A","status":"open","event_count":5}}"#,
        );
        assert_eq!(
            effect.targets,
            vec![RefreshTarget::Alarms, RefreshTarget::Dashboard]
        );
        let toast = effect.toast.expect("incident toast");
        assert_eq!(toast.kind, ToastKind::IncidentOpened);
        assert_eq!(toast.target, ToastTarget::Alarms);
        assert_eq!(toast.severity, ToastSeverity::Warn);
        assert_eq!(toast.message_key, "reactive.toast.incident_opened");
        assert!(toast.args.contains(&("rule".to_string(), "Rule A".to_string())));
        assert!(toast.dedupe_key.contains("i1"));

        let closed = event_effect(
            "incident.closed",
            r#"{"incident_id":"i1","rule_id":"r1","rule_name":"Rule A","status":"closed","event_count":5}"#,
        );
        let closed_toast = closed.toast.expect("closed toast");
        assert_eq!(closed_toast.kind, ToastKind::IncidentClosed);
        assert_eq!(closed_toast.severity, ToastSeverity::Success);
        assert_ne!(closed_toast.dedupe_key, toast.dedupe_key);

        let backup = event_effect(
            "backup.failed",
            r#"{"id":4,"type":"backup.failed","data":{"status":"failed","file":"db.bak","error":"disk full","last_run_at":"2026-01-01T00:00:00Z"}}"#,
        );
        assert_eq!(backup.targets, vec![RefreshTarget::Backups]);
        let toast = backup.toast.expect("backup toast");
        assert_eq!(toast.kind, ToastKind::BackupFailed);
        assert_eq!(toast.target, ToastTarget::Settings);
        assert_eq!(toast.severity, ToastSeverity::Danger);
        assert!(toast.args.contains(&("detail".to_string(), "disk full".to_string())));

        let finished = event_effect("backup.finished", r#"{"file":"db.bak","status":"ok"}"#);
        assert_eq!(finished.toast.unwrap().kind, ToastKind::BackupFinished);

        let offline = event_effect(
            "agent.status",
            r#"{"agent_id":"a1","instance_id":"inst1","status":"offline"}"#,
        );
        let toast = offline.toast.expect("agent toast");
        assert_eq!(toast.kind, ToastKind::AgentOffline);
        assert_eq!(toast.target, ToastTarget::Agents);
        assert_eq!(toast.severity, ToastSeverity::Danger);

        let online = event_effect(
            "agent.status",
            r#"{"agent_id":"a1","instance_id":"inst1","status":"online"}"#,
        );
        assert!(online.toast.is_none());
        assert_eq!(
            online.targets,
            vec![RefreshTarget::Agents, RefreshTarget::Dashboard]
        );

        let seal = event_effect(
            "integrity.seal_failed",
            r#"{"instance_id":"inst1","hour":12,"error":"io error"}"#,
        );
        let toast = seal.toast.expect("integrity toast");
        assert_eq!(toast.kind, ToastKind::IntegritySealFailed);
        assert_eq!(toast.target, ToastTarget::Integrity);

        let report = event_effect(
            "report.generated",
            r#"{"schedule_id":"s1","report_id":"r1","format":"pdf"}"#,
        );
        let toast = report.toast.expect("report toast");
        assert_eq!(toast.kind, ToastKind::ReportGenerated);
        assert_eq!(toast.target, ToastTarget::Reports);

        assert!(event_effect("settings.changed", r#"{"scope":"smtp"}"#)
            .toast
            .is_none());
        assert!(event_effect("resync", r#"{"reason":"slow_consumer"}"#)
            .toast
            .is_none());
        assert_eq!(
            frame_effect(&frame(
                "resync",
                r#"{"reason":"last_event_id_expired"}"#
            ))
            .targets,
            vec![RefreshTarget::All]
        );
    }

    #[test]
    fn toast_center_dedupes_expires_dismisses_and_caps() {
        let spec = ToastSpec {
            kind: ToastKind::IncidentOpened,
            message_key: "reactive.toast.incident_opened",
            args: vec![("rule".to_string(), "Rule A".to_string())],
            target: ToastTarget::Alarms,
            severity: ToastSeverity::Warn,
            dedupe_key: "incident.opened:i1".to_string(),
        };
        let mut center = ToastCenter::default();
        assert_eq!(center.push(spec.clone(), 1_000), 1);
        assert_eq!(center.len(), 1);
        assert_eq!(center.toasts()[0].expires_ms, 1_000 + TOAST_TTL_MS);
        assert_eq!(center.push(spec.clone(), 2_000), 1);
        assert_eq!(center.len(), 1);
        assert_eq!(center.toasts()[0].expires_ms, 2_000 + TOAST_TTL_MS);
        center.expire(2_000 + TOAST_TTL_MS - 1);
        assert_eq!(center.len(), 1);
        center.expire(2_000 + TOAST_TTL_MS);
        assert!(center.is_empty());

        for index in 0..(MAX_TOASTS + 2) {
            let mut next = spec.clone();
            next.dedupe_key = format!("key-{index}");
            center.push(next, 5_000 + index as u64);
        }
        assert_eq!(center.len(), MAX_TOASTS);
        let oldest_id = center.toasts()[0].id;
        assert!(center.dismiss(oldest_id));
        assert!(!center.dismiss(oldest_id));
        assert_eq!(center.len(), MAX_TOASTS - 1);
        assert_eq!(center.dismiss_all(), MAX_TOASTS - 1);
        assert!(center.is_empty());
    }

    #[test]
    fn live_status_transitions_and_labels() {
        let mut status = StreamStatus::Idle;
        assert_eq!(status.label_key(), "reactive.stream.idle");
        status.apply_event(&StreamEvent::Connected);
        assert_eq!(status, StreamStatus::Live);
        assert!(status.is_live());
        assert_eq!(status.label_key(), "reactive.stream.live");
        status.apply_event(&StreamEvent::Reconnecting {
            attempt: 1,
            delay_ms: 1_000,
        });
        assert_eq!(status, StreamStatus::Reconnecting);
        assert!(!status.is_live());
        assert_eq!(status.label_key(), "reactive.stream.reconnecting");
        status.apply_event(&StreamEvent::Frame(frame("ready", "{}")));
        assert_eq!(status, StreamStatus::Live);
        status.apply_event(&StreamEvent::Stopped);
        assert_eq!(status, StreamStatus::Idle);
        let mut connecting = StreamStatus::Idle;
        connecting.apply_event(&StreamEvent::Frame(frame("ready", "{}")));
        assert_eq!(connecting, StreamStatus::Live);
        assert_eq!(
            StreamStatus::Connecting.label_key(),
            "reactive.stream.connecting"
        );
    }

    #[test]
    fn refresh_queue_debounces_coalesces_and_resync_is_immediate() {
        let mut queue = RefreshQueue::default();
        queue.push([RefreshTarget::Audit], 0);
        assert_eq!(queue.pending(), vec![RefreshTarget::Audit]);
        assert_eq!(queue.due_ms(), Some(REFRESH_DEBOUNCE_MS));
        assert!(queue.take_due(REFRESH_DEBOUNCE_MS - 1).is_empty());
        queue.push([RefreshTarget::Dashboard], 100);
        assert_eq!(queue.due_ms(), Some(100 + REFRESH_DEBOUNCE_MS));
        assert_eq!(
            queue.pending(),
            vec![RefreshTarget::Dashboard, RefreshTarget::Audit]
        );
        assert!(queue.take_due(REFRESH_DEBOUNCE_MS + 99).is_empty());
        assert_eq!(
            queue.take_due(100 + REFRESH_DEBOUNCE_MS),
            vec![RefreshTarget::Dashboard, RefreshTarget::Audit]
        );
        assert!(queue.pending().is_empty());

        queue.push([RefreshTarget::Audit], 500);
        queue.push([RefreshTarget::All], 510);
        assert_eq!(queue.pending(), vec![RefreshTarget::All]);
        assert_eq!(queue.due_ms(), Some(510));
        assert_eq!(queue.take_due(510), vec![RefreshTarget::All]);

        queue.push([RefreshTarget::Audit], 600);
        queue.clear();
        assert!(queue.pending().is_empty());
        assert_eq!(queue.due_ms(), None);
    }

    #[test]
    fn reactive_state_routes_events_to_queue_toasts_and_due_refreshes() {
        let mut state = ReactiveState::new();
        state.on_stream_event(&StreamEvent::Connected, 0);
        assert_eq!(state.status, StreamStatus::Live);
        let effect = state
            .on_stream_event(
                &StreamEvent::Frame(frame(
                    "incident.opened",
                    r#"{"id":1,"type":"incident.opened","data":{"incident_id":"i1","rule_id":"r1","rule_name":"Rule A"}}"#,
                )),
                100,
            )
            .expect("effect");
        assert!(effect.toast.is_some());
        assert_eq!(state.toasts.len(), 1);
        assert!(state.take_due_refreshes(100).is_empty());
        assert_eq!(
            state.take_due_refreshes(100 + REFRESH_DEBOUNCE_MS),
            vec![RefreshTarget::Dashboard, RefreshTarget::Alarms]
        );
        // Duplicate event dedupes the toast.
        state.on_stream_event(
            &StreamEvent::Frame(frame(
                "incident.opened",
                r#"{"incident_id":"i1","rule_id":"r1","rule_name":"Rule A"}"#,
            )),
            200,
        );
        assert_eq!(state.toasts.len(), 1);
        // Toasts expire on tick.
        let _ = state.take_due_refreshes(200 + TOAST_TTL_MS);
        assert!(state.toasts.is_empty());
        state.reset();
        assert_eq!(state.status, StreamStatus::Idle);
        assert!(state.toasts.is_empty());
    }

    #[test]
    fn fallback_poll_interval_slows_while_live_and_respects_auto_refresh() {
        assert_eq!(
            poll_interval(true, true),
            Some(Duration::from_secs(LIVE_POLL_INTERVAL_SECS))
        );
        assert_eq!(
            poll_interval(false, true),
            Some(Duration::from_secs(FALLBACK_POLL_INTERVAL_SECS))
        );
        assert_eq!(poll_interval(true, false), None);
        assert_eq!(poll_interval(false, false), None);
        assert!(!poll_due(Duration::from_secs(59), true, true));
        assert!(poll_due(Duration::from_secs(60), true, true));
        assert!(poll_due(Duration::from_secs(15), false, true));
        assert!(!poll_due(Duration::from_secs(60), true, false));
    }
}
