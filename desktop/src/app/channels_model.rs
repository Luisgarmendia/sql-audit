//! Notification channels, delivery history and audit-health channel choice:
//! API shapes, request builders, form validation and the pure state behind
//! the Ajustes sections. No GPUI types live here (see `channels_view.rs`).
//!
//! A channel URL carries a secret token: it is write-only. It is never kept
//! after a save, never shown (only "configurada · host") and never echoed in a
//! validation message.

use std::collections::HashMap;

use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};

use crate::api;
use crate::i18n;
use crate::inputs::{KeyOutcome, MiniField, MiniForm};

pub const KINDS: [&str; 4] = ["email", "webhook", "slack", "teams"];
pub const STATUSES: [&str; 3] = ["sent", "failed", "suppressed"];
pub const SOURCES: [&str; 3] = ["alarm", "health", "test"];
pub const DELIVERIES_PAGE: usize = 20;
pub const RECENT_DELIVERIES: usize = 100;
pub const MAX_RECIPIENTS: usize = 50;
pub const MAX_HEALTH_CHANNELS: usize = 50;
const MAX_NAME_CHARS: usize = 100;
const MAX_URL_CHARS: usize = 2048;

pub const CHANNELS_PATH: &str = "/api/notification-channels";
pub const HEALTH_PATH: &str = "/api/settings/health";

fn nullable<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

pub fn kind_label(kind: &str) -> &str {
    match kind {
        "email" => "Email",
        "webhook" => "Webhook",
        "slack" => "Slack",
        "teams" => "Teams",
        other => other,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Channel {
    pub id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "nullable")]
    pub kind: String,
    #[serde(default, deserialize_with = "nullable")]
    pub recipients: Vec<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub url_host: String,
    #[serde(default, deserialize_with = "nullable")]
    pub url_set: bool,
    #[serde(default, deserialize_with = "nullable")]
    pub enabled: bool,
}

impl Channel {
    /// What the list shows as destination. The URL itself is never known.
    pub fn target_label(&self) -> String {
        if self.kind == "email" {
            return if self.recipients.is_empty() {
                i18n::t("channels_model.no_recipients").to_string()
            } else {
                self.recipients.join(", ")
            };
        }
        match (self.url_set, self.url_host.trim()) {
            (false, _) => i18n::t("channels_model.no_url").to_string(),
            (true, "") => i18n::t("channels_model.configured").to_string(),
            (true, host) => i18n::t_fmt("channels_model.configured_host", &[("host", host)]),
        }
    }
}

pub fn parse_channels(body: &[u8]) -> Result<Vec<Channel>, String> {
    serde_json::from_slice::<Option<Vec<Channel>>>(body)
        .map(Option::unwrap_or_default)
        .map_err(|err| {
            i18n::t_fmt(
                "channels_model.invalid_channels_response",
                &[("err", &err.to_string())],
            )
        })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Delivery {
    pub id: String,
    #[serde(default)]
    pub channel_id: Option<String>,
    #[serde(default)]
    pub channel_name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub source: String,
    #[serde(default, deserialize_with = "nullable")]
    #[allow(dead_code)]
    pub source_id: String,
    #[serde(default, deserialize_with = "nullable")]
    pub status: String,
    #[serde(default, deserialize_with = "nullable")]
    pub category: String,
    #[serde(default, deserialize_with = "nullable")]
    pub message: String,
    #[serde(default, deserialize_with = "nullable")]
    pub attempts: i64,
    #[serde(default, deserialize_with = "nullable")]
    pub created_at: String,
}

impl Delivery {
    pub fn status_label(&self) -> &str {
        match self.status.as_str() {
            "sent" => i18n::t("channels_model.status_sent"),
            "failed" => i18n::t("channels_model.status_failed"),
            "suppressed" => i18n::t("channels_model.status_suppressed"),
            other => other,
        }
    }

    pub fn source_label(&self) -> &str {
        match self.source.as_str() {
            "alarm" => i18n::t("channels_model.source_alarm"),
            "health" => i18n::t("channels_model.source_health"),
            "test" => i18n::t("channels_model.source_test"),
            other => other,
        }
    }

    pub fn channel_label(&self) -> &str {
        match self.channel_name.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => name,
            None => i18n::t("channels_model.channel_deleted"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct DeliveryPage {
    #[serde(default, deserialize_with = "nullable")]
    pub items: Vec<Delivery>,
    #[serde(default)]
    pub total: i64,
}

pub fn parse_deliveries(body: &[u8]) -> Result<DeliveryPage, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "channels_model.invalid_deliveries_response",
            &[("err", &err.to_string())],
        )
    })
}

/// Newest delivery of each channel; `items` come newest first.
pub fn last_delivery_by_channel(items: &[Delivery]) -> HashMap<&str, &Delivery> {
    let mut last = HashMap::new();
    for item in items {
        if let Some(id) = item.channel_id.as_deref() {
            last.entry(id).or_insert(item);
        }
    }
    last
}

pub fn last_status_label(delivery: Option<&Delivery>) -> &str {
    delivery.map_or(i18n::t("channels_model.no_deliveries"), Delivery::status_label)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub status: String,
    pub category: String,
    pub message: String,
}

impl TestResult {
    /// One-line outcome of "Probar" and whether it succeeded.
    pub fn line(&self, name: &str) -> (String, bool) {
        match self.status.as_str() {
            "sent" => (i18n::t_fmt("channels_model.test_sent", &[("name", name)]), true),
            "failed" => {
                let detail = if self.message.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", self.message)
                };
                (
                    i18n::t_fmt(
                        "channels_model.test_failed",
                        &[
                            ("name", name),
                            ("category", &self.category),
                            ("detail", &detail),
                        ],
                    ),
                    false,
                )
            }
            other => (
                i18n::t_fmt(
                    "channels_model.test_unknown",
                    &[("name", name), ("other", other)],
                ),
                false,
            ),
        }
    }
}

pub fn parse_test_result(body: &[u8]) -> Result<TestResult, String> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default, deserialize_with = "nullable")]
        status: String,
        #[serde(default, deserialize_with = "nullable")]
        category: String,
        #[serde(default, deserialize_with = "nullable")]
        message: String,
    }
    let raw: Raw = serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "channels_model.invalid_test_response",
            &[("err", &err.to_string())],
        )
    })?;
    Ok(TestResult {
        status: raw.status,
        category: raw.category,
        message: raw.message,
    })
}

// ---- delivery history filters and paging ----------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryFilter {
    pub status: Option<String>,
    pub source: Option<String>,
    pub channel_id: Option<String>,
}

pub fn deliveries_path(filter: &DeliveryFilter, offset: usize) -> String {
    let mut path = format!("/api/notification-deliveries?limit={DELIVERIES_PAGE}&offset={offset}");
    for (key, value) in [
        ("status", &filter.status),
        ("source", &filter.source),
        ("channel_id", &filter.channel_id),
    ] {
        if let Some(value) = value {
            path.push_str(&format!("&{key}={}", api::encode_query_value(value)));
        }
    }
    path
}

pub fn recent_deliveries_path() -> String {
    format!("/api/notification-deliveries?limit={RECENT_DELIVERIES}")
}

/// Next filter value: all → each option in order → all.
pub fn cycle_option(current: Option<&str>, options: &[&str]) -> Option<String> {
    let next = match current.and_then(|c| options.iter().position(|o| *o == c)) {
        Some(index) => index + 1,
        None => 0,
    };
    options.get(next).map(|option| option.to_string())
}

pub fn cycle_channel(current: Option<&str>, channels: &[Channel]) -> Option<String> {
    let next = match current.and_then(|c| channels.iter().position(|ch| ch.id == c)) {
        Some(index) => index + 1,
        None => 0,
    };
    channels.get(next).map(|channel| channel.id.clone())
}

pub fn filter_channel_label<'a>(channels: &'a [Channel], id: Option<&str>) -> &'a str {
    match id {
        None => i18n::t("channels_model.all"),
        Some(id) => channels
            .iter()
            .find(|channel| channel.id == id)
            .map_or(i18n::t("channels_model.channel_deleted_short"), |channel| {
                channel.name.as_str()
            }),
    }
}

pub fn next_offset(offset: usize, total: i64) -> Option<usize> {
    let next = offset + DELIVERIES_PAGE;
    ((next as i64) < total).then_some(next)
}

pub fn prev_offset(offset: usize) -> Option<usize> {
    (offset > 0).then(|| offset.saturating_sub(DELIVERIES_PAGE))
}

pub fn page_label(offset: usize, shown: usize, total: i64) -> String {
    if shown == 0 || total <= 0 {
        return i18n::t("channels_model.no_deliveries").to_string();
    }
    i18n::t_fmt(
        "channels_model.page_label",
        &[
            ("from", &(offset + 1).to_string()),
            ("to", &(offset + shown).to_string()),
            ("total", &total.to_string()),
        ],
    )
}

// ---- channel form ----------------------------------------------------------

pub const NAME: usize = 0;
pub const KIND: usize = 1;
pub const RECIPIENTS: usize = 2;
pub const URL: usize = 3;

/// Label of the channel form field at `index`, resolved at render time.
pub fn field_label(index: usize) -> &'static str {
    match index {
        NAME => i18n::t("channels_model.field_name"),
        KIND => i18n::t("channels_model.field_kind"),
        RECIPIENTS => i18n::t("channels_model.field_recipients"),
        URL => "URL",
        _ => "",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormKey {
    Ignored,
    Changed,
    Save,
    Cancel,
}

pub struct ChannelForm {
    pub form: MiniForm,
    /// The channel being edited; `None` when creating.
    pub editing: Option<Channel>,
    pub busy: bool,
    pub error: Option<String>,
}

impl ChannelForm {
    pub fn new_channel() -> Self {
        Self::build(None)
    }

    pub fn edit(channel: &Channel) -> Self {
        let mut form = Self::build(Some(channel.clone()));
        form.form.fields[NAME].set_value(channel.name.clone());
        form.form.fields[KIND].value = if KINDS.contains(&channel.kind.as_str()) {
            channel.kind.clone()
        } else {
            KINDS[0].to_string()
        };
        form.form.fields[RECIPIENTS].set_value(channel.recipients.join(", "));
        form
    }

    fn build(editing: Option<Channel>) -> Self {
        Self {
            form: MiniForm::new(vec![
                MiniField::text(field_label(NAME), ""),
                MiniField::choice(
                    field_label(KIND),
                    KINDS[0],
                    KINDS.iter().map(|kind| kind.to_string()).collect(),
                ),
                MiniField::text(field_label(RECIPIENTS), ""),
                MiniField::text(field_label(URL), "").secret(),
            ]),
            editing,
            busy: false,
            error: None,
        }
    }

    pub fn kind(&self) -> &str {
        self.form.value(KIND)
    }

    pub fn is_visible(&self, index: usize) -> bool {
        match index {
            RECIPIENTS => self.kind() == "email",
            URL => self.kind() != "email",
            _ => true,
        }
    }

    /// Placeholder of the URL box: an existing URL is never shown.
    pub fn url_placeholder(&self) -> String {
        match &self.editing {
            Some(channel) if channel.url_set && channel.kind == self.kind() => i18n::t_fmt(
                "channels_model.url_keep_placeholder",
                &[("target", &channel.target_label())],
            ),
            _ => "https://…".to_string(),
        }
    }

    pub fn edited(&mut self) {
        self.error = None;
    }

    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        paste: impl FnOnce() -> Option<String>,
    ) -> FormKey {
        if self.busy {
            return FormKey::Ignored;
        }
        match self.form.handle_key(key, shift, primary, alt, paste) {
            KeyOutcome::Ignored => FormKey::Ignored,
            KeyOutcome::Cancel => FormKey::Cancel,
            KeyOutcome::Submit => FormKey::Save,
            KeyOutcome::Edited => {
                self.error = None;
                FormKey::Changed
            }
            KeyOutcome::Moved => {
                let delta = if key == "up" || (key == "tab" && shift) {
                    -1
                } else {
                    1
                };
                for _ in 0..self.form.fields.len() {
                    if self.is_visible(self.form.active) {
                        break;
                    }
                    self.form.move_active(delta);
                }
                FormKey::Changed
            }
        }
    }

    /// Validates the form and builds the POST / PUT body.
    pub fn body(&self) -> Result<Value, String> {
        let name = self.form.value(NAME).trim();
        if name.is_empty() {
            return Err(i18n::t("channels_model.name_required").to_string());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(i18n::t("channels_model.name_too_long").to_string());
        }
        let kind = self.kind();
        if kind == "email" {
            let recipients = parse_recipients(self.form.value(RECIPIENTS))?;
            return Ok(json!({"name": name, "type": kind, "recipients": recipients}));
        }
        let url = self.form.value(URL).trim();
        if url.is_empty() {
            return match &self.editing {
                Some(channel) if channel.kind == kind && channel.url_set => {
                    Ok(json!({"name": name, "type": kind}))
                }
                Some(channel) if channel.kind != "email" && channel.kind != kind => {
                    Err(i18n::t("channels_model.kind_change_needs_url").to_string())
                }
                _ => Err(i18n::t("channels_model.url_required").to_string()),
            };
        }
        validate_url(url)?;
        Ok(json!({"name": name, "type": kind, "url": url}))
    }
}

fn parse_recipients(raw: &str) -> Result<Vec<String>, String> {
    let mut list: Vec<String> = Vec::new();
    for part in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if !part.is_empty() && !list.iter().any(|known| known == part) {
            list.push(part.to_string());
        }
    }
    if list.is_empty() {
        return Err(i18n::t("channels_model.recipient_required").to_string());
    }
    if list.len() > MAX_RECIPIENTS {
        return Err(i18n::t("channels_model.too_many_recipients").to_string());
    }
    if let Some(bad) = list.iter().find(|addr| !api::valid_email_address(addr)) {
        return Err(i18n::t_fmt(
            "channels_model.invalid_recipient",
            &[("recipient", bad)],
        ));
    }
    Ok(list)
}

/// The messages never include the URL: it holds a secret token.
fn validate_url(url: &str) -> Result<(), String> {
    if url.chars().count() > MAX_URL_CHARS {
        return Err(i18n::t("channels_model.url_too_long").to_string());
    }
    let invalid = || i18n::t("channels_model.url_invalid").to_string();
    let lower = url.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url["https://".len()..]
    } else if lower.starts_with("http://") {
        &url["http://".len()..]
    } else {
        return Err(invalid());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    if host.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

// ---- audit health channels ------------------------------------------------

pub fn toggle_id(ids: &mut Vec<String>, id: &str) {
    match ids.iter().position(|known| known == id) {
        Some(position) => {
            ids.remove(position);
        }
        None => ids.push(id.to_string()),
    }
}

pub fn health_body(ids: &[String]) -> Result<Value, String> {
    if ids.len() > MAX_HEALTH_CHANNELS {
        return Err(i18n::t("channels_model.too_many_health_channels").to_string());
    }
    Ok(json!({ "channel_ids": ids }))
}

pub fn parse_health(body: &[u8]) -> Result<Vec<String>, String> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default, deserialize_with = "nullable")]
        channel_ids: Vec<String>,
    }
    serde_json::from_slice::<Raw>(body)
        .map(|raw| raw.channel_ids)
        .map_err(|err| {
            i18n::t_fmt(
                "channels_model.invalid_health_response",
                &[("err", &err.to_string())],
            )
        })
}

// ---- channel choice of the alarm rule form --------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelOption {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// `None` while only the rule itself knows the channel.
    pub enabled: Option<bool>,
}

/// Channels a rule can pick: the loaded ones plus the ones the rule already
/// has (so they stay visible and kept when the list could not be loaded).
pub fn channel_options(loaded: &[Channel], existing: &[api::ChannelRef]) -> Vec<ChannelOption> {
    let mut options: Vec<ChannelOption> = loaded
        .iter()
        .map(|channel| ChannelOption {
            id: channel.id.clone(),
            name: channel.name.clone(),
            kind: channel.kind.clone(),
            enabled: Some(channel.enabled),
        })
        .collect();
    for channel in existing {
        if !options.iter().any(|option| option.id == channel.id) {
            options.push(ChannelOption {
                id: channel.id.clone(),
                name: channel.name.clone(),
                kind: channel.kind.clone(),
                enabled: None,
            });
        }
    }
    options.sort_by_key(|option| option.name.to_lowercase());
    options
}

// ---- state ----------------------------------------------------------------

pub type LoadResult = Result<(Vec<Channel>, Vec<Delivery>), String>;

#[derive(Default)]
pub struct ChannelsState {
    pub items: Option<Vec<Channel>>,
    pub recent: Vec<Delivery>,
    pub load_error: Option<String>,
    pub loading: bool,
    generation: u64,
    pub form: Option<ChannelForm>,
    /// Keyboard focus is in the channel form.
    pub focused: bool,
    pub message: Option<(String, bool)>,
    pub busy_id: Option<String>,
    pub confirm_delete: Option<String>,
    pub deliveries: Option<DeliveryPage>,
    pub filter: DeliveryFilter,
    pub offset: usize,
    pub deliveries_loading: bool,
    pub deliveries_error: Option<String>,
    pub deliveries_generation: u64,
    pub health_saved: Vec<String>,
    pub health_draft: Vec<String>,
    pub health_loaded: bool,
    pub health_saving: bool,
    pub health_message: Option<(String, bool)>,
    pub health_error: Option<String>,
}

impl ChannelsState {
    pub fn start_load(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.generation
    }

    pub fn finish_load(&mut self, generation: u64, result: LoadResult) {
        if generation != self.generation {
            return;
        }
        self.loading = false;
        match result {
            Ok((items, recent)) => {
                self.items = Some(items);
                self.recent = recent;
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(error),
        }
    }

    pub fn channels(&self) -> &[Channel] {
        self.items.as_deref().unwrap_or(&[])
    }

    pub fn last_status(&self, id: &str) -> &str {
        last_status_label(last_delivery_by_channel(&self.recent).get(id).copied())
    }

    /// First call asks for confirmation; the second one on the same channel
    /// returns the id to delete.
    pub fn ask_delete(&mut self, id: &str) -> Option<String> {
        if self.confirm_delete.as_deref() == Some(id) {
            self.confirm_delete = None;
            return Some(id.to_string());
        }
        self.confirm_delete = Some(id.to_string());
        None
    }

    pub fn start_deliveries(&mut self) -> u64 {
        self.deliveries_generation = self.deliveries_generation.wrapping_add(1);
        self.deliveries_loading = true;
        self.deliveries_generation
    }

    pub fn finish_deliveries(&mut self, generation: u64, result: Result<DeliveryPage, String>) {
        if generation != self.deliveries_generation {
            return;
        }
        self.deliveries_loading = false;
        match result {
            Ok(page) => {
                self.deliveries = Some(page);
                self.deliveries_error = None;
            }
            Err(error) => self.deliveries_error = Some(error),
        }
    }

    pub fn health_dirty(&self) -> bool {
        self.health_saved != self.health_draft
    }

    /// Adopts the stored choice; unsaved edits are kept.
    pub fn apply_health(&mut self, ids: Vec<String>) {
        let dirty = self.health_dirty();
        self.health_saved = ids;
        if !dirty {
            self.health_draft = self.health_saved.clone();
        }
        self.health_loaded = true;
        self.health_error = None;
    }

    pub fn toggle_health(&mut self, id: &str) {
        toggle_id(&mut self.health_draft, id);
        self.health_message = None;
    }

    /// Closes the form and gives the keyboard back.
    pub fn close_form(&mut self) {
        self.form = None;
        self.focused = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CHANNELS: &str = r#"[
        {"id":"c1","name":"Ops Slack","type":"slack","recipients":null,"url_host":"hooks.slack.com","url_set":true,"enabled":true,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"},
        {"id":"c2","name":"DBA mail","type":"email","recipients":["a@x.com","b@x.com"],"url_host":"","url_set":false,"enabled":false,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"},
        {"id":"c3","name":"Teams","type":"teams","recipients":[],"url_host":"","url_set":true,"enabled":true},
        {"id":"c4","name":"Hook","type":"webhook","url_host":"","url_set":false,"enabled":true}
    ]"#;

    fn channels() -> Vec<Channel> {
        parse_channels(CHANNELS.as_bytes()).unwrap()
    }

    fn delivery(id: &str, channel: Option<&str>, status: &str) -> Delivery {
        Delivery {
            id: id.into(),
            channel_id: channel.map(str::to_string),
            channel_name: channel.map(|c| format!("name-{c}")),
            source: "alarm".into(),
            source_id: "i1".into(),
            status: status.into(),
            category: "ok".into(),
            message: String::new(),
            attempts: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn channels_parse_and_the_url_is_only_ever_shown_as_configured_with_its_host() {
        let list = channels();
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].kind, "slack");
        assert_eq!(list[0].target_label(), "configurada · hooks.slack.com");
        assert_eq!(list[1].target_label(), "a@x.com, b@x.com");
        assert_eq!(list[2].target_label(), "configurada");
        assert_eq!(list[3].target_label(), "sin URL");
        assert!(!list[1].enabled);
        assert_eq!(kind_label("email"), "Email");
        assert_eq!(kind_label("teams"), "Teams");
        assert_eq!(kind_label("sms"), "sms");
        let err = parse_channels(b"nope").unwrap_err();
        assert!(err.starts_with("Respuesta de canales no válida: "), "{err}");
        assert!(parse_channels(b"null").unwrap().is_empty());
    }

    #[test]
    fn deliveries_parse_with_deleted_channels_and_label_their_state() {
        let page = parse_deliveries(
            br#"{"items":[
            {"id":"d1","channel_id":"c1","channel_name":"Ops","source":"alarm","source_id":"i1","status":"failed","category":"network","message":"sin red","attempts":3,"created_at":"2026-01-01T00:00:00Z"},
            {"id":"d2","channel_id":null,"channel_name":null,"source":"test","source_id":"c9","status":"suppressed","category":"","message":"","attempts":0,"created_at":"2026-01-01T00:00:00Z"}],"total":7}"#,
        )
        .unwrap();
        assert_eq!(page.total, 7);
        assert_eq!(page.items[0].status_label(), "fallido");
        assert_eq!(page.items[0].source_label(), "alarma");
        assert_eq!(page.items[0].channel_label(), "Ops");
        assert_eq!(page.items[1].status_label(), "suprimido");
        assert_eq!(page.items[1].source_label(), "prueba");
        assert_eq!(page.items[1].channel_label(), "(canal eliminado)");
        assert_eq!(delivery("x", None, "sent").status_label(), "enviado");
        assert_eq!(delivery("x", None, "sent").source_label(), "alarma");
        let empty = parse_deliveries(br#"{"items":null,"total":0}"#).unwrap();
        assert!(empty.items.is_empty());
        let err = parse_deliveries(b"nope").unwrap_err();
        assert!(err.starts_with("Respuesta de envíos no válida: "), "{err}");
    }

    #[test]
    fn last_delivery_per_channel_is_the_newest_one() {
        // Newest first, as the API returns them.
        let items = vec![
            delivery("d1", Some("c1"), "failed"),
            delivery("d2", Some("c2"), "sent"),
            delivery("d3", Some("c1"), "sent"),
            delivery("d4", None, "failed"),
        ];
        let last = last_delivery_by_channel(&items);
        assert_eq!(last.len(), 2);
        assert_eq!(last["c1"].status, "failed");
        assert_eq!(last["c2"].status, "sent");
        assert_eq!(last_status_label(last.get("c1").copied()), "fallido");
        assert_eq!(last_status_label(last.get("c9").copied()), "sin envíos");
    }

    #[test]
    fn test_result_is_reported_per_channel_without_trusting_unknown_status() {
        let sent =
            parse_test_result(br#"{"status":"sent","category":"ok","message":"Enviado"}"#).unwrap();
        assert_eq!(sent.line("Ops"), ("«Ops»: enviado".to_string(), true));
        let failed = parse_test_result(
            r#"{"status":"failed","category":"http_4xx","message":"El destino rechazó el mensaje"}"#.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            failed.line("Ops"),
            (
                "«Ops»: falló (http_4xx) — El destino rechazó el mensaje".to_string(),
                false
            )
        );
        let odd = parse_test_result(br#"{"status":"???","category":"","message":""}"#).unwrap();
        assert!(!odd.line("Ops").1);
        assert!(parse_test_result(b"x")
            .unwrap_err()
            .starts_with("Respuesta de prueba no válida: "));
    }

    #[test]
    fn delivery_path_carries_filters_and_paging() {
        let none = DeliveryFilter::default();
        assert_eq!(
            deliveries_path(&none, 0),
            "/api/notification-deliveries?limit=20&offset=0"
        );
        let filter = DeliveryFilter {
            status: Some("failed".into()),
            source: Some("health".into()),
            channel_id: Some("c 1&x".into()),
        };
        assert_eq!(
            deliveries_path(&filter, 40),
            "/api/notification-deliveries?limit=20&offset=40&status=failed&source=health&channel_id=c%201%26x"
        );
        assert_eq!(next_offset(0, 53), Some(20));
        assert_eq!(next_offset(40, 53), None);
        assert_eq!(next_offset(0, 20), None);
        assert_eq!(prev_offset(40), Some(20));
        assert_eq!(prev_offset(10), Some(0));
        assert_eq!(prev_offset(0), None);
        assert_eq!(page_label(0, 20, 53), "1–20 de 53");
        assert_eq!(page_label(40, 13, 53), "41–53 de 53");
        assert_eq!(page_label(0, 0, 0), "sin envíos");
    }

    #[test]
    fn filters_cycle_through_every_value_and_back_to_all() {
        let mut current: Option<String> = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            current = cycle_option(current.as_deref(), &STATUSES);
            seen.push(current.clone());
        }
        assert_eq!(
            seen,
            vec![
                Some("sent".to_string()),
                Some("failed".to_string()),
                Some("suppressed".to_string()),
                None
            ]
        );
        // A value that no longer exists falls back to the first one.
        assert_eq!(
            cycle_option(Some("gone"), &SOURCES),
            Some("alarm".to_string())
        );
        let list = channels();
        assert_eq!(cycle_channel(None, &list), Some("c1".to_string()));
        assert_eq!(cycle_channel(Some("c4"), &list), None);
        assert_eq!(cycle_channel(None, &[]), None);
        assert_eq!(filter_channel_label(&list, Some("c2")), "DBA mail");
        assert_eq!(filter_channel_label(&list, Some("zz")), "canal eliminado");
        assert_eq!(filter_channel_label(&list, None), "todos");
    }

    fn type_into(form: &mut ChannelForm, index: usize, text: &str) {
        form.form.fields[index].editor().insert(text);
    }

    #[test]
    fn email_form_builds_a_recipient_list_and_never_sends_a_url() {
        let mut form = ChannelForm::new_channel();
        type_into(&mut form, NAME, "  DBA mail ");
        type_into(&mut form, RECIPIENTS, "a@x.com, b@x.com;  a@x.com");
        assert_eq!(
            form.body().unwrap(),
            json!({"name":"DBA mail","type":"email","recipients":["a@x.com","b@x.com"]})
        );
        type_into(&mut form, URL, "https://ignored.example");
        assert!(form.body().unwrap().get("url").is_none());
        assert_eq!(form.kind(), "email");
    }

    #[test]
    fn email_form_rejects_empty_invalid_and_too_many_recipients() {
        let mut form = ChannelForm::new_channel();
        type_into(&mut form, NAME, "Mail");
        assert_eq!(form.body().unwrap_err(), "Indica al menos un destinatario");
        type_into(&mut form, RECIPIENTS, "a@x.com, nope");
        assert_eq!(form.body().unwrap_err(), "Destinatario no válido: nope");
        let many: Vec<String> = (0..=MAX_RECIPIENTS)
            .map(|n| format!("u{n}@x.com"))
            .collect();
        form.form.fields[RECIPIENTS].set_value(many.join(","));
        assert_eq!(
            form.body().unwrap_err(),
            "Un canal admite como máximo 50 destinatarios"
        );
    }

    #[test]
    fn name_is_required_and_bounded() {
        let mut form = ChannelForm::new_channel();
        type_into(&mut form, RECIPIENTS, "a@x.com");
        assert_eq!(form.body().unwrap_err(), "El nombre es obligatorio");
        form.form.fields[NAME].set_value("x".repeat(101));
        assert_eq!(
            form.body().unwrap_err(),
            "El nombre admite como máximo 100 caracteres"
        );
        form.form.fields[NAME].set_value("x".repeat(100));
        assert!(form.body().is_ok());
    }

    #[test]
    fn url_channels_validate_scheme_host_and_length_without_echoing_the_url() {
        for kind in ["webhook", "slack", "teams"] {
            let mut form = ChannelForm::new_channel();
            type_into(&mut form, NAME, "Hook");
            form.form.fields[KIND].value = kind.into();
            assert_eq!(form.body().unwrap_err(), "La URL es obligatoria");
            for bad in [
                "hooks.slack.com/x",
                "ftp://h/x",
                "https://",
                "https:///path",
                "http://:80/x",
            ] {
                form.form.fields[URL].set_value(bad);
                let err = form.body().unwrap_err();
                assert_eq!(
                    err,
                    "La URL debe empezar por http:// o https:// e incluir el servidor"
                );
            }
            form.form.fields[URL].set_value("ftp://h.example/T0KEN-secret");
            assert!(!form.body().unwrap_err().contains("T0KEN"));
            form.form.fields[URL].set_value(format!("https://h.example/{}", "a".repeat(2048)));
            assert_eq!(
                form.body().unwrap_err(),
                "La URL admite como máximo 2048 caracteres"
            );
            form.form.fields[URL]
                .set_value("  HTTPS://user@hooks.example:8443/services/T/B/X?x=1 ");
            assert_eq!(
                form.body().unwrap(),
                json!({"name":"Hook","type":kind,"url":"HTTPS://user@hooks.example:8443/services/T/B/X?x=1"})
            );
            assert!(form.body().unwrap().get("recipients").is_none());
        }
    }

    #[test]
    fn editing_keeps_the_stored_url_unless_the_type_changes() {
        let list = channels();
        // Same type, empty URL: omitted so the server keeps the sealed one.
        let mut form = ChannelForm::edit(&list[0]);
        assert_eq!(form.form.value(NAME), "Ops Slack");
        assert_eq!(form.kind(), "slack");
        assert_eq!(form.form.value(URL), "");
        assert_eq!(
            form.body().unwrap(),
            json!({"name":"Ops Slack","type":"slack"})
        );
        // A new URL replaces it.
        type_into(&mut form, URL, "https://hooks.slack.com/services/N");
        assert_eq!(
            form.body().unwrap()["url"],
            "https://hooks.slack.com/services/N"
        );
        // Changing the type of a URL channel needs a new URL.
        let mut form = ChannelForm::edit(&list[0]);
        form.form.fields[KIND].value = "teams".into();
        assert_eq!(
            form.body().unwrap_err(),
            "Cambiar el tipo de canal exige indicar la URL nueva"
        );
        // An email channel turned into a webhook has no URL yet.
        let mut form = ChannelForm::edit(&list[1]);
        assert_eq!(form.form.value(RECIPIENTS), "a@x.com, b@x.com");
        form.form.fields[KIND].value = "webhook".into();
        assert_eq!(form.body().unwrap_err(), "La URL es obligatoria");
        // A URL channel without a stored URL also needs one.
        let form = ChannelForm::edit(&list[3]);
        assert_eq!(form.body().unwrap_err(), "La URL es obligatoria");
        // The URL box starts empty and masked: the secret is never shown.
        assert!(ChannelForm::edit(&list[0]).form.fields[URL].opts.secret);
    }

    #[test]
    fn form_navigation_skips_the_fields_of_the_other_type() {
        let mut form = ChannelForm::new_channel();
        let press =
            |form: &mut ChannelForm, key: &str| form.handle_key(key, false, false, false, || None);
        assert!(!form.is_visible(URL) && form.is_visible(RECIPIENTS));
        assert_eq!(press(&mut form, "tab"), FormKey::Changed);
        assert_eq!(form.form.active, KIND);
        assert_eq!(press(&mut form, "tab"), FormKey::Changed);
        assert_eq!(form.form.active, RECIPIENTS);
        // Wraps over the hidden URL field.
        assert_eq!(press(&mut form, "tab"), FormKey::Changed);
        assert_eq!(form.form.active, NAME);
        // Choosing a URL type swaps the visible fields.
        form.form.set_active(KIND);
        assert_eq!(press(&mut form, "right"), FormKey::Changed);
        assert_eq!(form.kind(), "webhook");
        assert!(form.is_visible(URL) && !form.is_visible(RECIPIENTS));
        press(&mut form, "tab");
        assert_eq!(form.form.active, URL);
        press(&mut form, "tab");
        assert_eq!(form.form.active, NAME);
        press(&mut form, "up");
        assert_eq!(form.form.active, URL);
        assert_eq!(press(&mut form, "enter"), FormKey::Save);
        assert_eq!(press(&mut form, "escape"), FormKey::Cancel);
        form.busy = true;
        assert_eq!(press(&mut form, "enter"), FormKey::Ignored);
    }

    #[test]
    fn rule_channel_options_merge_loaded_and_existing_channels_by_name() {
        let existing = vec![
            api::ChannelRef {
                id: "c1".into(),
                name: "Ops Slack".into(),
                kind: "slack".into(),
            },
            api::ChannelRef {
                id: "gone".into(),
                name: "alpha".into(),
                kind: "email".into(),
            },
        ];
        let options = channel_options(&channels(), &existing);
        let names: Vec<&str> = options.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["alpha", "DBA mail", "Hook", "Ops Slack", "Teams"]);
        assert_eq!(options[0].enabled, None);
        assert_eq!(options[1].enabled, Some(false));
        assert!(channel_options(&[], &[]).is_empty());
    }

    #[test]
    fn health_channels_toggle_serialize_and_parse() {
        let mut ids = vec!["c1".to_string()];
        toggle_id(&mut ids, "c2");
        toggle_id(&mut ids, "c1");
        assert_eq!(ids, ["c2"]);
        assert_eq!(health_body(&ids).unwrap(), json!({"channel_ids":["c2"]}));
        assert_eq!(health_body(&[]).unwrap(), json!({"channel_ids":[]}));
        let many: Vec<String> = (0..=MAX_HEALTH_CHANNELS).map(|n| format!("c{n}")).collect();
        assert_eq!(
            health_body(&many).unwrap_err(),
            "La salud admite como máximo 50 canales"
        );
        assert_eq!(
            parse_health(br#"{"channel_ids":["a","b"]}"#).unwrap(),
            ["a", "b"]
        );
        assert!(parse_health(br#"{"channel_ids":null}"#).unwrap().is_empty());
        assert!(parse_health(b"{}").unwrap().is_empty());
        assert!(parse_health(b"x")
            .unwrap_err()
            .starts_with("Respuesta de salud no válida: "));
    }

    #[test]
    fn state_ignores_stale_loads_and_asks_before_deleting() {
        let mut state = ChannelsState::default();
        let first = state.start_load();
        let second = state.start_load();
        state.finish_load(first, Ok((channels(), Vec::new())));
        assert!(state.items.is_none(), "stale answer dropped");
        state.finish_load(
            second,
            Ok((channels(), vec![delivery("d", Some("c1"), "sent")])),
        );
        assert_eq!(state.items.as_ref().unwrap().len(), 4);
        assert_eq!(state.last_status("c1"), "enviado");
        assert_eq!(state.last_status("c2"), "sin envíos");
        // A failed refresh keeps the last data and shows the error.
        let third = state.start_load();
        state.finish_load(third, Err("sin conexión".into()));
        assert_eq!(state.items.as_ref().unwrap().len(), 4);
        assert_eq!(state.load_error.as_deref(), Some("sin conexión"));

        assert_eq!(state.ask_delete("c1"), None);
        assert_eq!(state.confirm_delete.as_deref(), Some("c1"));
        assert_eq!(state.ask_delete("c2"), None, "another channel re-asks");
        assert_eq!(state.ask_delete("c2"), Some("c2".to_string()));
        assert_eq!(state.confirm_delete, None);
    }

    #[test]
    fn health_selection_tracks_unsaved_changes() {
        let mut state = ChannelsState::default();
        state.apply_health(vec!["c1".into()]);
        assert!(!state.health_dirty());
        state.toggle_health("c2");
        assert!(state.health_dirty());
        assert_eq!(state.health_draft, ["c1", "c2"]);
        state.toggle_health("c2");
        assert!(!state.health_dirty());
        // A reload never clobbers unsaved edits.
        state.toggle_health("c3");
        state.apply_health(vec!["c9".into()]);
        assert_eq!(state.health_draft, ["c1", "c3"]);
        assert_eq!(state.health_saved, ["c9"]);
    }
}
