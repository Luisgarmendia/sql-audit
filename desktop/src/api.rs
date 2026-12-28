//! Control plane HTTP API client and data models.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use rustls::pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};

use crate::alerts::{parse_templates, AlarmTemplate, RuleConditions};
use ureq::rustls;

use crate::format;
use crate::i18n;
use crate::logging;

pub const DEFAULT_API_BASE: &str = "https://127.0.0.1:8080";
pub const DEPRECATED_TOKEN_FLAG_NOTICE: &str =
    "--token is deprecated; use --token-file <path> instead";
pub const PLAINTEXT_HTTP_LOOPBACK_WARNING: &str =
    "warning: sending the bearer token over plaintext http:// to a loopback host; use https:// when possible";
static PLAINTEXT_TOKEN_WARNING_LOGGED: AtomicBool = AtomicBool::new(false);
pub const EVENT_PAGE_LIMIT: usize = 200;
/// Audit list reads may scan a large events database; allow them 20s.
pub const AUDIT_READ_TIMEOUT: Duration = Duration::from_secs(20);
pub const DEFAULT_TOKEN_FILE: &str = "controld-data/admin.token";
/// Message returned by a 401 without a valid token.
pub fn unauthorized_message() -> &'static str {
    i18n::t("api.unauthorized_message")
}

/// Why a snapshot fetch failed. `Unauthorized` stops auto-refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Unauthorized,
    Other(String),
}

/// Time window presets for the audit log filter bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RangePreset {
    #[default]
    All,
    Last15m,
    Last1h,
    Last24h,
    Last7d,
    Last30d,
}

impl RangePreset {
    pub const ALL: [RangePreset; 6] = [
        RangePreset::All,
        RangePreset::Last15m,
        RangePreset::Last1h,
        RangePreset::Last24h,
        RangePreset::Last7d,
        RangePreset::Last30d,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RangePreset::All => i18n::t("api.range_all"),
            RangePreset::Last15m => i18n::t("api.range_last_15m"),
            RangePreset::Last1h => i18n::t("api.range_last_1h"),
            RangePreset::Last24h => i18n::t("api.range_last_24h"),
            RangePreset::Last7d => i18n::t("api.range_last_7d"),
            RangePreset::Last30d => i18n::t("palette.range_last_30d"),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            RangePreset::All => "all",
            RangePreset::Last15m => "15m",
            RangePreset::Last1h => "1h",
            RangePreset::Last24h => "24h",
            RangePreset::Last7d => "7d",
            RangePreset::Last30d => "30d",
        }
    }

    /// Lower bound as RFC3339 (UTC, whole seconds), or `None` for all time.
    pub fn lower_bound_rfc3339(self, now: DateTime<Utc>) -> Option<String> {
        let seconds = match self {
            RangePreset::All => return None,
            RangePreset::Last15m => 15 * 60,
            RangePreset::Last1h => 60 * 60,
            RangePreset::Last24h => 24 * 60 * 60,
            RangePreset::Last7d => 7 * 24 * 60 * 60,
            RangePreset::Last30d => 30 * 24 * 60 * 60,
        };
        Some((now - ChronoDuration::seconds(seconds)).to_rfc3339_opts(SecondsFormat::Secs, true))
    }
}

/// Range presets accepted by the alarm-rule preview endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewRange {
    Last1h,
    #[default]
    Last24h,
    Last7d,
    Last30d,
    All,
}

impl PreviewRange {
    pub const ALL: [PreviewRange; 5] = [
        PreviewRange::Last1h,
        PreviewRange::Last24h,
        PreviewRange::Last7d,
        PreviewRange::Last30d,
        PreviewRange::All,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PreviewRange::Last1h => "1h",
            PreviewRange::Last24h => "24h",
            PreviewRange::Last7d => "7d",
            PreviewRange::Last30d => "30d",
            PreviewRange::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PreviewRange::Last1h => "1 h",
            PreviewRange::Last24h => "24 h",
            PreviewRange::Last7d => "7 d",
            PreviewRange::Last30d => "30 d",
            PreviewRange::All => i18n::t("api.range_all_short"),
        }
    }

    /// Human-readable window for the preview headline ("in …").
    pub fn window_label(self) -> &'static str {
        match self {
            PreviewRange::Last1h => i18n::t("api.preview_window_1h"),
            PreviewRange::Last24h => i18n::t("api.preview_window_24h"),
            PreviewRange::Last7d => i18n::t("api.preview_window_7d"),
            PreviewRange::Last30d => i18n::t("api.preview_window_30d"),
            PreviewRange::All => i18n::t("api.preview_window_all"),
        }
    }

    pub fn next(self) -> PreviewRange {
        match self {
            PreviewRange::Last1h => PreviewRange::Last24h,
            PreviewRange::Last24h => PreviewRange::Last7d,
            PreviewRange::Last7d => PreviewRange::Last30d,
            PreviewRange::Last30d => PreviewRange::All,
            PreviewRange::All => PreviewRange::Last1h,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filters {
    pub instance: Option<String>,
    pub database: Option<String>,
    /// Exact case-insensitive `object_name` match on `GET /api/events`.
    pub object: Option<String>,
    /// Exact `action` match on `GET /api/events`.
    pub action: Option<String>,
    /// Case-insensitive table label/native classification match on `GET /api/events`.
    pub label: Option<String>,
    pub category: Option<String>,
    /// Exact `principal` match on `GET /api/events`.
    pub principal: Option<String>,
    /// Exact `client_host` match on `GET /api/events`.
    pub client_host: Option<String>,
    pub q: String,
    /// Words of the statement text (`statement_q` on `GET /api/events`).
    pub statement_q: String,
    /// Consult session of the cold archive: events come from
    /// `/api/archive/consult/{session}/events` instead of the live database.
    /// Not a user filter (see `is_empty`).
    pub archive_session: Option<String>,
    pub success: Option<bool>,
    pub range: RangePreset,
    /// Explicit `(from, to)` bounds (RFC3339) that override `range`, set when
    /// drilling down from the dashboard.
    pub window: Option<(String, String)>,
    /// Page size requested from `/api/events`; `None` uses
    /// [`EVENT_PAGE_LIMIT`]. Not a user filter (see `is_empty`).
    pub limit: Option<usize>,
    /// Advanced audit-log filter: `include_batches=1` shows batch/RPC rows.
    pub include_batches: bool,
    /// Grouped audit-list mode (`grouped=1`, default); `false` requests the
    /// flat per-event listing (`grouped=0`). Not a user filter (see `is_empty`).
    pub grouped: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            instance: None,
            database: None,
            object: None,
            action: None,
            label: None,
            category: None,
            principal: None,
            client_host: None,
            q: String::new(),
            statement_q: String::new(),
            archive_session: None,
            success: None,
            range: RangePreset::default(),
            window: None,
            limit: None,
            include_batches: false,
            grouped: true,
        }
    }
}

impl Filters {
    pub fn cleared() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.instance.is_none()
            && self.database.is_none()
            && self.object.is_none()
            && self.action.is_none()
            && self
                .label
                .as_deref()
                .is_none_or(|label| label.trim().is_empty())
            && self.category.is_none()
            && self.principal.is_none()
            && self.client_host.is_none()
            && self.q.trim().is_empty()
            && self.statement_q.trim().is_empty()
            && self.success.is_none()
            && self.range == RangePreset::All
            && self.window.is_none()
            && !self.include_batches
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Event {
    pub id: String,
    pub occurred_at: String,
    pub received_at: String,
    pub instance_id: String,
    pub database_name: Option<String>,
    pub engine: String,
    pub category: String,
    pub action: String,
    pub principal: String,
    pub client_host: Option<String>,
    pub object_name: Option<String>,
    #[serde(default)]
    pub application_name: Option<String>,
    /// Engine statement text, already truncated by the agent (the marker is
    /// appended when it was cut).
    #[serde(default)]
    pub statement: Option<String>,
    pub success: bool,
    pub severity: String,
    pub session_id: String,
    pub sequence_no: u64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub raw: String,
    /// Linked batch counts for an access event of a database with row counts
    /// enabled; absent when row counts are disabled or unlinked.
    #[serde(default)]
    pub query_rows: Option<i64>,
    #[serde(default)]
    pub query_ms: Option<i64>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub query_unlinked: bool,
}

/// Derived result of the batch/RPC linked to an access event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct QueryResult {
    #[serde(default)]
    pub rows_returned: Option<i64>,
    #[serde(default)]
    pub rows_affected: Option<i64>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub tables: Vec<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub batch_id: String,
    #[serde(default)]
    pub batch_occurred_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub unlinked: String,
}

impl QueryResult {
    pub fn is_unlinked(&self) -> bool {
        !self.unlinked.trim().is_empty()
    }
}

/// One audit part of a split statement, as `GET /api/events/{id}` returns it.
#[derive(Debug, Clone, Deserialize)]
pub struct EventPart {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sequence_no: u64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub statement: String,
    #[serde(default)]
    pub is_this: bool,
    /// UTF-8 byte offset of this part in `joined_statement`.
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub offset: i64,
    /// UTF-8 byte length of this part in `joined_statement`; may be 0.
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub length: i64,
}

/// Missing sequence-number range of an incomplete split statement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct EventPartRange {
    #[serde(default)]
    pub from: i64,
    #[serde(default)]
    pub to: i64,
}

/// `GET /api/events/{id}`: the event plus the statement reconstructed from
/// every contiguous part of the same `occurred_at` and `session_id`.
#[derive(Debug, Clone, Deserialize)]
pub struct EventDetail {
    #[serde(flatten)]
    pub event: Event,
    #[serde(default, deserialize_with = "null_as_false")]
    pub split_part: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub parts: Vec<EventPart>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub joined_statement: String,
    /// The statement text is not known to be whole.
    #[serde(default, deserialize_with = "null_as_false")]
    pub statement_incomplete: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub missing_parts: Vec<EventPartRange>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub missing_end: bool,
    /// Additive group context of the event (older servers omit it).
    #[serde(default)]
    pub group: Option<EventGroupDetail>,
    /// Derived result of the linked batch for row-count databases.
    #[serde(default)]
    pub query_result: Option<QueryResult>,
}

/// One bounded child summary of a grouped audit item (`GET /api/events`).
#[derive(Debug, Clone, Deserialize)]
pub struct EventChild {
    #[serde(flatten)]
    pub event: Event,
    #[serde(default, deserialize_with = "null_as_false")]
    pub split_part: bool,
    #[serde(default, deserialize_with = "null_as_false")]
    pub statement_incomplete: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub missing_parts: Vec<EventPartRange>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub missing_end: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_role: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_parent_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_link: String,
}

impl std::ops::Deref for EventChild {
    type Target = Event;
    fn deref(&self) -> &Self::Target {
        &self.event
    }
}

/// One logical query group row of the grouped audit list (`GET /api/events?grouped=1`).
#[derive(Debug, Clone, Deserialize)]
pub struct AuditEvent {
    #[serde(flatten)]
    pub event: Event,
    #[serde(default, deserialize_with = "null_as_false")]
    pub split_part: bool,
    #[serde(default, deserialize_with = "null_as_false")]
    pub statement_incomplete: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub missing_parts: Vec<EventPartRange>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub missing_end: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_role: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_parent_id: String,
    #[serde(default)]
    pub group_count: Option<i64>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_link: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub children: Vec<EventChild>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub children_total: i64,
    #[serde(default, deserialize_with = "null_as_false")]
    pub children_truncated: bool,
}

impl std::ops::Deref for AuditEvent {
    type Target = Event;
    fn deref(&self) -> &Self::Target {
        &self.event
    }
}

impl AuditEvent {
    pub fn has_children(&self) -> bool {
        !self.children.is_empty()
    }

    /// Total child events of the group, including children not sent in the
    /// bounded list page.
    pub fn child_count(&self) -> usize {
        if let Some(count) = self.group_count {
            return count.max(0) as usize;
        }
        if self.children_total > 0 {
            return self.children_total as usize;
        }
        self.children.len()
    }

    pub fn is_group_parent(&self) -> bool {
        self.group_role == "parent"
    }
}

/// Additive `group` object of `GET /api/events/{id}`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct EventGroupDetail {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_role: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_parent_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_link: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub group_count: i64,
    #[serde(default)]
    pub statement: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub joined_statement: String,
    #[serde(default, deserialize_with = "null_as_false")]
    pub split_part: bool,
    #[serde(default, deserialize_with = "null_as_false")]
    pub statement_incomplete: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub missing_parts: Vec<EventPartRange>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub missing_end: bool,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub children: Vec<EventChild>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub children_total: i64,
    #[serde(default, deserialize_with = "null_as_false")]
    pub children_truncated: bool,
}

impl EventGroupDetail {
    /// Parent/base SQL of the group, preferring the reconstructed statement.
    pub fn base_statement(&self) -> Option<&str> {
        if !self.joined_statement.trim().is_empty() {
            return Some(self.joined_statement.as_str());
        }
        self.statement
            .as_deref()
            .filter(|text| !text.trim().is_empty())
    }
}

/// Grouped audit list page (`GET /api/events?grouped=1`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AuditEventsResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<AuditEvent>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub total: i64,
    #[serde(default)]
    #[allow(dead_code)]
    pub limit: usize,
    #[serde(default)]
    #[allow(dead_code)]
    pub offset: usize,
    /// The grouped server reached its bounded scan window; older groups may
    /// exist beyond it. Older control planes omit the field.
    #[serde(default, deserialize_with = "null_as_false")]
    pub scan_capped: bool,
}

/// One enabled row-counts database from `GET /api/row-counts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RowCountDatabase {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database_name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub enabled_at: Option<String>,
    #[serde(default)]
    pub script_applied: bool,
    #[serde(default)]
    pub last_batch_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RowCountsResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<RowCountDatabase>,
}

/// `PUT /api/row-counts`: the toggle fields plus the stored categories.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct RowCountPutResponse {
    #[serde(flatten)]
    pub item: RowCountDatabase,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Overview {
    #[serde(default)]
    pub event_count: i64,
    #[serde(default)]
    pub events_by_category: HashMap<String, i64>,
    #[serde(default)]
    pub agents_online: i64,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    /// Agents in scope with warn / critical audit health. The sidebar badge
    /// counts every agent instead (an instance filter scopes this one).
    #[serde(default)]
    #[allow(dead_code)]
    pub agents_health: AgentsHealthCounts,
}

#[derive(Debug, Clone, Copy, Deserialize, Default, PartialEq, Eq)]
pub struct AgentsHealthCounts {
    #[serde(default)]
    pub warn: i64,
    #[serde(default)]
    pub critical: i64,
}

fn null_as_false<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}

fn null_as_empty_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn null_as_zero_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<i64>::deserialize(deserializer)?.unwrap_or(0))
}

fn null_as_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<u64>::deserialize(deserializer)?.unwrap_or(0))
}

fn null_to_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Vec<T>>::deserialize(deserializer).map(|value| value.unwrap_or_default())
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn default_followed_object_type() -> String {
    FOLLOWED_OBJECT_TABLE.to_string()
}

/// Followed rows default `object_type` to `table` when it is absent, null or
/// empty (rows created before v0.1.47).
fn deserialize_followed_object_type<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(default_followed_object_type))
}

/// Agent log pages tolerate `items: null` and null entries inside the array.
fn logs_items<'de, D>(deserializer: D) -> Result<Vec<AgentLogEntry>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(
        Option::<Vec<Option<AgentLogEntry>>>::deserialize(deserializer)?
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .collect(),
    )
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EventsResponse {
    #[serde(default)]
    pub items: Vec<Event>,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    #[allow(dead_code)]
    pub limit: usize,
    #[serde(default)]
    #[allow(dead_code)]
    pub offset: usize,
}

/// One line of an agent's own log, as `GET /api/logs` returns it.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct AgentLogEntry {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub timestamp: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub timestamp_unix_ms: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub level: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub target: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub message: String,
}

/// `GET /api/logs` page. `total` counts every match, ignoring the cursor.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LogsResponse {
    #[serde(default, deserialize_with = "logs_items")]
    pub items: Vec<AgentLogEntry>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub total: i64,
    /// The applied search, echoed back. A server without log search omits it.
    #[serde(default)]
    pub q: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub engine: String,
    pub host: String,
    pub port: i64,
    pub environment: String,
    #[serde(default)]
    pub sql_username: String,
    #[serde(default)]
    pub audit_path: String,
    #[serde(default)]
    pub sql_auth: String,
    #[serde(default)]
    pub categories: Vec<String>,
    pub event_count: i64,
    pub last_event_at: Option<String>,
    #[allow(dead_code)]
    pub agent_status: Option<String>,
    pub agent_last_seen_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_at: Option<String>,
}

/// `GET /api/instances/{id}` detail response. It carries the full editable
/// fields, including the ones the list projection omits.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct InstanceDetail {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: i64,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub sql_auth: String,
    #[serde(default)]
    pub sql_username: String,
    #[serde(default)]
    pub audit_path: String,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub event_count: i64,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default)]
    pub agent_status: Option<String>,
    #[serde(default)]
    pub agent_last_seen_at: Option<String>,
}

impl From<InstanceDetail> for Instance {
    fn from(detail: InstanceDetail) -> Self {
        Instance {
            id: detail.id,
            name: detail.name,
            engine: detail.engine,
            host: detail.host,
            port: detail.port,
            environment: detail.environment,
            sql_username: detail.sql_username,
            audit_path: detail.audit_path,
            sql_auth: detail.sql_auth,
            categories: detail.categories,
            event_count: detail.event_count,
            last_event_at: detail.last_event_at,
            agent_status: detail.agent_status,
            agent_last_seen_at: detail.agent_last_seen_at,
            revoked: false,
            revoked_at: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Database {
    pub instance_id: String,
    pub database_name: String,
    pub event_count: i64,
    pub last_event_at: Option<String>,
}

/// `GET /api/inventories/databases` row: one database snapshot reported by an
/// agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct InventoryDatabase {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database_name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub tables: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub columns: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub updated_at: String,
    /// `read`, `no_permission`, `offline`, `system`, `error` or `unknown`
    /// (old agent); empty from a control plane that predates the field.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
    /// When the agent reported its database list.
    #[serde(default)]
    pub reported_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InventoryDatabasesResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<InventoryDatabase>,
}

/// Column of a table in the stored inventory, including SQL Server native
/// classification fields (empty when the server has none).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct InventoryColumn {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub ordinal: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub data_type: String,
    #[serde(default, deserialize_with = "null_as_false")]
    pub nullable: bool,
    #[serde(default, deserialize_with = "null_as_false")]
    pub is_computed: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub sensitivity_label: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub sensitivity_information_type: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub sensitivity_rank: String,
}

/// Followed-table projection embedded in `GET /api/inventories/tables`,
/// including the coverage fields added by S7.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FollowedSummary {
    #[serde(
        default = "default_followed_object_type",
        deserialize_with = "deserialize_followed_object_type"
    )]
    pub object_type: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub actions: Vec<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub updated_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub events_since_followed: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct InventoryTable {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub schema_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub table_name: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub columns: Vec<InventoryColumn>,
    #[serde(default)]
    pub followed: Option<FollowedSummary>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct InventoryTablesResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<InventoryTable>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    #[allow(dead_code)]
    pub total: i64,
}

/// One followed object returned by `GET /api/followed-tables`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FollowedObject {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub schema_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub table_name: String,
    #[serde(
        default = "default_followed_object_type",
        deserialize_with = "deserialize_followed_object_type"
    )]
    pub object_type: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub actions: Vec<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub updated_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub events_since_followed: i64,
}

impl FollowedObject {
    pub fn is_procedure(&self) -> bool {
        self.object_type
            .eq_ignore_ascii_case(FOLLOWED_OBJECT_PROCEDURE)
    }

    pub fn object_key(&self) -> String {
        format!("{}.{}", self.schema_name, self.table_name)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FollowedObjectsResponse {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<FollowedObject>,
}

/// Range presets of `GET /api/followed-tables/summary`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableRange {
    Last1h,
    #[default]
    Last24h,
    Last7d,
    Last30d,
    All,
}

impl TableRange {
    pub const ALL: [TableRange; 5] = [
        TableRange::Last1h,
        TableRange::Last24h,
        TableRange::Last7d,
        TableRange::Last30d,
        TableRange::All,
    ];

    pub fn key(self) -> &'static str {
        match self {
            TableRange::Last1h => "1h",
            TableRange::Last24h => "24h",
            TableRange::Last7d => "7d",
            TableRange::Last30d => "30d",
            TableRange::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TableRange::Last1h => "1h",
            TableRange::Last24h => "24h",
            TableRange::Last7d => "7d",
            TableRange::Last30d => "30d",
            TableRange::All => i18n::t("api.range_all_short"),
        }
    }

    pub fn next(self) -> TableRange {
        match self {
            TableRange::Last1h => TableRange::Last24h,
            TableRange::Last24h => TableRange::Last7d,
            TableRange::Last7d => TableRange::Last30d,
            TableRange::Last30d => TableRange::All,
            TableRange::All => TableRange::Last1h,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TableActionCount {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub action: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TablePrincipalCount {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub principal: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

/// `GET /api/followed-tables/summary` response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct TableSummary {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub range: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub events: i64,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub by_action: Vec<TableActionCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub by_principal: Vec<TablePrincipalCount>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Agent {
    pub id: String,
    pub instance_id: String,
    pub version: String,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub update_available: bool,
    #[allow(dead_code)]
    pub status: String,
    pub online: bool,
    pub last_seen_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_at: Option<String>,
    /// Version the operator asked this agent to update to; empty when none.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub update_target: String,
    /// Why the agent is not applying that target; empty when it is not held.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub update_blocked: String,
    /// Audit health of the last heartbeat; absent on older control planes.
    #[serde(default)]
    pub health: Option<AgentHealth>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AgentHealth {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub reasons: Vec<HealthReason>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub audits: Vec<AuditHealth>,
    #[serde(default)]
    pub reported_at: Option<String>,
    /// Followed tables of the agent's instance and whether a platform
    /// database specification audits them; empty until the agent reports its
    /// specifications (and while that report is truncated).
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub followed_coverage: Vec<FollowedCoverage>,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
pub struct FollowedCoverage {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    #[allow(dead_code)]
    pub instance: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub schema: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub table: String,
    #[serde(default, deserialize_with = "null_as_false")]
    pub covered_by_spec: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct HealthReason {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub code: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub message: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    #[allow(dead_code)]
    pub path: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AuditHealth {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub path: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub audit_name: String,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub status_desc: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    pub newest_event_at: Option<String>,
    #[serde(default)]
    pub lag_seconds: Option<i64>,
    #[serde(default)]
    pub disk_free_bytes: Option<i64>,
    #[serde(default)]
    #[allow(dead_code)]
    pub disk_total_bytes: Option<i64>,
    #[serde(default)]
    pub last_error: Option<AuditError>,
    /// How the agent reads this path; empty when unknown or on old agents.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub reading_mode: String,
    /// Informational reading notice for this path; empty when none or on old
    /// control planes.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub notice: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AuditError {
    #[serde(default)]
    pub code: Option<i64>,
    #[serde(default)]
    pub message: Option<String>,
}

impl Agent {
    /// Pending update target, or `None` when no update was requested.
    pub fn pending_target(&self) -> Option<&str> {
        let target = self.update_target.trim();
        (!target.is_empty()).then_some(target)
    }
}

/// Fallback descriptor of a health reason code when the server did not send a
/// message; empty for codes without one.
pub fn health_reason_fallback(code: &str) -> &'static str {
    match code {
        "audit_notice" => i18n::t("health_view.audit_notice"),
        "exclusions_degraded" => i18n::t("api.health_exclusions_degraded"),
        "coverage_at_risk" => i18n::t("api.health_coverage_at_risk"),
        "coverage_exceeded" => i18n::t("api.health_coverage_exceeded"),
        _ => "",
    }
}

/// Formats a version as `v<version>` (without doubling an existing `v`).
pub fn version_label(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return "v—".to_string();
    }
    let bare = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    format!("v{bare}")
}

pub fn optional_version_label(version: Option<&str>) -> Option<String> {
    version
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(version_label)
}

pub fn control_plane_version_line(version: Option<&str>) -> String {
    match optional_version_label(version) {
        Some(label) => i18n::t_fmt("api.control_plane_version", &[("version", &label)]),
        None => i18n::t("api.control_plane_version_unknown").to_string(),
    }
}

/// Badge shown on an agent row when an update is available.
pub fn update_badge(agent: &Agent) -> Option<String> {
    if !agent.update_available {
        return None;
    }
    match optional_version_label(agent.latest_version.as_deref()) {
        Some(latest) => Some(i18n::t_fmt(
            "api.update_available_with_version",
            &[("version", &latest)],
        )),
        None => Some(i18n::t("api.update_available").to_string()),
    }
}

static RELEASE_UPDATE_PUBLIC_KEY: [u8; 32] = [
    0x71, 0x26, 0xc9, 0xa8, 0x77, 0xf6, 0x5a, 0x2e, 0xae, 0xb5, 0x49, 0x60, 0x21, 0x08, 0xc7, 0xfd,
    0x3b, 0xc6, 0xa6, 0x78, 0xca, 0x53, 0x3a, 0x73, 0x05, 0x59, 0x22, 0xaa, 0x7b, 0x27, 0xb0, 0x58,
];
const RELEASE_UPDATE_KEY_ID: &str = "sqlaudit-update-23ef580e";

#[derive(Clone, Copy)]
struct ReleaseTrust<'a> {
    public_key: &'a [u8; 32],
    key_id: &'a str,
}

const RELEASE_TRUST: ReleaseTrust<'static> = ReleaseTrust {
    public_key: &RELEASE_UPDATE_PUBLIC_KEY,
    key_id: RELEASE_UPDATE_KEY_ID,
};

/// Signed descriptor of the platform installer: Ed25519 over
/// version + "\n" + size + "\n" + sha256.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct InstallerDescriptor {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub version: String,
    #[serde(default, deserialize_with = "null_as_u64")]
    pub size: u64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub sha256: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub key_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub signature: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub expires: String,
    #[serde(default)]
    pub next_key: Option<NextKey>,
}

/// Optional next release signing key carried by a signed manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct NextKey {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub key_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub public_key: String,
}

fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let bytes = input.trim().as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }
    fn value(byte: u8) -> Option<u32> {
        match byte {
            b'A'..=b'Z' => Some((byte - b'A') as u32),
            b'a'..=b'z' => Some((byte - b'a' + 26) as u32),
            b'0'..=b'9' => Some((byte - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == chunks;
        let a = value(chunk[0])?;
        let b = value(chunk[1])?;
        out.push(((a << 2) | (b >> 4)) as u8);
        if chunk[2] == b'=' {
            if chunk[3] != b'=' || !last {
                return None;
            }
            continue;
        }
        let c = value(chunk[2])?;
        out.push((((b & 15) << 4) | (c >> 2)) as u8);
        if chunk[3] == b'=' {
            if !last {
                return None;
            }
            continue;
        }
        let d = value(chunk[3])?;
        out.push((((c & 3) << 6) | d) as u8);
    }
    Some(out)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    context.update(bytes);
    let digest = context.finish();
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

impl InstallerDescriptor {
    fn canonical_payload(&self) -> Vec<u8> {
        format!(
            "{}\n{}\n{}",
            self.version.trim(),
            self.size,
            self.sha256.trim().to_ascii_lowercase()
        )
        .into_bytes()
    }

    #[allow(dead_code)]
    fn verify_with(&self, trust: ReleaseTrust<'_>) -> Result<(), String> {
        self.verify_with_trust(trust, None)
    }

    fn verify_with_trust(
        &self,
        trust: ReleaseTrust<'_>,
        next_key: Option<&TrustedKey>,
    ) -> Result<(), String> {
        if self.key_id.trim().is_empty() || self.signature.trim().is_empty() {
            return Err("missing signature or key_id".to_string());
        }
        let signature = decode_base64_standard(&self.signature)
            .filter(|bytes| bytes.len() == 64)
            .ok_or_else(|| "malformed signature".to_string())?;
        let mut matched = false;
        let mut last_error = None;
        if self.key_id == trust.key_id {
            matched = true;
            match ring::signature::UnparsedPublicKey::new(
                &ring::signature::ED25519,
                trust.public_key,
            )
            .verify(&self.canonical_payload(), &signature)
            {
                Ok(()) => return Ok(()),
                Err(_) => last_error = Some("signature does not match the descriptor".to_string()),
            }
        }
        if let Some(next) = next_key {
            if self.key_id == next.key_id {
                matched = true;
                if ring::signature::UnparsedPublicKey::new(
                    &ring::signature::ED25519,
                    &next.public_key,
                )
                .verify(&self.canonical_payload(), &signature)
                .is_ok()
                {
                    return Ok(());
                }
                if last_error.is_none() {
                    last_error = Some("signature does not match the descriptor".to_string());
                }
            }
        }
        if matched {
            Err(last_error.unwrap_or_else(|| "signature does not match the descriptor".to_string()))
        } else {
            Err("unknown key_id".to_string())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrustedKey {
    key_id: String,
    public_key: [u8; 32],
}

fn decode_next_key(next: &NextKey) -> Option<TrustedKey> {
    let key_id = next.key_id.trim();
    if key_id.is_empty() {
        return None;
    }
    let raw = decode_base64_standard(next.public_key.trim())?;
    let public_key: [u8; 32] = raw.try_into().ok()?;
    Some(TrustedKey {
        key_id: key_id.to_string(),
        public_key,
    })
}

fn update_trust_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .map(|dir| dir.join("SQL Audit Platform").join("update-next-key.json"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|value| !value.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })?;
        Some(base.join("sql-audit-platform").join("update-next-key.json"))
    }
}

fn load_persisted_next_key(path: &Path) -> Option<NextKey> {
    let raw = std::fs::read(path).ok()?;
    let next: NextKey = serde_json::from_slice(&raw).ok()?;
    decode_next_key(&next)?;
    Some(next)
}

fn persist_next_key(path: &Path, next: &NextKey) -> Result<(), String> {
    let trusted = decode_next_key(next).ok_or_else(|| "invalid next_key".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let normalized = NextKey {
        key_id: trusted.key_id,
        public_key: next.public_key.trim().to_string(),
    };
    let raw = serde_json::to_vec(&normalized).map_err(|error| error.to_string())?;
    std::fs::write(path, raw).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn check_descriptor_expiry(expires: &str, now: DateTime<Utc>) -> Result<(), String> {
    let trimmed = expires.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let expiry = DateTime::parse_from_rfc3339(trimmed)
        .map_err(|error| format!("manifest expires is not RFC3339: {error}"))?
        .with_timezone(&Utc);
    if now >= expiry {
        return Err("manifest descriptor expired".to_string());
    }
    Ok(())
}

fn verify_installer_download(
    bytes: &[u8],
    descriptor: Option<&InstallerDescriptor>,
    trust: ReleaseTrust<'_>,
) -> Result<(), String> {
    verify_installer_download_with_trust(bytes, descriptor, trust, None, Utc::now())
}

fn verify_installer_download_with_trust(
    bytes: &[u8],
    descriptor: Option<&InstallerDescriptor>,
    trust: ReleaseTrust<'_>,
    next_key: Option<&TrustedKey>,
    now: DateTime<Utc>,
) -> Result<(), String> {
    let descriptor = descriptor.ok_or_else(|| "missing installer signature".to_string())?;
    descriptor.verify_with_trust(trust, next_key)?;
    check_descriptor_expiry(&descriptor.expires, now)?;
    if bytes.len() as u64 != descriptor.size {
        return Err("installer size does not match the signed descriptor".to_string());
    }
    let actual_sha = sha256_hex(bytes);
    if !actual_sha.eq_ignore_ascii_case(descriptor.sha256.trim()) {
        return Err("installer sha256 does not match the signed descriptor".to_string());
    }
    Ok(())
}

/// `GET /api/update`: the control plane's cached update check plus its running
/// version. The console verifies the signed installer descriptor before
/// offering an update.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UpdateStatus {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub current_version: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub latest_version: String,
    #[serde(default, deserialize_with = "null_as_false")]
    pub update_available: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub checked_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub error: String,
    /// Last result recorded by the host installer; absent when unknown.
    #[serde(default)]
    pub last_apply: Option<LastApply>,
    /// Notes of every version newer than the running one, newest first.
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub notes: Vec<ReleaseNotes>,
    /// Notes of the running version; omitted when it has none.
    #[serde(default)]
    pub current_notes: Option<ReleaseNotes>,
    /// Signed platform installer descriptor; absent on older servers or
    /// unsigned releases.
    #[serde(default)]
    pub installer: Option<InstallerDescriptor>,
    /// Set only after the descriptor verified with the pinned release key.
    #[serde(skip)]
    installer_verified: bool,
    /// Optional manifest expiry (RFC3339 UTC) when sent top-level.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub expires: String,
    /// Optional next signing key when sent top-level.
    #[serde(default)]
    pub next_key: Option<NextKey>,
}

/// Published notes of one version. Items keep their `**bold**` and `` `code` ``
/// marks; `date` is a calendar day (`YYYY-MM-DD`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ReleaseNotes {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub version: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub date: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub groups: Vec<NoteGroup>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct NoteGroup {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub title: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<String>,
}

/// `last_apply` of `GET /api/update`: the host installer's last result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LastApply {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub result: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub error: String,
}

/// `error` of `GET /api/update` when the latest release publishes no
/// `latest.json`; it is informational, not a failure of the console.
pub const NO_DESCRIPTOR_ERROR: &str = "no update descriptor published";

pub const UPDATE_PATH: &str = "/api/update";

impl UpdateStatus {
    /// Footer line for a failed last apply with its reason; `None` when the
    /// last apply succeeded or is unknown.
    pub fn failed_apply_line(&self) -> Option<String> {
        let last = self.last_apply.as_ref().filter(|l| l.result == "failed")?;
        let reason = last.error.trim();
        Some(if reason.is_empty() {
            i18n::t("api.last_apply_failed").to_string()
        } else {
            i18n::t_fmt("api.last_apply_failed_reason", &[("reason", reason)])
        })
    }

    /// Short reason of a failed check, or `None` when it succeeded.
    pub fn failure(&self) -> Option<&str> {
        let error = self.error.trim();
        (!error.is_empty()).then_some(error)
    }

    /// Latest version the console may offer. A failed check or an unsigned or
    /// invalid installer descriptor never offers an update.
    pub fn offered_latest(&self) -> Option<&str> {
        if self.failure().is_some() || !self.update_available || !self.installer_verified {
            return None;
        }
        let latest = self.latest_version.trim();
        if latest.is_empty() {
            return None;
        }
        let installer = self.installer.as_ref()?;
        (installer.version.trim() == latest).then_some(latest)
    }

    /// Notes to read before updating; `None` when there is no update or the
    /// server sent no notes.
    pub fn pending_notes(&self) -> Option<&[ReleaseNotes]> {
        self.offered_latest()?;
        (!self.notes.is_empty()).then_some(&self.notes[..])
    }

    /// Notes of the running version, `None` when it has none.
    pub fn installed_notes(&self) -> Option<&ReleaseNotes> {
        self.current_notes
            .as_ref()
            .filter(|notes| !notes.groups.is_empty())
    }

    /// Compact sidebar notice, only while an update is offered.
    pub fn sidebar_notice(&self) -> Option<String> {
        self.offered_latest().map(|latest| {
            i18n::t_fmt(
                "api.sidebar_update_available",
                &[("version", &version_label(latest))],
            )
        })
    }

    /// `checked_at` line: an explicit never-checked state, else the age and
    /// exact time of the last check.
    pub fn checked_label(&self, now: DateTime<Utc>) -> String {
        let checked = self.checked_at.trim();
        if checked.is_empty() {
            return i18n::t("api.checked_never").to_string();
        }
        if crate::format::parse_time(checked).is_none() {
            return i18n::t_fmt("api.checked_raw", &[("checked", checked)]);
        }
        let relative = crate::format::format_relative(checked, now);
        let exact = crate::format::format_exact(checked);
        i18n::t_fmt(
            "api.checked_at",
            &[("relative", &relative), ("exact", &exact)],
        )
    }
}

pub fn fetch_update_status(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<UpdateStatus, FetchError> {
    let trust_path = update_trust_path();
    fetch_update_status_with_path(
        base,
        token,
        tls,
        RELEASE_TRUST,
        trust_path.as_deref(),
        Utc::now(),
    )
}

fn verify_update_status(status: &mut UpdateStatus, trust: ReleaseTrust<'_>) {
    verify_update_status_with_path(status, trust, None, Utc::now());
}

fn verify_update_status_with_path(
    status: &mut UpdateStatus,
    trust: ReleaseTrust<'_>,
    next_key_path: Option<&Path>,
    now: DateTime<Utc>,
) {
    let persisted = next_key_path.and_then(load_persisted_next_key);
    let trusted_next = persisted.as_ref().and_then(decode_next_key);
    let effective_next = status
        .installer
        .as_ref()
        .and_then(|descriptor| descriptor.next_key.as_ref())
        .or(status.next_key.as_ref())
        .cloned();
    let expires = status
        .installer
        .as_ref()
        .map(|descriptor| descriptor.expires.as_str())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(status.expires.as_str())
        .to_string();
    let verified = status.installer.as_ref().is_some_and(|descriptor| {
        descriptor.version.trim() == status.latest_version.trim()
            && descriptor
                .verify_with_trust(trust, trusted_next.as_ref())
                .is_ok()
            && check_descriptor_expiry(&expires, now).is_ok()
    });
    status.installer_verified = verified;
    if verified {
        if let (Some(next), Some(path)) = (effective_next, next_key_path) {
            if decode_next_key(&next).is_some() {
                if let Err(error) = persist_next_key(path, &next) {
                    logging::warn(format!("update next key not persisted: {error}"));
                }
            }
        }
    }
}

fn fetch_update_status_trusted(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    trust: ReleaseTrust<'_>,
) -> Result<UpdateStatus, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let mut status: UpdateStatus = get_json(&agent, base, token, UPDATE_PATH)?;
    verify_update_status(&mut status, trust);
    Ok(status)
}

fn fetch_update_status_with_path(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    trust: ReleaseTrust<'_>,
    next_key_path: Option<&Path>,
    now: DateTime<Utc>,
) -> Result<UpdateStatus, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let mut status: UpdateStatus = get_json(&agent, base, token, UPDATE_PATH)?;
    verify_update_status_with_path(&mut status, trust, next_key_path, now);
    Ok(status)
}

pub const UPDATE_CHECK_PATH: &str = "/api/update/check";

/// `POST /api/update/check`: forces a fresh check on the host (it applies its
/// own cooldown). A viewer gets 403 there, so that case falls back to the
/// cached `GET /api/update`.
pub fn check_update_status(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<UpdateStatus, FetchError> {
    // The host may query the release server, so allow more than a plain read.
    let agent = tls.agent(Duration::from_secs(30));
    let trust_path = update_trust_path();
    match request_json("POST", &agent, base, token, UPDATE_CHECK_PATH) {
        Err((_, Some(403))) => fetch_update_status(base, token, tls),
        other => other.map_err(|(err, _)| err).map(|mut status: UpdateStatus| {
            verify_update_status_with_path(
                &mut status,
                RELEASE_TRUST,
                trust_path.as_deref(),
                Utc::now(),
            );
            status
        }),
    }
}

pub const UPDATE_INSTALLER_PATH: &str = "/api/update/installer";

/// Installer bytes plus the raw `Content-Disposition` of the response.
pub struct PlatformInstaller {
    pub bytes: Vec<u8>,
    pub disposition: Option<String>,
}

fn installer_signature_error() -> String {
    match i18n::current() {
        i18n::Lang::Es => "la firma del instalador no es válida".to_string(),
        i18n::Lang::En => "the installer signature is invalid".to_string(),
    }
}

/// `GET /api/update/installer`: streams the platform installer. The endpoint
/// is admin-only and may not exist on an older control plane, so its errors
/// are mapped to a localized notice. The downloaded bytes are verified against
/// the signed descriptor headers before they are returned for saving.
pub fn fetch_platform_installer(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<PlatformInstaller, String> {
    let trust_path = update_trust_path();
    fetch_platform_installer_with_path(base, token, tls, RELEASE_TRUST, trust_path.as_deref())
}

fn fetch_platform_installer_trusted(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    trust: ReleaseTrust<'_>,
) -> Result<PlatformInstaller, String> {
    fetch_platform_installer_with_path(base, token, tls, trust, None)
}

fn fetch_platform_installer_with_path(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    trust: ReleaseTrust<'_>,
    next_key_path: Option<&Path>,
) -> Result<PlatformInstaller, String> {
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        UPDATE_INSTALLER_PATH,
        None,
        Duration::from_secs(300),
    )
    .map_err(|message| {
        let message = platform_installer_error(&message.message);
        logging::error(i18n::t_fmt(
            "api.log_installer_error",
            &[("message", &logging::short_error(&message, 300))],
        ));
        message
    })?;
    let descriptor = response.update_headers.descriptor();
    let persisted = next_key_path.and_then(load_persisted_next_key);
    let trusted_next = persisted.as_ref().and_then(decode_next_key);
    if let Err(reason) = verify_installer_download_with_trust(
        &response.bytes,
        descriptor.as_ref(),
        trust,
        trusted_next.as_ref(),
        Utc::now(),
    ) {
        let message = installer_signature_error();
        logging::error(i18n::t_fmt(
            "api.log_installer_error",
            &[("message", &logging::short_error(&reason, 300))],
        ));
        return Err(message);
    }
    if let (Some(next), Some(path)) = (
        descriptor.as_ref().and_then(|d| d.next_key.as_ref()),
        next_key_path,
    ) {
        if decode_next_key(next).is_some() {
            if let Err(error) = persist_next_key(path, next) {
                logging::warn(format!("update next key not persisted: {error}"));
            }
        }
    }
    logging::info(i18n::t_fmt(
        "api.log_installer_info",
        &[
            ("status", &response.status.to_string()),
            ("bytes", &response.bytes.len().to_string()),
        ],
    ));
    Ok(PlatformInstaller {
        bytes: response.bytes,
        disposition: response.disposition,
    })
}

/// Suggested installer name: the server's `Content-Disposition` filename when
/// it is safe, else `sqlaudit-platform-setup-<latest_version>.exe`.
pub fn platform_installer_filename(disposition: Option<&str>, latest_version: &str) -> String {
    if let Some(name) = disposition.and_then(crate::backup::filename_from_disposition) {
        return name;
    }
    let version = safe_file_component(latest_version.trim());
    if version.is_empty() {
        "sqlaudit-platform-setup.exe".to_string()
    } else {
        format!("sqlaudit-platform-setup-{version}.exe")
    }
}

/// Localized text for the installer endpoint's known failures; anything else
/// (an unreachable host is already localized) stays raw.
pub fn platform_installer_error(message: &str) -> String {
    if message.contains("HTTP 403") || message == crate::auth::viewer_hint() {
        i18n::t("api.installer_forbidden").to_string()
    } else if message.contains("HTTP 404") {
        i18n::t("api.installer_not_offered").to_string()
    } else if message.contains("HTTP 502") {
        i18n::t("api.installer_upstream").to_string()
    } else {
        message.to_string()
    }
}

pub const UPDATE_APPLY_PATH: &str = "/api/update/apply";

/// `POST /api/update/apply`: the host accepted the update and is applying it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct UpdateApply {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub target_version: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
}

/// The host downloads and verifies the installer before answering, so this
/// call gets a longer timeout than the ordinary actions.
const UPDATE_APPLY_TIMEOUT: Duration = Duration::from_secs(300);

pub fn apply_update(base: &str, token: &str, tls: &TlsConfig) -> Result<UpdateApply, String> {
    let body = send_request(
        base,
        token,
        tls,
        "POST",
        UPDATE_APPLY_PATH,
        None,
        UPDATE_APPLY_TIMEOUT,
    )?;
    serde_json::from_slice(&body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_response_base",
            &[("base", base), ("err", &err.to_string())],
        )
    })
}

/// `POST /api/agents/{id}/update`: the control plane recorded the target the
/// agent receives on its next heartbeat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct AgentUpdate {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub agent_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub target_version: String,
}

pub fn agent_update_path(agent_id: &str) -> String {
    format!("/api/agents/{}/update", encode_query_value(agent_id))
}

pub fn update_agent(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    agent_id: &str,
) -> Result<AgentUpdate, String> {
    let body = send_request(
        base,
        token,
        tls,
        "POST",
        &agent_update_path(agent_id),
        None,
        ACTION_TIMEOUT,
    )?;
    serde_json::from_slice(&body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_response_base",
            &[("base", base), ("err", &err.to_string())],
        )
    })
}

/// Whether one remote action can be ordered now, and why not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ActionAvailability {
    pub available: bool,
    pub code: String,
    pub message: String,
    /// Structured reason of a blocked restart on newer servers; `None` on old
    /// servers, where the English message is the only detail.
    pub restart_blocker: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct OrderActions {
    pub restart: ActionAvailability,
    pub read_inventory: ActionAvailability,
}

/// Command an administrator runs on the agent's server instead.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ManualCommand {
    pub os: String,
    pub command: String,
}

/// One remote order and its state (`requested`, `received`, `done`, `expired`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentOrder {
    pub id: String,
    pub action: String,
    pub state: String,
    pub requested_by: String,
    pub requested_at: String,
    pub expires_at: String,
    pub received_at: Option<String>,
    pub completed_at: Option<String>,
    pub agent_started_at: Option<String>,
}

/// `GET /api/agents/{id}/orders`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AgentOrders {
    pub agent_id: String,
    pub started_at: Option<String>,
    pub actions: OrderActions,
    #[serde(deserialize_with = "null_to_empty_vec")]
    pub manual_commands: Vec<ManualCommand>,
    #[serde(deserialize_with = "null_to_empty_vec")]
    pub orders: Vec<AgentOrder>,
}

pub fn agent_orders_path(agent_id: &str) -> String {
    format!("/api/agents/{}/orders", encode_query_value(agent_id))
}

/// `None` when the control plane predates remote actions.
pub fn fetch_agent_orders(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    agent_id: &str,
) -> Result<Option<AgentOrders>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    match request_json("GET", &agent, base, token, &agent_orders_path(agent_id)) {
        Ok(orders) => Ok(Some(orders)),
        Err((_, Some(404 | 405))) => Ok(None),
        Err((error, _)) => Err(error),
    }
}

pub fn request_agent_order(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    agent_id: &str,
    action: &str,
) -> Result<AgentOrder, OrderRefusal> {
    let body = send_request_full_body(
        base,
        token,
        tls,
        "POST",
        &agent_orders_path(agent_id),
        Some(&json!({ "action": action })),
        ACTION_TIMEOUT,
    )
    .map_err(|(error, raw)| OrderRefusal {
        error,
        restart_blocker: error_restart_blocker(&raw),
    })?
    .bytes;
    serde_json::from_slice(&body).map_err(|err| OrderRefusal {
        error: i18n::t_fmt(
            "api.invalid_response_base",
            &[("base", base), ("err", &err.to_string())],
        )
        .into(),
        restart_blocker: None,
    })
}

/// Event filter of an alarm rule: a JSON object. It keeps every key it was
/// loaded with, including keys this console does not know yet, so editing a
/// rule never silently drops part of its filter.
#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(transparent)]
pub struct RuleFilter(pub Map<String, Value>);

const SUMMARY_KEYS: [&str; 5] = ["category", "action", "instance", "database", "success"];

impl RuleFilter {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// Plain text of a key: a string, or the string of an `eq` operator.
    pub fn plain_text(&self, key: &str) -> Option<String> {
        match self.get(key)? {
            Value::String(value) => Some(value.clone()),
            Value::Object(map) => match map.get("eq") {
                Some(Value::String(value)) => Some(value.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn success(&self) -> Option<bool> {
        self.get("success").and_then(Value::as_bool)
    }

    /// Compact one-line description, e.g. `login · LOGIN_FAILED · failed`.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for key in SUMMARY_KEYS {
            if let Some(part) = self
                .0
                .get(key)
                .and_then(|value| filter_summary_part(key, value))
            {
                parts.push(part);
            }
        }
        for (key, value) in &self.0 {
            if SUMMARY_KEYS.contains(&key.as_str()) {
                continue;
            }
            if let Some(part) = filter_summary_part(key, value) {
                parts.push(part);
            }
        }
        if parts.is_empty() {
            i18n::t("api.any_event").to_string()
        } else {
            parts.join(" · ")
        }
    }
}

fn filter_summary_part(key: &str, value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            Some(match key {
                "instance" => i18n::t_fmt("api.summary_instance", &[("value", text)]),
                "database" => i18n::t_fmt("api.summary_database", &[("value", text)]),
                _ => text.to_string(),
            })
        }
        Value::Bool(success) => Some(if *success {
            i18n::t("api.summary_success")
        } else {
            i18n::t("api.summary_failed")
        }
        .to_string()),
        Value::Object(_) => Some(format!(
            "{} {}",
            filter_key_label(key),
            filter_operator_summary(value)?
        )),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(filter_operator_summary).collect();
            if parts.is_empty() {
                None
            } else {
                Some(format!(
                    "{} {}",
                    filter_key_label(key),
                    parts.join(i18n::t("api.and_separator"))
                ))
            }
        }
        _ => None,
    }
}

pub fn filter_key_label(key: &str) -> &str {
    match key {
        "object" => i18n::t("api.filter_key_object"),
        "application" => i18n::t("api.filter_key_application"),
        "principal" => i18n::t("api.filter_key_principal"),
        "action" => i18n::t("api.filter_key_action"),
        "category" => i18n::t("api.filter_key_category"),
        "database" => i18n::t("api.filter_key_database"),
        "instance" => i18n::t("api.filter_key_instance"),
        "client_host" => i18n::t("api.filter_key_client_host"),
        "statement" => i18n::t("api.filter_key_statement"),
        _ => key,
    }
}

/// One operator object of a text filter value, e.g. `contains DROP`.
fn filter_operator_summary(value: &Value) -> Option<String> {
    let Value::Object(map) = value else {
        return None;
    };
    if map.len() != 1 {
        return None;
    }
    let (operator, operand) = map.iter().next()?;
    let shown = match operand {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => return None,
    };
    if shown.is_empty() {
        return None;
    }
    let operator = match FilterOperator::from_key(operator) {
        Some(operator) => operator.label(),
        None => operator.as_str(),
    };
    Some(format!("{operator} {shown}"))
}

/// Text keys of an alarm rule filter, in form order.
pub const RULE_FILTER_KEYS: [&str; 9] = [
    "object",
    "application",
    "principal",
    "action",
    "category",
    "database",
    "instance",
    "client_host",
    "statement",
];

/// Maximum number of values accepted by the `in` and `not_in` operators.
pub const FILTER_IN_LIMIT: usize = 20;

/// Maximum number of AND conditions of one text filter key.
pub const FILTER_CONDITIONS_LIMIT: usize = 8;

/// Help shown next to negated operators.
pub fn filter_negation_help() -> &'static str {
    i18n::t("api.filter_negation_help")
}

/// Operator of one text filter condition. `None` means the condition is not
/// constrained.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FilterOperator {
    #[default]
    None,
    Eq,
    Contains,
    Prefix,
    Suffix,
    Ne,
    NotContains,
    NotPrefix,
    NotSuffix,
    In,
    NotIn,
    ContainsAny,
}

impl FilterOperator {
    pub const ALL: [FilterOperator; 12] = [
        FilterOperator::None,
        FilterOperator::Eq,
        FilterOperator::Contains,
        FilterOperator::Prefix,
        FilterOperator::Suffix,
        FilterOperator::Ne,
        FilterOperator::NotContains,
        FilterOperator::NotPrefix,
        FilterOperator::NotSuffix,
        FilterOperator::In,
        FilterOperator::NotIn,
        FilterOperator::ContainsAny,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterOperator::None => i18n::t("api.operator_none"),
            FilterOperator::Eq => i18n::t("api.operator_eq"),
            FilterOperator::Contains => i18n::t("api.operator_contains"),
            FilterOperator::Prefix => i18n::t("api.operator_prefix"),
            FilterOperator::Suffix => i18n::t("api.operator_suffix"),
            FilterOperator::Ne => i18n::t("api.operator_not_equal"),
            FilterOperator::NotContains => i18n::t("api.operator_not_contains"),
            FilterOperator::NotPrefix => i18n::t("api.operator_not_prefix"),
            FilterOperator::NotSuffix => i18n::t("api.operator_not_suffix"),
            FilterOperator::In => i18n::t("api.operator_in"),
            FilterOperator::NotIn => i18n::t("api.operator_not_in"),
            FilterOperator::ContainsAny => i18n::t("api.operator_contains_any"),
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|operator| operator.label() == label)
    }

    /// JSON key of the operator object; `None` for the no-constraint state.
    pub fn key(self) -> Option<&'static str> {
        match self {
            FilterOperator::None => None,
            FilterOperator::Eq => Some("eq"),
            FilterOperator::Contains => Some("contains"),
            FilterOperator::Prefix => Some("prefix"),
            FilterOperator::Suffix => Some("suffix"),
            FilterOperator::Ne => Some("ne"),
            FilterOperator::NotContains => Some("not_contains"),
            FilterOperator::NotPrefix => Some("not_prefix"),
            FilterOperator::NotSuffix => Some("not_suffix"),
            FilterOperator::In => Some("in"),
            FilterOperator::NotIn => Some("not_in"),
            FilterOperator::ContainsAny => Some("contains_any"),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|operator| operator.key() == Some(key))
    }

    pub fn needs_value(self) -> bool {
        self != FilterOperator::None
    }

    /// Negated operators match only when the event field exists.
    pub fn is_negated(self) -> bool {
        matches!(
            self,
            FilterOperator::Ne
                | FilterOperator::NotContains
                | FilterOperator::NotPrefix
                | FilterOperator::NotSuffix
                | FilterOperator::NotIn
        )
    }

    /// Operators whose value is a comma-separated list.
    pub fn uses_list(self) -> bool {
        matches!(
            self,
            FilterOperator::In | FilterOperator::NotIn | FilterOperator::ContainsAny
        )
    }
}

/// Editable state of one text filter key (its first condition).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterKeyState {
    pub operator: FilterOperator,
    pub value: String,
}

/// One additional AND condition of a text filter key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterCondition {
    pub operator: FilterOperator,
    pub value: String,
}

/// Form state of an alarm rule filter. Keys the form does not edit (unknown
/// keys, or values it cannot represent) are kept in `preserved` and emitted
/// back unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFilterForm {
    keys: [FilterKeyState; RULE_FILTER_KEYS.len()],
    extra: [Vec<FilterCondition>; RULE_FILTER_KEYS.len()],
    array: [bool; RULE_FILTER_KEYS.len()],
    success: Option<bool>,
    preserved: Map<String, Value>,
    /// Conditions and stored JSON of each loaded key: an untouched key goes
    /// back exactly as stored.
    loaded: [Option<(Vec<FilterCondition>, Value)>; RULE_FILTER_KEYS.len()],
}

impl Default for RuleFilterForm {
    fn default() -> Self {
        Self {
            keys: std::array::from_fn(|_| FilterKeyState::default()),
            extra: std::array::from_fn(|_| Vec::new()),
            array: [false; RULE_FILTER_KEYS.len()],
            success: None,
            preserved: Map::new(),
            loaded: std::array::from_fn(|_| None),
        }
    }
}

impl RuleFilterForm {
    /// Loads an existing filter into editable state, preserving every key the
    /// form cannot represent.
    pub fn from_filter(filter: &RuleFilter) -> Self {
        let mut form = Self::default();
        for (key, value) in &filter.0 {
            if let Some(index) = RULE_FILTER_KEYS
                .iter()
                .position(|name| *name == key.as_str())
            {
                if let Some(mut conditions) = parse_text_matches(value) {
                    if let Some(first) = conditions.first().cloned() {
                        form.keys[index] = FilterKeyState {
                            operator: first.operator,
                            value: first.value,
                        };
                    }
                    conditions.drain(..conditions.len().min(1));
                    form.extra[index] = conditions;
                    form.array[index] = matches!(value, Value::Array(_));
                    let loaded = form.conditions(index);
                    if !loaded.is_empty() {
                        form.loaded[index] = Some((loaded, value.clone()));
                    }
                    continue;
                }
            }
            if key == "success" {
                if let Some(success) = value.as_bool() {
                    form.success = Some(success);
                    continue;
                }
            }
            form.preserved.insert(key.clone(), value.clone());
        }
        form
    }

    pub fn key(&self, index: usize) -> &FilterKeyState {
        &self.keys[index]
    }

    pub fn key_mut(&mut self, index: usize) -> &mut FilterKeyState {
        &mut self.keys[index]
    }

    /// Additional AND conditions of a key, after its first one.
    pub fn extra(&self, index: usize) -> &[FilterCondition] {
        &self.extra[index]
    }

    #[cfg(test)]
    pub fn push_extra(&mut self, index: usize, condition: FilterCondition) {
        self.extra[index].push(condition);
    }

    #[cfg(test)]
    pub fn remove_extra(&mut self, index: usize, position: usize) -> Option<FilterCondition> {
        self.extra[index].get(position)?;
        Some(self.extra[index].remove(position))
    }

    pub fn set_extra(&mut self, index: usize, conditions: Vec<FilterCondition>) {
        self.extra[index] = conditions;
    }

    /// Whether the key is emitted as an AND array even with one condition.
    pub fn set_array(&mut self, index: usize, is_array: bool) {
        self.array[index] = is_array;
    }

    pub fn success(&self) -> Option<bool> {
        self.success
    }

    pub fn set_success(&mut self, success: Option<bool>) {
        self.success = success;
    }

    fn conditions(&self, index: usize) -> Vec<FilterCondition> {
        let mut conditions = Vec::new();
        let first = &self.keys[index];
        if first.operator != FilterOperator::None {
            conditions.push(FilterCondition {
                operator: first.operator,
                value: first.value.clone(),
            });
        }
        conditions.extend(
            self.extra[index]
                .iter()
                .filter(|condition| condition.operator != FilterOperator::None)
                .cloned(),
        );
        conditions
    }

    /// Keys of conditions the form keeps but cannot show.
    pub fn unshown(&self) -> Vec<String> {
        self.preserved
            .keys()
            .map(|key| filter_key_label(key).to_string())
            .collect()
    }

    /// Validates the editable keys and builds the filter JSON object, merging
    /// the preserved keys back in.
    pub fn to_filter(&self) -> Result<Value, String> {
        let mut map = self.preserved.clone();
        for (index, name) in RULE_FILTER_KEYS.iter().enumerate() {
            let label = filter_key_label(name);
            let conditions = self.conditions(index);
            if let Some((loaded, stored)) = &self.loaded[index] {
                if *loaded == conditions {
                    map.insert((*name).to_string(), stored.clone());
                    continue;
                }
            }
            if !conditions.is_empty() && self.preserved.contains_key(*name) {
                return Err(i18n::t_fmt(
                    "api.filter_preserved_conflict",
                    &[("label", label)],
                ));
            }
            if conditions.is_empty() {
                if self.array[index] {
                    return Err(i18n::t_fmt(
                        "api.filter_condition_required",
                        &[("label", label)],
                    ));
                }
                continue;
            }
            if conditions.len() > FILTER_CONDITIONS_LIMIT {
                let limit = FILTER_CONDITIONS_LIMIT.to_string();
                return Err(i18n::t_fmt(
                    "api.filter_max_conditions",
                    &[("label", label), ("limit", &limit)],
                ));
            }
            let mut seen: Vec<FilterOperator> = Vec::new();
            let mut objects = Vec::new();
            for condition in &conditions {
                if seen.contains(&condition.operator) {
                    let operator = condition.operator.label();
                    return Err(i18n::t_fmt(
                        "api.filter_duplicate_operator",
                        &[("label", label), ("operator", operator)],
                    ));
                }
                seen.push(condition.operator);
                objects.push(condition_value(condition, label)?);
            }
            let single = objects.len() == 1 && !self.array[index];
            let value = if single && conditions[0].operator == FilterOperator::Eq {
                json!(conditions[0].value.trim())
            } else if single {
                objects.into_iter().next().unwrap_or(Value::Null)
            } else {
                Value::Array(objects)
            };
            map.insert((*name).to_string(), value);
        }
        if let Some(success) = self.success {
            map.insert("success".to_string(), json!(success));
        }
        Ok(Value::Object(map))
    }
}

/// One stored text filter value: a plain string, an operator object or an AND
/// array of operator objects.
fn parse_text_matches(value: &Value) -> Option<Vec<FilterCondition>> {
    match value {
        Value::String(text) => Some(vec![FilterCondition {
            operator: if text.trim().is_empty() {
                FilterOperator::None
            } else {
                FilterOperator::Eq
            },
            value: text.clone(),
        }]),
        Value::Object(_) => parse_condition(value).map(|condition| vec![condition]),
        Value::Array(items) => items.iter().map(parse_condition).collect(),
        _ => None,
    }
}

fn parse_condition(value: &Value) -> Option<FilterCondition> {
    let Value::Object(map) = value else {
        return None;
    };
    if map.len() != 1 {
        return None;
    }
    let (operator, operand) = map.iter().next()?;
    let operator = FilterOperator::from_key(operator)?;
    match operand {
        Value::String(text) if !operator.uses_list() => Some(FilterCondition {
            operator,
            value: text.clone(),
        }),
        Value::Array(items) if operator.uses_list() => {
            let values: Vec<&str> = items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()?;
            Some(FilterCondition {
                operator,
                value: values.join(", "),
            })
        }
        _ => None,
    }
}

fn condition_value(condition: &FilterCondition, label: &str) -> Result<Value, String> {
    let mut object = Map::new();
    if condition.operator.uses_list() {
        object.insert(
            condition.operator.key().unwrap_or_default().to_string(),
            json!(list_values(&condition.value, label)?),
        );
        return Ok(Value::Object(object));
    }
    let text = required_filter_value(&condition.value, label)?;
    object.insert(
        condition.operator.key().unwrap_or_default().to_string(),
        json!(text),
    );
    Ok(Value::Object(object))
}

fn required_filter_value(value: &str, label: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        Err(i18n::t_fmt("api.filter_value_required", &[("label", label)]))
    } else {
        Ok(value.to_string())
    }
}

fn list_values(value: &str, label: &str) -> Result<Vec<String>, String> {
    let values: Vec<String> = value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    if values.is_empty() {
        return Err(i18n::t_fmt(
            "api.filter_list_required",
            &[("label", label)],
        ));
    }
    if values.len() > FILTER_IN_LIMIT {
        let limit = FILTER_IN_LIMIT.to_string();
        return Err(i18n::t_fmt(
            "api.filter_max_values",
            &[("label", label), ("limit", &limit)],
        ));
    }
    Ok(values)
}

#[derive(Debug, Clone, Deserialize)]
pub struct AlarmRule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub filter: RuleFilter,
    #[serde(default)]
    pub group_by: Vec<String>,
    #[serde(default)]
    pub threshold: i64,
    #[serde(default)]
    pub window_seconds: i64,
    #[serde(default)]
    #[allow(dead_code)]
    pub notify_channel: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub notify_target: Option<String>,
    #[serde(default)]
    pub silence_minutes: i64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    #[allow(dead_code)]
    pub created_at: Option<String>,
    /// Notification channels of the rule (`[]` when it only logs).
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub channels: Vec<ChannelRef>,
    /// Conditions on top of the filter; absent when unset.
    #[serde(flatten)]
    pub conditions: RuleConditions,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ChannelRef {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_empty_string")]
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Incident {
    pub id: String,
    #[serde(default)]
    pub rule_id: String,
    #[serde(default)]
    pub rule_name: String,
    #[serde(default)]
    pub group_key: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub event_count: i64,
    #[serde(default)]
    pub opened_at: Option<String>,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default)]
    pub closed_at: Option<String>,
}

/// Rule snapshot of `GET /api/incidents/{id}`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncidentRule {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub filter: RuleFilter,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub group_by: Vec<String>,
    #[serde(default)]
    pub threshold: i64,
    #[serde(default)]
    pub window_seconds: i64,
    #[serde(default)]
    pub silence_minutes: i64,
    #[serde(default)]
    pub notify_channel: String,
    #[serde(flatten)]
    pub conditions: RuleConditions,
}

/// Evaluated time range of an incident (RFC 3339).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncidentRange {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
}

/// One step of an incident's history: `opened`, `acknowledged` or `resolved`.
#[derive(Debug, Clone, Deserialize)]
pub struct IncidentActivity {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IncidentNote {
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub created_at: String,
}

/// One baseline change covered by a `baseline` incident, as
/// `GET /api/incidents/{id}` sends it inside `changes`.
#[derive(Debug, Clone, Deserialize, Default, PartialEq, Eq)]
pub struct IncidentChange {
    #[serde(default)]
    pub id: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub detected_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub section: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub key: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub rollback: Option<String>,
}

/// `GET /api/incidents/{id}`: the incident plus its rule, group and history.
#[derive(Debug, Clone, Deserialize)]
pub struct IncidentDetail {
    #[serde(flatten)]
    pub incident: Incident,
    #[serde(default)]
    pub rule: IncidentRule,
    #[serde(default, deserialize_with = "null_to_empty_map")]
    pub group: BTreeMap<String, String>,
    #[serde(default)]
    pub range: IncidentRange,
    #[serde(default)]
    pub notified_at: Option<String>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub activity: Vec<IncidentActivity>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub notes: Vec<IncidentNote>,
    /// Baseline changes covered by a `baseline` incident; `[]` for normal
    /// incidents.
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub changes: Vec<IncidentChange>,
    /// Distinct statements among the related events (audit parts sharing
    /// `occurred_at` and `session_id` count once).
    #[serde(default)]
    pub distinct_statements: i64,
    #[serde(default)]
    pub acknowledged_at: Option<String>,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ValueCount {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub count: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncidentTops {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub actions: Vec<ValueCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub objects: Vec<ValueCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub databases: Vec<ValueCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub client_hosts: Vec<ValueCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub principals: Vec<ValueCount>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SeriesPoint {
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub count: i64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncidentSeries {
    #[serde(default)]
    pub bucket_seconds: i64,
    #[serde(default)]
    pub threshold: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub points: Vec<SeriesPoint>,
}

/// `GET /api/incidents/{id}/breakdown`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct IncidentBreakdown {
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub distinct_statements: i64,
    #[serde(default)]
    pub tops: IncidentTops,
    #[serde(default)]
    pub series: IncidentSeries,
}

fn null_to_empty_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<BTreeMap<String, String>>::deserialize(deserializer).map(Option::unwrap_or_default)
}

pub fn event_detail_path(id: &str) -> String {
    format!("/api/events/{}", encode_query_value(id))
}

pub fn parse_event_detail(body: &[u8]) -> Result<EventDetail, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("api.invalid_event_detail", &[("err", &err.to_string())])
    })
}

pub fn parse_incident_detail(body: &[u8]) -> Result<IncidentDetail, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("api.invalid_incident_detail", &[("err", &err.to_string())])
    })
}

pub fn parse_incident_breakdown(body: &[u8]) -> Result<IncidentBreakdown, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_incident_breakdown",
            &[("err", &err.to_string())],
        )
    })
}

pub fn parse_incident_events(body: &[u8]) -> Result<EventsResponse, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_incident_events",
            &[("err", &err.to_string())],
        )
    })
}

/// Related-events page of an incident, preserving additive split/group fields.
pub fn parse_incident_audit_events(body: &[u8]) -> Result<AuditEventsResponse, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_incident_events",
            &[("err", &err.to_string())],
        )
    })
}

pub const INCIDENT_EVENTS_PAGE: usize = 50;
pub const MAX_INCIDENT_NOTE_CHARS: usize = 2000;

pub fn incident_detail_path(id: &str) -> String {
    format!("/api/incidents/{}", encode_query_value(id))
}

pub fn incident_breakdown_path(id: &str) -> String {
    format!("{}/breakdown", incident_detail_path(id))
}

pub fn incident_notes_path(id: &str) -> String {
    format!("{}/notes", incident_detail_path(id))
}

/// The JSON page at `offset`, or with `csv` the full related-events export.
pub fn incident_events_path(id: &str, offset: usize, csv: bool) -> String {
    let base = format!("{}/events", incident_detail_path(id));
    if csv {
        format!("{base}?format=csv")
    } else {
        format!("{base}?limit={INCIDENT_EVENTS_PAGE}&offset={offset}")
    }
}

/// Trims a note and enforces the control plane's 1 to 2000 character limit.
pub fn validate_incident_note(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(i18n::t("api.note_empty").to_string());
    }
    if text.chars().count() > MAX_INCIDENT_NOTE_CHARS {
        let limit = MAX_INCIDENT_NOTE_CHARS.to_string();
        return Err(i18n::t_fmt("api.note_too_long", &[("limit", &limit)]));
    }
    Ok(text.to_string())
}

/// Filter over incident statuses in the Alarms pane. `Active` keeps the
/// existing default of open + acknowledged incidents; `All` includes
/// resolved ones in a single request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IncidentStatus {
    #[default]
    Active,
    Open,
    Ack,
    Resolved,
    All,
}

impl IncidentStatus {
    /// Cycle order: from the default active state the next value is `all`,
    /// followed by `open`, `ack` and `resolved`.
    pub const ALL: [IncidentStatus; 5] = [
        IncidentStatus::All,
        IncidentStatus::Open,
        IncidentStatus::Ack,
        IncidentStatus::Resolved,
        IncidentStatus::Active,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IncidentStatus::Active => i18n::t("api.incident_status_active"),
            IncidentStatus::Open => i18n::t("api.incident_status_open"),
            IncidentStatus::Ack => i18n::t("api.incident_status_ack"),
            IncidentStatus::Resolved => i18n::t("api.incident_status_resolved"),
            IncidentStatus::All => i18n::t("api.incident_status_all"),
        }
    }

    /// Status values requested from `GET /api/incidents` for this filter.
    pub fn api_statuses(self) -> &'static [&'static str] {
        match self {
            IncidentStatus::Active => &["open", "ack"],
            IncidentStatus::Open => &["open"],
            IncidentStatus::Ack => &["ack"],
            IncidentStatus::Resolved => &["resolved"],
            IncidentStatus::All => &["all"],
        }
    }

    pub fn next(self) -> IncidentStatus {
        let index = Self::ALL
            .iter()
            .position(|status| *status == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[allow(dead_code)]
pub struct AlarmPreviewRange {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AlarmPreviewGroup {
    #[serde(default)]
    pub key: Value,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub last_at: Option<String>,
    #[serde(default)]
    pub breaching: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AlarmPreview {
    #[serde(default)]
    #[allow(dead_code)]
    pub range: AlarmPreviewRange,
    #[serde(default)]
    pub matched: i64,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    #[allow(dead_code)]
    pub threshold: i64,
    #[serde(default)]
    #[allow(dead_code)]
    pub window_seconds: i64,
    #[serde(default)]
    pub group_by: Vec<String>,
    #[serde(default)]
    pub groups: Vec<AlarmPreviewGroup>,
    #[serde(default)]
    pub breaching_groups: i64,
    #[serde(default)]
    pub sample: Vec<Event>,
}

/// Alarm data is fetched best-effort: the alarm endpoints failing must not
/// take down the rest of the console.
#[derive(Debug, Clone, Default)]
pub struct Alarms {
    pub rules: Vec<AlarmRule>,
    pub incidents: Vec<Incident>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub overview: Overview,
    pub events: AuditEventsResponse,
    pub instances: Vec<Instance>,
    pub databases: Vec<Database>,
    pub agents: Vec<Agent>,
    pub alarms: Alarms,
}

/// Range presets of the dashboard (`GET /api/dashboard?range=`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DashRange {
    #[default]
    Last24h,
    Last7d,
    Last30d,
    All,
}

impl DashRange {
    pub const ALL: [DashRange; 4] = [
        DashRange::Last24h,
        DashRange::Last7d,
        DashRange::Last30d,
        DashRange::All,
    ];
    /// Fixed windows accepted by the noise/exclusions endpoints.
    pub const NOISE: [DashRange; 3] = [DashRange::Last24h, DashRange::Last7d, DashRange::Last30d];

    pub fn key(self) -> &'static str {
        match self {
            DashRange::Last24h => "24h",
            DashRange::Last7d => "7d",
            DashRange::Last30d => "30d",
            DashRange::All => "all",
        }
    }

    /// Compact range button label (`24h`, `7d`, `30d`, `All`).
    pub fn label(self) -> &'static str {
        match self {
            DashRange::Last24h => "24h",
            DashRange::Last7d => "7d",
            DashRange::Last30d => "30d",
            DashRange::All => i18n::t("api.range_all_short"),
        }
    }

    /// Header and empty-state window label (`last 24 h`, ..., `all time`).
    pub fn window_label(self) -> &'static str {
        match self {
            DashRange::Last24h => i18n::t("api.window_24h"),
            DashRange::Last7d => i18n::t("api.window_7d"),
            DashRange::Last30d => i18n::t("api.window_30d"),
            DashRange::All => i18n::t("api.window_all"),
        }
    }

    pub fn next(self) -> DashRange {
        match self {
            DashRange::Last24h => DashRange::Last7d,
            DashRange::Last7d => DashRange::Last30d,
            DashRange::Last30d => DashRange::All,
            DashRange::All => DashRange::Last24h,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardRange {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub bucket_seconds: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardTotals {
    #[serde(default)]
    pub events: i64,
    #[serde(default)]
    pub failed: i64,
    #[serde(default)]
    pub failed_logins: i64,
    #[serde(default)]
    pub ddl: i64,
    #[serde(default)]
    pub permission: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[allow(dead_code)]
pub struct DashboardCategories {
    #[serde(default)]
    pub login: i64,
    #[serde(default)]
    pub ddl: i64,
    #[serde(default)]
    pub dml: i64,
    #[serde(default)]
    pub permission: i64,
    #[serde(default)]
    pub admin: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardPoint {
    #[serde(default)]
    pub t: String,
    /// Exclusive end of the bucket; empty from a server that does not send it.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub end: String,
    #[serde(default)]
    pub login: i64,
    #[serde(default)]
    pub ddl: i64,
    #[serde(default)]
    pub dml: i64,
    #[serde(default)]
    pub permission: i64,
    #[serde(default)]
    pub admin: i64,
    #[serde(default)]
    pub failed: i64,
}

impl DashboardPoint {
    pub fn total(&self) -> i64 {
        self.login + self.ddl + self.dml + self.permission + self.admin
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TopPrincipal {
    #[serde(default)]
    pub principal: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub last_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TopHost {
    #[serde(default)]
    pub client_host: String,
    #[serde(default)]
    pub count: i64,
    #[serde(default)]
    pub last_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FleetItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub agent_online: bool,
    #[serde(default)]
    pub agent_last_seen_at: Option<String>,
    #[serde(default)]
    pub last_event_at: Option<String>,
    #[serde(default)]
    pub events_in_range: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Fleet {
    #[serde(default)]
    pub instances: i64,
    #[serde(default)]
    pub agents_online: i64,
    #[serde(default)]
    pub agents_offline: i64,
    #[serde(default)]
    pub instances_without_agent: i64,
    #[serde(default)]
    pub items: Vec<FleetItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardIncidents {
    #[serde(default)]
    pub open: i64,
    #[serde(default)]
    pub ack: i64,
    #[serde(default)]
    pub latest: Vec<Incident>,
}

/// Counters of the window immediately before the selected one. The API sends
/// `previous: null` for `range=all`, so every counter is also tolerated as
/// missing or null.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardPrevious {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub events: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub failed: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub failed_logins: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub ddl: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub permission_changes: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardDatabaseCount {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub database_name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardObjectCount {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub object_name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardApplicationCount {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub application_name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAgentVersion {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub version: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardInstanceRef {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
}

/// Additive attention block of the Panel (S3). Older control planes omit it,
/// so `Dashboard::attention` stays optional; every field tolerates missing or
/// null values.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAttention {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub items: Vec<DashboardAttentionItem>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub integrity: DashboardAttentionIntegrity,
    #[serde(default, deserialize_with = "null_as_default")]
    pub deliveries: DashboardAttentionDeliveries,
    #[serde(default, deserialize_with = "null_as_default")]
    pub baseline: DashboardAttentionBaseline,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub maintenance_active: Vec<DashboardMaintenanceWindow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAttentionItem {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub code: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub severity: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub instance_name: Option<String>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub count: i64,
    #[serde(default)]
    pub last_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAttentionIntegrity {
    #[serde(default)]
    pub last_seal_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub missing_hours: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub instances: Vec<DashboardIntegrityInstance>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[allow(dead_code)]
pub struct DashboardIntegrityInstance {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default)]
    pub last_seal_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub missing_hours: i64,
    #[serde(default)]
    pub valid: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAttentionDeliveries {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub failed: i64,
    #[serde(default)]
    pub last_failed_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardAttentionBaseline {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub changes: i64,
    #[serde(default)]
    pub last_change_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardMaintenanceWindow {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    #[allow(dead_code)]
    pub id: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub instance_name: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub starts_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub ends_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub note: String,
}

/// One row of the Panel's recent-incident list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DashboardRecentIncident {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub rule_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub rule_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub status: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub group_key: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub event_count: i64,
    #[serde(default)]
    pub opened_at: Option<String>,
    #[serde(default)]
    pub last_event_at: Option<String>,
}

impl DashboardRecentIncident {
    /// Adapts the legacy `incidents.latest` rows so the Panel keeps its old
    /// incident list when the API does not send `recent_incidents` yet.
    pub fn from_incident(incident: &Incident) -> Self {
        Self {
            id: incident.id.clone(),
            rule_id: incident.rule_id.clone(),
            rule_name: incident.rule_name.clone(),
            status: incident.status.clone(),
            group_key: incident.group_key.clone(),
            event_count: incident.event_count,
            opened_at: incident.opened_at.clone(),
            last_event_at: incident.last_event_at.clone(),
        }
    }
}

/// Direction of a counter against its previous window. `NoPrevious` and
/// `NoBase` are neutral: there is no meaningful percentage to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeltaTrend {
    Up,
    Down,
    Flat,
    NoPrevious,
    NoBase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DashboardDelta {
    pub trend: DeltaTrend,
    pub change: i64,
    pub percent: Option<i64>,
}

impl DashboardDelta {
    pub fn label(self) -> String {
        match self.trend {
            DeltaTrend::Up => format!("↑ +{} %", self.percent.unwrap_or(0)),
            DeltaTrend::Down => format!("↓ {} %", self.percent.unwrap_or(0)),
            DeltaTrend::Flat => "→ 0 %".to_string(),
            DeltaTrend::NoPrevious => i18n::t("api.delta_no_previous").to_string(),
            DeltaTrend::NoBase => i18n::t("api.delta_no_base").to_string(),
        }
    }
}

/// Delta of `current` against the previous window. A missing previous window
/// or a zero/negative base is neutral instead of an infinite percentage.
pub fn dashboard_delta(current: i64, previous: Option<i64>) -> DashboardDelta {
    match previous {
        None => DashboardDelta {
            trend: DeltaTrend::NoPrevious,
            change: 0,
            percent: None,
        },
        Some(previous) if previous <= 0 => DashboardDelta {
            trend: DeltaTrend::NoBase,
            change: current - previous,
            percent: None,
        },
        Some(previous) => {
            let change = current - previous;
            let percent = ((change as f64 / previous as f64) * 100.0).round() as i64;
            let trend = match change {
                change if change > 0 => DeltaTrend::Up,
                change if change < 0 => DeltaTrend::Down,
                _ => DeltaTrend::Flat,
            };
            DashboardDelta {
                trend,
                change,
                percent: Some(percent),
            }
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Dashboard {
    #[serde(default)]
    pub range: DashboardRange,
    #[serde(default)]
    pub totals: DashboardTotals,
    #[serde(default)]
    #[allow(dead_code)]
    pub by_category: DashboardCategories,
    #[serde(default)]
    pub series: Vec<DashboardPoint>,
    #[serde(default)]
    pub top_failed_principals: Vec<TopPrincipal>,
    #[serde(default)]
    pub top_failed_hosts: Vec<TopHost>,
    #[serde(default)]
    pub recent_changes: Vec<Event>,
    #[serde(default)]
    pub fleet: Fleet,
    #[serde(default)]
    pub incidents: DashboardIncidents,
    /// Previous equal-length window, `None` for `range=all` or when omitted.
    #[serde(default)]
    pub previous: Option<DashboardPrevious>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub by_database: Vec<DashboardDatabaseCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub top_objects: Vec<DashboardObjectCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub top_applications: Vec<DashboardApplicationCount>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub recent_incidents: Vec<DashboardRecentIncident>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub agents_by_version: Vec<DashboardAgentVersion>,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub certs_expiring_30d: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub instances_without_inventory: Vec<DashboardInstanceRef>,
    /// Additive attention block; `None` from an older control plane.
    #[serde(default)]
    pub attention: Option<DashboardAttention>,
}

/// What a dashboard click drills into.
#[derive(Debug, Clone)]
pub enum DashboardTarget {
    Bucket {
        t: String,
        end: String,
    },
    Events,
    Failed,
    FailedLogins,
    Ddl,
    Permission,
    Principal(String),
    Host(String),
    Instance(String),
    Database {
        instance_id: String,
        database_name: String,
    },
    Object(String),
    Change(Box<Event>),
}

/// `[t, end)` of a bucket as RFC3339 bounds, `None` when `t` is not a time.
pub fn bucket_window(t: &str, end: &str, bucket_seconds: i64) -> Option<(String, String)> {
    let start = DateTime::parse_from_rfc3339(t).ok()?.with_timezone(&Utc);
    let end = crate::format::bucket_end(start, end, bucket_seconds);
    Some((
        start.to_rfc3339_opts(SecondsFormat::Secs, true),
        end.to_rfc3339_opts(SecondsFormat::Secs, true),
    ))
}

/// A one-second margin around an event time, to open exactly that event.
fn event_window(occurred_at: &str) -> Option<(String, String)> {
    let at = DateTime::parse_from_rfc3339(occurred_at)
        .ok()?
        .with_timezone(&Utc);
    let second = ChronoDuration::seconds(1);
    Some((
        (at - second).to_rfc3339_opts(SecondsFormat::Secs, true),
        (at + second).to_rfc3339_opts(SecondsFormat::Secs, true),
    ))
}

/// Audit log filters for an alarm rule's event filter.
pub fn filters_for_rule_filter(filter: &RuleFilter) -> Filters {
    let mut out = Filters::cleared();
    let non_blank = |value: Option<String>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    out.category = non_blank(filter.plain_text("category"));
    out.q = non_blank(filter.plain_text("action")).unwrap_or_default();
    out.success = filter.success();
    out.instance = non_blank(filter.plain_text("instance"));
    out.database = non_blank(filter.plain_text("database"));
    out
}

/// Audit log filters for a dashboard click.
pub fn dashboard_filters(
    target: &DashboardTarget,
    range: &DashboardRange,
    instance: Option<&str>,
) -> Filters {
    let window = if range.from.is_empty() || range.to.is_empty() {
        None
    } else {
        Some((range.from.clone(), range.to.clone()))
    };
    let mut filters = Filters {
        instance: instance.map(str::to_string),
        window,
        ..Filters::default()
    };
    match target {
        DashboardTarget::Bucket { t, end } => {
            if let Some(window) = bucket_window(t, end, range.bucket_seconds) {
                filters.window = Some(window);
            }
        }
        DashboardTarget::Events => {}
        DashboardTarget::Failed => filters.success = Some(false),
        DashboardTarget::FailedLogins => {
            filters.category = Some("login".to_string());
            filters.success = Some(false);
        }
        DashboardTarget::Ddl => filters.category = Some("ddl".to_string()),
        DashboardTarget::Permission => filters.category = Some("permission".to_string()),
        DashboardTarget::Principal(value) | DashboardTarget::Host(value) => {
            filters.category = Some("login".to_string());
            filters.success = Some(false);
            filters.q = value.clone();
        }
        DashboardTarget::Instance(id) => {
            filters.instance = Some(id.clone());
            filters.window = None;
        }
        DashboardTarget::Database {
            instance_id,
            database_name,
        } => {
            filters.instance = Some(instance_id.clone());
            filters.database = Some(database_name.clone());
        }
        DashboardTarget::Object(name) => filters.object = Some(name.clone()),
        DashboardTarget::Change(event) => {
            filters.instance = Some(event.instance_id.clone());
            filters.category = Some(event.category.clone());
            if let Some(window) = event_window(&event.occurred_at) {
                filters.window = Some(window);
            }
        }
    }
    filters
}

pub fn dashboard_path(range: DashRange, instance: Option<&str>) -> String {
    let mut query = vec![format!("range={}", range.key())];
    push_param(&mut query, "instance", instance);
    path_with_query("/api/dashboard", query)
}

pub fn fetch_dashboard(
    base: &str,
    token: &str,
    range: DashRange,
    instance: Option<&str>,
    tls: &TlsConfig,
) -> Result<Dashboard, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, &dashboard_path(range, instance))
}

pub fn normalize_api_base(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

/// Platform conventions for the installer-written API base file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Both variants are exercised by tests; one exists per OS.
pub enum ApiBaseConfigPlatform {
    Unix,
    Windows,
}

/// `%APPDATA%\SQL Audit Platform\api-base.txt` on Windows and
/// `$XDG_CONFIG_HOME/sql-audit/api-base.txt` (falling back to
/// `$HOME/.config/sql-audit/api-base.txt`) on Unix.
pub fn api_base_config_path_for(
    platform: ApiBaseConfigPlatform,
    env: impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let non_blank = |name: &str| {
        env(name)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    match platform {
        ApiBaseConfigPlatform::Windows => non_blank("APPDATA")
            .map(|base| Path::new(&base).join("SQL Audit Platform").join("api-base.txt")),
        ApiBaseConfigPlatform::Unix => {
            let base = non_blank("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| non_blank("HOME").map(|home| Path::new(&home).join(".config")))?;
            Some(base.join("sql-audit").join("api-base.txt"))
        }
    }
}

#[cfg(windows)]
fn current_api_base_config_platform() -> ApiBaseConfigPlatform {
    ApiBaseConfigPlatform::Windows
}

#[cfg(not(windows))]
fn current_api_base_config_platform() -> ApiBaseConfigPlatform {
    ApiBaseConfigPlatform::Unix
}

/// Installer config location from the current environment.
pub fn api_base_config_path_from_env() -> Option<PathBuf> {
    api_base_config_path_for(current_api_base_config_platform(), |name| {
        std::env::var(name).ok()
    })
}

/// Reads and validates the installer API base file. Missing, unreadable,
/// empty or non-http(s) values are ignored.
pub fn read_api_base_config(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    Some(normalize_api_base(trimmed))
}

pub fn resolve_api_base_with_installer(
    args: impl IntoIterator<Item = String>,
    env_value: Option<String>,
    installer: Option<&str>,
) -> String {
    resolve_api_base_with_sources(args, env_value, None, installer).value
}

pub fn resolve_api_base(
    args: impl IntoIterator<Item = String>,
    env_value: Option<String>,
) -> String {
    let server_config = server_config_path_from_env()
        .as_deref()
        .and_then(read_server_config);
    let installer = api_base_config_path_from_env()
        .as_deref()
        .and_then(read_api_base_config);
    resolve_api_base_with_sources(args, env_value, server_config.as_ref(), installer.as_deref()).value
}

/// Persistent desktop connection file next to the installer `api-base.txt`.
pub const SERVER_CONFIG_FILE: &str = "server.conf";
/// Imported public CA certificate copied beside `server.conf`.
pub const SERVER_CA_FILE: &str = "server-ca.pem";

/// User server connection stored in `server.conf`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerConfig {
    pub url: Option<String>,
    pub ca_cert: Option<String>,
}

/// Which source supplied the effective API base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiBaseSource {
    Flag,
    Env,
    ServerConfig,
    Installer,
    Default,
}

/// Effective API base and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedApiBase {
    pub value: String,
    pub source: ApiBaseSource,
}

/// `%APPDATA%\SQL Audit Platform\server.conf` on Windows and
/// `$XDG_CONFIG_HOME/sql-audit/server.conf` (falling back to
/// `$HOME/.config/sql-audit/server.conf`) on Unix.
pub fn server_config_path_for(
    platform: ApiBaseConfigPlatform,
    env: impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let non_blank = |name: &str| {
        env(name)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let dir = match platform {
        ApiBaseConfigPlatform::Windows => {
            non_blank("APPDATA").map(|base| Path::new(&base).join("SQL Audit Platform"))
        }
        ApiBaseConfigPlatform::Unix => non_blank("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| non_blank("HOME").map(|home| Path::new(&home).join(".config")))
            .map(|base| base.join("sql-audit")),
    }?;
    Some(dir.join(SERVER_CONFIG_FILE))
}

pub fn server_config_path_from_env() -> Option<PathBuf> {
    server_config_path_for(current_api_base_config_platform(), |name| {
        std::env::var(name).ok()
    })
}

/// Parses `server.conf`: `key=value` lines, comments and blanks ignored, the
/// last value of a key wins. Unknown keys are ignored.
pub fn parse_server_config(text: &str) -> ServerConfig {
    let mut config = ServerConfig::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "url" => {
                config.url = (!value.is_empty()).then(|| normalize_api_base(value));
            }
            "ca_cert" => {
                config.ca_cert = (!value.is_empty()).then(|| value.to_string());
            }
            _ => {}
        }
    }
    config
}

pub fn server_config_contents(config: &ServerConfig) -> String {
    let mut contents = String::new();
    if let Some(url) = config.url.as_deref().map(str::trim).filter(|url| !url.is_empty()) {
        contents.push_str(&format!("url={}\n", normalize_api_base(url)));
    }
    if let Some(ca) = config.ca_cert.as_deref().map(str::trim).filter(|ca| !ca.is_empty()) {
        contents.push_str(&format!("ca_cert={ca}\n"));
    }
    contents
}

/// Reads and parses `server.conf`; a missing or unreadable file is `None`.
pub fn read_server_config(path: &Path) -> Option<ServerConfig> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| parse_server_config(&text))
}

/// Validates a server base URL: http/https only, no plaintext http to a
/// remote host; trims and removes trailing slashes.
pub fn validate_api_base(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(i18n::t("api.api_base_empty").to_string());
    }
    let Some((scheme, host)) = base_scheme_and_host(trimmed) else {
        return Err(i18n::t_fmt("api.api_base_invalid", &[("url", trimmed)]));
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || host.is_empty()
        || host.chars().any(char::is_whitespace)
    {
        return Err(i18n::t_fmt("api.api_base_invalid", &[("url", trimmed)]));
    }
    if scheme.eq_ignore_ascii_case("http") && !is_loopback_host(host) {
        return Err(i18n::t_fmt("api.api_base_http_remote", &[("host", host)]));
    }
    Ok(normalize_api_base(trimmed))
}

pub fn base_is_loopback(base: &str) -> bool {
    base_scheme_and_host(base).is_some_and(|(_, host)| is_loopback_host(host))
}

pub fn resolve_api_base_with_sources(
    args: impl IntoIterator<Item = String>,
    env_value: Option<String>,
    server_config: Option<&ServerConfig>,
    installer: Option<&str>,
) -> ResolvedApiBase {
    let mut args = args.into_iter();
    let _program = args.next();
    while let Some(arg) = args.next() {
        if arg == "--api" {
            if let Some(value) = args.next() {
                if !value.trim().is_empty() {
                    return ResolvedApiBase {
                        value: normalize_api_base(&value),
                        source: ApiBaseSource::Flag,
                    };
                }
            }
        } else if let Some(value) = arg.strip_prefix("--api=") {
            if !value.trim().is_empty() {
                return ResolvedApiBase {
                    value: normalize_api_base(value),
                    source: ApiBaseSource::Flag,
                };
            }
        }
    }
    if let Some(env_value) = env_value {
        if !env_value.trim().is_empty() {
            return ResolvedApiBase {
                value: normalize_api_base(&env_value),
                source: ApiBaseSource::Env,
            };
        }
    }
    if let Some(url) = server_config.and_then(|config| config.url.as_deref()) {
        if let Ok(value) = validate_api_base(url) {
            return ResolvedApiBase {
                value,
                source: ApiBaseSource::ServerConfig,
            };
        }
    }
    if let Some(installer) = installer {
        if let Ok(value) = validate_api_base(installer) {
            return ResolvedApiBase {
                value,
                source: ApiBaseSource::Installer,
            };
        }
    }
    ResolvedApiBase {
        value: DEFAULT_API_BASE.to_string(),
        source: ApiBaseSource::Default,
    }
}

/// Writes bytes through a sibling temp file and renames it into place.
fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| {
                i18n::t_fmt(
                    "api.server_config_create_dir_failed",
                    &[("path", &parent.display().to_string()), ("err", &err.to_string())],
                )
            })?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let write_error = |err: &dyn std::fmt::Display| {
        i18n::t_fmt(
            "api.server_config_write_failed",
            &[("path", &path.display().to_string()), ("err", &err.to_string())],
        )
    };
    std::fs::write(&temp, bytes).map_err(|err| write_error(&err))?;
    if let Err(err) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(write_error(&err));
    }
    Ok(())
}

/// Validates the URL and optional CA path, imports the CA into the config
/// directory as `server-ca.pem`, and writes `server.conf`. Nothing is written
/// when validation fails.
pub fn save_server_settings(
    config_path: &Path,
    url: &str,
    ca_cert: &str,
) -> Result<ServerConfig, String> {
    let url = validate_api_base(url)?;
    let config_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    let destination = config_dir.join(SERVER_CA_FILE);
    let ca_input = ca_cert.trim();
    let ca_bytes = if ca_input.is_empty() {
        None
    } else {
        TlsConfig::from_ca_file(ca_input)?;
        let bytes = std::fs::read(ca_input).map_err(|err| {
            i18n::t_fmt(
                "api.ca_file_load_failed",
                &[("path", ca_input), ("err", &err.to_string())],
            )
        })?;
        Some(bytes)
    };
    let config = ServerConfig {
        url: Some(url),
        ca_cert: ca_bytes.as_ref().map(|_| SERVER_CA_FILE.to_string()),
    };
    if let Some(bytes) = &ca_bytes {
        write_file_atomic(&destination, bytes)?;
    }
    let contents = server_config_contents(&config);
    write_file_atomic(config_path, contents.as_bytes())?;
    if ca_bytes.is_none() {
        match std::fs::remove_file(&destination) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(i18n::t_fmt(
                    "api.server_config_remove_ca_failed",
                    &[("path", &destination.display().to_string()), ("err", &err.to_string())],
                ));
            }
        }
    }
    Ok(config)
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        let value = if arg == name {
            iter.next().map(String::as_str)
        } else {
            arg.strip_prefix(prefix.as_str())
        };
        if let Some(value) = value {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn non_blank(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
enum TokenPlatform {
    Windows,
    Other,
}

#[cfg(windows)]
fn current_token_platform() -> TokenPlatform {
    TokenPlatform::Windows
}

#[cfg(not(windows))]
fn current_token_platform() -> TokenPlatform {
    TokenPlatform::Other
}

fn join_path(base: &str, parts: &[&str], separator: char) -> String {
    let mut path = base.trim().trim_end_matches(['/', '\\']).to_string();
    for part in parts {
        if !path.is_empty() {
            path.push(separator);
        }
        path.push_str(part);
    }
    path
}

fn default_token_paths(
    env: &impl Fn(&str) -> Option<String>,
    platform: TokenPlatform,
) -> Vec<String> {
    let mut paths = vec![DEFAULT_TOKEN_FILE.to_string()];
    match platform {
        TokenPlatform::Windows => {
            if let Some(base) = non_blank(env("APPDATA")) {
                paths.push(join_path(
                    &base,
                    &["SQL Audit Platform", "admin.token"],
                    '\\',
                ));
            }
            if let Some(base) = non_blank(env("ProgramData")) {
                paths.push(join_path(
                    &base,
                    &["SQL Audit Platform", "admin.token"],
                    '\\',
                ));
                paths.push(join_path(
                    &base,
                    &["SQL Audit Platform", "platform", "admin.token"],
                    '\\',
                ));
            }
        }
        TokenPlatform::Other => {
            if let Some(base) = non_blank(env("XDG_CONFIG_HOME")) {
                paths.push(join_path(
                    &base,
                    &["sql-audit-platform", "admin.token"],
                    '/',
                ));
            }
            paths.push("/var/lib/sql-audit-platform/admin.token".to_string());
        }
    }
    paths
}

/// Default token file locations in resolution order, for display and discovery.
pub fn token_search_paths() -> Vec<String> {
    let env = |name: &str| std::env::var(name).ok();
    default_token_paths(&env, current_token_platform())
}

/// Default token paths that may be read for `base`: empty for remote hosts.
pub fn token_search_paths_for_base(base: &str) -> Vec<String> {
    if base_is_loopback(base) {
        token_search_paths()
    } else {
        Vec::new()
    }
}

/// Resolves the admin token: `--token` > `SQLAUDIT_TOKEN` > `--token-file` >
/// `SQLAUDIT_TOKEN_FILE` > `controld-data/admin.token` > platform install paths.
/// `--token` stays accepted for compatibility; callers show
/// [`DEPRECATED_TOKEN_FLAG_NOTICE`] pointing at `--token-file`.
/// `env` and `read_file` are injected so the order is testable without touching
/// the environment or filesystem. Unreadable or blank sources fall through to
/// the next one.
pub fn resolve_token(
    args: &[String],
    env: impl Fn(&str) -> Option<String>,
    read_file: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    resolve_token_for(args, &env, current_token_platform(), read_file)
}

/// Resolves the admin token for a connection: explicit flag/env/token-file
/// sources always work; the local `admin.token` install paths are only read
/// when the resolved API base is loopback.
pub fn resolve_token_for_connection(
    args: &[String],
    api_base: &str,
    env: impl Fn(&str) -> Option<String>,
    read_file: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    resolve_token_for_base(args, &env, current_token_platform(), read_file, api_base)
}

fn resolve_token_for_base(
    args: &[String],
    env: &impl Fn(&str) -> Option<String>,
    platform: TokenPlatform,
    read_file: impl Fn(&str) -> Option<String>,
    api_base: &str,
) -> Option<String> {
    if let Some(token) = flag_value(args, "--token") {
        return Some(token);
    }
    if let Some(token) = non_blank(env("SQLAUDIT_TOKEN")) {
        return Some(token);
    }
    let mut files = Vec::new();
    if let Some(path) = flag_value(args, "--token-file") {
        files.push(path);
    }
    if let Some(path) = non_blank(env("SQLAUDIT_TOKEN_FILE")) {
        files.push(path);
    }
    if base_is_loopback(api_base) {
        files.extend(default_token_paths(env, platform));
    }
    files
        .into_iter()
        .find_map(|path| non_blank(read_file(&path)))
}

fn resolve_token_for(
    args: &[String],
    env: &impl Fn(&str) -> Option<String>,
    platform: TokenPlatform,
    read_file: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    resolve_token_for_base(args, env, platform, read_file, DEFAULT_API_BASE)
}

/// Deprecation notice when the legacy `--token` flag appears in argv.
pub fn deprecated_token_notice(args: &[String]) -> Option<&'static str> {
    args.iter()
        .skip(1)
        .find(|arg| *arg == "--token" || arg.starts_with("--token="))
        .map(|_| DEPRECATED_TOKEN_FLAG_NOTICE)
}

fn base_scheme_and_host(base: &str) -> Option<(&str, &str)> {
    let trimmed = base.trim();
    let scheme_end = trimmed.find("://")?;
    let scheme = &trimmed[..scheme_end];
    let rest = &trimmed[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next().unwrap_or(stripped)
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    };
    (!host.is_empty()).then_some((scheme, host))
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.');
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "::1" | "localhost"
    )
}

/// Checks whether a bearer token may be sent to `base`.
///
/// Plaintext `http://` to a non-loopback host is refused with a clear error.
/// Plaintext `http://` to loopback is accepted and yields the warning text.
/// HTTPS and token-less requests need no warning.
pub fn token_transport_check(base: &str, token: &str) -> Result<Option<&'static str>, String> {
    if token.trim().is_empty() {
        return Ok(None);
    }
    let Some((scheme, host)) = base_scheme_and_host(base) else {
        return Ok(None);
    };
    if !scheme.eq_ignore_ascii_case("http") {
        return Ok(None);
    }
    if is_loopback_host(host) {
        return Ok(Some(PLAINTEXT_HTTP_LOOPBACK_WARNING));
    }
    Err(format!(
        "refusing to send the bearer token over plaintext http:// to non-loopback host {host}; use https:// or a loopback address (127.0.0.1, ::1, localhost) instead"
    ))
}

/// Validates token transport, logging the loopback plaintext warning once per
/// process run. Returns the refusal message for non-loopback plaintext HTTP.
pub fn report_token_transport(base: &str, token: &str) -> Result<(), String> {
    match token_transport_check(base, token)? {
        Some(warning) => {
            if !PLAINTEXT_TOKEN_WARNING_LOGGED.swap(true, Ordering::Relaxed) {
                logging::warn(warning);
            }
            Ok(())
        }
        None => Ok(()),
    }
}

/// Resolves the extra CA certificate bundle path: `--ca-cert` > `SQLAUDIT_CA_CERT`.
pub fn resolve_ca_cert(args: &[String], env_value: Option<String>) -> Option<String> {
    flag_value(args, "--ca-cert").or_else(|| non_blank(env_value))
}

/// Resolves the saved CA path: relative paths are relative to the directory
/// that holds `server.conf`.
pub fn saved_ca_cert_path(saved: &ServerConfig, config_path: &Path) -> Option<String> {
    let ca = saved.ca_cert.as_deref()?.trim();
    if ca.is_empty() {
        return None;
    }
    let path = Path::new(ca);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(path)
    };
    Some(resolved.display().to_string())
}

pub fn resolve_ca_cert_with_config(
    args: &[String],
    env_value: Option<String>,
    saved: Option<&ServerConfig>,
    config_path: Option<&Path>,
) -> Option<String> {
    if let Some(explicit) = resolve_ca_cert(args, env_value) {
        return Some(explicit);
    }
    let saved = saved?;
    let ca = saved.ca_cert.as_deref()?.trim();
    if ca.is_empty() {
        return None;
    }
    match config_path {
        Some(path) => saved_ca_cert_path(saved, path),
        None => Some(ca.to_string()),
    }
}

/// Result of a lightweight connection reachability probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProbe {
    pub status: u16,
    pub version: Option<String>,
}

/// Probes the server with `/api/overview`: a 2xx, 401 or 403 response proves
/// the endpoint is reachable and TLS works. No bearer token is required.
pub fn probe_connection(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<ConnectionProbe, String> {
    let base = validate_api_base(base)?;
    let token = token.trim();
    if let Err(message) = token_transport_check(&base, token) {
        return Err(message);
    }
    let agent = tls.agent(Duration::from_secs(5));
    let url = format!("{base}/api/overview");
    let (language_header, language) = accept_language_header(i18n::current());
    let mut request = agent.request("GET", &url).set(language_header, language);
    if !token.is_empty() {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    match request.call() {
        Ok(response) => {
            let status = response.status();
            let version = response
                .into_json::<Value>()
                .ok()
                .and_then(|value| {
                    value
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            Ok(ConnectionProbe { status, version })
        }
        Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
            Ok(ConnectionProbe {
                status: code,
                version: None,
            })
        }
        Err(ureq::Error::Status(code, _)) => Err(i18n::t_fmt(
            "api.probe_http_status",
            &[("status", &code.to_string()), ("base", &base)],
        )),
        Err(error) => Err(log_transport_failure(&base, "GET", "/api/overview", &error)),
    }
}

/// Validates a server URL/CA path and probes with a temporary TLS config
/// without touching the stored configuration.
pub fn probe_server_settings(
    url: &str,
    ca_cert: &str,
    token: &str,
) -> Result<ConnectionProbe, String> {
    let base = validate_api_base(url)?;
    let ca_cert = ca_cert.trim();
    let tls = if ca_cert.is_empty() {
        TlsConfig::default()
    } else {
        TlsConfig::from_ca_file(ca_cert)?
    };
    probe_connection(&base, token, &tls)
}

/// TLS trust configuration for control-plane requests.
///
/// When no custom CA bundle was supplied, ureq's default root store is left
/// untouched. With a bundle, every agent trusts the system/webpki roots plus
/// the extra certificates while keeping normal certificate verification on.
#[derive(Clone, Default)]
pub struct TlsConfig {
    custom: Option<Arc<rustls::ClientConfig>>,
    insecure: bool,
}

impl TlsConfig {
    /// Loads a PEM bundle of extra trusted roots. Errors name the bad path.
    pub fn from_ca_file(path: &str) -> Result<Self, String> {
        let load_error = |err: &dyn std::fmt::Display| {
            i18n::t_fmt(
                "api.ca_file_load_failed",
                &[("path", path), ("err", &err.to_string())],
            )
        };
        let pem = std::fs::read(path).map_err(|err| load_error(&err))?;
        let certs = parse_ca_pem(&pem).map_err(|err| load_error(&err))?;
        let config = build_custom_tls_config(certs).map_err(|err| load_error(&err))?;
        Ok(Self {
            custom: Some(config),
            insecure: false,
        })
    }

    /// Accepts any server certificate. Explicit opt-in for self-signed hosts.
    pub fn insecure() -> Self {
        Self {
            custom: None,
            insecure: true,
        }
    }

    fn agent(&self, timeout: Duration) -> ureq::Agent {
        let builder = ureq::AgentBuilder::new().timeout(timeout);
        let builder = match &self.custom {
            Some(config) => builder.tls_config(config.clone()),
            None if self.insecure => builder.tls_config(insecure_tls_config()),
            None => builder,
        };
        builder.build()
    }

    /// Agent for a long-lived stream: no overall timeout, only connect and
    /// per-read timeouts so a dead connection reconnects without dropping a
    /// healthy stream that is only waiting on a heartbeat.
    pub(crate) fn streaming_agent(&self, read_timeout: Duration) -> ureq::Agent {
        let builder = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(read_timeout)
            .timeout_write(Duration::from_secs(5));
        let builder = match &self.custom {
            Some(config) => builder.tls_config(config.clone()),
            None if self.insecure => builder.tls_config(insecure_tls_config()),
            None => builder,
        };
        builder.build()
    }
}

/// rustls verifier that accepts every certificate. Only used for `--insecure`.
#[derive(Debug)]
struct NoCertificateVerification(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoCertificateVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[allow(deprecated)] // ring is the provider ureq uses for rustls here
fn insecure_tls_config() -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(ring_crypto_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("ring supports the default protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoCertificateVerification(provider)))
        .with_no_client_auth();
    Arc::new(config)
}

/// Reads the overview card the TUI connection screen probes after login.
pub fn fetch_overview(base: &str, token: &str, tls: &TlsConfig) -> Result<Overview, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, "/api/overview")
}

fn parse_ca_pem(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, String> {
    let mut certs = Vec::new();
    for item in CertificateDer::pem_slice_iter(pem) {
        certs.push(item.map_err(|err| {
            i18n::t_fmt("api.invalid_pem", &[("err", &err.to_string())])
        })?);
    }
    if certs.is_empty() {
        return Err(i18n::t("api.no_pem_certs").to_string());
    }
    Ok(certs)
}

#[allow(deprecated)] // same ring provider ureq itself uses for rustls
fn ring_crypto_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn build_custom_tls_config(
    certs: Vec<CertificateDer<'static>>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    // 0.8 reports per-store load errors in `errors` instead of a Result:
    // keep the previous behaviour of ignoring them and trusting what loaded.
    let native = rustls_native_certs::load_native_certs();
    roots.add_parsable_certificates(native.certs);
    let (valid, invalid) = roots.add_parsable_certificates(certs);
    if valid == 0 {
        return Err(if invalid > 0 {
            i18n::t("api.no_valid_ca_certs").to_string()
        } else {
            i18n::t("api.no_pem_certs").to_string()
        });
    }
    let config = rustls::ClientConfig::builder_with_provider(ring_crypto_provider().into())
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .map_err(|err| {
            i18n::t_fmt("api.invalid_tls_config", &[("err", &err.to_string())])
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

pub fn encode_query_value(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn push_param(query: &mut Vec<String>, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        if !value.is_empty() {
            query.push(format!("{key}={}", encode_query_value(value)));
        }
    }
}

fn path_with_query(path: &str, query: Vec<String>) -> String {
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", query.join("&"))
    }
}

pub fn row_counts_path() -> String {
    "/api/row-counts".to_string()
}

pub fn row_counts_script_path(instance_id: &str, database_name: &str, download: bool) -> String {
    let mut query = vec![
        format!("instance_id={}", encode_query_value(instance_id)),
        format!("database_name={}", encode_query_value(database_name)),
    ];
    if download {
        query.push("download=1".to_string());
    }
    path_with_query("/api/row-counts/script", query)
}

pub fn row_counts_put_body(instance_id: &str, database_name: &str, enabled: bool) -> Value {
    json!({
        "instance_id": instance_id,
        "database_name": database_name,
        "enabled": enabled,
    })
}

pub fn parse_row_counts(body: &[u8]) -> Result<Vec<RowCountDatabase>, String> {
    let response: RowCountsResponse = serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_row_counts",
            &[("err", &err.to_string())],
        )
    })?;
    Ok(response.items)
}

pub fn parse_row_counts_put(body: &[u8]) -> Result<RowCountPutResponse, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_row_counts",
            &[("err", &err.to_string())],
        )
    })
}

pub fn incidents_path(rule_id: Option<&str>, status: &str) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "rule_id", rule_id);
    push_param(&mut query, "status", Some(status));
    path_with_query("/api/incidents", query)
}

pub fn incident_paths(rule_id: Option<&str>, status: IncidentStatus) -> Vec<String> {
    status
        .api_statuses()
        .iter()
        .map(|status| incidents_path(rule_id, status))
        .collect()
}

/// One page of the cross-instance timeline (`GET /api/timeline`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct TimelineResponse {
    #[serde(default)]
    pub items: Vec<Event>,
    #[serde(default)]
    pub total: i64,
    #[serde(default)]
    pub truncated: bool,
}

/// Query of `GET /api/timeline`; one of `principal` or `client_host` is required.
#[derive(Debug, Clone, Default)]
pub struct TimelineQuery {
    pub principal: String,
    pub client_host: String,
    pub instance: Option<String>,
    pub range: PreviewRange,
    pub offset: usize,
    pub limit: usize,
}

/// Contract maximum page size of the timeline endpoint.
pub const TIMELINE_MAX_LIMIT: usize = 1000;

pub fn timeline_path(query: &TimelineQuery) -> String {
    let mut params = Vec::new();
    let principal = query.principal.trim();
    let client_host = query.client_host.trim();
    push_param(
        &mut params,
        "principal",
        (!principal.is_empty()).then_some(principal),
    );
    push_param(
        &mut params,
        "client_host",
        (!client_host.is_empty()).then_some(client_host),
    );
    push_param(
        &mut params,
        "instance",
        query
            .instance
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty()),
    );
    params.push(format!("range={}", query.range.key()));
    let limit = if query.limit == 0 {
        EVENT_PAGE_LIMIT
    } else {
        query.limit.min(TIMELINE_MAX_LIMIT)
    };
    params.push(format!("limit={limit}"));
    params.push(format!("offset={}", query.offset));
    path_with_query("/api/timeline", params)
}

pub fn parse_timeline(body: &[u8]) -> Result<TimelineResponse, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("api.invalid_timeline", &[("err", &err.to_string())])
    })
}

pub fn fetch_timeline(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    query: &TimelineQuery,
) -> Result<TimelineResponse, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, &timeline_path(query))
}

pub fn events_path_for_bounds(
    filters: &Filters,
    from: Option<&str>,
    to: Option<&str>,
    offset: usize,
) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance", filters.instance.as_deref());
    push_param(&mut query, "database", filters.database.as_deref());
    push_param(&mut query, "object", filters.object.as_deref());
    push_param(&mut query, "action", filters.action.as_deref());
    let label = filters
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty());
    push_param(&mut query, "label", label);
    push_param(&mut query, "category", filters.category.as_deref());
    push_param(&mut query, "principal", filters.principal.as_deref());
    push_param(&mut query, "client_host", filters.client_host.as_deref());
    let q = filters.q.trim();
    if !q.is_empty() {
        push_param(&mut query, "q", Some(q));
    }
    let statement_q = filters.statement_q.trim();
    if !statement_q.is_empty() {
        push_param(&mut query, "statement_q", Some(statement_q));
    }
    if let Some(success) = filters.success {
        query.push(format!("success={success}"));
    }
    if filters.include_batches {
        query.push("include_batches=1".to_string());
    }
    query.push(if filters.grouped {
        "grouped=1".to_string()
    } else {
        "grouped=0".to_string()
    });
    push_param(&mut query, "from", from);
    push_param(&mut query, "to", to);
    let limit = filters.limit.unwrap_or(EVENT_PAGE_LIMIT);
    query.push(format!("limit={limit}"));
    query.push(format!("offset={offset}"));
    match filters.archive_session.as_deref() {
        Some(session) => path_with_query(
            &format!(
                "/api/archive/consult/{}/events",
                encode_query_value(session)
            ),
            query,
        ),
        None => path_with_query("/api/events", query),
    }
}

pub fn events_path(filters: &Filters, now: DateTime<Utc>, offset: usize) -> String {
    if let Some((from, to)) = &filters.window {
        return events_path_for_bounds(filters, Some(from), Some(to), offset);
    }
    let from = filters.range.lower_bound_rfc3339(now);
    events_path_for_bounds(filters, from.as_deref(), None, offset)
}

pub fn next_event_offset(offset: usize, total: i64) -> Option<usize> {
    if total <= 0 {
        return None;
    }
    let next = offset.checked_add(EVENT_PAGE_LIMIT)?;
    (next < total as usize).then_some(next)
}

pub fn prev_event_offset(offset: usize) -> Option<usize> {
    if offset == 0 {
        None
    } else {
        Some(offset.saturating_sub(EVENT_PAGE_LIMIT))
    }
}

pub fn clamp_event_offset(offset: usize, total: i64) -> usize {
    if total <= 0 {
        return 0;
    }
    let total = total as usize;
    if offset < total {
        offset
    } else {
        ((total - 1) / EVENT_PAGE_LIMIT) * EVENT_PAGE_LIMIT
    }
}

pub fn overview_path_for_bounds(filters: &Filters, from: Option<&str>, to: Option<&str>) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance", filters.instance.as_deref());
    push_param(&mut query, "database", filters.database.as_deref());
    push_param(&mut query, "from", from);
    push_param(&mut query, "to", to);
    path_with_query("/api/overview", query)
}

pub fn overview_path(filters: &Filters, now: DateTime<Utc>) -> String {
    if let Some((from, to)) = &filters.window {
        return overview_path_for_bounds(filters, Some(from), Some(to));
    }
    let from = filters.range.lower_bound_rfc3339(now);
    overview_path_for_bounds(filters, from.as_deref(), None)
}

/// Distinct, sorted database names scoped to an instance (or all instances).
pub fn database_names_for(databases: &[Database], instance: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = databases
        .iter()
        .filter(|database| match instance {
            Some(instance) => database.instance_id == instance,
            None => true,
        })
        .map(|database| database.database_name.clone())
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

pub fn unreachable_message(base: &str) -> String {
    i18n::t_fmt("api.unreachable", &[("base", base)])
}

pub fn timeout_message(base: &str) -> String {
    i18n::t_fmt("api.timeout", &[("base", base)])
}

/// Whether a ureq transport failure was a timeout. Timeouts surface as
/// `ErrorKind::Io` (or a connect failure) whose message or source chain
/// carries the timeout/deadline marker.
fn is_timeout_error(error: &ureq::Error) -> bool {
    let ureq::Error::Transport(transport) = error else {
        return false;
    };
    if let Some(message) = transport.message() {
        let lower = message.to_ascii_lowercase();
        if lower.contains("timed out") || lower.contains("timeout") || lower.contains("deadline") {
            return true;
        }
    }
    let mut source = std::error::Error::source(transport);
    while let Some(err) = source {
        if let Some(io_error) = err.downcast_ref::<std::io::Error>() {
            if matches!(
                io_error.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                return true;
            }
        }
        let text = err.to_string().to_ascii_lowercase();
        if text.contains("timed out") || text.contains("timeout") {
            return true;
        }
        source = err.source();
    }
    let text = error.to_string().to_ascii_lowercase();
    text.contains("timed out") || text.contains("timeout") || text.contains("deadline")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TransportFailure {
    timeout: bool,
    message: String,
    error_text: String,
}

fn transport_failure(base: &str, error: &ureq::Error) -> TransportFailure {
    let timeout = is_timeout_error(error);
    TransportFailure {
        timeout,
        message: if timeout {
            timeout_message(base)
        } else {
            unreachable_message(base)
        },
        error_text: error.to_string(),
    }
}

fn transport_error_log_line(method: &str, path: &str, failure: &TransportFailure) -> String {
    let shown_path = logging::redact_path(path);
    let short = logging::short_error(&logging::redact(&failure.error_text), 300);
    let key = if failure.timeout {
        "api.log_timeout"
    } else {
        "api.log_offline"
    };
    i18n::t_fmt(
        key,
        &[
            ("method", method),
            ("path", &shown_path),
            ("error", &short),
        ],
    )
}

fn log_transport_failure(base: &str, method: &str, path: &str, error: &ureq::Error) -> String {
    let failure = transport_failure(base, error);
    logging::error(transport_error_log_line(method, path, &failure));
    failure.message
}

/// The `error` text of a JSON error body, else the trimmed body.
fn error_detail(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.trim().to_string())
}

/// A failed request: the display `message` and, when the JSON error body has
/// one, its stable machine `code` (never part of the message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub message: String,
    pub code: Option<String>,
    /// DNS names of the certificate on a `tls` hostname mismatch (optional
    /// in the body, empty when absent).
    pub cert_hosts: Vec<String>,
}

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self {
            message,
            code: None,
            cert_hosts: Vec::new(),
        }
    }
}

/// Refusal of an order (`POST /api/agents/{id}/orders`): the API error plus the
/// structured `restart_blocker` a newer control plane sends with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderRefusal {
    pub error: ApiError,
    pub restart_blocker: Option<String>,
}

impl From<OrderRefusal> for String {
    fn from(refusal: OrderRefusal) -> Self {
        refusal.error.message
    }
}

impl From<ApiError> for String {
    fn from(error: ApiError) -> Self {
        error.message
    }
}

fn error_code(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    if let Some(code) = value
        .get("code")
        .and_then(Value::as_str)
        .filter(|code| !code.is_empty())
    {
        return Some(code.to_string());
    }
    let error = value.get("error").and_then(Value::as_str)?;
    if error == crate::auth::MFA_REQUIRED_ERROR || error == crate::auth::MFA_INVALID_ERROR {
        return Some(error.to_string());
    }
    None
}

/// The optional `restart_blocker` of an order refusal body, when it is a
/// non-empty string.
fn error_restart_blocker(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("restart_blocker")?.as_str().map(str::to_string))
        .filter(|blocker| !blocker.is_empty())
}

/// The optional `cert_hosts` array of an error body: its non-empty strings
/// (at most 5); anything else gives none.
fn error_cert_hosts(body: &str) -> Vec<String> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            let hosts = value.get("cert_hosts")?.as_array()?;
            Some(
                hosts
                    .iter()
                    .filter_map(|host| host.as_str().map(str::trim))
                    .filter(|host| !host.is_empty())
                    .take(5)
                    .map(str::to_string)
                    .collect(),
            )
        })
        .unwrap_or_default()
}

/// `retry_after` is the `Retry-After` header (seconds) of a 429; it is kept
/// at the end of the message as `Retry-After: N` for `auth::map_error`.
fn http_error_message(code: u16, path: &str, body: &str, retry_after: Option<&str>) -> String {
    let mut detail = error_detail(body);
    if let (429, Some(seconds)) = (code, retry_after.map(str::trim)) {
        if !seconds.is_empty() {
            detail = format!("{detail}; Retry-After: {seconds}");
        }
    }
    if code == 409 {
        if let Some(message) = used_by_message(body) {
            return message;
        }
    }
    if code == 403 && detail == "forbidden" {
        // The viewer role hit a mutating or secret-revealing endpoint.
        return i18n::t("auth.viewer_hint").to_string();
    }
    if detail.is_empty() {
        i18n::t_fmt("api.http_error", &[("code", &code.to_string()), ("path", path)])
    } else {
        i18n::t_fmt(
            "api.http_error_detail",
            &[("code", &code.to_string()), ("path", path), ("detail", &detail)],
        )
    }
}

/// "in use by…" text of a 409 on deleting a channel that rules or the
/// health notifications still use (`used_by` of the answer).
fn used_by_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let parts: Vec<String> = value
        .get("used_by")?
        .as_array()?
        .iter()
        .filter_map(|item| match item.get("kind")?.as_str()? {
            "rule" => {
                let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                Some(if name.is_empty() {
                    i18n::t("api.used_by_rule").to_string()
                } else {
                    i18n::t_fmt("api.used_by_rule_named", &[("name", name)])
                })
            }
            "health" => Some(i18n::t("api.used_by_health").to_string()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return None;
    }
    Some(i18n::t_fmt(
        "api.channel_in_use",
        &[("items", &parts.join(", "))],
    ))
}

fn get_json<T: DeserializeOwned>(
    agent: &ureq::Agent,
    base: &str,
    token: &str,
    path: &str,
) -> Result<T, FetchError> {
    request_json("GET", agent, base, token, path).map_err(|(err, _)| err)
}

/// Header carrying the selected UI language so server texts match it.
fn accept_language_header(lang: i18n::Lang) -> (&'static str, &'static str) {
    ("Accept-Language", lang.as_str())
}

/// Sends a bodyless request. GET and HEAD are sent without body framing;
/// other methods send an explicit empty body so intermediates such as IIS/ARR
/// receive `Content-Length: 0` instead of rejecting the request with 411.
fn send_bodyless(request: ureq::Request, method: &str) -> Result<ureq::Response, ureq::Error> {
    if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        request.call()
    } else {
        request.send_bytes(&[])
    }
}

/// Sends `method` and decodes the JSON answer; a failure carries the HTTP
/// status when the host answered one.
fn request_json<T: DeserializeOwned>(
    method: &str,
    agent: &ureq::Agent,
    base: &str,
    token: &str,
    path: &str,
) -> Result<T, (FetchError, Option<u16>)> {
    if let Err(message) = report_token_transport(base, token) {
        return Err((FetchError::Other(message), None));
    }
    let url = format!("{base}{path}");
    let (language_header, language) = accept_language_header(i18n::current());
    let request = agent
        .request(method, &url)
        .set("Authorization", &format!("Bearer {token}"))
        .set(language_header, language);
    match send_bodyless(request, method) {
        Ok(response) => response.into_json::<T>().map_err(|err| {
            let message = i18n::t_fmt(
                "api.invalid_response_base",
                &[("base", base), ("err", &err.to_string())],
            );
            let shown_path = logging::redact_path(path);
            let short = logging::short_error(&message, 300);
            logging::error(i18n::t_fmt(
                "api.log_invalid_response",
                &[
                    ("method", method),
                    ("path", &shown_path),
                    ("error", &short),
                ],
            ));
            (FetchError::Other(message), None)
        }),
        Err(ureq::Error::Status(401, _)) => {
            let shown_path = logging::redact_path(path);
            logging::error(i18n::t_fmt(
                "api.log_unauthorized",
                &[("method", method), ("path", &shown_path)],
            ));
            Err((FetchError::Unauthorized, Some(401)))
        }
        Err(ureq::Error::Status(code, response)) => {
            let retry_after = response.header("Retry-After").map(str::to_string);
            let message = http_error_message(
                code,
                path,
                &response.into_string().unwrap_or_default(),
                retry_after.as_deref(),
            );
            let shown_path = logging::redact_path(path);
            let short = logging::short_error(&message, 300);
            let code_text = code.to_string();
            logging::error(i18n::t_fmt(
                "api.log_http_error",
                &[
                    ("method", method),
                    ("path", &shown_path),
                    ("code", &code_text),
                    ("error", &short),
                ],
            ));
            Err((FetchError::Other(message), Some(code)))
        }
        Err(error) => {
            let message = log_transport_failure(base, method, path, &error);
            Err((FetchError::Other(message), None))
        }
    }
}

/// `GET /api/row-counts` (viewer readable).
pub fn fetch_row_counts(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<RowCountDatabase>, String> {
    let path = row_counts_path();
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    parse_row_counts(&bytes)
}

/// `PUT /api/row-counts` (admin only): enables or disables row counts for one
/// database. The server error (e.g. missing dml) is returned verbatim.
pub fn set_row_counts(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    database_name: &str,
    enabled: bool,
) -> Result<RowCountPutResponse, String> {
    let path = row_counts_path();
    let body = row_counts_put_body(instance_id, database_name, enabled);
    let bytes = send_request(base, token, tls, "PUT", &path, Some(&body), ACTION_TIMEOUT)?;
    parse_row_counts_put(&bytes)
}

/// `GET /api/row-counts/script` (admin only): idempotent T-SQL for the DBA.
pub fn fetch_row_counts_script(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    database_name: &str,
) -> Result<String, String> {
    let path = row_counts_script_path(instance_id, database_name, true);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// One integrity seal row of `GET /api/integrity/seals`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegritySeal {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub id: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub period_start: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub period_end: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub event_count: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub prev_hash: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub hash: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
}

/// Answer of `POST /api/integrity/seal`: how many periods were sealed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegritySealCreated {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub created: i64,
}

/// One mismatching period reported by `GET /api/integrity/verify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegrityMismatch {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub period_start: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub period_end: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub reason: String,
}

/// Answer of `GET /api/integrity/verify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegrityVerifyResult {
    #[serde(default, deserialize_with = "null_as_false")]
    pub valid: bool,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub checked: i64,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub mismatches: Vec<IntegrityMismatch>,
}

/// One file row of `GET /api/integrity/reconciliation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegrityReconciliationRow {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub file_name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub delivered: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub stored: i64,
    #[serde(default, deserialize_with = "null_as_diff_i64")]
    pub difference: i64,
}

/// Summary block of `GET /api/integrity/reconciliation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegrityReconciliationSummary {
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub files: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub delivered: i64,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub stored: i64,
    #[serde(default, deserialize_with = "null_as_false")]
    pub ok: bool,
}

/// Answer of `GET /api/integrity/reconciliation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IntegrityReconciliation {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub rows: Vec<IntegrityReconciliationRow>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: IntegrityReconciliationSummary,
}

// Differences are signed; reuse the zero fallback for both signs and nulls.
fn null_as_diff_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<i64>::deserialize(deserializer)?.unwrap_or(0))
}

pub fn integrity_seals_path(instance_id: &str) -> String {
    format!(
        "/api/integrity/seals?instance_id={}",
        encode_query_value(instance_id)
    )
}

pub fn integrity_reconciliation_path(instance_id: &str) -> String {
    format!(
        "/api/integrity/reconciliation?instance_id={}",
        encode_query_value(instance_id)
    )
}

pub fn integrity_seals_export_path(instance_id: &str) -> String {
    format!(
        "/api/integrity/seals?instance_id={}&format=json",
        encode_query_value(instance_id)
    )
}

pub fn integrity_seals_fallback_filename(instance_id: &str) -> String {
    format!(
        "integrity-seals-{}.json",
        safe_file_component(instance_id.trim())
    )
}

/// Export file name: the server's `Content-Disposition` when it carries a safe
/// name, else `integrity-seals-<id>.json`.
pub fn integrity_seals_export_filename(disposition: Option<&str>, instance_id: &str) -> String {
    disposition
        .and_then(crate::backup::filename_from_disposition)
        .unwrap_or_else(|| integrity_seals_fallback_filename(instance_id))
}

pub fn integrity_verify_path(instance_id: &str, from: Option<&str>, to: Option<&str>) -> String {
    let mut query = vec![format!("instance_id={}", encode_query_value(instance_id))];
    push_param(&mut query, "from", from);
    push_param(&mut query, "to", to);
    path_with_query("/api/integrity/verify", query)
}

pub const INTEGRITY_SEAL_PATH: &str = "/api/integrity/seal";

pub fn parse_integrity_seals(body: &[u8]) -> Result<Vec<IntegritySeal>, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt("api.invalid_integrity_seals", &[("err", &err.to_string())])
    })
}

pub fn parse_integrity_seal_created(body: &[u8]) -> Result<IntegritySealCreated, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_integrity_seal_created",
            &[("err", &err.to_string())],
        )
    })
}

pub fn parse_integrity_verify(body: &[u8]) -> Result<IntegrityVerifyResult, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_integrity_verify",
            &[("err", &err.to_string())],
        )
    })
}

pub fn parse_integrity_reconciliation(body: &[u8]) -> Result<IntegrityReconciliation, String> {
    serde_json::from_slice(body).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_integrity_reconciliation",
            &[("err", &err.to_string())],
        )
    })
}

/// `GET /api/integrity/seals?instance_id=<id>` (viewer readable).
pub fn fetch_integrity_seals(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<Vec<IntegritySeal>, String> {
    let path = integrity_seals_path(instance_id);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    parse_integrity_seals(&bytes)
}

/// `POST /api/integrity/seal` with `{"instance_id": "<id>"}` (admin only).
pub fn seal_integrity_now(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<IntegritySealCreated, String> {
    let body = json!({ "instance_id": instance_id });
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        INTEGRITY_SEAL_PATH,
        Some(&body),
        ACTION_TIMEOUT,
    )?;
    parse_integrity_seal_created(&bytes)
}

/// `GET /api/integrity/verify?instance_id=<id>&from=&to=` (viewer readable).
pub fn fetch_integrity_verify(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<IntegrityVerifyResult, String> {
    let path = integrity_verify_path(instance_id, from, to);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    parse_integrity_verify(&bytes)
}

/// `GET /api/integrity/reconciliation?instance_id=<id>` (viewer readable).
pub fn fetch_integrity_reconciliation(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<IntegrityReconciliation, String> {
    let path = integrity_reconciliation_path(instance_id);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    parse_integrity_reconciliation(&bytes)
}

/// Exported seals JSON plus its suggested filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegritySealsExport {
    pub bytes: Vec<u8>,
    pub filename: String,
}

/// `GET /api/integrity/seals?instance_id=<id>&format=json` (viewer readable).
pub fn fetch_integrity_seals_export(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<IntegritySealsExport, String> {
    let path = integrity_seals_export_path(instance_id);
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        &path,
        None,
        Duration::from_secs(120),
    )
    .map_err(String::from)?;
    Ok(IntegritySealsExport {
        filename: integrity_seals_export_filename(response.disposition.as_deref(), instance_id),
        bytes: response.bytes,
    })
}

pub fn fetch_events(
    base: &str,
    token: &str,
    filters: &Filters,
    offset: usize,
    tls: &TlsConfig,
) -> Result<EventsResponse, FetchError> {
    let agent = tls.agent(AUDIT_READ_TIMEOUT);
    let now = Utc::now();
    get_json(&agent, base, token, &events_path(filters, now, offset))
}

/// One page of the desktop audit list, including additive group fields and
/// API-computed `split_part`.
pub fn fetch_audit_events(
    base: &str,
    token: &str,
    filters: &Filters,
    offset: usize,
    tls: &TlsConfig,
) -> Result<AuditEventsResponse, FetchError> {
    let agent = tls.agent(AUDIT_READ_TIMEOUT);
    let now = Utc::now();
    get_json(&agent, base, token, &events_path(filters, now, offset))
}

const EVENT_READ_TIMEOUT: Duration = Duration::from_secs(8);

/// `GET /api/events/{id}`: the event plus the statement reconstructed from
/// its contiguous audit parts.
pub fn fetch_event_detail(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<EventDetail, String> {
    let path = event_detail_path(id);
    let bytes = send_request(base, token, tls, "GET", &path, None, EVENT_READ_TIMEOUT)?;
    parse_event_detail(&bytes)
}

/// Fetches one page of agent logs. `path` comes from the Logs view query
/// builder, including its `before` cursor for older pages.
pub fn fetch_agent_logs(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
) -> Result<LogsResponse, FetchError> {
    // A search reads every stored line, which can take a few seconds.
    let agent = tls.agent(EVENT_READ_TIMEOUT);
    get_json(&agent, base, token, path)
}

pub fn fetch_snapshot(
    base: &str,
    token: &str,
    filters: &Filters,
    offset: usize,
    tls: &TlsConfig,
) -> Result<Snapshot, FetchError> {
    let agent = tls.agent(Duration::from_secs(3));
    let events_agent = tls.agent(AUDIT_READ_TIMEOUT);
    let now = Utc::now();
    let overview = get_json(&agent, base, token, &overview_path(filters, now))?;
    let events = get_json(
        &events_agent,
        base,
        token,
        &events_path(filters, now, offset),
    )?;
    let instances = get_json(&agent, base, token, "/api/instances")?;
    let databases = get_json(&agent, base, token, "/api/databases")?;
    let agents = get_json(&agent, base, token, "/api/agents")?;
    let alarms = fetch_alarms(&agent, base, token)?;
    Ok(Snapshot {
        overview,
        events,
        instances,
        databases,
        agents,
        alarms,
    })
}

fn fetch_alarms(agent: &ureq::Agent, base: &str, token: &str) -> Result<Alarms, FetchError> {
    let result = (|| {
        let rules: Vec<AlarmRule> = get_json(agent, base, token, "/api/alarm-rules")?;
        let mut incidents = Vec::new();
        for path in incident_paths(None, IncidentStatus::Active) {
            let mut rows: Vec<Incident> = get_json(agent, base, token, &path)?;
            incidents.append(&mut rows);
        }
        incidents.sort_by(|a, b| b.opened_at.cmp(&a.opened_at));
        Ok(Alarms {
            rules,
            incidents,
            error: None,
        })
    })();
    match result {
        Err(FetchError::Unauthorized) => Err(FetchError::Unauthorized),
        Err(FetchError::Other(message)) => Ok(Alarms {
            error: Some(message),
            ..Alarms::default()
        }),
        Ok(alarms) => Ok(alarms),
    }
}

/// Fetches incidents for the Alarms pane, optionally restricted to one rule.
pub fn fetch_incidents(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    rule_id: Option<&str>,
    status: IncidentStatus,
) -> Result<Vec<Incident>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let mut incidents = Vec::new();
    for path in incident_paths(rule_id, status) {
        let mut rows: Vec<Incident> = get_json(&agent, base, token, &path)?;
        incidents.append(&mut rows);
    }
    incidents.sort_by(|a, b| b.opened_at.cmp(&a.opened_at));
    Ok(incidents)
}

/// Sends a request and returns the raw response body. Errors are
/// human-readable; the token is never part of them.
pub fn send_request(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    send_request_coded(base, token, tls, method, path, body, timeout).map_err(String::from)
}

/// Like [`send_request`], keeping the error `code` apart from its message.
pub fn send_request_coded(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<Vec<u8>, ApiError> {
    send_request_full(base, token, tls, method, path, body, timeout).map(|response| response.bytes)
}

#[derive(Debug, Clone, Default)]
struct UpdateSignatureHeaders {
    version: Option<String>,
    size: Option<String>,
    sha256: Option<String>,
    key_id: Option<String>,
    signature: Option<String>,
    expires: Option<String>,
    next_key_id: Option<String>,
    next_key_public_key: Option<String>,
}

impl UpdateSignatureHeaders {
    fn descriptor(&self) -> Option<InstallerDescriptor> {
        let next_key = match (
            self.next_key_id.as_ref(),
            self.next_key_public_key.as_ref(),
        ) {
            (Some(key_id), Some(public_key))
                if !key_id.trim().is_empty() && !public_key.trim().is_empty() =>
            {
                Some(NextKey {
                    key_id: key_id.trim().to_string(),
                    public_key: public_key.trim().to_string(),
                })
            }
            _ => None,
        };
        Some(InstallerDescriptor {
            version: self.version.as_ref()?.trim().to_string(),
            size: self.size.as_ref()?.trim().parse().ok()?,
            sha256: self.sha256.as_ref()?.trim().to_string(),
            key_id: self.key_id.as_ref()?.trim().to_string(),
            signature: self.signature.as_ref()?.trim().to_string(),
            expires: self
                .expires
                .as_ref()
                .map(|value| value.trim().to_string())
                .unwrap_or_default(),
            next_key,
        })
    }
}

/// Raw answer of a request: status, body and `Content-Disposition`.
struct RawResponse {
    status: u16,
    bytes: Vec<u8>,
    disposition: Option<String>,
    update_headers: UpdateSignatureHeaders,
}

/// Like [`send_request_full`], also keeping the raw error body so callers can
/// read additive fields (`restart_blocker`) a newer server sends.
fn send_request_full_body(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<RawResponse, (ApiError, String)> {
    if let Err(message) = report_token_transport(base, token) {
        return Err((ApiError::from(message), String::new()));
    }
    let agent = tls.agent(timeout);
    let (language_header, language) = accept_language_header(i18n::current());
    let mut request = agent
        .request(method, &format!("{base}{path}"))
        .set(language_header, language);
    // Login is the only unauthenticated call: it carries no token.
    if !token.is_empty() {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let result = match body {
        Some(body) => request.send_json(body.clone()),
        None => send_bodyless(request, method),
    };
    match result {
        Ok(response) => {
            let status = response.status();
            let disposition = response.header("Content-Disposition").map(str::to_string);
            let update_headers = UpdateSignatureHeaders {
                version: response.header("X-Update-Version").map(str::to_string),
                size: response.header("X-Update-Size").map(str::to_string),
                sha256: response.header("X-Update-Sha256").map(str::to_string),
                key_id: response.header("X-Update-Key-Id").map(str::to_string),
                signature: response.header("X-Update-Signature").map(str::to_string),
                expires: response.header("X-Update-Expires").map(str::to_string),
                next_key_id: response.header("X-Update-Next-Key-Id").map(str::to_string),
                next_key_public_key: response
                    .header("X-Update-Next-Public-Key")
                    .map(str::to_string),
            };
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(512 * 1024 * 1024)
                .read_to_end(&mut bytes)
                .map_err(|err| {
                    let message = i18n::t_fmt(
                        "api.read_response_failed",
                        &[("path", path), ("err", &err.to_string())],
                    );
                    let shown_path = logging::redact_path(path);
                    let short = logging::short_error(&message, 300);
                    let status_text = status.to_string();
                    logging::error(i18n::t_fmt(
                        "api.log_http_status",
                        &[
                            ("method", method),
                            ("path", &shown_path),
                            ("status", &status_text),
                            ("error", &short),
                        ],
                    ));
                    (ApiError::from(message), String::new())
                })?;
            Ok(RawResponse {
                status,
                bytes,
                disposition,
                update_headers,
            })
        }
        Err(ureq::Error::Status(code, response)) => {
            let retry_after = response.header("Retry-After").map(str::to_string);
            let body = response.into_string().unwrap_or_default();
            // A 401 is a rejected token, except the directory's "bad
            // credentials" answer (login and the settings test) and the MFA
            // login step codes.
            let detail = error_detail(&body);
            if code == 401
                && detail != crate::auth::SERVER_INVALID_CREDENTIALS
                && detail != crate::auth::MFA_REQUIRED_ERROR
                && detail != crate::auth::MFA_INVALID_ERROR
            {
                let message = unauthorized_message().to_string();
                logging::error(format!(
                    "API {method} {} -> HTTP 401: {}",
                    logging::redact_path(path),
                    logging::short_error(&message, 300)
                ));
                return Err((message.into(), body));
            }
            let message = http_error_message(code, path, &body, retry_after.as_deref());
            let shown_path = logging::redact_path(path);
            let short = logging::short_error(&message, 300);
            let code_text = code.to_string();
            logging::error(i18n::t_fmt(
                "api.log_http_error",
                &[
                    ("method", method),
                    ("path", &shown_path),
                    ("code", &code_text),
                    ("error", &short),
                ],
            ));
            Err((
                ApiError {
                    message,
                    code: error_code(&body),
                    cert_hosts: error_cert_hosts(&body),
                },
                body,
            ))
        }
        Err(error) => {
            let message = log_transport_failure(base, method, path, &error);
            Err((message.into(), String::new()))
        }
    }
}

/// Like [`send_request_full_body`], discarding the raw error body.
fn send_request_full(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
    timeout: Duration,
) -> Result<RawResponse, ApiError> {
    send_request_full_body(base, token, tls, method, path, body, timeout).map_err(|(error, _)| error)
}

const ACTION_TIMEOUT: Duration = Duration::from_secs(10);

fn send_action(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<(), String> {
    send_request(base, token, tls, method, path, body, ACTION_TIMEOUT).map(|_| ())
}

pub fn create_instance(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<(), String> {
    send_action(base, token, tls, "POST", "/api/instances", Some(body))
}

pub fn instance_update_path(id: &str) -> String {
    format!("/api/instances/{}", encode_query_value(id))
}

pub fn update_instance(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    body: &Value,
) -> Result<(), String> {
    send_action(
        base,
        token,
        tls,
        "PATCH",
        &instance_update_path(id),
        Some(body),
    )
}

/// Fetches the full instance detail for the edit form; the list snapshot omits
/// sql_username, audit_path and sql_auth.
pub fn fetch_instance_detail(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<Instance, String> {
    let path = instance_update_path(id);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    let detail: InstanceDetail = serde_json::from_slice(&bytes).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_instance_detail_base",
            &[("base", base), ("err", &err.to_string())],
        )
    })?;
    Ok(detail.into())
}

fn agent_artifact_path(instance_id: &str, os: &str, kind: &str) -> String {
    format!(
        "/api/instances/{}/agent-{}?os={}",
        encode_query_value(instance_id),
        kind,
        encode_query_value(os)
    )
}

pub fn agent_installer_path(instance_id: &str, os: &str) -> String {
    agent_artifact_path(instance_id, os, "installer")
}

pub fn agent_bundle_path(instance_id: &str, os: &str) -> String {
    agent_artifact_path(instance_id, os, "bundle")
}

pub fn fetch_agent_installer(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    os: &str,
) -> Result<Vec<u8>, String> {
    let path = agent_installer_path(instance_id, os);
    send_request(
        base,
        token,
        tls,
        "GET",
        &path,
        None,
        Duration::from_secs(120),
    )
}

/// Manual agent ZIP plus its suggested filename (`Content-Disposition` when
/// safe, else the backend's naming convention).
pub struct AgentBundle {
    pub bytes: Vec<u8>,
    pub filename: String,
}

pub fn fetch_agent_bundle(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    os: &str,
) -> Result<AgentBundle, String> {
    let path = agent_bundle_path(instance_id, os);
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        &path,
        None,
        Duration::from_secs(120),
    )
    .map_err(String::from)?;
    Ok(AgentBundle {
        filename: bundle_filename_from(response.disposition.as_deref(), instance_id, os),
        bytes: response.bytes,
    })
}

pub fn set_rule_enabled(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    enabled: bool,
) -> Result<(), String> {
    let path = format!("/api/alarm-rules/{}", encode_query_value(id));
    send_action(
        base,
        token,
        tls,
        "PATCH",
        &path,
        Some(&json!({ "enabled": enabled })),
    )
}

pub fn delete_rule(base: &str, token: &str, tls: &TlsConfig, id: &str) -> Result<(), String> {
    let path = format!("/api/alarm-rules/{}", encode_query_value(id));
    send_action(base, token, tls, "DELETE", &path, None)
}

pub fn create_rule(base: &str, token: &str, tls: &TlsConfig, body: &Value) -> Result<(), String> {
    send_action(base, token, tls, "POST", "/api/alarm-rules", Some(body))
}

/// `PUT /api/alarm-rules/{id}`: replaces a rule with the same body as create
/// plus its enabled state. `created_at` is preserved by the control plane.
pub fn update_rule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    body: &Value,
) -> Result<(), String> {
    let path = format!("/api/alarm-rules/{}", encode_query_value(id));
    send_action(base, token, tls, "PUT", &path, Some(body))
}

pub const PREVIEW_PATH: &str = "/api/alarm-rules/preview";

pub const ALARM_TEMPLATES_PATH: &str = "/api/alarm-templates";

fn template_action_path(key: &str, action: &str) -> String {
    format!(
        "{ALARM_TEMPLATES_PATH}/{}/{action}",
        encode_query_value(key)
    )
}

/// The recommended alarms; `None` when the server is older and has none.
pub fn fetch_alarm_templates(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Option<Vec<AlarmTemplate>>, String> {
    match send_request(
        base,
        token,
        tls,
        "GET",
        ALARM_TEMPLATES_PATH,
        None,
        ACTION_TIMEOUT,
    ) {
        Ok(bytes) => parse_templates(&bytes).map(Some),
        Err(message) if message.contains("HTTP 404 ") => Ok(None),
        Err(message) => Err(message),
    }
}

/// How often a template would have fired on stored events.
pub fn fetch_template_preview(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    key: &str,
    body: &Value,
) -> Result<AlarmPreview, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        &template_action_path(key, "preview"),
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_preview(base, &bytes)
}

/// Creates the rule of a template.
pub fn activate_alarm_template(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    key: &str,
    body: &Value,
) -> Result<(), String> {
    send_action(
        base,
        token,
        tls,
        "POST",
        &template_action_path(key, "activate"),
        Some(body),
    )
}

pub fn saved_preview_path(id: &str, range: PreviewRange) -> String {
    let path = format!("/api/alarm-rules/{}/preview", encode_query_value(id));
    path_with_query(
        &path,
        vec![format!("range={}", encode_query_value(range.key()))],
    )
}

fn parse_preview(base: &str, bytes: &[u8]) -> Result<AlarmPreview, String> {
    serde_json::from_slice(bytes).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_preview_base",
            &[("base", base), ("err", &err.to_string())],
        )
    })
}

pub fn fetch_rule_preview(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<AlarmPreview, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        PREVIEW_PATH,
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_preview(base, &bytes)
}

pub fn fetch_saved_rule_preview(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    range: PreviewRange,
) -> Result<AlarmPreview, String> {
    let path = saved_preview_path(id, range);
    let bytes = send_request(base, token, tls, "GET", &path, None, ACTION_TIMEOUT)?;
    parse_preview(base, &bytes)
}

pub const INVENTORY_DATABASES_PATH: &str = "/api/inventories/databases";
pub const FOLLOWED_TABLES_PATH: &str = "/api/followed-tables";
pub const FOLLOWED_OBJECT_TABLE: &str = "table";
pub const FOLLOWED_OBJECT_PROCEDURE: &str = "procedure";
pub const MAX_FOLLOWED_LABEL_RUNES: usize = 64;
pub const MAX_FOLLOWED_IDENTIFIER_BYTES: usize = 128;

pub fn inventory_databases_path() -> &'static str {
    INVENTORY_DATABASES_PATH
}

pub fn followed_tables_path() -> &'static str {
    FOLLOWED_TABLES_PATH
}

pub fn inventory_tables_path(instance_id: &str, database_name: &str) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance_id", Some(instance_id));
    push_param(&mut query, "database_name", Some(database_name));
    path_with_query("/api/inventories/tables", query)
}

pub fn delete_followed_table_path(
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance_id", Some(instance_id));
    push_param(&mut query, "database_name", Some(database_name));
    push_param(&mut query, "schema_name", Some(schema_name));
    push_param(&mut query, "table_name", Some(table_name));
    path_with_query(FOLLOWED_TABLES_PATH, query)
}

pub fn table_summary_path(
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
    range: TableRange,
) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance_id", Some(instance_id));
    push_param(&mut query, "database_name", Some(database_name));
    push_param(&mut query, "schema_name", Some(schema_name));
    push_param(&mut query, "table_name", Some(table_name));
    query.push(format!("range={}", encode_query_value(range.key())));
    path_with_query("/api/followed-tables/summary", query)
}

/// Validates an object identifier the procedure follow accepts; the server
/// applies the same rules for `database_name`, `schema_name` and `table_name`.
pub fn validate_followed_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(i18n::t_fmt("api.identifier_empty", &[("label", label)]));
    }
    if value.len() > MAX_FOLLOWED_IDENTIFIER_BYTES {
        let limit = MAX_FOLLOWED_IDENTIFIER_BYTES.to_string();
        return Err(i18n::t_fmt(
            "api.identifier_too_long",
            &[("label", label), ("limit", &limit)],
        ));
    }
    if value.chars().any(|c| c < ' ' || c == '\u{7f}') {
        return Err(i18n::t_fmt("api.identifier_control", &[("label", label)]));
    }
    if value.contains(']') {
        return Err(i18n::t_fmt(
            "api.identifier_bracket",
            &[("label", label)],
        ));
    }
    Ok(())
}

/// Builds the `POST /api/followed-tables` body: following is only a bookmark
/// over the general audit, so it sends no actions; the label is trimmed and
/// capped at 64 runes like the server.
pub fn followed_object_body(
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
    object_type: &str,
    label: &str,
) -> Result<Value, String> {
    let object_type = object_type.trim().to_ascii_lowercase();
    if object_type != FOLLOWED_OBJECT_TABLE && object_type != FOLLOWED_OBJECT_PROCEDURE {
        return Err(i18n::t("api.object_type_invalid").to_string());
    }
    let label = label.trim();
    if label.chars().count() > MAX_FOLLOWED_LABEL_RUNES {
        return Err(i18n::t("api.label_too_long").to_string());
    }
    Ok(json!({
        "instance_id": instance_id,
        "database_name": database_name,
        "schema_name": schema_name,
        "table_name": table_name,
        "object_type": object_type,
        "label": label,
    }))
}

/// `POST /api/followed-tables` body for a table (object_type `table`).
pub fn followed_table_body(
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
    label: &str,
) -> Result<Value, String> {
    followed_object_body(
        instance_id,
        database_name,
        schema_name,
        table_name,
        FOLLOWED_OBJECT_TABLE,
        label,
    )
}

/// `POST /api/followed-tables` body for a stored procedure (object_type
/// `procedure`): only valid identifiers are required, no inventory row.
pub fn followed_procedure_body(
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    procedure_name: &str,
) -> Result<Value, String> {
    let database_name = database_name.trim();
    let schema_name = schema_name.trim();
    let procedure_name = procedure_name.trim();
    validate_followed_identifier(
        i18n::t("api.identifier_label_database"),
        database_name,
    )?;
    validate_followed_identifier(i18n::t("api.identifier_label_schema"), schema_name)?;
    validate_followed_identifier(
        i18n::t("api.identifier_label_procedure"),
        procedure_name,
    )?;
    let mut body = followed_object_body(
        instance_id,
        database_name,
        schema_name,
        procedure_name,
        FOLLOWED_OBJECT_PROCEDURE,
        "",
    )?;
    // The procedure form has no label; send only the documented keys.
    if let Some(map) = body.as_object_mut() {
        map.remove("label");
    }
    Ok(body)
}

pub fn fetch_inventory_databases(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<InventoryDatabase>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let response: InventoryDatabasesResponse =
        get_json(&agent, base, token, inventory_databases_path())?;
    Ok(response.items)
}

pub fn fetch_inventory_tables(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    database_name: &str,
) -> Result<Vec<InventoryTable>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let path = inventory_tables_path(instance_id, database_name);
    let response: InventoryTablesResponse = get_json(&agent, base, token, &path)?;
    Ok(response.items)
}

#[allow(clippy::too_many_arguments)]
pub fn fetch_table_summary(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
    range: TableRange,
) -> Result<TableSummary, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let path = table_summary_path(instance_id, database_name, schema_name, table_name, range);
    get_json(&agent, base, token, &path)
}

pub fn fetch_followed_tables(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<FollowedObject>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let response: FollowedObjectsResponse = get_json(&agent, base, token, followed_tables_path())?;
    Ok(response.items)
}

pub fn save_followed_table(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<(), String> {
    send_action(base, token, tls, "POST", FOLLOWED_TABLES_PATH, Some(body))
}

pub fn delete_followed_table(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    database_name: &str,
    schema_name: &str,
    table_name: &str,
) -> Result<(), String> {
    let path = delete_followed_table_path(instance_id, database_name, schema_name, table_name);
    send_action(base, token, tls, "DELETE", &path, None)
}

/// `action` is `ack` or `resolve`.
pub fn incident_action(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    action: &str,
) -> Result<(), String> {
    let path = format!("/api/incidents/{}/{action}", encode_query_value(id));
    send_action(base, token, tls, "POST", &path, None)
}

const INCIDENT_READ_TIMEOUT: Duration = Duration::from_secs(8);
const INCIDENT_EXPORT_TIMEOUT: Duration = Duration::from_secs(120);

fn get_incident_body(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    send_request(base, token, tls, "GET", path, None, timeout)
}

pub fn fetch_incident_detail(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<IncidentDetail, String> {
    let path = incident_detail_path(id);
    parse_incident_detail(&get_incident_body(
        base,
        token,
        tls,
        &path,
        INCIDENT_READ_TIMEOUT,
    )?)
}

pub fn fetch_incident_events(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    offset: usize,
) -> Result<EventsResponse, String> {
    let path = incident_events_path(id, offset, false);
    parse_incident_events(&get_incident_body(
        base,
        token,
        tls,
        &path,
        INCIDENT_READ_TIMEOUT,
    )?)
}

/// Related-events page preserving additive `split_part`/group fields (desktop
/// incident panel).
pub fn fetch_incident_audit_events(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    offset: usize,
) -> Result<AuditEventsResponse, String> {
    let path = incident_events_path(id, offset, false);
    parse_incident_audit_events(&get_incident_body(
        base,
        token,
        tls,
        &path,
        INCIDENT_READ_TIMEOUT,
    )?)
}

pub fn fetch_incident_breakdown(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<IncidentBreakdown, String> {
    let path = incident_breakdown_path(id);
    parse_incident_breakdown(&get_incident_body(
        base,
        token,
        tls,
        &path,
        INCIDENT_READ_TIMEOUT,
    )?)
}

/// Downloads the related-events CSV and saves it at `path`.
pub fn download_incident_events_csv(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    path: &Path,
) -> Result<PathBuf, String> {
    let bytes = get_incident_body(
        base,
        token,
        tls,
        &incident_events_path(id, 0, true),
        INCIDENT_EXPORT_TIMEOUT,
    )?;
    save_to_path(path, &bytes)
}

pub fn add_incident_note(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    text: &str,
) -> Result<(), String> {
    send_action(
        base,
        token,
        tls,
        "POST",
        &incident_notes_path(id),
        Some(&json!({ "text": text })),
    )
}

/// `PATCH /api/alarm-rules/{id}` with only `silence_minutes`.
pub fn set_rule_silence(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    minutes: i64,
) -> Result<(), String> {
    let path = format!("/api/alarm-rules/{}", encode_query_value(id));
    send_action(
        base,
        token,
        tls,
        "PATCH",
        &path,
        Some(&json!({ "silence_minutes": minutes })),
    )
}

/// The S5 template: repeated failed logins per principal and instance.
pub fn template_rule_body() -> Value {
    json!({
        "name": i18n::t("api.template_failed_login_burst"),
        "filter": { "category": "login", "action": "LOGIN_FAILED" },
        "group_by": ["principal", "instance_id"],
        "threshold": 5,
        "window_seconds": 600,
        "notify_channel": "log",
        "silence_minutes": 0,
    })
}

pub const FORM_FIELD_COUNT: usize = 10;

pub const GROUP_BY_FIELDS: [&str; 6] = [
    "principal",
    "object_name",
    "instance_id",
    "database_name",
    "client_host",
    "action",
];

pub fn valid_email_address(addr: &str) -> bool {
    if addr.is_empty() || addr.chars().any(char::is_whitespace) {
        return false;
    }
    let Some(at) = addr.find('@') else {
        return false;
    };
    at > 0 && at == addr.rfind('@').unwrap_or(at) && at + 1 < addr.len()
}

fn parse_port_field(port: &str) -> Result<Option<u16>, String> {
    if port.is_empty() {
        return Ok(None);
    }
    match port.parse::<u16>() {
        Ok(value) if value > 0 => Ok(Some(value)),
        _ => Err(i18n::t("api.port_invalid").to_string()),
    }
}

fn validate_sql_auth(sql_auth: &str) -> Result<Option<String>, String> {
    match sql_auth {
        "" => Ok(None),
        "windows" | "sql" => Ok(Some(sql_auth.to_string())),
        _ => Err(i18n::t("api.sql_auth_invalid").to_string()),
    }
}

fn parse_categories_field(raw: &str) -> Result<Option<Vec<String>>, String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let category = part.trim().to_ascii_lowercase();
        if category.is_empty() {
            continue;
        }
        if !matches!(
            category.as_str(),
            "login" | "ddl" | "dml" | "permission" | "admin"
        ) {
            return Err(i18n::t_fmt("api.unknown_category", &[("category", &category)]));
        }
        if !out.contains(&category) {
            out.push(category);
        }
    }
    if out.is_empty() {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

/// Builds the `POST /api/instances` body from the form fields, in order:
/// name, id, host, port, environment, sql_auth, sql_username, sql_password,
/// audit_path, categories.
pub fn instance_body(fields: &[String; FORM_FIELD_COUNT]) -> Result<Value, String> {
    let [name, id, host, port, environment, sql_auth, sql_username, _, audit_path, categories] =
        fields.each_ref().map(|f| f.trim());
    if name.is_empty() {
        return Err(i18n::t("api.name_required").to_string());
    }
    if host.is_empty() {
        return Err(i18n::t("api.host_required").to_string());
    }
    let port = parse_port_field(port)?;
    let sql_auth = validate_sql_auth(sql_auth)?;
    let categories = parse_categories_field(categories)?;
    let mut body = serde_json::Map::new();
    body.insert("name".into(), json!(name));
    body.insert("host".into(), json!(host));
    if !id.is_empty() {
        body.insert("id".into(), json!(id));
    }
    if let Some(port) = port {
        body.insert("port".into(), json!(port));
    }
    if !environment.is_empty() {
        body.insert("environment".into(), json!(environment));
    }
    if let Some(sql_auth) = sql_auth {
        body.insert("sql_auth".into(), json!(sql_auth));
    }
    if !sql_username.is_empty() {
        body.insert("sql_username".into(), json!(sql_username));
    }
    // Passwords are sent verbatim (not trimmed).
    if !fields[7].is_empty() {
        body.insert("sql_password".into(), json!(fields[7]));
    }
    if !audit_path.is_empty() {
        body.insert("audit_path".into(), json!(audit_path));
    }
    if let Some(categories) = categories {
        body.insert("categories".into(), json!(categories));
    }
    Ok(Value::Object(body))
}

/// Builds the `PATCH /api/instances/{id}` body from the same form fields.
/// The id is immutable and omitted; a blank password keeps the current one.
pub fn instance_update_body(fields: &[String; FORM_FIELD_COUNT]) -> Result<Value, String> {
    let [name, _, host, port, environment, sql_auth, sql_username, _, audit_path, categories] =
        fields.each_ref().map(|f| f.trim());
    if name.is_empty() {
        return Err(i18n::t("api.name_required").to_string());
    }
    if host.is_empty() {
        return Err(i18n::t("api.host_required").to_string());
    }
    let port = parse_port_field(port)?;
    let sql_auth = validate_sql_auth(sql_auth)?;
    let categories = parse_categories_field(categories)?;
    let mut body = serde_json::Map::new();
    body.insert("name".into(), json!(name));
    body.insert("host".into(), json!(host));
    if let Some(port) = port {
        body.insert("port".into(), json!(port));
    }
    body.insert("environment".into(), json!(environment));
    if let Some(sql_auth) = sql_auth {
        body.insert("sql_auth".into(), json!(sql_auth));
    }
    body.insert("sql_username".into(), json!(sql_username));
    // Passwords are sent verbatim (not trimmed); blank keeps the current password.
    if !fields[7].is_empty() {
        body.insert("sql_password".into(), json!(fields[7]));
    }
    body.insert("audit_path".into(), json!(audit_path));
    if let Some(categories) = categories {
        body.insert("categories".into(), json!(categories));
    }
    Ok(Value::Object(body))
}

#[derive(Debug, Clone, Default)]
pub struct RuleDraft {
    pub name: String,
    pub filter: RuleFilterForm,
    pub group_by: Vec<String>,
    pub threshold: String,
    pub window_minutes: String,
    /// Notification channels of the rule; empty means it only logs.
    pub channel_ids: Vec<String>,
    pub silence_minutes: String,
}

pub const MAX_RULE_CHANNELS: usize = 50;

struct RuleShape {
    filter: Value,
    group_by: Vec<String>,
    threshold: i64,
    window_seconds: i64,
}

/// Validates the previewable part of a rule (filter, group_by, threshold and
/// window) and builds its JSON filter.
fn rule_shape(draft: &RuleDraft) -> Result<RuleShape, String> {
    let filter = draft.filter.to_filter()?;
    if draft.group_by.is_empty() {
        return Err(i18n::t("api.group_by_required").to_string());
    }
    for field in &draft.group_by {
        if !GROUP_BY_FIELDS.contains(&field.as_str()) {
            return Err(i18n::t_fmt(
                "api.group_by_invalid_field",
                &[("field", field)],
            ));
        }
    }
    let threshold = draft
        .threshold
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|v| *v >= 1)
        .ok_or_else(|| i18n::t("api.threshold_invalid").to_string())?;
    let window_minutes = draft
        .window_minutes
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|v| *v >= 1)
        .ok_or_else(|| i18n::t("api.window_invalid").to_string())?;
    let window_seconds = window_minutes
        .checked_mul(60)
        .filter(|v| *v >= 1)
        .ok_or_else(|| i18n::t("api.window_too_large").to_string())?;
    Ok(RuleShape {
        filter,
        group_by: draft.group_by.clone(),
        threshold,
        window_seconds,
    })
}

/// Validates the rule form and builds the `POST /api/alarm-rules` body.
pub fn rule_body(draft: &RuleDraft) -> Result<Value, String> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err(i18n::t("api.name_required").to_string());
    }
    let shape = rule_shape(draft)?;
    let silence_raw = draft.silence_minutes.trim();
    let silence_minutes = if silence_raw.is_empty() {
        0
    } else {
        silence_raw
            .parse::<i64>()
            .ok()
            .filter(|v| *v >= 0)
            .ok_or_else(|| i18n::t("api.silence_invalid").to_string())?
    };
    let mut channel_ids: Vec<String> = Vec::new();
    for id in &draft.channel_ids {
        let id = id.trim();
        if !id.is_empty() && !channel_ids.iter().any(|known| known == id) {
            channel_ids.push(id.to_string());
        }
    }
    if channel_ids.len() > MAX_RULE_CHANNELS {
        let limit = MAX_RULE_CHANNELS.to_string();
        return Err(i18n::t_fmt("api.rule_max_channels", &[("limit", &limit)]));
    }
    Ok(json!({
        "name": name,
        "filter": shape.filter,
        "group_by": shape.group_by,
        "threshold": shape.threshold,
        "window_seconds": shape.window_seconds,
        "channel_ids": channel_ids,
        "silence_minutes": silence_minutes,
    }))
}

/// Builds the `PUT /api/alarm-rules/{id}` body: the create payload plus the
/// rule's enabled state (the create endpoint always enables new rules).
pub fn rule_update_body(draft: &RuleDraft, enabled: bool) -> Result<Value, String> {
    let mut body = rule_body(draft)?;
    body["enabled"] = Value::Bool(enabled);
    Ok(body)
}

/// Builds the `POST /api/alarm-rules/preview` body from the rule form.
pub fn preview_body(draft: &RuleDraft, range: PreviewRange) -> Result<Value, String> {
    let shape = rule_shape(draft)?;
    Ok(json!({
        "filter": shape.filter,
        "group_by": shape.group_by,
        "threshold": shape.threshold,
        "window_seconds": shape.window_seconds,
        "range": range.key(),
    }))
}

/// One file-name component with path-hostile characters replaced.
fn safe_file_component(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Single-file installer name with path-hostile characters replaced:
/// `sqlaudit-agent-setup-<id>.exe` on Windows, `sqlaudit-agent-<id>.run` on Linux.
pub fn installer_filename(instance_id: &str, os: &str) -> String {
    let safe = safe_file_component(instance_id);
    match os {
        "windows" => format!("sqlaudit-agent-setup-{safe}.exe"),
        _ => format!("sqlaudit-agent-{safe}.run"),
    }
}

/// Manual bundle ZIP name matching the control plane's attachment:
/// `sqlaudit-agent-<id>-<os>.zip`.
pub fn bundle_filename(instance_id: &str, os: &str) -> String {
    format!(
        "sqlaudit-agent-{}-{}.zip",
        safe_file_component(instance_id),
        safe_file_component(os)
    )
}

fn bundle_filename_from(disposition: Option<&str>, instance_id: &str, os: &str) -> String {
    disposition
        .and_then(crate::backup::filename_from_disposition)
        .unwrap_or_else(|| bundle_filename(instance_id, os))
}

/// Creates `folder` (and missing parents) if needed.
pub fn ensure_folder(folder: &Path) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|err| {
        i18n::t_fmt(
            "api.create_folder_failed",
            &[("path", &folder.display().to_string()), ("err", &err.to_string())],
        )
    })
}

/// Writes `bytes` to `path` (creating its parent folder when missing) through a
/// temp file in the same folder + rename, so no half-written file is left.
pub fn save_to_path(path: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        ensure_folder(parent)?;
    }
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    tmp_name.push(".part");
    let tmp = path.with_file_name(tmp_name);
    if let Err(err) = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(i18n::t_fmt(
            "api.save_failed",
            &[("path", &path.display().to_string()), ("err", &err.to_string())],
        ));
    }
    Ok(path.to_path_buf())
}

/// Storage/retention settings as returned by `GET /api/storage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct StorageInfo {
    #[serde(default)]
    pub events: i64,
    #[serde(default)]
    pub db_bytes: i64,
    #[serde(default)]
    pub wal_bytes: i64,
    #[serde(default)]
    pub oldest_event_at: Option<String>,
    #[serde(default)]
    pub newest_event_at: Option<String>,
    #[serde(default)]
    pub retention_days: i64,
    /// `building`, `ready` or `unavailable`; empty on older control planes.
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub search_index_state: String,
    #[serde(default)]
    pub search_index_percent: i64,
    /// Events of already archived days waiting for a late segment.
    #[serde(default)]
    pub archive_late_rows: i64,
}

pub const STORAGE_PATH: &str = "/api/storage";
pub const BACKUP_PATH: &str = "/api/backup";

pub fn storage_path() -> &'static str {
    STORAGE_PATH
}

pub fn backup_path() -> &'static str {
    BACKUP_PATH
}

pub fn fetch_storage(base: &str, token: &str, tls: &TlsConfig) -> Result<StorageInfo, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, storage_path())
}

pub const PORTAL_TLS_PATH: &str = "/api/settings/tls";
pub const PORTAL_TLS_MAX_PEM_BYTES: usize = 128 * 1024;

/// Certificate metadata of `GET`/`PUT /api/settings/tls` (admin only).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct PortalTlsCertificate {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub subject: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub issuer: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub dns_names: Vec<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub not_before: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub not_after: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub fingerprint_sha256: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub days_remaining: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalTlsManaged {
    pub host_matches: bool,
    pub certificate: PortalTlsCertificate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalTlsSettings {
    Managed(PortalTlsManaged),
    NotManaged { reason: String },
}

#[derive(Deserialize)]
struct PortalTlsSettingsRaw {
    #[serde(default)]
    managed: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    reason: String,
    #[serde(default)]
    host_matches: bool,
    #[serde(default)]
    certificate: Option<PortalTlsCertificate>,
}

#[derive(Deserialize)]
struct PortalTlsUpdateRaw {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    host_matches: bool,
    #[serde(default)]
    certificate: Option<PortalTlsCertificate>,
}

fn invalid_portal_tls_response(reason: &str) -> String {
    i18n::t_fmt("api.invalid_tls_response", &[("err", reason)])
}

pub fn parse_portal_tls_settings(body: &[u8]) -> Result<PortalTlsSettings, String> {
    let raw: PortalTlsSettingsRaw = serde_json::from_slice(body).map_err(|err| {
        invalid_portal_tls_response(&err.to_string())
    })?;
    if raw.managed {
        let certificate = raw
            .certificate
            .ok_or_else(|| invalid_portal_tls_response("managed without certificate"))?;
        Ok(PortalTlsSettings::Managed(PortalTlsManaged {
            host_matches: raw.host_matches,
            certificate,
        }))
    } else {
        Ok(PortalTlsSettings::NotManaged { reason: raw.reason })
    }
}

pub fn parse_portal_tls_update(body: &[u8]) -> Result<PortalTlsManaged, String> {
    let raw: PortalTlsUpdateRaw = serde_json::from_slice(body).map_err(|err| {
        invalid_portal_tls_response(&err.to_string())
    })?;
    if !raw.ok {
        return Err(invalid_portal_tls_response("ok is not true"));
    }
    let certificate = raw
        .certificate
        .ok_or_else(|| invalid_portal_tls_response("missing certificate"))?;
    Ok(PortalTlsManaged {
        host_matches: raw.host_matches,
        certificate,
    })
}

/// Localized text for the known `PUT /api/settings/tls` refusals.
pub fn map_portal_tls_error(detail: &str) -> Option<String> {
    let detail = detail.trim();
    let key = match detail {
        "invalid certificate" => "api.tls_error_invalid_certificate",
        "invalid private key" => "api.tls_error_invalid_key",
        "certificate and key do not match" => "api.tls_error_mismatch",
        "certificate is expired" => "api.tls_error_expired",
        "certificate is not yet valid" => "api.tls_error_not_yet_valid",
        "portal tls is not managed by controld" => "api.tls_error_not_managed",
        _ => {
            if let Some(host) = detail.strip_prefix("certificate does not match host ") {
                return Some(i18n::t_fmt(
                    "api.tls_error_host_mismatch",
                    &[("host", host.trim())],
                ));
            }
            return None;
        }
    };
    Some(i18n::t(key).to_string())
}

pub fn validate_portal_tls_paths(cert_path: &str, key_path: &str) -> Result<(), String> {
    if cert_path.trim().is_empty() {
        return Err(i18n::t("api.tls_cert_path_required").to_string());
    }
    if key_path.trim().is_empty() {
        return Err(i18n::t("api.tls_key_path_required").to_string());
    }
    Ok(())
}

fn portal_tls_too_large(path: &str) -> String {
    let limit = format!("{} KiB", PORTAL_TLS_MAX_PEM_BYTES / 1024);
    i18n::t_fmt(
        "api.tls_path_too_large",
        &[("path", path), ("limit", &limit)],
    )
}

/// Reads a local PEM file as UTF-8, bounded to 128 KiB.
pub fn read_portal_tls_pem(path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    let file = Path::new(trimmed);
    let metadata = match std::fs::metadata(file) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(i18n::t_fmt(
                "api.tls_path_missing",
                &[("path", trimmed)],
            ));
        }
        Err(err) => {
            return Err(i18n::t_fmt(
                "api.tls_path_unreadable",
                &[("path", trimmed), ("err", &err.to_string())],
            ));
        }
    };
    if metadata.len() > PORTAL_TLS_MAX_PEM_BYTES as u64 {
        return Err(portal_tls_too_large(trimmed));
    }
    let bytes = std::fs::read(file).map_err(|err| {
        i18n::t_fmt(
            "api.tls_path_unreadable",
            &[("path", trimmed), ("err", &err.to_string())],
        )
    })?;
    if bytes.len() > PORTAL_TLS_MAX_PEM_BYTES {
        return Err(portal_tls_too_large(trimmed));
    }
    String::from_utf8(bytes).map_err(|_| {
        i18n::t_fmt("api.tls_path_not_utf8", &[("path", trimmed)])
    })
}

pub fn read_portal_tls_paths(
    cert_path: &str,
    key_path: &str,
) -> Result<(String, String), String> {
    validate_portal_tls_paths(cert_path, key_path)?;
    let cert_pem = read_portal_tls_pem(cert_path)?;
    let key_pem = read_portal_tls_pem(key_path)?;
    Ok((cert_pem, key_pem))
}

pub fn portal_tls_update_body(cert_pem: &str, key_pem: &str) -> Value {
    json!({ "cert_pem": cert_pem, "key_pem": key_pem })
}

pub fn fetch_portal_tls(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<PortalTlsSettings, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "GET",
        PORTAL_TLS_PATH,
        None,
        ACTION_TIMEOUT,
    )?;
    parse_portal_tls_settings(&bytes)
}

/// Reads the local PEM files, uploads them once to `PUT /api/settings/tls`
/// and wipes the private key copies from memory afterwards.
pub fn update_portal_tls(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    cert_path: &str,
    key_path: &str,
) -> Result<PortalTlsManaged, String> {
    let (cert_pem, mut key_pem) = read_portal_tls_paths(cert_path, key_path)?;
    let mut body = portal_tls_update_body(&cert_pem, &key_pem);
    crate::backup::wipe(&mut key_pem);
    let result = send_request_full_body(
        base,
        token,
        tls,
        "PUT",
        PORTAL_TLS_PATH,
        Some(&body),
        ACTION_TIMEOUT,
    );
    if let Some(Value::String(secret)) = body.get_mut("key_pem") {
        crate::backup::wipe(secret);
    }
    let response = match result {
        Ok(response) => response,
        Err((error, raw_body)) => {
            let detail = error_detail(&raw_body);
            return Err(map_portal_tls_error(&detail).unwrap_or(error.message));
        }
    };
    parse_portal_tls_update(&response.bytes)
}

const TIMEZONE_SETTING_PATH: &str = "/api/settings/timezone";

/// `GET`/`PUT /api/settings/timezone`.
#[derive(Deserialize)]
struct ZoneAnswer {
    timezone: String,
    periods: Vec<ZonePeriod>,
}

#[derive(Deserialize)]
struct ZonePeriod {
    from: String,
    offset_seconds: i64,
}

impl ZoneAnswer {
    fn zone(self) -> Result<format::Zone, String> {
        let periods = self
            .periods
            .iter()
            .map(|period| Some((format::parse_time(&period.from)?, period.offset_seconds)))
            .collect::<Option<Vec<_>>>();
        periods
            .and_then(|periods| format::Zone::new(self.timezone, periods))
            .ok_or_else(|| i18n::t("api.invalid_timezone_response").to_string())
    }
}

/// The platform zone; `None` from a server without the setting (404).
pub fn fetch_platform_zone(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Option<format::Zone>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    match request_json::<ZoneAnswer>("GET", &agent, base, token, TIMEZONE_SETTING_PATH) {
        Ok(answer) => answer.zone().map(Some).map_err(FetchError::Other),
        Err((_, Some(404))) => Ok(None),
        Err((error, _)) => Err(error),
    }
}

/// Saves the platform zone (admin only) and returns it.
pub fn update_platform_zone(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    name: &str,
) -> Result<format::Zone, String> {
    let body = json!({ "timezone": name });
    let bytes = send_request(
        base,
        token,
        tls,
        "PUT",
        TIMEZONE_SETTING_PATH,
        Some(&body),
        ACTION_TIMEOUT,
    )?;
    serde_json::from_slice::<ZoneAnswer>(&bytes).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_timezone_response_err",
            &[("err", &err.to_string())],
        )
    })?
        .zone()
}

/// One zone of `GET /api/timezones`, with its offset at that moment.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ZoneOption {
    pub name: String,
    pub offset_seconds: i64,
}

pub fn fetch_time_zones(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<ZoneOption>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, "/api/timezones")
}

/// Largest "días en caliente" value the control plane accepts.
pub const MAX_RETENTION_DAYS: i64 = 3650;

/// Parses the editable hot days field (`0` keeps events forever).
pub fn parse_retention_days(raw: &str) -> Result<i64, String> {
    raw.trim()
        .parse::<i64>()
        .ok()
        .filter(|value| (0..=MAX_RETENTION_DAYS).contains(value))
        .ok_or_else(|| i18n::t("api.retention_range").to_string())
}

/// Builds the `PATCH /api/storage` body, rejecting values the API refuses.
pub fn storage_update_body(retention_days: i64) -> Result<Value, String> {
    if !(0..=MAX_RETENTION_DAYS).contains(&retention_days) {
        return Err(i18n::t("api.retention_range").to_string());
    }
    Ok(json!({ "retention_days": retention_days }))
}

pub fn update_storage_retention(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    retention_days: i64,
) -> Result<i64, String> {
    let body = storage_update_body(retention_days)?;
    let bytes = send_request(
        base,
        token,
        tls,
        "PATCH",
        storage_path(),
        Some(&body),
        ACTION_TIMEOUT,
    )?;
    #[derive(Deserialize)]
    struct RetentionResponse {
        #[serde(default)]
        retention_days: i64,
    }
    let parsed: RetentionResponse = serde_json::from_slice(&bytes).map_err(|err| {
        i18n::t_fmt(
            "api.invalid_retention_response",
            &[("base", base), ("err", &err.to_string())],
        )
    })?;
    Ok(parsed.retention_days)
}

/// Encrypted backup filename in the control plane's attachment format.
pub fn backup_filename(now: DateTime<Utc>) -> String {
    format!("sqlaudit-backup-{}.sqlbackup", now.format("%Y%m%d-%H%M%S"))
}

/// Backup bytes plus the filename the control plane suggested, if any.
pub struct BackupDownload {
    pub bytes: Vec<u8>,
    #[allow(dead_code)] // the save dialog suggests its own name
    pub filename: Option<String>,
}

pub fn fetch_backup(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    passphrase: &str,
) -> Result<BackupDownload, String> {
    let body = crate::backup::request_body(passphrase);
    let response = send_request_full(
        base,
        token,
        tls,
        "POST",
        backup_path(),
        Some(&body),
        Duration::from_secs(120),
    )
    .map_err(|message| crate::backup::map_error(&message.message))?;
    Ok(BackupDownload {
        bytes: response.bytes,
        filename: response
            .disposition
            .as_deref()
            .and_then(crate::backup::filename_from_disposition),
    })
}

// ---- signed evidence downloads (S2c) ------------------------------------

pub const EVIDENCE_PATH: &str = "/api/evidence";
pub const EVIDENCE_DEFAULT_FILENAME: &str = "evidence.zip";

/// `GET /api/evidence?incident_id=<id>`.
pub fn evidence_incident_path(incident_id: &str) -> String {
    format!(
        "{EVIDENCE_PATH}?incident_id={}",
        encode_query_value(incident_id.trim())
    )
}

/// Range-mode path with only the parameters the evidence endpoint accepts.
pub fn evidence_range_path(filters: &Filters, from: &str, to: &str) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "from", Some(from));
    push_param(&mut query, "to", Some(to));
    push_param(&mut query, "instance_id", filters.instance.as_deref());
    push_param(&mut query, "principal", filters.principal.as_deref());
    push_param(&mut query, "client_host", filters.client_host.as_deref());
    push_param(&mut query, "category", filters.category.as_deref());
    push_param(&mut query, "action", filters.action.as_deref());
    push_param(&mut query, "object", filters.object.as_deref());
    push_param(&mut query, "database", filters.database.as_deref());
    if filters.include_batches {
        query.push("include_batches=1".to_string());
    }
    path_with_query(EVIDENCE_PATH, query)
}

/// Suggested evidence filename from `Content-Disposition`, else `evidence.zip`.
pub fn evidence_filename(disposition: Option<&str>) -> String {
    disposition
        .and_then(crate::backup::filename_from_disposition)
        .unwrap_or_else(|| EVIDENCE_DEFAULT_FILENAME.to_string())
}

/// Evidence ZIP bytes plus its suggested filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceDownload {
    pub bytes: Vec<u8>,
    pub filename: String,
}

/// `GET /api/evidence`: the signed evidence ZIP.
pub fn fetch_evidence(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
) -> Result<EvidenceDownload, String> {
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        path,
        None,
        Duration::from_secs(120),
    )
    .map_err(String::from)?;
    Ok(EvidenceDownload {
        bytes: response.bytes,
        filename: evidence_filename(response.disposition.as_deref()),
    })
}

// ---- management reports (S2-S7) -----------------------------------------

/// Longest decision comment the control plane stores.
pub const MAX_REPORT_DECISION_COMMENT_CHARS: usize = 2000;
/// Rows a risk report returns at most (the rest is its `total`).
pub const REPORT_RISK_LIMIT: usize = 500;

/// Which report a request or an export refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    Principal,
    Instance,
    Risk,
    Trends,
}

impl ReportKind {
    pub const ALL: [ReportKind; 4] = [
        ReportKind::Principal,
        ReportKind::Instance,
        ReportKind::Risk,
        ReportKind::Trends,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ReportKind::Principal => "principal",
            ReportKind::Instance => "instance",
            ReportKind::Risk => "risk",
            ReportKind::Trends => "trends",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ReportKind::Principal => i18n::t("api.report_kind_principal"),
            ReportKind::Instance => i18n::t("api.report_kind_instance"),
            ReportKind::Risk => i18n::t("api.report_kind_risk"),
            ReportKind::Trends => i18n::t("api.report_kind_trends"),
        }
    }
}

/// File format of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Csv,
    Pdf,
}

impl ReportFormat {
    pub const ALL: [ReportFormat; 2] = [ReportFormat::Csv, ReportFormat::Pdf];

    pub fn key(self) -> &'static str {
        match self {
            ReportFormat::Csv => "csv",
            ReportFormat::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ReportFormat::Csv => "CSV",
            ReportFormat::Pdf => "PDF",
        }
    }

    pub fn extension(self) -> &'static str {
        self.key()
    }
}

/// Filters shared by the report endpoints. `range` (or `from_day`/`to_day`),
/// `instance` and `timezone` come from the range bar; the rest belongs to one
/// report kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportQuery {
    /// Custom range as local days of `timezone`, both included.
    pub from_day: String,
    pub to_day: String,
    /// Named range (`today`, `7d`, `30d`); the server resolves it and rejects
    /// it together with the days.
    pub range: Option<String>,
    pub instance: Option<String>,
    pub principal: Option<String>,
    pub preset: Option<String>,
    pub timezone: Option<String>,
    pub dba: Option<String>,
}

impl ReportQuery {
    fn range_params(&self, query: &mut Vec<String>) {
        if self.range.is_some() {
            push_param(query, "range", self.range.as_deref());
        } else {
            push_param(query, "from_day", Some(self.from_day.as_str()));
            push_param(query, "to_day", Some(self.to_day.as_str()));
        }
        push_param(query, "instance", self.instance.as_deref());
        push_param(query, "timezone", self.timezone.as_deref());
    }

    pub fn principal_path(&self) -> String {
        let mut query = Vec::new();
        push_param(&mut query, "principal", self.principal.as_deref());
        self.range_params(&mut query);
        path_with_query("/api/reports/principal", query)
    }

    pub fn instance_path(&self) -> String {
        let mut query = Vec::new();
        self.range_params(&mut query);
        path_with_query("/api/reports/instance", query)
    }

    pub fn risk_path(&self) -> String {
        let mut query = Vec::new();
        push_param(&mut query, "preset", self.preset.as_deref());
        self.range_params(&mut query);
        push_param(&mut query, "dba", self.dba.as_deref());
        path_with_query("/api/reports/risk", query)
    }

    /// `GET /api/reports/export` for `kind`: the same filters as its report
    /// plus `kind` and `format` (trends exports the instance report data).
    pub fn export_path(&self, kind: ReportKind, format: ReportFormat) -> String {
        let mut query = vec![
            format!("kind={}", kind.key()),
            format!("format={}", format.key()),
        ];
        if kind == ReportKind::Principal {
            push_param(&mut query, "principal", self.principal.as_deref());
        }
        if kind == ReportKind::Risk {
            push_param(&mut query, "preset", self.preset.as_deref());
        }
        self.range_params(&mut query);
        if kind == ReportKind::Risk {
            push_param(&mut query, "dba", self.dba.as_deref());
        }
        path_with_query("/api/reports/export", query)
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportRange {
    pub from: String,
    pub to: String,
    pub previous_from: String,
    pub previous_to: String,
    pub timezone: String,
    /// The `_local` fields carry the same instant as their UTC twin in the
    /// report zone; empty from a server that does not send them.
    pub from_local: String,
    pub to_local: String,
    pub previous_from_local: String,
    pub previous_to_local: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportSummary {
    pub total: i64,
    #[serde(default)]
    pub by_category: BTreeMap<String, i64>,
    pub failed: i64,
    pub successful_logins: i64,
    pub failed_logins: i64,
    pub ddl: i64,
    pub permission: i64,
    pub admin: i64,
    #[serde(default)]
    pub first_seen: Option<String>,
    #[serde(default)]
    pub last_seen: Option<String>,
    pub first_seen_local: Option<String>,
    pub last_seen_local: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportTop {
    pub value: String,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportSeriesPoint {
    pub t: String,
    /// End of the bucket `[t, end)`, with the zone offset like `t`.
    pub end: String,
    pub total: i64,
    #[serde(default)]
    pub by_category: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportPrevious {
    pub total: i64,
    #[serde(default)]
    pub by_category: BTreeMap<String, i64>,
    /// Percent change per key (and `total`); `None` when the previous count
    /// was zero.
    #[serde(default)]
    pub change_percent: BTreeMap<String, Option<f64>>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportTrends {
    #[serde(default)]
    pub day: Vec<ReportSeriesPoint>,
    #[serde(default)]
    pub hour: Vec<ReportSeriesPoint>,
    #[serde(default)]
    pub previous: ReportPrevious,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportInstanceRow {
    pub instance_id: String,
    pub events: i64,
    pub failed: i64,
    #[serde(default)]
    pub first_seen: Option<String>,
    #[serde(default)]
    pub last_seen: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReportDecision {
    pub id: String,
    pub scope: String,
    pub subject: String,
    #[serde(default)]
    pub range_from: Option<String>,
    #[serde(default)]
    pub range_to: Option<String>,
    pub status: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub created_at: String,
    pub range_from_local: Option<String>,
    pub range_to_local: Option<String>,
    pub created_at_local: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DecisionsPage {
    #[serde(default)]
    pub items: Vec<ReportDecision>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct PrincipalReport {
    pub range: ReportRange,
    pub principal: String,
    #[serde(default)]
    pub instance: String,
    pub summary: ReportSummary,
    #[serde(default)]
    pub top_actions: Vec<ReportTop>,
    #[serde(default)]
    pub top_objects: Vec<ReportTop>,
    #[serde(default)]
    pub top_databases: Vec<ReportTop>,
    #[serde(default)]
    pub top_client_hosts: Vec<ReportTop>,
    #[serde(default)]
    pub by_instance: Vec<ReportInstanceRow>,
    /// Instances with events; `by_instance` is cut at 100.
    pub by_instance_total: i64,
    pub by_instance_truncated: bool,
    #[serde(default)]
    pub trends: ReportTrends,
    #[serde(default)]
    pub latest_decision: Option<ReportDecision>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct InstanceReport {
    pub range: ReportRange,
    #[serde(default)]
    pub instance: String,
    pub summary: ReportSummary,
    #[serde(default)]
    pub top_principals: Vec<ReportTop>,
    #[serde(default)]
    pub top_objects: Vec<ReportTop>,
    #[serde(default)]
    pub top_failed_principals: Vec<ReportTop>,
    #[serde(default)]
    pub top_failed_actions: Vec<ReportTop>,
    #[serde(default)]
    pub trends: ReportTrends,
    #[serde(default)]
    pub latest_decision: Option<ReportDecision>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RiskRow {
    pub event_id: String,
    pub occurred_at: String,
    pub instance_id: String,
    pub principal: String,
    #[serde(default)]
    pub client_host: String,
    #[serde(default)]
    pub object_name: String,
    pub action: String,
    #[serde(default)]
    pub reason: String,
    pub occurred_at_local: String,
    /// `reason` in Spanish; empty from a server that does not send it.
    pub reason_es: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RiskReport {
    pub preset: String,
    pub range: ReportRange,
    #[serde(default)]
    pub instance: String,
    #[serde(default)]
    pub rows: Vec<RiskRow>,
    pub total: i64,
    pub limit: i64,
    #[serde(default)]
    pub latest_decision: Option<ReportDecision>,
}

/// Export bytes plus the server's `Content-Disposition`.
pub struct ReportDownload {
    pub bytes: Vec<u8>,
    pub disposition: Option<String>,
}

pub fn fetch_principal_report(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    query: &ReportQuery,
) -> Result<PrincipalReport, FetchError> {
    let agent = tls.agent(Duration::from_secs(20));
    get_json(&agent, base, token, &query.principal_path())
}

pub fn fetch_instance_report(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    query: &ReportQuery,
) -> Result<InstanceReport, FetchError> {
    let agent = tls.agent(Duration::from_secs(20));
    get_json(&agent, base, token, &query.instance_path())
}

pub fn fetch_risk_report(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    query: &ReportQuery,
) -> Result<RiskReport, FetchError> {
    let agent = tls.agent(Duration::from_secs(30));
    get_json(&agent, base, token, &query.risk_path())
}

/// `GET /api/reports/export`: the CSV or PDF bytes of one report.
pub fn fetch_report_export(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
) -> Result<ReportDownload, String> {
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        path,
        None,
        Duration::from_secs(120),
    )?;
    Ok(ReportDownload {
        bytes: response.bytes,
        disposition: response.disposition,
    })
}

pub fn report_decisions_path(
    scope: Option<&str>,
    subject: Option<&str>,
    status: Option<&str>,
    pending: bool,
    limit: usize,
    offset: usize,
) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "scope", scope);
    push_param(&mut query, "subject", subject);
    push_param(&mut query, "status", status);
    if pending {
        query.push("pending=true".to_string());
    }
    query.push(format!("limit={limit}"));
    if offset > 0 {
        query.push(format!("offset={offset}"));
    }
    path_with_query("/api/reports/decisions", query)
}

pub fn report_decision_path(id: &str) -> String {
    format!("/api/reports/decisions/{}", encode_query_value(id))
}

pub fn fetch_report_decisions(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
    timezone: &str,
) -> Result<DecisionsPage, FetchError> {
    let agent = tls.agent(Duration::from_secs(10));
    let local = format!("{path}&timezone={}", encode_query_value(timezone));
    match get_json(&agent, base, token, &local) {
        // A server without local times rejects the parameter.
        Err(FetchError::Other(message)) if message.contains("unknown parameter: timezone") => {
            get_json(&agent, base, token, path)
        }
        answer => answer,
    }
}

pub fn create_report_decision(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<ReportDecision, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        "/api/reports/decisions",
        Some(body),
        ACTION_TIMEOUT,
    )?;
    serde_json::from_slice(&bytes).map_err(|err| {
        i18n::t_fmt("api.invalid_response", &[("err", &err.to_string())])
    })
}

pub fn delete_report_decision(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<(), String> {
    send_action(base, token, tls, "DELETE", &report_decision_path(id), None)
}

// ---- maintenance windows --------------------------------------------------

pub const MAINTENANCE_NOTE_MAX: usize = 2000;

/// One maintenance window of `/api/maintenance-windows`. Missing or null fields
/// fall back to their zero value; `instance_id` is `None` for all instances.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct MaintenanceWindow {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub id: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub starts_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub ends_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub note: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_by: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_false")]
    pub active: bool,
}

pub fn maintenance_windows_path() -> &'static str {
    "/api/maintenance-windows"
}

pub fn maintenance_window_path(id: &str) -> String {
    format!(
        "{}/{}",
        maintenance_windows_path(),
        encode_query_value(id)
    )
}

pub fn parse_maintenance_windows(body: &[u8]) -> Result<Vec<MaintenanceWindow>, String> {
    serde_json::from_slice::<Option<Vec<MaintenanceWindow>>>(body)
        .map(Option::unwrap_or_default)
        .map_err(|err| {
            i18n::t_fmt(
                "api.invalid_response",
                &[("err", &err.to_string())],
            )
        })
}

/// Body of the maintenance window payload after the localized form already
/// checked its fields. The single owner of the wire shape.
pub fn maintenance_window_body_value(
    instance_id: Option<&str>,
    starts_at: &str,
    ends_at: &str,
    note: &str,
) -> Value {
    let instance = instance_id
        .map(str::trim)
        .filter(|id| !id.is_empty());
    json!({
        "instance_id": instance,
        "starts_at": starts_at,
        "ends_at": ends_at,
        "note": note,
    })
}

/// Validates and builds the JSON body of `POST`/`PUT /api/maintenance-windows`.
/// Timestamps are normalized to RFC 3339 UTC; the server requires `ends_at`
/// after `starts_at` and a note of at most 2000 characters.
pub fn maintenance_window_body(
    instance_id: Option<&str>,
    starts_at: &str,
    ends_at: &str,
    note: &str,
) -> Result<Value, String> {
    let starts = format::parse_time(starts_at.trim())
        .ok_or_else(|| i18n::t("maintenance.err.startInvalid").to_string())?;
    let ends = format::parse_time(ends_at.trim())
        .ok_or_else(|| i18n::t("maintenance.err.endInvalid").to_string())?;
    if ends <= starts {
        return Err(i18n::t("maintenance.err.order").to_string());
    }
    let note = note.trim();
    if note.chars().count() > MAINTENANCE_NOTE_MAX {
        return Err(i18n::t("maintenance.err.noteLong").to_string());
    }
    let rfc = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Secs, true);
    Ok(maintenance_window_body_value(
        instance_id,
        &rfc(starts),
        &rfc(ends),
        note,
    ))
}

/// `GET /api/maintenance-windows` (viewer readable).
pub fn fetch_maintenance_windows(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<MaintenanceWindow>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let rows: Option<Vec<MaintenanceWindow>> =
        get_json(&agent, base, token, maintenance_windows_path())?;
    Ok(rows.unwrap_or_default())
}

/// `POST /api/maintenance-windows` (admin only).
pub fn create_maintenance_window(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<(), String> {
    send_request(
        base,
        token,
        tls,
        "POST",
        maintenance_windows_path(),
        Some(body),
        ACTION_TIMEOUT,
    )
    .map(|_| ())
}

/// `PUT /api/maintenance-windows/{id}` (admin only).
pub fn update_maintenance_window(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    body: &Value,
) -> Result<(), String> {
    let path = maintenance_window_path(id);
    send_request(
        base,
        token,
        tls,
        "PUT",
        &path,
        Some(body),
        ACTION_TIMEOUT,
    )
    .map(|_| ())
}

/// `DELETE /api/maintenance-windows/{id}` (admin only).
pub fn delete_maintenance_window(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<(), String> {
    send_action(
        base,
        token,
        tls,
        "DELETE",
        &maintenance_window_path(id),
        None,
    )
}

#[cfg(test)]
mod alert_rule_tests {
    use super::*;

    const STORED: &str = r#"{
        "object": {"in": ["a,b", "c"]},
        "principal": {"eq": " sa "},
        "statement": [{"contains": "login"}, {"contains_any": ["create", "alter"]},
                      {"not_contains": " user "}],
        "success": true
    }"#;

    #[test]
    fn unmodified_conditions_are_sent_back_exactly_as_stored() {
        let stored: Value = serde_json::from_str(STORED).unwrap();
        let filter: RuleFilter = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(
            RuleFilterForm::from_filter(&filter).to_filter().unwrap(),
            stored
        );
    }

    #[test]
    fn contains_any_is_an_editable_list_operator() {
        let operator = FilterOperator::from_key("contains_any").expect("known operator");
        assert_eq!(operator.label(), "contiene alguno de");
        assert!(operator.uses_list());
        let filter: RuleFilter =
            serde_json::from_value(json!({"statement": {"contains_any": ["a", "b"]}})).unwrap();
        assert_eq!(filter.summary(), "sentencia contiene alguno de a, b");
    }

    #[test]
    fn a_condition_the_form_cannot_show_is_named_and_never_replaced() {
        let filter: RuleFilter =
            serde_json::from_value(json!({"action": {"regex": "x"}, "future": 1})).unwrap();
        let mut form = RuleFilterForm::from_filter(&filter);
        assert_eq!(form.unshown(), ["acción", "future"]);
        let index = RULE_FILTER_KEYS
            .iter()
            .position(|name| *name == "action")
            .unwrap();
        *form.key_mut(index) = FilterKeyState {
            operator: FilterOperator::Eq,
            value: "y".into(),
        };
        assert!(form.to_filter().unwrap_err().contains("acción"));
    }

    #[test]
    fn rules_and_incident_rules_keep_their_conditions() {
        let value = json!({"id": "r", "name": "n",
            "after_failures": {"count": 5, "window_seconds": 300}, "rows_over": 10});
        let rule: AlarmRule = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(rule.conditions.rows_over, Some(json!(10)));
        let incident: IncidentRule = serde_json::from_value(value).unwrap();
        assert_eq!(
            incident.conditions.after_failures,
            Some(json!({"count": 5, "window_seconds": 300}))
        );
        assert_eq!(incident.conditions.first_seen, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn api_base_is_normalized() {
        assert_eq!(
            normalize_api_base(" http://127.0.0.1:8080/ "),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_api_base("http://localhost:9000///"),
            "http://localhost:9000"
        );
    }

    #[test]
    fn error_cert_hosts_are_optional_strings_capped_at_five() {
        assert_eq!(
            error_cert_hosts(r#"{"code":"tls","cert_hosts":["a.edu","",7," b.edu "]}"#),
            vec!["a.edu", "b.edu"]
        );
        assert_eq!(
            error_cert_hosts(r#"{"cert_hosts":["1","2","3","4","5","6"]}"#).len(),
            5
        );
        for body in [
            r#"{"error":"x"}"#,
            r#"{"cert_hosts":"a.edu"}"#,
            "not json",
            "",
        ] {
            assert!(error_cert_hosts(body).is_empty(), "{body}");
        }
    }

    #[test]
    fn default_api_base_is_https_loopback() {
        assert_eq!(DEFAULT_API_BASE, "https://127.0.0.1:8080");
        assert_eq!(
            resolve_api_base_with_installer(strings(&["sql-audit-desktop"]), None, None),
            "https://127.0.0.1:8080"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("  ".into()),
                None
            ),
            "https://127.0.0.1:8080"
        );
    }

    #[test]
    fn installer_api_base_resolution_precedence_is_arg_env_file_default() {
        let installer = Some("http://127.0.0.1:8080\n");
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop", "--api", "http://localhost:9000/"]),
                Some("http://127.0.0.1:9999".into()),
                installer
            ),
            "http://localhost:9000"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop", "--api=http://localhost:7000/"]),
                Some("http://127.0.0.1:9999".into()),
                installer
            ),
            "http://localhost:7000"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("http://127.0.0.1:9999/".into()),
                installer
            ),
            "http://127.0.0.1:9999"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("  ".into()),
                installer
            ),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("ftp://127.0.0.1:9999".into()),
                installer
            ),
            "ftp://127.0.0.1:9999"
        );
        assert_eq!(
            resolve_api_base_with_installer(strings(&["sql-audit-desktop"]), None, installer),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            resolve_api_base_with_installer(strings(&["sql-audit-desktop"]), None, None),
            DEFAULT_API_BASE
        );
    }

    #[test]
    fn installer_api_base_config_is_trimmed_validated_and_normalized() {
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                None,
                Some("  https://127.0.0.1:9123/  \n")
            ),
            "https://127.0.0.1:9123"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                None,
                Some("http://[::1]:8080///\r\n")
            ),
            "http://[::1]:8080"
        );
        for invalid in [
            "",
            "   \n\t ",
            "127.0.0.1:8080",
            "ftp://127.0.0.1:8080",
            "ws://127.0.0.1:8080",
            "not a url",
        ] {
            assert_eq!(
                resolve_api_base_with_installer(
                    strings(&["sql-audit-desktop"]),
                    None,
                    Some(invalid)
                ),
                DEFAULT_API_BASE,
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn installer_api_base_config_paths_follow_platform_conventions() {
        let env = |pairs: &[(&str, &str)]| {
            let pairs: Vec<(String, String)> = pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            }
        };
        assert_eq!(
            api_base_config_path_for(
                ApiBaseConfigPlatform::Windows,
                env(&[("APPDATA", "C:\\Users\\ana\\AppData\\Roaming")])
            ),
            Some(
                PathBuf::from("C:\\Users\\ana\\AppData\\Roaming")
                    .join("SQL Audit Platform")
                    .join("api-base.txt")
            )
        );
        assert_eq!(
            api_base_config_path_for(ApiBaseConfigPlatform::Windows, env(&[])),
            None
        );
        assert_eq!(
            api_base_config_path_for(
                ApiBaseConfigPlatform::Unix,
                env(&[("XDG_CONFIG_HOME", "/home/ana/.config")])
            ),
            Some(
                PathBuf::from("/home/ana/.config")
                    .join("sql-audit")
                    .join("api-base.txt")
            )
        );
        assert_eq!(
            api_base_config_path_for(ApiBaseConfigPlatform::Unix, env(&[("HOME", "/home/ana")])),
            Some(
                PathBuf::from("/home/ana")
                    .join(".config")
                    .join("sql-audit")
                    .join("api-base.txt")
            )
        );
        assert_eq!(
            api_base_config_path_for(
                ApiBaseConfigPlatform::Unix,
                env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/ana")])
            ),
            Some(
                PathBuf::from("/xdg")
                    .join("sql-audit")
                    .join("api-base.txt")
            )
        );
        assert_eq!(
            api_base_config_path_for(
                ApiBaseConfigPlatform::Unix,
                env(&[("XDG_CONFIG_HOME", "  "), ("HOME", "/home/ana")])
            ),
            Some(
                PathBuf::from("/home/ana")
                    .join(".config")
                    .join("sql-audit")
                    .join("api-base.txt")
            )
        );
        assert_eq!(
            api_base_config_path_for(ApiBaseConfigPlatform::Unix, env(&[])),
            None
        );
    }

    #[test]
    fn installer_api_base_config_is_read_from_file() {
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-api-base-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("api-base.txt");
        std::fs::write(&path, "  http://127.0.0.1:8080/  \n").unwrap();
        assert_eq!(
            read_api_base_config(&path).as_deref(),
            Some("http://127.0.0.1:8080")
        );
        std::fs::write(&path, "ftp://127.0.0.1:8080\n").unwrap();
        assert_eq!(read_api_base_config(&path), None);
        std::fs::write(&path, " \n").unwrap();
        assert_eq!(read_api_base_config(&path), None);
        assert_eq!(read_api_base_config(&dir.join("missing.txt")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bearer_token_is_refused_over_plaintext_http_to_a_non_loopback_host() {
        let error = send_request(
            "http://192.0.2.1:8080",
            "tok",
            &TlsConfig::default(),
            "GET",
            "/api/overview",
            None,
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert!(error.contains("plaintext"), "{error}");
        assert!(error.contains("192.0.2.1"), "{error}");
        assert!(error.contains("https://"), "{error}");

        let agent = TlsConfig::default().agent(Duration::from_millis(100));
        let (error, status) = request_json::<Overview>(
            "GET",
            &agent,
            "http://192.0.2.1:8080",
            "tok",
            "/api/overview",
        )
        .unwrap_err();
        assert_eq!(status, None);
        match error {
            FetchError::Other(message) => {
                assert!(message.contains("plaintext"), "{message}");
                assert!(message.contains("192.0.2.1"), "{message}");
            }
            FetchError::Unauthorized => panic!("expected a transport refusal"),
        }
    }

    #[test]
    fn loopback_plaintext_with_token_is_allowed_with_a_warning() {
        for base in [
            "http://127.0.0.1:8080",
            "http://localhost:9000",
            "http://LOCALHOST/",
            "http://[::1]:8080",
        ] {
            assert_eq!(
                token_transport_check(base, "tok"),
                Ok(Some(PLAINTEXT_HTTP_LOOPBACK_WARNING)),
                "{base}"
            );
        }
        assert!(PLAINTEXT_HTTP_LOOPBACK_WARNING.contains("plaintext"));
        assert!(PLAINTEXT_HTTP_LOOPBACK_WARNING.contains("warning"));
        assert!(PLAINTEXT_HTTP_LOOPBACK_WARNING.contains("http://"));
        assert_eq!(
            token_transport_check("https://192.0.2.1:8080", "tok"),
            Ok(None)
        );
        assert_eq!(
            token_transport_check("http://192.0.2.1:8080", ""),
            Ok(None)
        );
        assert_eq!(
            token_transport_check("http://192.0.2.1:8080", "   "),
            Ok(None)
        );
        let error = token_transport_check("http://192.0.2.1:8080", "tok").unwrap_err();
        assert!(error.contains("plaintext"), "{error}");
        assert!(error.contains("192.0.2.1"), "{error}");
        assert!(error.contains("https://"), "{error}");
    }

    #[test]
    fn token_flag_is_accepted_but_deprecated_towards_token_file() {
        for argv in [
            strings(&["sql-audit-desktop", "--token", "legacy"]),
            strings(&["sql-audit-desktop", "--token=legacy"]),
        ] {
            assert_eq!(
                deprecated_token_notice(&argv),
                Some(DEPRECATED_TOKEN_FLAG_NOTICE)
            );
        }
        assert!(DEPRECATED_TOKEN_FLAG_NOTICE.contains("--token-file"));
        assert!(DEPRECATED_TOKEN_FLAG_NOTICE.contains("--token"));
        assert!(DEPRECATED_TOKEN_FLAG_NOTICE.contains("deprecated"));
        assert_eq!(
            deprecated_token_notice(&strings(&[
                "sql-audit-desktop",
                "--token-file",
                "legacy"
            ])),
            None
        );
        assert_eq!(
            token_with_platform(&["--token", "legacy"], TokenPlatform::Other, &[], &[]).as_deref(),
            Some("legacy")
        );
    }

    #[test]
    fn api_base_resolution_prefers_cli_then_env_then_default() {
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop", "--api", "http://localhost:9000/"]),
                Some("http://127.0.0.1:9999".into()),
                None
            ),
            "http://localhost:9000"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop", "--api=http://localhost:7000/"]),
                None,
                None
            ),
            "http://localhost:7000"
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("http://127.0.0.1:9999/".into()),
                None
            ),
            "http://127.0.0.1:9999"
        );
        assert_eq!(
            resolve_api_base_with_installer(strings(&["sql-audit-desktop"]), None, None),
            DEFAULT_API_BASE
        );
        assert_eq!(
            resolve_api_base_with_installer(
                strings(&["sql-audit-desktop"]),
                Some("  ".into()),
                None
            ),
            DEFAULT_API_BASE
        );
    }

    fn token_with_platform(
        args: &[&str],
        platform: TokenPlatform,
        env: &[(&str, &str)],
        files: &[(&str, &str)],
    ) -> Option<String> {
        let mut argv = vec!["sql-audit-desktop"];
        argv.extend_from_slice(args);
        let env_lookup = |name: &str| {
            env.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        resolve_token_for(&strings(&argv), &env_lookup, platform, |path| {
            files
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, c)| c.to_string())
        })
    }

    #[test]
    fn token_resolution_order() {
        let files = [
            ("flag.tok", "from-flag-file\n"),
            ("env.tok", "from-env-file"),
            (DEFAULT_TOKEN_FILE, "from-default"),
        ];
        let all_args = ["--token-file", "flag.tok", "--token", "  from-flag  "];
        let env = [
            ("SQLAUDIT_TOKEN", "from-env"),
            ("SQLAUDIT_TOKEN_FILE", "env.tok"),
        ];
        assert_eq!(
            token_with_platform(&all_args, TokenPlatform::Other, &env, &files).as_deref(),
            Some("from-flag")
        );
        assert_eq!(
            token_with_platform(&["--token=eq"], TokenPlatform::Other, &env, &files).as_deref(),
            Some("eq")
        );
        assert_eq!(
            token_with_platform(
                &["--token-file", "flag.tok"],
                TokenPlatform::Other,
                &[
                    ("SQLAUDIT_TOKEN", " from-env "),
                    ("SQLAUDIT_TOKEN_FILE", "env.tok")
                ],
                &files
            )
            .as_deref(),
            Some("from-env")
        );
        assert_eq!(
            token_with_platform(
                &["--token-file=flag.tok"],
                TokenPlatform::Other,
                &[("SQLAUDIT_TOKEN_FILE", "env.tok")],
                &files
            )
            .as_deref(),
            Some("from-flag-file")
        );
        assert_eq!(
            token_with_platform(
                &[],
                TokenPlatform::Other,
                &[("SQLAUDIT_TOKEN_FILE", "env.tok")],
                &files
            )
            .as_deref(),
            Some("from-env-file")
        );
        assert_eq!(
            token_with_platform(
                &[],
                TokenPlatform::Other,
                &[("SQLAUDIT_TOKEN", "  ")],
                &files
            )
            .as_deref(),
            Some("from-default")
        );
        assert_eq!(
            token_with_platform(
                &["--token-file", "flag.tok"],
                TokenPlatform::Windows,
                &[("APPDATA", "C:\\Users\\u\\AppData\\Roaming")],
                &files
            )
            .as_deref(),
            Some("from-flag-file")
        );
    }

    #[test]
    fn token_resolution_falls_through_blank_and_missing() {
        // Blank file content and missing files fall through to the next source.
        let files = [("blank.tok", " \n"), (DEFAULT_TOKEN_FILE, "dflt")];
        assert_eq!(
            token_with_platform(
                &["--token-file", "blank.tok"],
                TokenPlatform::Other,
                &[("SQLAUDIT_TOKEN_FILE", "missing")],
                &files
            )
            .as_deref(),
            Some("dflt")
        );
        assert_eq!(
            token_with_platform(&["--token", " "], TokenPlatform::Other, &[], &[]),
            None
        );
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Other, &[], &[]),
            None
        );
    }

    #[test]
    fn windows_token_search_paths_keep_legacy_and_platform() {
        let env = [
            ("APPDATA", "C:\\Users\\u\\AppData\\Roaming"),
            ("ProgramData", "C:\\ProgramData"),
        ];
        let lookup = |name: &str| {
            env.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        assert_eq!(
            default_token_paths(&lookup, TokenPlatform::Windows),
            vec![
                DEFAULT_TOKEN_FILE.to_string(),
                "C:\\Users\\u\\AppData\\Roaming\\SQL Audit Platform\\admin.token".to_string(),
                "C:\\ProgramData\\SQL Audit Platform\\admin.token".to_string(),
                "C:\\ProgramData\\SQL Audit Platform\\platform\\admin.token".to_string(),
            ]
        );
    }

    #[test]
    fn token_resolution_discovers_windows_install_paths() {
        let appdata = "C:\\Users\\u\\AppData\\Roaming";
        let programdata = "C:\\ProgramData";
        let appdata_token = "C:\\Users\\u\\AppData\\Roaming\\SQL Audit Platform\\admin.token";
        let programdata_token = "C:\\ProgramData\\SQL Audit Platform\\admin.token";
        let platformdata_token = "C:\\ProgramData\\SQL Audit Platform\\platform\\admin.token";
        let env = [("APPDATA", appdata), ("ProgramData", programdata)];

        let files = [
            (DEFAULT_TOKEN_FILE, "from-default"),
            (appdata_token, "from-appdata"),
            (programdata_token, "from-programdata"),
        ];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &env, &files).as_deref(),
            Some("from-default")
        );

        let files = [
            (appdata_token, " from-appdata\n "),
            (programdata_token, "from-programdata"),
        ];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &env, &files).as_deref(),
            Some("from-appdata")
        );

        let files = [(programdata_token, "from-programdata")];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &env, &files).as_deref(),
            Some("from-programdata")
        );
        let files = [
            (programdata_token, "from-programdata"),
            (platformdata_token, "from-platformdata"),
        ];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &env, &files).as_deref(),
            Some("from-programdata")
        );
        let files = [(platformdata_token, "from-platformdata")];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &env, &files).as_deref(),
            Some("from-platformdata")
        );
        assert_eq!(
            token_with_platform(
                &[],
                TokenPlatform::Windows,
                &[("APPDATA", "  "), ("ProgramData", programdata)],
                &files
            )
            .as_deref(),
            Some("from-platformdata")
        );
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Windows, &[], &files),
            None
        );
    }

    #[test]
    fn token_resolution_discovers_linux_install_paths() {
        let xdg = "/home/u/.config";
        let xdg_token = "/home/u/.config/sql-audit-platform/admin.token";
        let var_token = "/var/lib/sql-audit-platform/admin.token";
        let env = [("XDG_CONFIG_HOME", xdg)];

        let files = [
            (DEFAULT_TOKEN_FILE, "from-default"),
            (xdg_token, " from-xdg\n"),
            (var_token, "from-var"),
        ];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Other, &env, &files).as_deref(),
            Some("from-default")
        );

        let files = [(xdg_token, " from-xdg\n"), (var_token, "from-var")];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Other, &env, &files).as_deref(),
            Some("from-xdg")
        );

        let files = [(var_token, "from-var")];
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Other, &env, &files).as_deref(),
            Some("from-var")
        );
        assert_eq!(
            token_with_platform(
                &[],
                TokenPlatform::Other,
                &[("XDG_CONFIG_HOME", "  ")],
                &files
            )
            .as_deref(),
            Some("from-var")
        );
        assert_eq!(
            token_with_platform(&[], TokenPlatform::Other, &[], &[]),
            None
        );
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode_query_value("a b&c/d=e"), "a%20b%26c%2Fd%3De");
        assert_eq!(encode_query_value("sql-prod-01"), "sql-prod-01");
    }

    #[test]
    fn accept_language_header_matches_the_selected_locale() {
        assert_eq!(
            accept_language_header(i18n::Lang::Es),
            ("Accept-Language", "es")
        );
        assert_eq!(
            accept_language_header(i18n::Lang::En),
            ("Accept-Language", "en")
        );
    }

    #[test]
    fn event_path_applies_filters_and_paging() {
        let mut filters = Filters::default();
        filters.instance = Some("sql-prod-01".into());
        filters.database = Some("Billing".into());
        filters.category = Some("ddl".into());
        let now = fixed_now();
        assert_eq!(
            events_path(&filters, now, 0),
            "/api/events?instance=sql-prod-01&database=Billing&category=ddl&grouped=1&limit=200&offset=0"
        );
        assert_eq!(
            events_path(&Filters::default(), now, 0),
            "/api/events?grouped=1&limit=200&offset=0"
        );
        assert_eq!(
            events_path(&filters, now, 200),
            "/api/events?instance=sql-prod-01&database=Billing&category=ddl&grouped=1&limit=200&offset=200"
        );
    }

    #[test]
    fn event_page_offset_helpers_enforce_first_and_last_page_bounds() {
        assert_eq!(prev_event_offset(0), None);
        assert_eq!(prev_event_offset(200), Some(0));
        assert_eq!(prev_event_offset(400), Some(200));
        assert_eq!(prev_event_offset(5200), Some(5000));

        assert_eq!(next_event_offset(0, 5230), Some(200));
        assert_eq!(next_event_offset(5000, 5230), Some(5200));
        assert_eq!(next_event_offset(5200, 5230), None);
        assert_eq!(next_event_offset(0, 200), None);
        assert_eq!(next_event_offset(200, 400), None);
        assert_eq!(next_event_offset(200, 401), Some(400));
        assert_eq!(next_event_offset(0, 0), None);
    }

    #[test]
    fn event_page_offset_clamps_to_last_valid_page_after_total_shrinks() {
        assert_eq!(clamp_event_offset(5200, 5230), 5200);
        assert_eq!(clamp_event_offset(5200, 340), 200);
        assert_eq!(clamp_event_offset(5200, 200), 0);
        assert_eq!(clamp_event_offset(400, 350), 200);
        assert_eq!(clamp_event_offset(400, 201), 200);
        assert_eq!(clamp_event_offset(400, 200), 0);
        assert_eq!(clamp_event_offset(400, 0), 0);
        assert_eq!(clamp_event_offset(0, 0), 0);
    }

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-03-04T05:06:07Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn audit_filter_builder_encodes_all_supported_params() {
        let mut filters = Filters::default();
        filters.instance = Some("sql-prod-01".into());
        filters.database = Some("Billing".into());
        filters.category = Some("ddl".into());
        filters.q = "login fail".into();
        filters.success = Some(false);
        assert_eq!(
            events_path_for_bounds(
                &filters,
                Some("2024-01-02T03:04:05Z"),
                Some("2024-01-02T04:05:06Z"),
                0
            ),
            "/api/events?instance=sql-prod-01&database=Billing&category=ddl&q=login%20fail&success=false&grouped=1&from=2024-01-02T03%3A04%3A05Z&to=2024-01-02T04%3A05%3A06Z&limit=200&offset=0"
        );
        filters.success = Some(true);
        filters.q = "  ".into();
        assert_eq!(
            events_path_for_bounds(&filters, None, None, 400),
            "/api/events?instance=sql-prod-01&database=Billing&category=ddl&success=true&grouped=1&limit=200&offset=400"
        );
    }

    #[test]
    fn window_presets_compute_rfc3339_from_now() {
        let now = fixed_now();
        assert_eq!(RangePreset::All.lower_bound_rfc3339(now), None);
        assert_eq!(
            RangePreset::Last15m.lower_bound_rfc3339(now).as_deref(),
            Some("2024-03-04T04:51:07Z")
        );
        assert_eq!(
            RangePreset::Last1h.lower_bound_rfc3339(now).as_deref(),
            Some("2024-03-04T04:06:07Z")
        );
        assert_eq!(
            RangePreset::Last24h.lower_bound_rfc3339(now).as_deref(),
            Some("2024-03-03T05:06:07Z")
        );
        assert_eq!(
            RangePreset::Last7d.lower_bound_rfc3339(now).as_deref(),
            Some("2024-02-26T05:06:07Z")
        );
        assert_eq!(
            RangePreset::Last30d.lower_bound_rfc3339(now).as_deref(),
            Some("2024-02-03T05:06:07Z")
        );
        let mut filters = Filters::default();
        filters.range = RangePreset::Last15m;
        assert_eq!(
            events_path(&filters, now, 0),
            "/api/events?grouped=1&from=2024-03-04T04%3A51%3A07Z&limit=200&offset=0"
        );
        assert_eq!(
            overview_path(&filters, now),
            "/api/overview?from=2024-03-04T04%3A51%3A07Z"
        );
    }

    #[test]
    fn overview_path_uses_scope_and_window_not_event_only_filters() {
        let mut filters = Filters::default();
        filters.instance = Some("sql-prod-01".into());
        filters.database = Some("Billing".into());
        filters.category = Some("ddl".into());
        filters.q = "login fail".into();
        filters.success = Some(true);
        filters.range = RangePreset::Last1h;
        assert_eq!(
            overview_path(&filters, fixed_now()),
            "/api/overview?instance=sql-prod-01&database=Billing&from=2024-03-04T04%3A06%3A07Z"
        );
    }

    #[test]
    fn database_names_are_filtered_by_instance_and_sorted_unique() {
        let databases = vec![
            Database {
                instance_id: "a".into(),
                database_name: "zeta".into(),
                event_count: 1,
                last_event_at: None,
            },
            Database {
                instance_id: "a".into(),
                database_name: "alpha".into(),
                event_count: 1,
                last_event_at: None,
            },
            Database {
                instance_id: "a".into(),
                database_name: "alpha".into(),
                event_count: 1,
                last_event_at: None,
            },
            Database {
                instance_id: "b".into(),
                database_name: "beta".into(),
                event_count: 1,
                last_event_at: None,
            },
        ];
        assert_eq!(
            database_names_for(&databases, Some("a")),
            vec!["alpha".to_string(), "zeta".to_string()]
        );
        assert_eq!(
            database_names_for(&databases, Some("missing")),
            Vec::<String>::new()
        );
        assert_eq!(
            database_names_for(&databases, None),
            vec!["alpha".to_string(), "beta".to_string(), "zeta".to_string()]
        );
    }

    #[test]
    fn clear_filters_resets_every_field_to_defaults() {
        let mut filters = Filters::default();
        filters.instance = Some("sql-prod-01".into());
        filters.database = Some("Billing".into());
        filters.category = Some("ddl".into());
        filters.q = "login fail".into();
        filters.success = Some(false);
        filters.range = RangePreset::Last24h;
        assert!(!filters.is_empty());
        let cleared = Filters::cleared();
        assert_eq!(cleared, Filters::default());
        assert!(cleared.is_empty());
        assert_eq!(cleared.range, RangePreset::All);
        assert!(cleared.q.is_empty());
        assert_eq!(cleared.success, None);
        assert_eq!(cleared.instance, None);
        assert_eq!(cleared.database, None);
        assert_eq!(cleared.category, None);
    }

    #[test]
    fn overview_path_only_uses_scope_filters() {
        let mut filters = Filters::default();
        filters.instance = Some("sql-prod-01".into());
        filters.database = Some("Billing".into());
        filters.category = Some("ddl".into());
        let now = fixed_now();
        assert_eq!(
            overview_path(&filters, now),
            "/api/overview?instance=sql-prod-01&database=Billing"
        );
        assert_eq!(overview_path(&Filters::default(), now), "/api/overview");
    }

    #[test]
    fn unreachable_message_names_base_and_service() {
        assert_eq!(
            unreachable_message("http://127.0.0.1:8080"),
            "El plano de control no está accesible en http://127.0.0.1:8080 — en este host inicia el servicio: sc start SqlAuditPlatformControl"
        );
    }

    #[test]
    fn alarm_payloads_deserialize_and_summarize() {
        let rules: Vec<AlarmRule> = serde_json::from_str(
            r#"[{"id":"r1","name":"Burst","filter":{"category":"login","action":"LOGIN_FAILED","success":false},"group_by":["principal","instance_id"],"threshold":5,"window_seconds":600,"notify_channel":"log","notify_target":"","enabled":true,"created_at":"2026-01-01T00:00:00Z"}]"#,
        )
        .unwrap();
        assert_eq!(rules[0].filter.summary(), "login · LOGIN_FAILED · fallido");
        assert_eq!(rules[0].group_by, ["principal", "instance_id"]);
        assert!(rules[0].enabled);
        assert_eq!(rules[0].silence_minutes, 0);
        assert_eq!(RuleFilter::default().summary(), "cualquier evento");
        let incidents: Vec<Incident> = serde_json::from_str(
            r#"[{"id":"i1","rule_id":"r1","rule_name":"Burst","group_key":"sa|sql1","status":"open","event_count":7,"opened_at":"2026-01-01T00:00:00Z","last_event_at":"2026-01-01T00:05:00Z","closed_at":null}]"#,
        )
        .unwrap();
        assert_eq!(incidents[0].event_count, 7);
        assert_eq!(incidents[0].closed_at, None);
    }

    #[test]
    fn alarm_preview_payload_parses_groups_breaching_and_sample() {
        let preview: AlarmPreview = serde_json::from_str(
            r#"{
                "range":{"from":"2026-03-04T15:00:00Z","to":"2026-03-05T15:00:00Z"},
                "matched":3,"total":10,"threshold":2,"window_seconds":600,
                "group_by":["principal","instance_id"],
                "groups":[
                    {"key":{"principal":"sa","instance_id":"localhost"},"count":3,"last_at":"2026-03-05T14:30:00Z","breaching":true},
                    {"key":{"principal":"app","instance_id":"db01"},"count":1,"last_at":"2026-03-05T13:00:00Z","breaching":false}
                ],
                "breaching_groups":1,
                "sample":[{
                    "id":"ev-1","occurred_at":"2026-03-05T14:30:10Z","received_at":"2026-03-05T14:30:11Z",
                    "instance_id":"sql-01","database_name":"Sales","engine":"sqlserver","category":"login",
                    "action":"LOGIN_FAILED","principal":"sa","client_host":null,"object_name":null,
                    "success":false,"severity":"high","session_id":"s1","sequence_no":7,"raw":"{}"
                }]
            }"#,
        )
        .unwrap();
        assert_eq!(preview.range.from, "2026-03-04T15:00:00Z");
        assert_eq!(preview.range.to, "2026-03-05T15:00:00Z");
        assert_eq!(preview.matched, 3);
        assert_eq!(preview.total, 10);
        assert_eq!(preview.threshold, 2);
        assert_eq!(preview.window_seconds, 600);
        assert_eq!(preview.group_by, ["principal", "instance_id"]);
        assert_eq!(preview.breaching_groups, 1);
        assert_eq!(preview.groups.len(), 2);
        assert_eq!(preview.groups[0].key["principal"], "sa");
        assert_eq!(preview.groups[0].count, 3);
        assert_eq!(
            preview.groups[0].last_at.as_deref(),
            Some("2026-03-05T14:30:00Z")
        );
        assert!(preview.groups[0].breaching);
        assert!(!preview.groups[1].breaching);
        assert_eq!(preview.sample.len(), 1);
        assert_eq!(preview.sample[0].action, "LOGIN_FAILED");
        assert_eq!(preview.sample[0].principal, "sa");
    }

    #[test]
    fn preview_ranges_cycle_through_all_presets() {
        assert_eq!(
            PreviewRange::ALL.map(PreviewRange::key),
            ["1h", "24h", "7d", "30d", "all"]
        );
        assert_eq!(
            PreviewRange::ALL.map(PreviewRange::label),
            ["1 h", "24 h", "7 d", "30 d", "Todo"]
        );
        assert_eq!(PreviewRange::default(), PreviewRange::Last24h);
        assert_eq!(PreviewRange::Last1h.window_label(), "la última hora");
        assert_eq!(PreviewRange::Last24h.window_label(), "las últimas 24 h");
        assert_eq!(PreviewRange::Last7d.window_label(), "los últimos 7 días");
        assert_eq!(PreviewRange::Last30d.window_label(), "los últimos 30 días");
        assert_eq!(PreviewRange::All.window_label(), "todo el tiempo");
        assert_eq!(PreviewRange::Last30d.next(), PreviewRange::All);
        assert_eq!(PreviewRange::All.next(), PreviewRange::Last1h);
        let mut range = PreviewRange::default();
        for _ in 0..PreviewRange::ALL.len() {
            range = range.next();
        }
        assert_eq!(range, PreviewRange::default());
    }

    #[test]
    fn rule_filter_maps_to_audit_filters() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "category": " login ",
            "action": " LOGIN_FAILED ",
            "success": false,
            "instance": "sql-01",
            "database": "Sales"
        }))
        .unwrap();
        let filters = filters_for_rule_filter(&filter);
        assert_eq!(filters.category.as_deref(), Some("login"));
        assert_eq!(filters.q, "LOGIN_FAILED");
        assert_eq!(filters.success, Some(false));
        assert_eq!(filters.instance.as_deref(), Some("sql-01"));
        assert_eq!(filters.database.as_deref(), Some("Sales"));
        assert_eq!(filters.range, RangePreset::All);
        assert_eq!(filters.window, None);
        assert!(!filters.is_empty());

        let blank: RuleFilter = serde_json::from_value(json!({
            "category": "  ",
            "action": "",
            "instance": " ",
            "database": ""
        }))
        .unwrap();
        assert_eq!(filters_for_rule_filter(&blank), Filters::cleared());
    }

    #[test]
    fn incident_paths_include_rule_and_status() {
        assert_eq!(
            incidents_path(Some("r1"), "all"),
            "/api/incidents?rule_id=r1&status=all"
        );
        assert_eq!(
            incidents_path(Some("a b"), "open"),
            "/api/incidents?rule_id=a%20b&status=open"
        );
        assert_eq!(incidents_path(None, "open"), "/api/incidents?status=open");
        assert_eq!(
            incident_paths(Some("r1"), IncidentStatus::Active),
            vec![
                "/api/incidents?rule_id=r1&status=open".to_string(),
                "/api/incidents?rule_id=r1&status=ack".to_string(),
            ]
        );
        assert_eq!(
            incident_paths(Some("r1"), IncidentStatus::All),
            vec!["/api/incidents?rule_id=r1&status=all".to_string()]
        );
    }

    #[test]
    fn incident_status_cycle_includes_all_and_keeps_active_default() {
        assert_eq!(IncidentStatus::default(), IncidentStatus::Active);
        assert_eq!(
            IncidentStatus::ALL,
            [
                IncidentStatus::All,
                IncidentStatus::Open,
                IncidentStatus::Ack,
                IncidentStatus::Resolved,
                IncidentStatus::Active,
            ]
        );
        assert_eq!(IncidentStatus::Active.next(), IncidentStatus::All);
        assert_eq!(IncidentStatus::All.next(), IncidentStatus::Open);
        assert_eq!(IncidentStatus::Open.next(), IncidentStatus::Ack);
        assert_eq!(IncidentStatus::Ack.next(), IncidentStatus::Resolved);
        assert_eq!(IncidentStatus::Resolved.next(), IncidentStatus::Active);
        assert_eq!(IncidentStatus::Active.api_statuses(), &["open", "ack"]);
        assert_eq!(IncidentStatus::All.api_statuses(), &["all"]);
    }

    #[test]
    fn preview_body_and_paths_build_requests() {
        let mut draft = rule_draft();
        draft.group_by = vec!["principal".into(), "instance_id".into()];
        let body = preview_body(&draft, PreviewRange::All).unwrap();
        assert_eq!(body["filter"]["category"], "login");
        assert_eq!(body["filter"]["action"], "LOGIN_FAILED");
        assert_eq!(body["filter"]["success"], false);
        assert_eq!(body["filter"]["instance"], "sql-prod-01");
        assert_eq!(body["filter"]["database"], "Billing");
        assert_eq!(body["group_by"], json!(["principal", "instance_id"]));
        assert_eq!(body["threshold"], 5);
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(body["range"], "all");
        assert!(body.get("name").is_none());

        draft.group_by.clear();
        assert_eq!(
            preview_body(&draft, PreviewRange::Last24h).unwrap_err(),
            "Agrupar por necesita al menos un campo"
        );
        assert_eq!(
            saved_preview_path("r 1", PreviewRange::Last7d),
            "/api/alarm-rules/r%201/preview?range=7d"
        );
    }

    #[test]
    fn template_rule_matches_s5() {
        let body = template_rule_body();
        assert_eq!(body["filter"]["category"], "login");
        assert_eq!(body["filter"]["action"], "LOGIN_FAILED");
        assert_eq!(body["group_by"], json!(["principal", "instance_id"]));
        assert_eq!(body["threshold"], 5);
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(body["notify_channel"], "log");
        assert_eq!(body["silence_minutes"], 0);
    }

    fn form(values: [&str; FORM_FIELD_COUNT]) -> [String; FORM_FIELD_COUNT] {
        values.map(str::to_string)
    }

    #[test]
    fn instance_body_validates_and_omits_blanks() {
        assert_eq!(
            instance_body(&form(["", "", "h", "", "", "", "", "", "", ""])).unwrap_err(),
            "El nombre es obligatorio"
        );
        assert_eq!(
            instance_body(&form(["n", "", " ", "", "", "", "", "", "", ""])).unwrap_err(),
            "El host es obligatorio"
        );
        assert_eq!(
            instance_body(&form(["n", "", "h", "99999", "", "", "", "", "", ""])).unwrap_err(),
            "El puerto debe ser un número entre 1 y 65535"
        );
        assert_eq!(
            instance_body(&form(["n", "", "h", "", "", "", "", "", "", ""])).unwrap(),
            json!({"name":"n","host":"h"})
        );
        assert_eq!(
            instance_body(&form([
                " n ",
                "i",
                "h",
                "1433",
                "prod",
                "sql",
                "u",
                " p ",
                "D:\\Audit",
                "login, ddl, login"
            ]))
            .unwrap(),
            json!({
                "name":"n","id":"i","host":"h","port":1433,"environment":"prod",
                "sql_auth":"sql","sql_username":"u","sql_password":" p ",
                "audit_path":"D:\\Audit","categories":["login","ddl"]
            })
        );
        assert_eq!(
            instance_body(&form(["n", "", "h", "", "", "kerberos", "", "", "", ""])).unwrap_err(),
            "La autenticación SQL debe ser windows o sql"
        );
        assert_eq!(
            instance_body(&form(["n", "", "h", "", "", "", "", "", "", "bogus"])).unwrap_err(),
            "Categoría desconocida \"bogus\""
        );
    }

    #[test]
    fn instance_update_body_omits_id_and_blank_password() {
        let fields = form([
            " n ",
            "sql-prod-01",
            "db01",
            "1433",
            "prod",
            "sql",
            "sa",
            "",
            "D:\\Audit",
            "login,ddl",
        ]);
        let body = instance_update_body(&fields).unwrap();
        assert_eq!(
            body,
            json!({
                "name":"n","host":"db01","port":1433,"environment":"prod",
                "sql_auth":"sql","sql_username":"sa","audit_path":"D:\\Audit",
                "categories":["login","ddl"]
            })
        );
        assert!(body.get("id").is_none());
        assert!(body.get("sql_password").is_none());

        let fields = form([
            "n",
            "sql-prod-01",
            "db01",
            "",
            "",
            "windows",
            "",
            " new pass ",
            "",
            "",
        ]);
        assert_eq!(
            instance_update_body(&fields).unwrap(),
            json!({
                "name":"n","host":"db01","environment":"","sql_auth":"windows",
                "sql_username":"","sql_password":" new pass ","audit_path":""
            })
        );
        assert_eq!(
            instance_update_body(&form(["", "", "h", "", "", "", "", "", "", ""])).unwrap_err(),
            "El nombre es obligatorio"
        );
        assert_eq!(
            instance_update_body(&form(["n", "", "", "", "", "", "", "", "", ""])).unwrap_err(),
            "El host es obligatorio"
        );
        assert_eq!(
            instance_update_body(&form(["n", "", "h", "0", "", "", "", "", "", ""])).unwrap_err(),
            "El puerto debe ser un número entre 1 y 65535"
        );
        assert_eq!(
            instance_update_body(&form(["n", "", "h", "", "", "kerberos", "", "", "", ""]))
                .unwrap_err(),
            "La autenticación SQL debe ser windows o sql"
        );
    }

    #[test]
    fn instance_update_path_encodes_id() {
        assert_eq!(
            instance_update_path("sql-prod-01"),
            "/api/instances/sql-prod-01"
        );
        assert_eq!(instance_update_path("a b/c"), "/api/instances/a%20b%2Fc");
    }

    #[test]
    fn instance_detail_parses_and_converts_to_snapshot_instance() {
        let detail: InstanceDetail = serde_json::from_str(
            r#"{"id":"sql-01","name":"SQL 01","engine":"sqlserver","host":"db01.example","port":1433,"environment":"prod","sql_auth":"sql","sql_username":"sa","audit_path":"D:\\SqlAudit","categories":["login","ddl"],"event_count":8,"last_event_at":"2026-12-15T17:05:36Z","agent_status":"online","agent_last_seen_at":null,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-02T00:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(detail.id, "sql-01");
        assert_eq!(detail.sql_auth, "sql");
        assert_eq!(detail.sql_username, "sa");
        assert_eq!(detail.audit_path, "D:\\SqlAudit");
        assert_eq!(detail.categories, ["login", "ddl"]);
        let instance: Instance = detail.into();
        assert_eq!(instance.id, "sql-01");
        assert_eq!(instance.name, "SQL 01");
        assert_eq!(instance.host, "db01.example");
        assert_eq!(instance.port, 1433);
        assert_eq!(instance.event_count, 8);
        assert_eq!(instance.sql_auth, "sql");
        assert_eq!(instance.sql_username, "sa");
        assert_eq!(instance.audit_path, "D:\\SqlAudit");
        assert_eq!(instance.categories, ["login", "ddl"]);

        let minimal: InstanceDetail = serde_json::from_str(
            r#"{"id":"sql-02","name":"SQL 02","engine":"sqlserver","host":"db02","port":1433,"environment":"","sql_auth":"windows","sql_username":"","audit_path":"","categories":[]}"#,
        )
        .unwrap();
        let instance: Instance = minimal.into();
        assert_eq!(instance.event_count, 0);
        assert_eq!(instance.last_event_at, None);
        assert_eq!(instance.agent_status, None);
        assert_eq!(instance.agent_last_seen_at, None);
    }

    fn filter_form(
        entries: &[(&str, FilterOperator, &str)],
        success: Option<bool>,
    ) -> RuleFilterForm {
        let mut form = RuleFilterForm::default();
        for (key, operator, value) in entries {
            let index = RULE_FILTER_KEYS
                .iter()
                .position(|name| name == key)
                .unwrap();
            *form.key_mut(index) = FilterKeyState {
                operator: *operator,
                value: (*value).to_string(),
            };
        }
        form.set_success(success);
        form
    }

    fn rule_draft() -> RuleDraft {
        RuleDraft {
            name: "Burst".into(),
            filter: filter_form(
                &[
                    ("category", FilterOperator::Eq, "login"),
                    ("action", FilterOperator::Eq, "LOGIN_FAILED"),
                    ("instance", FilterOperator::Eq, "sql-prod-01"),
                    ("database", FilterOperator::Eq, "Billing"),
                ],
                Some(false),
            ),
            group_by: vec!["principal".into(), "instance_id".into()],
            threshold: "5".into(),
            window_minutes: "10".into(),
            channel_ids: vec!["c1".into(), "c2".into()],
            silence_minutes: "60".into(),
        }
    }

    #[test]
    fn rule_body_builds_full_and_minimal_payloads() {
        assert_eq!(
            rule_body(&rule_draft()).unwrap(),
            json!({
                "name":"Burst",
                "filter":{
                    "category":"login","action":"LOGIN_FAILED","success":false,
                    "instance":"sql-prod-01","database":"Billing"
                },
                "group_by":["principal","instance_id"],
                "threshold":5,
                "window_seconds":600,
                "channel_ids":["c1","c2"],
                "silence_minutes":60
            })
        );
        let minimal = RuleDraft {
            name: " Only ".into(),
            filter: RuleFilterForm::default(),
            group_by: vec!["principal".into()],
            threshold: "1".into(),
            window_minutes: "1".into(),
            channel_ids: Vec::new(),
            silence_minutes: "".into(),
        };
        assert_eq!(
            rule_body(&minimal).unwrap(),
            json!({
                "name":"Only",
                "filter":{},
                "group_by":["principal"],
                "threshold":1,
                "window_seconds":60,
                "channel_ids":[],
                "silence_minutes":0
            })
        );
    }

    #[test]
    fn rule_body_validates_fields() {
        let mut d = rule_draft();
        d.name = " ".into();
        assert_eq!(rule_body(&d).unwrap_err(), "El nombre es obligatorio");

        let mut d = rule_draft();
        d.group_by.clear();
        assert_eq!(
            rule_body(&d).unwrap_err(),
            "Agrupar por necesita al menos un campo"
        );

        let mut d = rule_draft();
        d.group_by = vec!["bogus".into()];
        assert_eq!(
            rule_body(&d).unwrap_err(),
            "El campo de agrupación \"bogus\" no está permitido"
        );

        for bad in ["", "0", "-1", "abc"] {
            let mut d = rule_draft();
            d.threshold = bad.into();
            assert_eq!(
                rule_body(&d).unwrap_err(),
                "El umbral debe ser un número entero >= 1"
            );
        }
        for bad in ["", "0", "-5", "1.5"] {
            let mut d = rule_draft();
            d.window_minutes = bad.into();
            assert_eq!(
                rule_body(&d).unwrap_err(),
                "La ventana (minutos) debe ser un número entero >= 1"
            );
        }
        for bad in ["-1", "abc", "1.5"] {
            let mut d = rule_draft();
            d.silence_minutes = bad.into();
            assert_eq!(
                rule_body(&d).unwrap_err(),
                "El silencio (minutos) debe ser un número entero >= 0"
            );
        }
        let mut d = rule_draft();
        d.silence_minutes = "0".into();
        assert_eq!(rule_body(&d).unwrap()["silence_minutes"], 0);

        let mut d = rule_draft();
        d.channel_ids = (0..=MAX_RULE_CHANNELS).map(|n| format!("c{n}")).collect();
        assert_eq!(
            rule_body(&d).unwrap_err(),
            "Una regla admite como máximo 50 canales"
        );
        d.channel_ids.pop();
        assert_eq!(
            rule_body(&d).unwrap()["channel_ids"]
                .as_array()
                .unwrap()
                .len(),
            MAX_RULE_CHANNELS
        );
    }

    #[test]
    fn rule_update_body_keeps_create_fields_and_adds_enabled() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],
            "unknown":{"x":1}
        }))
        .unwrap();
        let draft = RuleDraft {
            name: "Burst".into(),
            filter: RuleFilterForm::from_filter(&filter),
            group_by: vec!["principal".into()],
            threshold: "5".into(),
            window_minutes: "10".into(),
            channel_ids: Vec::new(),
            silence_minutes: "0".into(),
        };
        let body = rule_update_body(&draft, false).unwrap();
        assert_eq!(body["name"], "Burst");
        assert_eq!(body["enabled"], false);
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(body["silence_minutes"], 0);
        assert_eq!(
            body["filter"]["statement"],
            json!([{"contains":"DELETE"},{"not_contains":"WHERE"}])
        );
        assert_eq!(body["filter"]["unknown"], json!({"x":1}));
        assert_eq!(rule_update_body(&draft, true).unwrap()["enabled"], true);

        let mut invalid = draft;
        invalid.name = " ".into();
        assert_eq!(
            rule_update_body(&invalid, true).unwrap_err(),
            "El nombre es obligatorio"
        );
    }

    #[test]
    fn filter_form_builds_plain_and_operator_json() {
        let form = filter_form(
            &[
                ("object", FilterOperator::Contains, "Clientes"),
                ("application", FilterOperator::Prefix, "ERP"),
                ("principal", FilterOperator::Ne, "sa"),
                (
                    "client_host",
                    FilterOperator::In,
                    " 10.0.0.1 , 10.0.0.2 ,, ",
                ),
                ("action", FilterOperator::Eq, " LOGIN_FAILED "),
            ],
            Some(true),
        );
        assert_eq!(
            form.to_filter().unwrap(),
            json!({
                "object":{"contains":"Clientes"},
                "application":{"prefix":"ERP"},
                "principal":{"ne":"sa"},
                "client_host":{"in":["10.0.0.1","10.0.0.2"]},
                "action":"LOGIN_FAILED",
                "success":true
            })
        );
        assert_eq!(RuleFilterForm::default().to_filter().unwrap(), json!({}));
    }

    #[test]
    fn filter_form_parses_existing_filter_and_preserves_legacy_keys() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "category":"login",
            "object":{"contains":"Clientes"},
            "client_host":{"in":["a","b"]},
            "statement":{"contains":"DROP"},
            "success":false
        }))
        .unwrap();
        let mut form = RuleFilterForm::from_filter(&filter);
        assert_eq!(
            form.key(4),
            &FilterKeyState {
                operator: FilterOperator::Eq,
                value: "login".into()
            }
        );
        assert_eq!(form.key(0).operator, FilterOperator::Contains);
        assert_eq!(form.key(0).value, "Clientes");
        assert_eq!(form.key(7).operator, FilterOperator::In);
        assert_eq!(form.key(7).value, "a, b");
        assert_eq!(form.success(), Some(false));
        // Round-trip keeps the keys the form cannot edit.
        assert_eq!(
            form.to_filter().unwrap(),
            json!({
                "category":"login",
                "object":{"contains":"Clientes"},
                "client_host":{"in":["a","b"]},
                "statement":{"contains":"DROP"},
                "success":false
            })
        );
        // Clearing one key drops only that key.
        form.key_mut(4).operator = FilterOperator::None;
        form.key_mut(4).value.clear();
        let built = form.to_filter().unwrap();
        assert_eq!(built.get("category"), None);
        assert_eq!(built["statement"], json!({"contains":"DROP"}));

        // A value the form cannot represent is preserved instead of lost.
        let odd: RuleFilter = serde_json::from_value(json!({"category":{"regex":"x"}})).unwrap();
        let odd_form = RuleFilterForm::from_filter(&odd);
        assert_eq!(odd_form.key(4).operator, FilterOperator::None);
        assert_eq!(
            odd_form.to_filter().unwrap(),
            json!({"category":{"regex":"x"}})
        );
    }

    #[test]
    fn filter_form_edits_statement_like_other_text_keys() {
        let index = RULE_FILTER_KEYS
            .iter()
            .position(|name| *name == "statement")
            .expect("statement is an editable filter key");
        for (operator, value) in [
            (FilterOperator::Eq, "SELECT 1"),
            (FilterOperator::Contains, "DROP"),
            (FilterOperator::Prefix, "ALTER"),
            (FilterOperator::Ne, "GRANT"),
            (FilterOperator::In, "a, b"),
        ] {
            let form = filter_form(&[("statement", operator, value)], None);
            let built = form.to_filter().unwrap();
            let filter: RuleFilter = serde_json::from_value(built.clone()).unwrap();
            let loaded = RuleFilterForm::from_filter(&filter);
            assert_eq!(loaded.key(index).operator, operator);
            assert_eq!(loaded.key(index).value, value);
            assert_eq!(loaded.to_filter().unwrap(), built);
        }
    }

    #[test]
    fn filter_form_validates_operator_values_and_in_limit() {
        let empty = filter_form(&[("object", FilterOperator::Contains, "  ")], None);
        assert_eq!(
            empty.to_filter().unwrap_err(),
            "El filtro «objeto» necesita un valor"
        );

        let empty_in = filter_form(&[("principal", FilterOperator::In, " , ,")], None);
        assert_eq!(
            empty_in.to_filter().unwrap_err(),
            "El filtro «principal» necesita al menos un valor en la lista"
        );

        let too_many = (1..=21)
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let over = filter_form(&[("action", FilterOperator::In, too_many.as_str())], None);
        assert_eq!(
            over.to_filter().unwrap_err(),
            "El filtro «acción» admite como máximo 20 valores"
        );

        let exactly = (1..=20)
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let at_limit = filter_form(&[("action", FilterOperator::In, exactly.as_str())], None);
        let built = at_limit.to_filter().unwrap();
        assert_eq!(built["action"]["in"].as_array().unwrap().len(), 20);
    }

    fn condition(operator: FilterOperator, value: &str) -> FilterCondition {
        FilterCondition {
            operator,
            value: value.to_string(),
        }
    }

    fn statement_index() -> usize {
        RULE_FILTER_KEYS
            .iter()
            .position(|name| *name == "statement")
            .expect("statement is an editable filter key")
    }

    #[test]
    fn filter_operator_covers_the_s9_operators() {
        for (operator, key, label) in [
            (FilterOperator::Suffix, "suffix", "termina con"),
            (FilterOperator::NotContains, "not_contains", "no contiene"),
            (FilterOperator::NotPrefix, "not_prefix", "no empieza con"),
            (FilterOperator::NotSuffix, "not_suffix", "no termina con"),
            (FilterOperator::NotIn, "not_in", "no en lista"),
        ] {
            assert_eq!(operator.key(), Some(key));
            assert_eq!(FilterOperator::from_key(key), Some(operator));
            assert_eq!(operator.label(), label);
            assert_eq!(FilterOperator::from_label(label), Some(operator));
        }
        for operator in [
            FilterOperator::Ne,
            FilterOperator::NotIn,
            FilterOperator::NotContains,
            FilterOperator::NotPrefix,
            FilterOperator::NotSuffix,
        ] {
            assert!(operator.is_negated(), "{operator:?}");
        }
        for operator in [
            FilterOperator::Eq,
            FilterOperator::Contains,
            FilterOperator::Prefix,
            FilterOperator::Suffix,
            FilterOperator::In,
        ] {
            assert!(!operator.is_negated(), "{operator:?}");
        }
        assert!(FilterOperator::In.uses_list());
        assert!(FilterOperator::NotIn.uses_list());
        assert!(!FilterOperator::Contains.uses_list());
        assert_eq!(
            filter_negation_help(),
            "Una negación solo coincide si el campo existe"
        );
    }

    #[test]
    fn filter_form_parses_and_composes_condition_arrays() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],
            "object":"Clientes"
        }))
        .unwrap();
        let mut form = RuleFilterForm::from_filter(&filter);
        let statement = statement_index();
        assert_eq!(form.key(statement).operator, FilterOperator::Contains);
        assert_eq!(form.key(statement).value, "DELETE");
        assert_eq!(form.extra(statement).len(), 1);
        assert_eq!(
            form.extra(statement)[0],
            condition(FilterOperator::NotContains, "WHERE")
        );
        assert_eq!(
            form.to_filter().unwrap(),
            json!({
                "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}],
                "object":"Clientes"
            })
        );
        form.push_extra(statement, condition(FilterOperator::Suffix, "x"));
        assert_eq!(
            form.to_filter().unwrap()["statement"],
            json!([
                {"contains":"DELETE"},
                {"not_contains":"WHERE"},
                {"suffix":"x"}
            ])
        );
        form.remove_extra(statement, 1);
        assert_eq!(
            form.to_filter().unwrap()["statement"],
            json!([{"contains":"DELETE"},{"not_contains":"WHERE"}])
        );
        // A one-element stored array keeps its array shape.
        let one: RuleFilter =
            serde_json::from_value(json!({"statement":[{"contains":"DROP"}]})).unwrap();
        assert_eq!(
            RuleFilterForm::from_filter(&one).to_filter().unwrap(),
            json!({"statement":[{"contains":"DROP"}]})
        );
    }

    #[test]
    fn filter_form_round_trips_each_new_operator() {
        for (operator, value) in [
            (FilterOperator::Suffix, "tabla"),
            (FilterOperator::NotContains, "DROP"),
            (FilterOperator::NotPrefix, "sp_"),
            (FilterOperator::NotSuffix, "_old"),
            (FilterOperator::NotIn, "a, b"),
        ] {
            let form = filter_form(&[("statement", operator, value)], None);
            let built = form.to_filter().unwrap();
            let filter: RuleFilter = serde_json::from_value(built.clone()).unwrap();
            let loaded = RuleFilterForm::from_filter(&filter);
            assert_eq!(loaded.key(statement_index()).operator, operator);
            assert_eq!(loaded.key(statement_index()).value, value);
            assert_eq!(loaded.to_filter().unwrap(), built);
        }
    }

    #[test]
    fn filter_form_validates_condition_arrays() {
        let statement = statement_index();
        let mut repeated = filter_form(&[("statement", FilterOperator::Contains, "DELETE")], None);
        repeated.push_extra(statement, condition(FilterOperator::Contains, "WHERE"));
        assert_eq!(
            repeated.to_filter().unwrap_err(),
            "El filtro «sentencia» repite el operador «contiene»"
        );

        let mut too_many = filter_form(&[("statement", FilterOperator::Contains, "a")], None);
        for (operator, value) in [
            (FilterOperator::Eq, "a"),
            (FilterOperator::Prefix, "a"),
            (FilterOperator::Suffix, "a"),
            (FilterOperator::Ne, "a"),
            (FilterOperator::NotContains, "a"),
            (FilterOperator::NotPrefix, "a"),
            (FilterOperator::NotSuffix, "a"),
            (FilterOperator::In, "a"),
        ] {
            too_many.push_extra(statement, condition(operator, value));
        }
        assert_eq!(
            too_many.to_filter().unwrap_err(),
            "El filtro «sentencia» admite como máximo 8 condiciones"
        );

        let mut missing = filter_form(&[("statement", FilterOperator::Contains, "x")], None);
        missing.push_extra(statement, condition(FilterOperator::Suffix, "  "));
        assert_eq!(
            missing.to_filter().unwrap_err(),
            "El filtro «sentencia» necesita un valor"
        );

        let mut empty_list = filter_form(&[("statement", FilterOperator::Contains, "x")], None);
        empty_list.push_extra(statement, condition(FilterOperator::NotIn, " , "));
        assert_eq!(
            empty_list.to_filter().unwrap_err(),
            "El filtro «sentencia» necesita al menos un valor en la lista"
        );

        let empty_array: RuleFilter = serde_json::from_value(json!({"statement":[]})).unwrap();
        assert_eq!(
            RuleFilterForm::from_filter(&empty_array)
                .to_filter()
                .unwrap_err(),
            "El filtro «sentencia» necesita al menos una condición"
        );
    }

    #[test]
    fn filter_form_preserves_unknown_keys_and_unreadable_arrays() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "unknown_key":{"x":1},
            "statement":[{"contains":"DROP"},{"regex":"x"}]
        }))
        .unwrap();
        assert_eq!(
            RuleFilterForm::from_filter(&filter).to_filter().unwrap(),
            json!({
                "unknown_key":{"x":1},
                "statement":[{"contains":"DROP"},{"regex":"x"}]
            })
        );
    }

    #[test]
    fn filter_summary_describes_condition_arrays() {
        let filter: RuleFilter = serde_json::from_value(json!({
            "statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}]
        }))
        .unwrap();
        assert_eq!(
            filter.summary(),
            "sentencia contiene DELETE y no contiene WHERE"
        );
    }

    #[test]
    fn rule_body_sends_channel_ids_once_and_never_a_legacy_target() {
        let mut draft = rule_draft();
        draft.channel_ids = vec!["c2".into(), "c1".into(), "c2".into(), " ".into()];
        let body = rule_body(&draft).unwrap();
        assert_eq!(body["channel_ids"], json!(["c2", "c1"]));
        // The URL of a channel never travels in a rule.
        assert!(body.get("notify_channel").is_none());
        assert!(body.get("notify_target").is_none());
        let update = rule_update_body(&draft, true).unwrap();
        assert_eq!(update["channel_ids"], json!(["c2", "c1"]));
        // A rule without channels sends an explicit empty list so it only
        // logs (a missing key would keep the stored links).
        draft.channel_ids.clear();
        assert_eq!(rule_body(&draft).unwrap()["channel_ids"], json!([]));
    }

    #[test]
    fn used_by_409_is_reported_as_en_uso_por_with_rules_and_health() {
        let body = r#"{"error":"notification channel is in use and cannot be deleted","used_by":[{"kind":"rule","id":"r1","name":"Ráfaga"},{"kind":"rule","id":"r2","name":"DDL"},{"kind":"health"}]}"#;
        assert_eq!(
            http_error_message(409, "/api/notification-channels/c1", body, None),
            "El canal está en uso por: regla «Ráfaga», regla «DDL», salud de la auditoría. Quítalo de ahí antes de eliminarlo."
        );
        // Other 409s keep the generic message.
        assert_eq!(
            http_error_message(
                409,
                "/api/notification-channels",
                r#"{"error":"a notification channel with that name already exists"}"#,
                None
            ),
            "El plano de control devolvió HTTP 409 para /api/notification-channels: a notification channel with that name already exists"
        );
        assert_eq!(
            http_error_message(
                409,
                "/api/notification-channels/c1",
                r#"{"error":"in use","used_by":[]}"#,
                None
            ),
            "El plano de control devolvió HTTP 409 para /api/notification-channels/c1: in use"
        );
    }

    #[test]
    fn agent_health_overview_and_rule_channels_parse() {
        let agents: Vec<Agent> = serde_json::from_str(
            r#"[{"id":"a1","instance_id":"sql1","version":"1.0","status":"ok","online":true,"last_seen_at":null,
            "health":{"status":"critical","reasons":[{"code":"audit_stopped","message":"La auditoría «x» no está iniciada","path":"D:/a"}],
            "audits":[{"path":"D:/a","audit_name":"x","enabled":true,"status_desc":"STOPPED","newest_event_at":"2026-01-01T00:00:00Z","lag_seconds":2520,"disk_free_bytes":1288490188,"disk_total_bytes":null,"last_error":{"code":33224,"message":"missing files"}}],
            "reported_at":"2026-01-01T00:01:00Z"}},
            {"id":"a2","instance_id":"sql2","version":"1.0","status":"ok","online":true,"last_seen_at":null,
            "health":{"status":"unknown","reasons":[{"code":"no_data","message":"sin datos de salud","path":""}],"audits":null,"reported_at":null}},
            {"id":"a3","instance_id":"sql3","version":"1.0","status":"ok","online":true,"last_seen_at":null}]"#,
        )
        .unwrap();
        let health = agents[0].health.as_ref().unwrap();
        assert_eq!(health.status, "critical");
        assert_eq!(health.reasons[0].code, "audit_stopped");
        let audit = &health.audits[0];
        assert_eq!(audit.enabled, Some(true));
        assert_eq!(audit.status_desc.as_deref(), Some("STOPPED"));
        assert_eq!(audit.lag_seconds, Some(2520));
        assert_eq!(audit.disk_free_bytes, Some(1_288_490_188));
        assert_eq!(audit.disk_total_bytes, None);
        let error = audit.last_error.as_ref().unwrap();
        assert_eq!(error.code, Some(33224));
        assert_eq!(error.message.as_deref(), Some("missing files"));
        assert_eq!(health.reported_at.as_deref(), Some("2026-01-01T00:01:00Z"));
        assert!(agents[1].health.as_ref().unwrap().audits.is_empty());
        assert!(agents[2].health.is_none());

        let overview: Overview =
            serde_json::from_str(r#"{"event_count":1,"agents_health":{"warn":2,"critical":1}}"#)
                .unwrap();
        assert_eq!(overview.agents_health.warn, 2);
        assert_eq!(overview.agents_health.critical, 1);
        let old: Overview = serde_json::from_str(r#"{"event_count":1}"#).unwrap();
        assert_eq!(old.agents_health.warn + old.agents_health.critical, 0);

        let rules: Vec<AlarmRule> = serde_json::from_str(
            r#"[{"id":"r1","name":"A","notify_channel":"slack","notify_target":"","channels":[{"id":"c1","name":"Ops","type":"slack"}]},{"id":"r2","name":"B","channels":null}]"#,
        )
        .unwrap();
        assert_eq!(rules[0].channels[0].id, "c1");
        assert_eq!(rules[0].channels[0].name, "Ops");
        assert_eq!(rules[0].channels[0].kind, "slack");
        assert!(rules[1].channels.is_empty());
    }

    #[test]
    fn alarm_rule_parses_silence_and_new_channels() {
        let rules: Vec<AlarmRule> = serde_json::from_str(
            r#"[{"id":"r1","name":"Mail","notify_channel":"email","silence_minutes":60,"enabled":true},{"id":"r2","name":"Slack","notify_channel":"slack","enabled":false}]"#,
        )
        .unwrap();
        assert_eq!(rules[0].notify_channel, "email");
        assert_eq!(rules[0].silence_minutes, 60);
        assert_eq!(rules[1].notify_channel, "slack");
        assert_eq!(rules[1].silence_minutes, 0);
    }

    #[test]
    fn storage_json_parses_and_retention_body_validates() {
        let storage: StorageInfo = serde_json::from_str(
            r#"{"events":42,"db_bytes":1048576,"wal_bytes":2048,"oldest_event_at":"2026-01-01T00:00:00Z","newest_event_at":null,"retention_days":30}"#,
        )
        .unwrap();
        assert_eq!(storage.events, 42);
        assert_eq!(storage.db_bytes, 1_048_576);
        assert_eq!(storage.wal_bytes, 2_048);
        assert_eq!(
            storage.oldest_event_at.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(storage.newest_event_at, None);
        assert_eq!(storage.retention_days, 30);

        let empty: StorageInfo = serde_json::from_str(
            r#"{"events":0,"db_bytes":0,"wal_bytes":0,"oldest_event_at":null,"newest_event_at":null,"retention_days":0}"#,
        )
        .unwrap();
        assert_eq!(empty.events, 0);
        assert_eq!(empty.oldest_event_at, None);
        assert_eq!(empty.retention_days, 0);

        assert_eq!(storage_update_body(0).unwrap(), json!({"retention_days":0}));
        assert_eq!(storage_update_body(7).unwrap(), json!({"retention_days":7}));
        assert_eq!(
            storage_update_body(-1).unwrap_err(),
            "Los días en caliente deben ser un número entero entre 0 y 3650 (0 = conservar todo)"
        );
        assert_eq!(parse_retention_days(" 30 ").unwrap(), 30);
        assert_eq!(parse_retention_days("0").unwrap(), 0);
        assert!(parse_retention_days("").is_err());
        assert!(parse_retention_days("-2").is_err());
        assert!(parse_retention_days("abc").is_err());
    }

    #[test]
    fn backup_filename_and_path_match_attachment_contract() {
        let now = DateTime::parse_from_rfc3339("2026-03-05T14:30:10Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(
            backup_filename(now),
            "sqlaudit-backup-20260305-143010.sqlbackup"
        );
        assert_eq!(backup_path(), "/api/backup");
        assert_eq!(storage_path(), "/api/storage");
    }

    #[test]
    fn installer_filename_and_path_per_os() {
        assert_eq!(
            installer_filename("sql-prod_01", "windows"),
            "sqlaudit-agent-setup-sql-prod_01.exe"
        );
        assert_eq!(
            installer_filename("sql-prod_01", "linux"),
            "sqlaudit-agent-sql-prod_01.run"
        );
        assert_eq!(
            installer_filename("a/b c", "windows"),
            "sqlaudit-agent-setup-a_b_c.exe"
        );
        assert_eq!(
            installer_filename("a/b c", "linux"),
            "sqlaudit-agent-a_b_c.run"
        );
        assert_eq!(
            agent_installer_path("sql-prod-01", "windows"),
            "/api/instances/sql-prod-01/agent-installer?os=windows"
        );
        assert_eq!(
            agent_installer_path("a b/c", "linux"),
            "/api/instances/a%20b%2Fc/agent-installer?os=linux"
        );
    }

    #[test]
    fn agent_bundle_path_and_filename_match_the_backend_contract() {
        assert_eq!(
            agent_bundle_path("sql-prod-01", "windows"),
            "/api/instances/sql-prod-01/agent-bundle?os=windows"
        );
        assert_eq!(
            agent_bundle_path("a b/c", "linux"),
            "/api/instances/a%20b%2Fc/agent-bundle?os=linux"
        );
        assert_eq!(
            bundle_filename("sql-prod_01", "windows"),
            "sqlaudit-agent-sql-prod_01-windows.zip"
        );
        assert_eq!(
            bundle_filename("a/b c", "linux"),
            "sqlaudit-agent-a_b_c-linux.zip"
        );
        assert_eq!(
            bundle_filename_from(
                Some("attachment; filename=\"sqlaudit-agent-sql-01-linux.zip\""),
                "ignored",
                "windows"
            ),
            "sqlaudit-agent-sql-01-linux.zip"
        );
        assert_eq!(
            bundle_filename_from(
                Some("attachment; filename=\"../evil.zip\""),
                "sql-01",
                "linux"
            ),
            "sqlaudit-agent-sql-01-linux.zip"
        );
        assert_eq!(
            bundle_filename_from(None, "sql-01", "windows"),
            "sqlaudit-agent-sql-01-windows.zip"
        );
    }

    #[test]
    fn platform_installer_filename_parses_disposition_and_falls_back_to_latest() {
        assert_eq!(UPDATE_INSTALLER_PATH, "/api/update/installer");
        assert_eq!(
            platform_installer_filename(
                Some("attachment; filename=\"sqlaudit-platform-setup-0.2.0.exe\""),
                "9.9.9"
            ),
            "sqlaudit-platform-setup-0.2.0.exe"
        );
        assert_eq!(
            platform_installer_filename(
                Some("attachment; filename=sqlaudit-platform-setup-0.2.0.exe"),
                "9.9.9"
            ),
            "sqlaudit-platform-setup-0.2.0.exe"
        );
        assert_eq!(
            platform_installer_filename(None, "0.2.0"),
            "sqlaudit-platform-setup-0.2.0.exe"
        );
        assert_eq!(
            platform_installer_filename(Some("attachment"), "0.2.0"),
            "sqlaudit-platform-setup-0.2.0.exe"
        );
        // A hostile suggestion is rejected and the version is sanitized.
        assert_eq!(
            platform_installer_filename(Some("attachment; filename=\"../evil.exe\""), "1/2"),
            "sqlaudit-platform-setup-1_2.exe"
        );
        assert_eq!(
            platform_installer_filename(None, " "),
            "sqlaudit-platform-setup.exe"
        );
    }

    #[test]
    fn platform_installer_errors_are_spanish_and_specific() {
        assert_eq!(
            platform_installer_error(
                "El plano de control devolvió HTTP 403 para /api/update/installer: forbidden"
            ),
            "No tienes permiso para descargar el instalador (requiere rol Administrador)"
        );
        assert_eq!(
            platform_installer_error(crate::auth::viewer_hint()),
            "No tienes permiso para descargar el instalador (requiere rol Administrador)"
        );
        assert_eq!(
            platform_installer_error(
                "El plano de control devolvió HTTP 404 para /api/update/installer"
            ),
            "El plano de control no ofrece el instalador de actualización"
        );
        assert_eq!(
            platform_installer_error(
                "El plano de control devolvió HTTP 502 para /api/update/installer: bad gateway"
            ),
            "No se pudo obtener el instalador del servidor de actualizaciones"
        );
        let network = unreachable_message("http://127.0.0.1:8080");
        assert_eq!(platform_installer_error(&network), network);
    }

    #[test]
    fn save_to_path_creates_missing_folders_and_writes_bytes() {
        let root = temp_test_dir("save-to-path");
        let folder = root.join("nested").join("out");
        let path = folder.join("sqlaudit-verify.sql");
        let written = save_to_path(&path, b"SELECT 1;\n").unwrap();
        assert_eq!(written, path);
        assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 1;\n");
        save_to_path(&path, b"SELECT 2;\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"SELECT 2;\n");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ca_cert_resolution_prefers_cli_then_env() {
        assert_eq!(
            resolve_ca_cert(
                &strings(&["sql-audit-desktop", "--ca-cert", " /etc/ca.pem "]),
                Some("env.pem".into())
            ),
            Some("/etc/ca.pem".to_string())
        );
        assert_eq!(
            resolve_ca_cert(
                &strings(&["sql-audit-desktop", "--ca-cert=/etc/ca.pem"]),
                Some("env.pem".into())
            ),
            Some("/etc/ca.pem".to_string())
        );
        assert_eq!(
            resolve_ca_cert(&strings(&["sql-audit-desktop"]), Some(" env.pem ".into())),
            Some("env.pem".to_string())
        );
        assert_eq!(
            resolve_ca_cert(
                &strings(&["sql-audit-desktop", "--ca-cert", " "]),
                Some("  ".into())
            ),
            None
        );
        assert_eq!(
            resolve_ca_cert(&strings(&["sql-audit-desktop"]), None),
            None
        );
    }

    fn temp_test_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "sql-audit-desktop-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_ca() -> (rcgen::Certificate, rcgen::KeyPair) {
        let mut dn = rcgen::DistinguishedName::new();
        dn.push(rcgen::DnType::CommonName, "SQL Audit Test CA");
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name = dn;
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        (cert, key)
    }

    #[test]
    fn ca_pem_loading_accepts_single_and_multiple_certs() {
        let (ca_cert, _) = test_ca();
        let pem = ca_cert.pem();
        assert_eq!(parse_ca_pem(pem.as_bytes()).unwrap().len(), 1);

        let dir = temp_test_dir("ca-valid");
        let single_path = dir.join("ca.pem");
        std::fs::write(&single_path, &pem).unwrap();
        let single = TlsConfig::from_ca_file(single_path.to_str().unwrap()).unwrap();
        assert!(single.custom.is_some());

        let bundle = format!("{pem}\n{pem}\n");
        let bundle_path = dir.join("bundle.pem");
        std::fs::write(&bundle_path, &bundle).unwrap();
        assert_eq!(parse_ca_pem(bundle.as_bytes()).unwrap().len(), 2);
        assert!(TlsConfig::from_ca_file(bundle_path.to_str().unwrap()).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ca_pem_loading_reports_unreadable_and_invalid_files() {
        let dir = temp_test_dir("ca-invalid");

        let missing = dir.join("missing.pem");
        let missing_str = missing.to_str().unwrap();
        let err = TlsConfig::from_ca_file(missing_str)
            .err()
            .expect("missing file should fail");
        assert!(
            err.starts_with(&format!(
                "no se pudo cargar el certificado CA {missing_str}: "
            )),
            "{err}"
        );

        let junk = dir.join("junk.pem");
        std::fs::write(&junk, "not a certificate\n").unwrap();
        let junk_str = junk.to_str().unwrap();
        let err = TlsConfig::from_ca_file(junk_str)
            .err()
            .expect("non-PEM file should fail");
        assert!(
            err.starts_with(&format!("no se pudo cargar el certificado CA {junk_str}: ")),
            "{err}"
        );

        let broken = dir.join("broken.pem");
        std::fs::write(
            &broken,
            "-----BEGIN CERTIFICATE-----\n!!!notbase64!!!\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        let broken_str = broken.to_str().unwrap();
        let err = TlsConfig::from_ca_file(broken_str)
            .err()
            .expect("invalid PEM should fail");
        assert!(
            err.starts_with(&format!(
                "no se pudo cargar el certificado CA {broken_str}: "
            )),
            "{err}"
        );

        let empty = dir.join("empty.pem");
        std::fs::write(&empty, "").unwrap();
        let err = TlsConfig::from_ca_file(empty.to_str().unwrap())
            .err()
            .expect("empty file should fail");
        assert!(
            err.starts_with(&format!(
                "no se pudo cargar el certificado CA {}: ",
                empty.to_str().unwrap()
            )),
            "{err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn serve_https_once(
        cert: CertificateDer<'static>,
        key: Vec<u8>,
    ) -> (String, std::thread::JoinHandle<()>) {
        let config = rustls::ServerConfig::builder_with_provider(ring_crypto_provider().into())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(key),
                ),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
            let Ok(conn) = rustls::ServerConnection::new(config) else {
                return;
            };
            let mut tls = rustls::StreamOwned::new(conn, stream);
            let mut buf = [0u8; 4096];
            if tls.read(&mut buf).unwrap_or(0) == 0 {
                return;
            }
            let body = "{\"event_count\":0}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = tls.write_all(response.as_bytes());
            let _ = tls.flush();
        });
        (format!("https://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn https_trusts_custom_ca_when_configured_and_rejects_otherwise() {
        let (ca_cert, ca_key) = test_ca();
        let mut server_dn = rcgen::DistinguishedName::new();
        server_dn.push(rcgen::DnType::CommonName, "localhost");
        let mut server_params =
            rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params.distinguished_name = server_dn;
        server_params
            .subject_alt_names
            .push(rcgen::SanType::IpAddress("127.0.0.1".parse().unwrap()));
        server_params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyEncipherment,
        ];
        server_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let server_key = rcgen::KeyPair::generate().unwrap();
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();
        let server_cert_der: CertificateDer<'static> = server_cert.into();
        let server_key_der = server_key.serialize_der();

        let dir = temp_test_dir("https");
        let ca_path = dir.join("ca.pem");
        std::fs::write(&ca_path, ca_cert.pem()).unwrap();

        let (base, server) = serve_https_once(server_cert_der.clone(), server_key_der.clone());
        let result = send_request(
            &base,
            "tok",
            &TlsConfig::default(),
            "GET",
            "/api/overview",
            None,
            Duration::from_secs(5),
        );
        assert!(
            result.is_err(),
            "https without custom CA must fail, got {result:?}"
        );
        server.join().unwrap();

        let (base, server) = serve_https_once(server_cert_der, server_key_der);
        let custom = TlsConfig::from_ca_file(ca_path.to_str().unwrap()).unwrap();
        let result = send_request(
            &base,
            "tok",
            &custom,
            "GET",
            "/api/overview",
            None,
            Duration::from_secs(5),
        );
        assert_eq!(result.unwrap(), br#"{"event_count":0}"#.to_vec());
        server.join().unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn api_responses_deserialize() {
        let overview: Overview = serde_json::from_str(
            r#"{"event_count":12,"events_by_category":{"login":6},"agents_online":1,"last_event_at":null}"#,
        )
        .unwrap();
        assert_eq!(overview.event_count, 12);
        assert_eq!(overview.events_by_category.get("login"), Some(&6));
        assert_eq!(overview.agents_online, 1);
        assert_eq!(overview.last_event_at, None);

        let events: EventsResponse = serde_json::from_str(
            r#"{"items":[{"id":"evt-1","occurred_at":"2026-12-15T17:05:35Z","received_at":"2026-12-15T17:05:36Z","instance_id":"sql-prod-01","database_name":null,"engine":"sqlserver","category":"login","action":"LOGIN_FAILED","principal":"sa","client_host":"10.0.0.1","object_name":null,"success":false,"severity":"high","session_id":"s-1","sequence_no":12,"raw":"{\"a\":1}"}],"total":12,"limit":200,"offset":0}"#,
        )
        .unwrap();
        assert_eq!(events.total, 12);
        assert_eq!(events.items[0].action, "LOGIN_FAILED");
        assert_eq!(events.items[0].database_name, None);
        assert!(!events.items[0].success);

        let instances: Vec<Instance> = serde_json::from_str(
            r#"[{"id":"sql-prod-01","name":"sql-prod-01","engine":"sqlserver","host":"10.0.1.5","port":1433,"environment":"prod","sql_username":"sa","audit_path":"D:\\SqlAudit","sql_auth":"sql","categories":["login"],"event_count":8,"last_event_at":null,"agent_status":"online","agent_last_seen_at":null,"revoked":true,"revoked_at":"2026-12-17T10:00:00Z"}]"#,
        )
        .unwrap();
        assert_eq!(instances[0].port, 1433);
        assert_eq!(instances[0].agent_status.as_deref(), Some("online"));
        assert_eq!(instances[0].sql_username, "sa");
        assert_eq!(instances[0].audit_path, "D:\\SqlAudit");
        assert_eq!(instances[0].sql_auth, "sql");
        assert!(instances[0].revoked);
        assert_eq!(
            instances[0].revoked_at.as_deref(),
            Some("2026-12-17T10:00:00Z")
        );

        let legacy: Vec<Instance> = serde_json::from_str(
            r#"[{"id":"sql-prod-01","name":"sql-prod-01","engine":"sqlserver","host":"10.0.1.5","port":1433,"environment":"prod","categories":["login"],"event_count":8,"last_event_at":null,"agent_status":null,"agent_last_seen_at":null}]"#,
        )
        .unwrap();
        assert_eq!(legacy[0].sql_username, "");
        assert_eq!(legacy[0].audit_path, "");
        assert_eq!(legacy[0].sql_auth, "");
        assert!(!legacy[0].revoked);
        assert_eq!(legacy[0].revoked_at, None);

        let dbs: Vec<Database> = serde_json::from_str(
            r#"[{"instance_id":"sql-prod-01","database_name":"Billing","event_count":3,"last_event_at":null}]"#,
        )
        .unwrap();
        assert_eq!(dbs[0].database_name, "Billing");

        let agents: Vec<Agent> = serde_json::from_str(
            r#"[{"id":"sql-prod-01","instance_id":"sql-prod-01","version":"0.1.0","status":"online","online":true,"last_seen_at":null,"revoked":true,"revoked_at":"2026-12-17T10:00:00Z"}]"#,
        )
        .unwrap();
        assert!(agents[0].online);
        assert_eq!(agents[0].version, "0.1.0");
        assert_eq!(agents[0].latest_version, None);
        assert!(!agents[0].update_available);
        assert!(agents[0].revoked);
        assert_eq!(
            agents[0].revoked_at.as_deref(),
            Some("2026-12-17T10:00:00Z")
        );
    }

    #[test]
    fn event_statement_is_optional_and_deserialized() {
        let base = json!({
            "id":"evt-1","occurred_at":"2026-12-15T17:05:35Z","received_at":"2026-12-15T17:05:36Z",
            "instance_id":"sql-prod-01","database_name":null,"engine":"sqlserver",
            "category":"login","action":"LOGIN_FAILED","principal":"sa","client_host":null,
            "object_name":null,"success":false,"severity":"high","session_id":"s-1",
            "sequence_no":12,"raw":"{}"
        });
        let event: Event = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(event.statement, None);
        let mut with_statement = base;
        with_statement["statement"] = json!("SELECT 1");
        let event: Event = serde_json::from_value(with_statement).unwrap();
        assert_eq!(event.statement.as_deref(), Some("SELECT 1"));
    }

    #[test]
    fn event_detail_parses_parts_and_joined_statement() {
        let body = br#"{"id":"p2","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":2,"raw":"{}","parts":[{"id":"p1","sequence_no":1,"statement":"A","is_this":false},{"id":"p2","sequence_no":2,"statement":"B","is_this":true}],"joined_statement":"A\nB"}"#;
        let detail = parse_event_detail(body).unwrap();
        assert_eq!(detail.event.id, "p2");
        assert_eq!(detail.parts.len(), 2);
        assert!(!detail.parts[0].is_this);
        assert!(detail.parts[1].is_this);
        assert_eq!(detail.parts[1].sequence_no, 2);
        assert_eq!(detail.joined_statement, "A\nB");
        assert!(!detail.statement_incomplete);
        assert!(detail.missing_parts.is_empty());
        assert!(!detail.missing_end);
    }

    #[test]
    fn event_detail_parses_incomplete_statement_ranges() {
        let body = br#"{"id":"p3","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":3,"raw":"{}","parts":[],"joined_statement":"","statement_incomplete":true,"missing_parts":[{"from":1,"to":2},{"from":4,"to":4}],"missing_end":true}"#;
        let detail = parse_event_detail(body).unwrap();
        assert!(detail.statement_incomplete);
        assert_eq!(detail.missing_parts.len(), 2);
        assert_eq!(detail.missing_parts[0], EventPartRange { from: 1, to: 2 });
        assert_eq!(detail.missing_parts[1], EventPartRange { from: 4, to: 4 });
        assert!(detail.missing_end);

        let empty = br#"{"id":"p4","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":4,"raw":"{}","statement_incomplete":true,"missing_parts":null,"missing_end":false}"#;
        let detail = parse_event_detail(empty).unwrap();
        assert!(detail.statement_incomplete);
        assert!(detail.missing_parts.is_empty());
        assert!(!detail.missing_end);
    }

    #[test]
    fn event_detail_tolerates_null_parts_and_rejects_garbage() {
        let body = br#"{"id":"p1","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}","parts":null,"joined_statement":null}"#;
        let detail = parse_event_detail(body).unwrap();
        assert!(detail.parts.is_empty());
        assert_eq!(detail.joined_statement, "");
        let err = parse_event_detail(b"nope").unwrap_err();
        assert!(err.contains("detalle de evento"), "{err}");
    }

    #[test]
    fn event_detail_path_encodes_the_id() {
        assert_eq!(event_detail_path("a b/c"), "/api/events/a%20b%2Fc");
        assert_eq!(event_detail_path("evt-1"), "/api/events/evt-1");
    }

    #[test]
    fn grouped_mode_is_the_default_and_flat_mode_requests_grouped_zero() {
        let mut filters = Filters::default();
        assert!(filters.grouped);
        assert!(filters.is_empty());
        let path = events_path(&filters, fixed_now(), 0);
        assert!(path.contains("grouped=1"), "{path}");

        filters.grouped = false;
        assert!(filters.is_empty());
        let path = events_path(&filters, fixed_now(), 0);
        assert!(path.contains("grouped=0"), "{path}");
        let bounds = events_path_for_bounds(&filters, None, None, 0);
        assert!(bounds.contains("grouped=0"), "{bounds}");
    }

    #[test]
    fn grouped_list_deserializes_contract_fields_and_old_flat_items() {
        let page: AuditEventsResponse = serde_json::from_str(
            r#"{"items":[{"id":"b1","occurred_at":"2026-05-01T10:00:10Z","received_at":"2026-05-01T10:00:11Z","instance_id":"i1","database_name":"App","engine":"sql_server","category":"admin","action":"BATCH_COMPLETED","principal":"alice","client_host":null,"object_name":"App","application_name":null,"statement":"SELECT 1; SELECT 2","success":true,"severity":"info","session_id":"s1","sequence_no":10,"raw":"{}","group_id":"b1","group_role":"parent","group_count":2,"group_link":"linked","children_total":2,"children_truncated":false,"statement_incomplete":true,"missing_parts":[{"from":2,"to":2}],"missing_end":true,"split_part":true,"children":[{"id":"a1","occurred_at":"2026-05-01T10:00:02Z","received_at":"2026-05-01T10:00:03Z","instance_id":"i1","database_name":"App","engine":"sql_server","category":"dml","action":"SELECT","principal":"alice","client_host":"host","object_name":"dbo.A","application_name":"SSMS","statement":"SELECT * FROM dbo.A","success":true,"severity":"info","session_id":"s1","sequence_no":7,"split_part":false,"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked","query_rows":5,"query_ms":10}]},{"id":"l1","occurred_at":"2026-05-01T10:00:05Z","received_at":"2026-05-01T10:00:05Z","instance_id":"i1","database_name":null,"engine":"sql_server","category":"login","action":"LOGIN_SUCCESS","principal":"alice","client_host":null,"object_name":null,"statement":null,"success":true,"severity":"info","session_id":"s2","sequence_no":9,"raw":"{}","group_id":"l1","group_role":"standalone","group_count":0,"group_link":"missing","split_part":false}],"total":2,"limit":200,"offset":0}"#,
        )
        .unwrap();
        assert_eq!(page.items.len(), 2);
        let parent = &page.items[0];
        assert_eq!(parent.group_id, "b1");
        assert_eq!(parent.group_role, "parent");
        assert_eq!(parent.group_link, "linked");
        assert_eq!(parent.group_count, Some(2));
        assert_eq!(parent.child_count(), 2);
        assert!(parent.has_children());
        assert!(parent.split_part);
        assert!(parent.statement_incomplete);
        assert!(parent.missing_end);
        assert_eq!(parent.missing_parts, vec![EventPartRange { from: 2, to: 2 }]);
        assert_eq!(parent.children.len(), 1);
        let child = &parent.children[0];
        assert_eq!(child.id, "a1");
        assert_eq!(child.group_role, "child");
        assert_eq!(child.group_parent_id, "b1");
        assert_eq!(child.split_part, false);
        assert_eq!(child.statement.as_deref(), Some("SELECT * FROM dbo.A"));
        assert_eq!(child.query_rows, Some(5));
        assert_eq!(child.query_ms, Some(10));
        assert_eq!(child.raw, "");
        let standalone = &page.items[1];
        assert_eq!(standalone.group_role, "standalone");
        assert_eq!(standalone.group_link, "missing");
        assert!(!standalone.has_children());
        assert_eq!(standalone.child_count(), 0);

        // Older flat responses still deserialize with defaults.
        let flat: AuditEventsResponse = serde_json::from_str(
            r#"{"items":[{"id":"old","occurred_at":"t","received_at":"t","instance_id":"i","engine":"e","category":"c","action":"a","principal":"p","success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}"}],"total":1,"limit":200,"offset":0}"#,
        )
        .unwrap();
        let old = &flat.items[0];
        assert_eq!(old.id, "old");
        assert!(!old.split_part);
        assert!(old.group_id.is_empty());
        assert_eq!(old.group_count, None);
        assert!(old.children.is_empty());
        assert!(!old.statement_incomplete);
        assert!(old.missing_parts.is_empty());
    }

    #[test]
    fn event_detail_parses_split_part_offsets_and_group_contract() {
        let detail = parse_event_detail(
            br#"{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                "engine":"e","category":"dml","action":"SELECT","principal":"p",
                "success":true,"severity":"s","session_id":"s","sequence_no":2,"raw":"{}",
                "split_part":true,"statement_incomplete":true,"missing_parts":[{"from":3,"to":3}],"missing_end":true,
                "parts":[{"id":"p1","sequence_no":1,"statement":"SELECT * ","is_this":false,"offset":0,"length":9},
                         {"id":"p2","sequence_no":2,"statement":"FROM t","is_this":true,"offset":9,"length":6}],
                "joined_statement":"SELECT * FROM t",
                "group":{"group_id":"b1","group_role":"child","group_parent_id":"b1","group_link":"linked",
                    "group_count":2,"statement":"SELECT * FROM t","joined_statement":"SELECT * FROM t",
                    "split_part":true,"statement_incomplete":false,"missing_parts":null,"missing_end":false,
                    "children":[{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                        "engine":"e","category":"dml","action":"SELECT","principal":"p",
                        "success":true,"severity":"s","session_id":"s","sequence_no":2,
                        "statement":"FROM t","split_part":true,"group_id":"b1","group_role":"child",
                        "group_parent_id":"b1","group_link":"linked"}],
                    "children_total":2,"children_truncated":true}}"#,
        )
        .unwrap();
        assert!(detail.split_part);
        assert_eq!(detail.parts[0].offset, 0);
        assert_eq!(detail.parts[0].length, 9);
        assert_eq!(detail.parts[1].offset, 9);
        assert_eq!(detail.parts[1].length, 6);
        let group = detail.group.as_ref().unwrap();
        assert_eq!(group.group_id, "b1");
        assert_eq!(group.group_role, "child");
        assert_eq!(group.group_parent_id, "b1");
        assert_eq!(group.group_link, "linked");
        assert_eq!(group.group_count, 2);
        assert_eq!(group.statement.as_deref(), Some("SELECT * FROM t"));
        assert_eq!(group.joined_statement, "SELECT * FROM t");
        assert_eq!(group.base_statement(), Some("SELECT * FROM t"));
        assert!(group.split_part);
        assert!(group.missing_parts.is_empty());
        assert_eq!(group.children.len(), 1);
        assert_eq!(group.children[0].id, "a1");
        assert_eq!(group.children_total, 2);
        assert!(group.children_truncated);

        // Detail from an older server without split_part/group/offsets.
        let legacy = parse_event_detail(
            br#"{"id":"x","occurred_at":"t","received_at":"t","instance_id":"i",
                "engine":"e","category":"c","action":"a","principal":"p",
                "success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}",
                "parts":[{"id":"x","sequence_no":1,"statement":"SELECT 1","is_this":true}]}"#,
        )
        .unwrap();
        assert!(!legacy.split_part);
        assert_eq!(legacy.parts[0].offset, 0);
        assert_eq!(legacy.parts[0].length, 0);
        assert!(legacy.group.is_none());
    }

    #[test]
    fn event_list_and_detail_parse_query_counts_and_unlinked() {
        let mut page: EventsResponse = serde_json::from_value(json!({
            "items": [
                {"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                 "engine":"e","category":"dml","action":"SELECT","principal":"p",
                 "success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}",
                 "query_rows":7,"query_ms":1000},
                {"id":"a2","occurred_at":"t","received_at":"t","instance_id":"i",
                 "engine":"e","category":"dml","action":"SELECT","principal":"p",
                 "success":true,"severity":"s","session_id":"s","sequence_no":2,"raw":"{}",
                 "query_unlinked":true},
                {"id":"a3","occurred_at":"t","received_at":"t","instance_id":"i",
                 "engine":"e","category":"dml","action":"SELECT","principal":"p",
                 "success":true,"severity":"s","session_id":"s","sequence_no":3,"raw":"{}"}
            ],
            "total":3,"limit":200,"offset":0
        }))
        .unwrap();
        assert_eq!(page.items[0].query_rows, Some(7));
        assert_eq!(page.items[0].query_ms, Some(1000));
        assert!(!page.items[0].query_unlinked);
        assert!(page.items[1].query_unlinked);
        assert_eq!(page.items[1].query_rows, None);
        assert!(!page.items[2].query_unlinked);
        assert_eq!(page.items[2].query_rows, None);

        let detail = parse_event_detail(
            br#"{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                "engine":"e","category":"dml","action":"SELECT","principal":"p",
                "success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}",
                "query_result":{"rows_returned":4,"rows_affected":2,"duration_ms":35,
                "tables":["dbo.A","sales.B"],"batch_id":"b1",
                "batch_occurred_at":"2026-04-01T12:00:11Z"}}"#,
        )
        .unwrap();
        let qr = detail.query_result.as_ref().unwrap();
        assert_eq!(qr.rows_returned, Some(4));
        assert_eq!(qr.rows_affected, Some(2));
        assert_eq!(qr.duration_ms, Some(35));
        assert_eq!(qr.tables, ["dbo.A", "sales.B"]);
        assert_eq!(qr.batch_id, "b1");
        assert_eq!(
            qr.batch_occurred_at.as_deref(),
            Some("2026-04-01T12:00:11Z")
        );
        assert!(!qr.is_unlinked());

        let missing = parse_event_detail(
            br#"{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                "engine":"e","category":"dml","action":"SELECT","principal":"p",
                "success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}",
                "query_result":{"unlinked":"ambiguous"}}"#,
        )
        .unwrap();
        let qr = missing.query_result.as_ref().unwrap();
        assert!(qr.is_unlinked());
        assert_eq!(qr.unlinked, "ambiguous");
        assert_eq!(qr.rows_returned, None);
        assert!(qr.tables.is_empty());
        let disabled = parse_event_detail(
            br#"{"id":"a1","occurred_at":"t","received_at":"t","instance_id":"i",
                "engine":"e","category":"dml","action":"SELECT","principal":"p",
                "success":true,"severity":"s","session_id":"s","sequence_no":1,"raw":"{}"}"#,
        )
        .unwrap();
        assert!(disabled.query_result.is_none());
        page.total = 3;
    }

    #[test]
    fn include_batches_is_an_optional_advanced_filter() {
        let mut filters = Filters::cleared();
        assert!(!filters.include_batches);
        assert!(filters.is_empty());
        filters.include_batches = true;
        assert!(!filters.is_empty());
        let path = events_path(&filters, fixed_now(), 0);
        assert_eq!(path, "/api/events?include_batches=1&grouped=1&limit=200&offset=0");
        let off = Filters::default();
        assert!(!events_path(&off, fixed_now(), 0).contains("include_batches"));
        assert!(Filters::cleared().is_empty());
    }

    #[test]
    fn row_counts_paths_bodies_and_responses() {
        assert_eq!(row_counts_path(), "/api/row-counts");
        assert_eq!(
            row_counts_script_path("sql 01", "Sales/2026", false),
            "/api/row-counts/script?instance_id=sql%2001&database_name=Sales%2F2026"
        );
        assert_eq!(
            row_counts_script_path("sql-01", "Sales", true),
            "/api/row-counts/script?instance_id=sql-01&database_name=Sales&download=1"
        );
        assert_eq!(
            row_counts_put_body("sql-01", "Sales", true),
            json!({"instance_id":"sql-01","database_name":"Sales","enabled":true})
        );
        assert_eq!(
            row_counts_put_body("sql-01", "Sales", false),
            json!({"instance_id":"sql-01","database_name":"Sales","enabled":false})
        );
        let list = parse_row_counts(
            br#"{"items":[{"instance_id":"i1","database_name":"App","enabled":true,
                "enabled_at":"2026-04-01T12:00:00Z","script_applied":true,
                "last_batch_at":"2026-04-01T12:00:11Z"},
                {"instance_id":"i1","database_name":"HR","enabled":true,
                 "enabled_at":"2026-04-01T12:00:00Z","script_applied":false,
                 "last_batch_at":null}]}"#,
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].instance_id, "i1");
        assert_eq!(list[0].database_name, "App");
        assert!(list[0].enabled && list[0].script_applied);
        assert_eq!(
            list[0].last_batch_at.as_deref(),
            Some("2026-04-01T12:00:11Z")
        );
        assert!(!list[1].script_applied);
        assert_eq!(list[1].last_batch_at, None);
        let empty = parse_row_counts(br#"{"items":null}"#).unwrap();
        assert!(empty.is_empty());
        assert!(parse_row_counts(b"nope").unwrap_err().contains("filas"));

        let put = parse_row_counts_put(
            br#"{"instance_id":"i1","database_name":"App","enabled":true,
                "enabled_at":"2026-04-01T12:00:00Z","script_applied":false,
                "last_batch_at":null,"categories":["login","dml","admin"]}"#,
        )
        .unwrap();
        assert_eq!(put.item.database_name, "App");
        assert!(put.item.enabled);
        assert_eq!(put.categories, ["login", "dml", "admin"]);
        let disabled = parse_row_counts_put(
            br#"{"instance_id":"i1","database_name":"App","enabled":false,
                "enabled_at":null,"script_applied":false,"last_batch_at":null,"categories":null}"#,
        )
        .unwrap();
        assert!(!disabled.item.enabled);
        assert!(disabled.categories.is_empty());
    }

    #[test]
    fn overview_version_is_optional_and_tolerant() {
        let overview: Overview =
            serde_json::from_str(r#"{"event_count":1,"version":"0.1.6"}"#).unwrap();
        assert_eq!(overview.version.as_deref(), Some("0.1.6"));
        assert_eq!(overview.event_count, 1);
        let missing: Overview = serde_json::from_str(r#"{"event_count":2}"#).unwrap();
        assert_eq!(missing.version, None);
        let nulled: Overview = serde_json::from_str(r#"{"version":null}"#).unwrap();
        assert_eq!(nulled.version, None);
    }

    #[test]
    fn version_labels_and_control_plane_line_format_v() {
        assert_eq!(version_label("0.1.6"), "v0.1.6");
        assert_eq!(version_label("v0.1.6"), "v0.1.6");
        assert_eq!(version_label("  "), "v—");
        assert_eq!(
            optional_version_label(Some(" 0.1.6 ")),
            Some("v0.1.6".to_string())
        );
        assert_eq!(optional_version_label(None), None);
        assert_eq!(
            control_plane_version_line(Some("0.1.6")),
            "plano de control v0.1.6"
        );
        assert_eq!(
            control_plane_version_line(None),
            "versión del plano de control desconocida"
        );
        assert_eq!(
            control_plane_version_line(Some(" ")),
            "versión del plano de control desconocida"
        );
    }

    #[test]
    fn agent_parsing_tolerates_missing_and_null_update_fields_and_decides_badge() {
        let agents: Vec<Agent> = serde_json::from_str(
            r#"[
                {"id":"a1","instance_id":"sql-01","version":"0.1.6","latest_version":"0.1.6","update_available":false,"status":"online","online":true,"last_seen_at":null},
                {"id":"a2","instance_id":"sql-02","version":"0.1.0","latest_version":"0.1.6","update_available":true,"status":"offline","online":false,"last_seen_at":null},
                {"id":"a3","instance_id":"sql-03","version":"0.1.0","status":"online","online":true,"last_seen_at":null},
                {"id":"a4","instance_id":"sql-04","version":"0.1.0","latest_version":null,"update_available":null,"status":"online","online":true,"last_seen_at":null},
                {"id":"a5","instance_id":"sql-05","version":"0.1.0","latest_version":null,"update_available":true,"status":"online","online":true,"last_seen_at":null}
            ]"#,
        )
        .unwrap();
        assert_eq!(agents.len(), 5);
        assert_eq!(agents[1].latest_version.as_deref(), Some("0.1.6"));
        assert!(agents[1].update_available);
        assert_eq!(agents[2].latest_version, None);
        assert!(!agents[2].update_available);
        assert_eq!(agents[3].latest_version, None);
        assert!(!agents[3].update_available);
        assert_eq!(
            update_badge(&agents[1]),
            Some("actualización disponible → v0.1.6".to_string())
        );
        assert_eq!(update_badge(&agents[0]), None);
        assert_eq!(update_badge(&agents[2]), None);
        assert_eq!(update_badge(&agents[3]), None);
        assert_eq!(
            update_badge(&agents[4]),
            Some("actualización disponible".to_string())
        );
    }

    #[test]
    fn update_status_deserializes_the_five_fields_and_tolerates_missing() {
        let status: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"2026-02-01T09:00:00Z","error":""}"#,
        )
        .unwrap();
        assert_eq!(status.current_version, "0.1.6");
        assert_eq!(status.latest_version, "0.1.7");
        assert!(status.update_available);
        assert_eq!(status.checked_at, "2026-02-01T09:00:00Z");
        assert_eq!(status.error, "");
        assert_eq!(UPDATE_PATH, "/api/update");

        let unknown: UpdateStatus = serde_json::from_str("{}").unwrap();
        assert_eq!(unknown, UpdateStatus::default());

        let nulled: UpdateStatus = serde_json::from_str(
            r#"{"current_version":null,"latest_version":null,"update_available":null,"checked_at":null,"error":null}"#,
        )
        .unwrap();
        assert_eq!(nulled, UpdateStatus::default());
    }

    #[test]
    fn update_status_never_offers_an_update_on_error() {
        let now = DateTime::parse_from_rfc3339("2026-02-01T09:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        // Newer signed release: offered with its checked_at.
        let mut available: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"2026-02-01T09:00:00Z","error":""}"#,
        )
        .unwrap();
        available.installer = Some(InstallerDescriptor {
            version: "0.1.7".into(),
            ..InstallerDescriptor::default()
        });
        available.installer_verified = true;
        assert_eq!(available.failure(), None);
        assert_eq!(available.offered_latest(), Some("0.1.7"));
        assert_eq!(
            available.checked_label(now),
            "comprobado hace 5 min · 2026-02-01 09:00:00 UTC"
        );

        // Same (or older) release: nothing to offer.
        let current: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.6","update_available":false,"checked_at":"2026-02-01T09:00:00Z","error":""}"#,
        )
        .unwrap();
        assert_eq!(current.offered_latest(), None);

        // A failed check is never an available update, even if the host also
        // set update_available.
        let failed: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"2026-02-01T09:00:00Z","error":"firma no válida"}"#,
        )
        .unwrap();
        assert_eq!(failed.failure(), Some("firma no válida"));
        assert_eq!(failed.offered_latest(), None);

        // Never checked: explicit unknown state, no error and no offer.
        let unknown = UpdateStatus {
            current_version: "0.1.6".to_string(),
            ..UpdateStatus::default()
        };
        assert_eq!(unknown.failure(), None);
        assert_eq!(unknown.offered_latest(), None);
        assert_eq!(unknown.checked_label(now), "sin comprobar todavía");
    }

    #[test]
    fn sidebar_notice_only_when_an_update_is_offered() {
        let mut offered: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"2026-02-01T09:00:00Z","error":""}"#,
        )
        .unwrap();
        offered.installer = Some(InstallerDescriptor {
            version: "0.1.7".into(),
            ..InstallerDescriptor::default()
        });
        offered.installer_verified = true;
        assert_eq!(
            offered.sidebar_notice().as_deref(),
            Some("Actualización disponible → v0.1.7")
        );
        let current: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.6","update_available":false,"checked_at":"","error":""}"#,
        )
        .unwrap();
        assert_eq!(current.sidebar_notice(), None);
        let failed: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"","error":"sin red"}"#,
        )
        .unwrap();
        assert_eq!(failed.sidebar_notice(), None);
    }

    #[test]
    fn agent_update_target_deserializes_and_defaults_to_none() {
        let agents: Vec<Agent> = serde_json::from_str(
            r#"[{"id":"a1","instance_id":"i","version":"0.1.0","status":"online","online":true,"last_seen_at":null,"update_available":true,"update_target":"0.2.0"},
                {"id":"a2","instance_id":"i","version":"0.1.0","status":"online","online":true,"last_seen_at":null,"update_target":""},
                {"id":"a3","instance_id":"i","version":"0.1.0","status":"online","online":true,"last_seen_at":null,"update_target":null},
                {"id":"a4","instance_id":"i","version":"0.1.0","status":"online","online":true,"last_seen_at":null}]"#,
        )
        .unwrap();
        assert_eq!(agents[0].pending_target(), Some("0.2.0"));
        assert_eq!(agents[1].pending_target(), None);
        assert_eq!(agents[2].pending_target(), None);
        assert_eq!(agents[3].pending_target(), None);
    }

    #[test]
    fn agent_update_response_and_path() {
        let accepted: AgentUpdate =
            serde_json::from_str(r#"{"agent_id":"a 1","target_version":"0.2.0"}"#).unwrap();
        assert_eq!(accepted.agent_id, "a 1");
        assert_eq!(accepted.target_version, "0.2.0");
        let nulled: AgentUpdate =
            serde_json::from_str(r#"{"agent_id":null,"target_version":null}"#).unwrap();
        assert_eq!(nulled, AgentUpdate::default());
        assert_eq!(agent_update_path("a 1"), "/api/agents/a%201/update");
    }

    #[test]
    fn update_apply_deserializes_the_accepted_target() {
        let accepted: UpdateApply =
            serde_json::from_str(r#"{"target_version":"0.1.7","status":"applying"}"#).unwrap();
        assert_eq!(accepted.target_version, "0.1.7");
        assert_eq!(accepted.status, "applying");
        assert_eq!(UPDATE_APPLY_PATH, "/api/update/apply");

        let unknown: UpdateApply = serde_json::from_str("{}").unwrap();
        assert_eq!(unknown, UpdateApply::default());
        let nulled: UpdateApply =
            serde_json::from_str(r#"{"target_version":null,"status":null}"#).unwrap();
        assert_eq!(nulled, UpdateApply::default());
    }
}

#[cfg(test)]
mod audit_hotfix_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    /// Serves `connections` requests, each delayed by `delay`, with a body
    /// chosen from the request path. Every worker runs independently so the
    /// client calls can overlap.
    fn serve_delayed(
        delay: Duration,
        connections: usize,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut workers = Vec::new();
            for _ in 0..connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    continue;
                };
                workers.push(std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let mut buf = [0u8; 8192];
                    let mut n = 0;
                    loop {
                        match stream.read(&mut buf[n..]) {
                            Ok(0) => break,
                            Ok(read) => {
                                n += read;
                                if request_complete(&buf[..n]) {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let text = String::from_utf8_lossy(&buf[..n]);
                    let line = text.lines().next().unwrap_or("");
                    let path = line.split_whitespace().nth(1).unwrap_or("/");
                    let body = if path.starts_with("/api/events") {
                        r#"{"items":[],"total":0,"limit":200,"offset":0}"#
                    } else if path.starts_with("/api/overview") {
                        r#"{"event_count":0}"#
                    } else {
                        "[]"
                    };
                    if path.starts_with("/api/events") {
                        std::thread::sleep(delay);
                    }
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes());
                }));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn audit_list_and_flat_fetches_wait_past_the_old_three_second_timeout() {
        let delay = Duration::from_millis(3200);
        let (base, server) = serve_delayed(delay, 2);
        let tls = TlsConfig::default();
        let flat = Filters {
            grouped: false,
            ..Filters::default()
        };
        let base_flat = base.clone();
        let tls_flat = tls.clone();
        let flat_fetch = std::thread::spawn(move || {
            fetch_events(&base_flat, "tok", &flat, 0, &tls_flat)
        });
        let base_grouped = base.clone();
        let grouped_fetch = std::thread::spawn(move || {
            fetch_audit_events(&base_grouped, "tok", &Filters::default(), 0, &tls)
        });
        let flat = flat_fetch.join().unwrap().unwrap();
        let grouped = grouped_fetch.join().unwrap().unwrap();
        assert_eq!(flat.total, 0);
        assert_eq!(grouped.total, 0);
        server.join().unwrap();
    }

    #[test]
    fn snapshot_event_fetch_waits_past_the_old_three_second_timeout() {
        let delay = Duration::from_millis(3200);
        let (base, server) = serve_delayed(delay, 8);
        let tls = TlsConfig::default();
        let snapshot = fetch_snapshot(&base, "tok", &Filters::default(), 0, &tls).unwrap();
        assert_eq!(snapshot.events.total, 0);
        assert_eq!(snapshot.overview.event_count, 0);
        server.join().unwrap();
    }

    #[test]
    fn transport_timeouts_are_classified_as_timeout_in_both_request_paths() {
        let delay = Duration::from_millis(250);
        let (base, server) = serve_delayed(delay, 2);
        let tls = TlsConfig::default();
        let expected = i18n::t_fmt("api.timeout", &[("base", &base)]);
        let err = send_request(
            &base,
            "tok",
            &tls,
            "GET",
            "/api/events?grouped=1",
            None,
            Duration::from_millis(80),
        )
        .unwrap_err();
        assert_eq!(err, expected);
        assert_ne!(err, unreachable_message(&base));

        let agent = tls.agent(Duration::from_millis(80));
        let (err, status) = request_json::<EventsResponse>(
            "GET",
            &agent,
            &base,
            "tok",
            "/api/events?grouped=1",
        )
        .unwrap_err();
        assert_eq!(status, None);
        assert_eq!(err, FetchError::Other(expected));
        server.join().unwrap();
    }

    #[test]
    fn transport_failure_retains_error_text_and_redacts_logged_path() {
        let tls = TlsConfig::default();
        let (base, server) = serve_delayed(Duration::from_millis(250), 1);
        let agent = tls.agent(Duration::from_millis(80));
        let raw = agent
            .request(
                "GET",
                &format!("{base}/api/events?grouped=1&token=abc123SECRET"),
            )
            .call()
            .unwrap_err();
        let failure = transport_failure(&base, &raw);
        assert!(failure.timeout);
        assert_eq!(failure.message, timeout_message(&base));
        assert!(!failure.error_text.is_empty());
        let expected_error = logging::short_error(&logging::redact(&failure.error_text), 300);
        let log_line =
            transport_error_log_line("GET", "/api/events?token=abc123SECRET&grouped=1", &failure);
        assert!(log_line.contains(&expected_error), "{log_line}");
        assert!(!log_line.contains("api.log_timeout"), "{log_line}");
        assert!(!log_line.contains("abc123SECRET"), "{log_line}");
        assert!(
            log_line.contains("/api/events?token=[redacted]&grouped=1"),
            "{log_line}"
        );
        server.join().unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let base = format!("http://127.0.0.1:{port}");
        let agent = tls.agent(Duration::from_secs(1));
        let raw = agent
            .request("GET", &format!("{base}/api/events?token=abc123SECRET"))
            .call()
            .unwrap_err();
        let failure = transport_failure(&base, &raw);
        assert!(!failure.timeout);
        assert_eq!(failure.message, unreachable_message(&base));
        assert!(!failure.error_text.is_empty());
        let expected_error = logging::short_error(&logging::redact(&failure.error_text), 300);
        let log_line = transport_error_log_line("GET", "/api/events?token=abc123SECRET", &failure);
        assert!(log_line.contains(&expected_error), "{log_line}");
        assert!(!log_line.contains("abc123SECRET"), "{log_line}");
    }

    #[test]
    fn audit_read_timeout_is_twenty_seconds_and_other_timeouts_stay() {
        assert_eq!(AUDIT_READ_TIMEOUT, Duration::from_secs(20));
        assert_eq!(EVENT_READ_TIMEOUT, Duration::from_secs(8));
        assert_eq!(INCIDENT_READ_TIMEOUT, Duration::from_secs(8));
        assert_eq!(ACTION_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn audit_events_response_parses_scan_capped_default_and_true() {
        let old: AuditEventsResponse = serde_json::from_str(r#"{"items":[],"total":0}"#).unwrap();
        assert!(!old.scan_capped);
        let capped: AuditEventsResponse =
            serde_json::from_str(r#"{"items":[],"total":50,"scan_capped":true}"#).unwrap();
        assert!(capped.scan_capped);
        let explicit: AuditEventsResponse =
            serde_json::from_str(r#"{"items":[],"total":50,"scan_capped":false}"#).unwrap();
        assert!(!explicit.scan_capped);
    }

    #[test]
    fn transport_connection_failure_keeps_the_unreachable_message() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let base = format!("http://127.0.0.1:{port}");
        let flat = Filters {
            grouped: false,
            ..Filters::default()
        };
        let err = fetch_events(&base, "tok", &flat, 0, &TlsConfig::default()).unwrap_err();
        assert_eq!(err, FetchError::Other(unreachable_message(&base)));
    }
}

#[cfg(test)]
mod dashboard_tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "range": {"from": "2026-03-04T15:00:00Z", "to": "2026-03-05T15:00:00Z", "bucket_seconds": 3600},
        "totals": {"events": 10, "failed": 4, "failed_logins": 3, "ddl": 2, "permission": 1},
        "by_category": {"login": 5, "ddl": 2, "dml": 1, "permission": 1, "admin": 1},
        "series": [
            {"t": "2026-03-04T15:00:00Z", "login": 1, "ddl": 0, "dml": 0, "permission": 0, "admin": 0, "failed": 1},
            {"t": "2026-03-04T16:00:00Z", "login": 0, "ddl": 2, "dml": 1, "permission": 1, "admin": 1, "failed": 0}
        ],
        "top_failed_principals": [{"principal": "sa", "count": 3, "last_at": "2026-03-05T14:00:00Z"}],
        "top_failed_hosts": [{"client_host": "10.0.0.5", "count": 2, "last_at": null}],
        "recent_changes": [{
            "id": "ev-1", "occurred_at": "2026-03-05T14:30:10Z", "received_at": "2026-03-05T14:30:11Z",
            "instance_id": "sql-01", "database_name": null, "engine": "sqlserver", "category": "ddl",
            "action": "CREATE_TABLE", "principal": "alice", "client_host": null, "object_name": null,
            "success": true, "severity": "info", "session_id": "s", "sequence_no": 1, "raw": "{}"
        }],
        "fleet": {"instances": 2, "agents_online": 1, "agents_offline": 0, "instances_without_agent": 1,
            "items": [{"id": "sql-01", "name": "SQL 01", "agent_online": true,
                "agent_last_seen_at": "2026-03-05T14:59:00Z", "last_event_at": null, "events_in_range": 9}]},
        "incidents": {"open": 1, "ack": 2, "latest": [{"id": "i1", "rule_name": "Failed logins", "status": "open"}]},
        "attention": {
            "items": [{"kind": "agent", "code": "agent_offline", "severity": "critical",
                "instance_id": "sql-01", "instance_name": "SQL 01", "count": 2,
                "last_at": "2026-03-05T14:00:00Z"}],
            "integrity": {"last_seal_at": "2026-03-05T13:00:00Z", "missing_hours": 4,
                "instances": [{"instance_id": "sql-01", "name": "SQL 01",
                    "last_seal_at": "2026-03-05T13:00:00Z", "missing_hours": 4, "valid": false}]},
            "deliveries": {"failed": 1, "last_failed_at": "2026-03-05T14:10:00Z"},
            "baseline": {"changes": 2, "last_change_at": "2026-03-05T12:00:00Z"},
            "maintenance_active": [{"id": "mw-1", "instance_id": null, "instance_name": null,
                "starts_at": "2026-03-05T14:00:00Z", "ends_at": "2026-03-05T16:00:00Z", "note": "Ventana"}]
        }
    }"#;

    fn sample() -> Dashboard {
        serde_json::from_str(SAMPLE).unwrap()
    }

    #[test]
    fn dashboard_payload_parses() {
        let d = sample();
        assert_eq!(d.range.bucket_seconds, 3600);
        assert_eq!(d.totals.failed_logins, 3);
        assert_eq!(d.by_category.admin, 1);
        assert_eq!(d.series.len(), 2);
        assert_eq!(d.series[1].total(), 5);
        assert_eq!(d.top_failed_principals[0].principal, "sa");
        assert_eq!(d.top_failed_hosts[0].last_at, None);
        assert_eq!(d.recent_changes[0].action, "CREATE_TABLE");
        assert!(d.fleet.items[0].agent_online);
        assert_eq!(d.fleet.items[0].events_in_range, 9);
        assert_eq!(d.incidents.latest[0].rule_name, "Failed logins");
        assert_eq!(d.incidents.ack, 2);
        let attention = d.attention.as_ref().expect("attention block");
        assert_eq!(attention.items[0].code, "agent_offline");
        assert_eq!(attention.items[0].severity, "critical");
        assert_eq!(attention.items[0].count, 2);
        assert_eq!(attention.integrity.missing_hours, 4);
        assert_eq!(attention.integrity.instances[0].valid, Some(false));
        assert_eq!(attention.deliveries.failed, 1);
        assert_eq!(attention.baseline.changes, 2);
        assert_eq!(attention.maintenance_active[0].id, "mw-1");
        let legacy = DashboardRecentIncident::from_incident(&d.incidents.latest[0]);
        assert_eq!(legacy.rule_name, "Failed logins");
        assert_eq!(legacy.status, "open");
    }

    #[test]
    fn dash_range_covers_all_and_cycles() {
        assert_eq!(
            DashRange::ALL,
            [
                DashRange::Last24h,
                DashRange::Last7d,
                DashRange::Last30d,
                DashRange::All,
            ]
        );
        assert_eq!(
            DashRange::ALL.map(DashRange::key),
            ["24h", "7d", "30d", "all"]
        );
        assert_eq!(
            DashRange::ALL.map(DashRange::label),
            ["24h", "7d", "30d", "Todo"]
        );
        assert_eq!(
            DashRange::ALL.map(DashRange::window_label),
            [
                "últimas 24 h",
                "últimos 7 d",
                "últimos 30 d",
                "todo el tiempo"
            ]
        );
        assert_eq!(DashRange::Last30d.next(), DashRange::All);
        assert_eq!(DashRange::All.next(), DashRange::Last24h);
        assert_eq!(
            DashRange::Last24h.next().next().next().next(),
            DashRange::Last24h
        );
        assert_eq!(
            DashRange::NOISE,
            [DashRange::Last24h, DashRange::Last7d, DashRange::Last30d]
        );
    }

    #[test]
    fn dashboard_path_carries_range_and_instance() {
        assert_eq!(
            dashboard_path(DashRange::Last24h, None),
            "/api/dashboard?range=24h"
        );
        assert_eq!(
            dashboard_path(DashRange::Last30d, Some("sql 01")),
            "/api/dashboard?range=30d&instance=sql%2001"
        );
        assert_eq!(
            dashboard_path(DashRange::All, None),
            "/api/dashboard?range=all"
        );
        assert_eq!(
            dashboard_path(DashRange::All, Some("sql 01")),
            "/api/dashboard?range=all&instance=sql%2001"
        );
    }

    #[test]
    fn dashboard_all_payload_parses_with_multi_day_bucket() {
        let payload = r#"{
            "range": {"from": "2025-01-01T00:00:00Z", "to": "2026-12-17T00:00:00Z", "bucket_seconds": 172800},
            "totals": {"events": 0},
            "series": []
        }"#;
        let d: Dashboard = serde_json::from_str(payload).unwrap();
        assert_eq!(d.range.bucket_seconds, 172800);
        assert_eq!(d.totals.events, 0);
        assert!(d.series.is_empty());
        assert!(d.recent_changes.is_empty());
    }

    #[test]
    fn dashboard_insights_parse_the_additive_fields() {
        let payload = r#"{
            "range": {"from": "2026-03-04T15:00:00Z", "to": "2026-03-05T15:00:00Z", "bucket_seconds": 3600},
            "previous": {"events": 8, "failed": 2, "failed_logins": null, "ddl": 1, "permission_changes": 3},
            "by_database": [
                {"instance_id": "sql-01", "database_name": "Billing", "count": 4},
                {"instance_id": null, "database_name": null, "count": null}
            ],
            "top_objects": [{"object_name": "dbo.Clientes", "count": 7}],
            "top_applications": [{"application_name": "SSMS", "count": 2}],
            "recent_incidents": [{"id": "i1", "rule_id": "r1", "rule_name": "Failed logins",
                "status": "open", "group_key": "sa", "event_count": 5,
                "opened_at": "2026-03-05T14:00:00Z", "last_event_at": null}],
            "agents_by_version": [{"version": "", "count": 2}, {"version": "0.1.6", "count": 1}],
            "certs_expiring_30d": 2,
            "instances_without_inventory": [{"instance_id": "sql-02", "name": "SQL 02"}]
        }"#;
        let d: Dashboard = serde_json::from_str(payload).unwrap();
        let previous = d.previous.unwrap();
        assert_eq!(previous.events, 8);
        assert_eq!(previous.failed, 2);
        assert_eq!(previous.failed_logins, 0);
        assert_eq!(previous.ddl, 1);
        assert_eq!(previous.permission_changes, 3);
        assert_eq!(d.by_database.len(), 2);
        assert_eq!(d.by_database[0].database_name, "Billing");
        assert_eq!(d.by_database[1].instance_id, "");
        assert_eq!(d.by_database[1].count, 0);
        assert_eq!(d.top_objects[0].object_name, "dbo.Clientes");
        assert_eq!(d.top_applications[0].application_name, "SSMS");
        assert_eq!(d.recent_incidents[0].rule_name, "Failed logins");
        assert_eq!(d.recent_incidents[0].last_event_at, None);
        assert_eq!(d.agents_by_version[0].version, "");
        assert_eq!(d.agents_by_version[1].count, 1);
        assert_eq!(d.certs_expiring_30d, 2);
        assert_eq!(d.instances_without_inventory[0].name, "SQL 02");
    }

    #[test]
    fn dashboard_insights_default_when_missing_or_null() {
        let payload = r#"{
            "previous": null,
            "by_database": null,
            "top_objects": null,
            "top_applications": null,
            "recent_incidents": null,
            "agents_by_version": null,
            "certs_expiring_30d": null,
            "instances_without_inventory": null
        }"#;
        let d: Dashboard = serde_json::from_str(payload).unwrap();
        assert!(d.previous.is_none());
        assert!(d.by_database.is_empty());
        assert!(d.top_objects.is_empty());
        assert!(d.top_applications.is_empty());
        assert!(d.recent_incidents.is_empty());
        assert!(d.agents_by_version.is_empty());
        assert_eq!(d.certs_expiring_30d, 0);
        assert!(d.instances_without_inventory.is_empty());

        let missing: Dashboard = serde_json::from_str("{}").unwrap();
        assert!(missing.previous.is_none());
        assert!(missing.by_database.is_empty());
        assert_eq!(missing.certs_expiring_30d, 0);

        let empty_previous: Dashboard = serde_json::from_str(r#"{"previous": {}}"#).unwrap();
        let previous = empty_previous.previous.unwrap();
        assert_eq!(previous.events, 0);
        assert_eq!(previous.permission_changes, 0);

        let empty_arrays: Dashboard = serde_json::from_str(
            r#"{"by_database": [], "top_objects": [], "top_applications": [],
                "recent_incidents": [], "agents_by_version": [],
                "instances_without_inventory": [], "certs_expiring_30d": 0}"#,
        )
        .unwrap();
        assert!(empty_arrays.by_database.is_empty());
        assert!(empty_arrays.top_objects.is_empty());
        assert!(empty_arrays.top_applications.is_empty());
        assert!(empty_arrays.recent_incidents.is_empty());
        assert!(empty_arrays.agents_by_version.is_empty());
        assert!(empty_arrays.instances_without_inventory.is_empty());
        assert_eq!(empty_arrays.certs_expiring_30d, 0);
    }

    #[test]
    fn dashboard_attention_parses_items_widgets_and_maintenance() {
        let payload = r#"{
            "attention": {
                "items": [
                    {"kind": "agent", "code": "agent_offline", "severity": "critical",
                     "instance_id": "sql-01", "instance_name": "SQL 01", "count": 2,
                     "last_at": "2026-03-05T14:00:00Z"},
                    {"kind": "delivery", "code": "deliveries_failed", "severity": "warn",
                     "instance_id": null, "instance_name": null, "count": 3, "last_at": null}
                ],
                "integrity": {
                    "last_seal_at": "2026-03-05T13:00:00Z",
                    "missing_hours": 5,
                    "instances": [
                        {"instance_id": "sql-01", "name": "SQL 01",
                         "last_seal_at": "2026-03-05T13:00:00Z", "missing_hours": 5, "valid": false},
                        {"instance_id": "sql-02", "name": "SQL 02",
                         "last_seal_at": null, "missing_hours": 0, "valid": null}
                    ]
                },
                "deliveries": {"failed": 3, "last_failed_at": "2026-03-05T14:10:00Z"},
                "baseline": {"changes": 4, "last_change_at": "2026-03-05T12:00:00Z"},
                "maintenance_active": [
                    {"id": "mw-1", "instance_id": null, "instance_name": null,
                     "starts_at": "2026-03-05T14:00:00Z", "ends_at": "2026-03-05T16:00:00Z",
                     "note": "Ventana global"},
                    {"id": "mw-2", "instance_id": "sql-01", "instance_name": "SQL 01",
                     "starts_at": "2026-03-05T14:30:00Z", "ends_at": "2026-03-05T15:30:00Z", "note": ""}
                ]
            }
        }"#;
        let d: Dashboard = serde_json::from_str(payload).unwrap();
        let attention = d.attention.unwrap();
        assert_eq!(attention.items.len(), 2);
        assert_eq!(attention.items[0].kind, "agent");
        assert_eq!(attention.items[0].code, "agent_offline");
        assert_eq!(attention.items[0].severity, "critical");
        assert_eq!(attention.items[0].instance_id.as_deref(), Some("sql-01"));
        assert_eq!(attention.items[0].instance_name.as_deref(), Some("SQL 01"));
        assert_eq!(attention.items[0].count, 2);
        assert_eq!(
            attention.items[0].last_at.as_deref(),
            Some("2026-03-05T14:00:00Z")
        );
        assert_eq!(attention.items[1].instance_id, None);
        assert_eq!(attention.items[1].instance_name, None);
        assert_eq!(attention.items[1].last_at, None);
        assert_eq!(
            attention.integrity.last_seal_at.as_deref(),
            Some("2026-03-05T13:00:00Z")
        );
        assert_eq!(attention.integrity.missing_hours, 5);
        assert_eq!(attention.integrity.instances.len(), 2);
        assert_eq!(attention.integrity.instances[0].instance_id, "sql-01");
        assert_eq!(attention.integrity.instances[0].valid, Some(false));
        assert_eq!(attention.integrity.instances[1].valid, None);
        assert_eq!(attention.deliveries.failed, 3);
        assert_eq!(
            attention.deliveries.last_failed_at.as_deref(),
            Some("2026-03-05T14:10:00Z")
        );
        assert_eq!(attention.baseline.changes, 4);
        assert_eq!(
            attention.baseline.last_change_at.as_deref(),
            Some("2026-03-05T12:00:00Z")
        );
        assert_eq!(attention.maintenance_active.len(), 2);
        assert_eq!(attention.maintenance_active[0].instance_id, None);
        assert_eq!(attention.maintenance_active[0].note, "Ventana global");
        assert_eq!(
            attention.maintenance_active[1].instance_id.as_deref(),
            Some("sql-01")
        );
        assert_eq!(
            attention.maintenance_active[1].starts_at,
            "2026-03-05T14:30:00Z"
        );
    }

    #[test]
    fn dashboard_attention_tolerates_old_payloads_and_missing_fields() {
        let old: Dashboard = serde_json::from_str(r#"{"totals":{"events":1}}"#).unwrap();
        assert!(old.attention.is_none());
        let nulled: Dashboard = serde_json::from_str(r#"{"attention":null}"#).unwrap();
        assert!(nulled.attention.is_none());
        assert!(Dashboard::default().attention.is_none());

        let sparse: Dashboard = serde_json::from_str(
            r#"{"attention":{
                "items": [{"code": "audit_error"}],
                "integrity": null,
                "deliveries": null,
                "baseline": null,
                "maintenance_active": null
            }}"#,
        )
        .unwrap();
        let attention = sparse.attention.unwrap();
        assert_eq!(attention.items.len(), 1);
        assert_eq!(attention.items[0].kind, "");
        assert_eq!(attention.items[0].code, "audit_error");
        assert_eq!(attention.items[0].severity, "");
        assert_eq!(attention.items[0].instance_id, None);
        assert_eq!(attention.items[0].count, 0);
        assert_eq!(attention.items[0].last_at, None);
        assert_eq!(attention.integrity.last_seal_at, None);
        assert_eq!(attention.integrity.missing_hours, 0);
        assert!(attention.integrity.instances.is_empty());
        assert_eq!(attention.deliveries.failed, 0);
        assert_eq!(attention.deliveries.last_failed_at, None);
        assert_eq!(attention.baseline.changes, 0);
        assert_eq!(attention.baseline.last_change_at, None);
        assert!(attention.maintenance_active.is_empty());

        let empty_items: Dashboard = serde_json::from_str(
            r#"{"attention":{"items":null,"integrity":{},"deliveries":{},"baseline":{},"maintenance_active":[]}}"#,
        )
        .unwrap();
        let attention = empty_items.attention.unwrap();
        assert!(attention.items.is_empty());
        assert!(attention.integrity.instances.is_empty());
        assert_eq!(attention.deliveries.failed, 0);
        assert_eq!(attention.baseline.changes, 0);
        assert!(attention.maintenance_active.is_empty());
    }

    #[test]
    fn dashboard_delta_formats_arrow_sign_and_percentage() {
        let up = dashboard_delta(120, Some(100));
        assert_eq!(up.trend, DeltaTrend::Up);
        assert_eq!(up.change, 20);
        assert_eq!(up.percent, Some(20));
        assert_eq!(up.label(), "↑ +20 %");

        let down = dashboard_delta(80, Some(100));
        assert_eq!(down.trend, DeltaTrend::Down);
        assert_eq!(down.change, -20);
        assert_eq!(down.percent, Some(-20));
        assert_eq!(down.label(), "↓ -20 %");

        let flat = dashboard_delta(100, Some(100));
        assert_eq!(flat.trend, DeltaTrend::Flat);
        assert_eq!(flat.label(), "→ 0 %");

        let rounded = dashboard_delta(1, Some(3));
        assert_eq!(rounded.percent, Some(-67));
        assert_eq!(rounded.label(), "↓ -67 %");
    }

    #[test]
    fn dashboard_delta_is_neutral_without_previous_or_base() {
        let none = dashboard_delta(10, None);
        assert_eq!(none.trend, DeltaTrend::NoPrevious);
        assert_eq!(none.percent, None);
        assert_eq!(none.label(), "→ sin comparación");

        let zero = dashboard_delta(10, Some(0));
        assert_eq!(zero.trend, DeltaTrend::NoBase);
        assert_eq!(zero.percent, None);
        assert_eq!(zero.change, 10);
        assert_eq!(zero.label(), "→ sin base");

        let negative = dashboard_delta(10, Some(-5));
        assert_eq!(negative.trend, DeltaTrend::NoBase);
    }

    #[test]
    fn dashboard_breakdown_clicks_map_to_audit_filters() {
        let d = sample();
        let window = Some((d.range.from.clone(), d.range.to.clone()));

        let database = dashboard_filters(
            &DashboardTarget::Database {
                instance_id: "sql-02".to_string(),
                database_name: "Billing".to_string(),
            },
            &d.range,
            Some("sql-01"),
        );
        assert_eq!(database.instance.as_deref(), Some("sql-02"));
        assert_eq!(database.database.as_deref(), Some("Billing"));
        assert_eq!(database.window, window);

        let object = dashboard_filters(
            &DashboardTarget::Object("dbo.Clientes".to_string()),
            &d.range,
            Some("sql-01"),
        );
        assert_eq!(object.instance.as_deref(), Some("sql-01"));
        assert_eq!(object.object.as_deref(), Some("dbo.Clientes"));
        assert_eq!(object.window, window);
    }

    #[test]
    fn dashboard_clicks_map_to_audit_filters() {
        let d = sample();
        let window = Some((d.range.from.clone(), d.range.to.clone()));

        let bucket = dashboard_filters(
            &DashboardTarget::Bucket {
                t: "2026-03-04T16:00:00Z".to_string(),
                end: String::new(),
            },
            &d.range,
            Some("sql-01"),
        );
        assert_eq!(
            bucket.window,
            Some((
                "2026-03-04T16:00:00Z".to_string(),
                "2026-03-04T17:00:00Z".to_string()
            ))
        );
        assert_eq!(bucket.instance.as_deref(), Some("sql-01"));

        let failed = dashboard_filters(&DashboardTarget::Failed, &d.range, None);
        assert_eq!(failed.success, Some(false));
        assert_eq!(failed.category, None);
        assert_eq!(failed.window, window);

        let logins = dashboard_filters(&DashboardTarget::FailedLogins, &d.range, None);
        assert_eq!(logins.category.as_deref(), Some("login"));
        assert_eq!(logins.success, Some(false));

        let ddl = dashboard_filters(&DashboardTarget::Ddl, &d.range, None);
        assert_eq!(ddl.category.as_deref(), Some("ddl"));
        assert_eq!(ddl.success, None);

        let principal = dashboard_filters(
            &DashboardTarget::Principal("sa".to_string()),
            &d.range,
            None,
        );
        assert_eq!(principal.q, "sa");
        assert_eq!(principal.category.as_deref(), Some("login"));
        assert_eq!(principal.success, Some(false));
        assert_eq!(principal.window, window);

        let instance = dashboard_filters(
            &DashboardTarget::Instance("sql-02".to_string()),
            &d.range,
            None,
        );
        assert_eq!(instance.instance.as_deref(), Some("sql-02"));
        assert_eq!(instance.window, None);

        let change = dashboard_filters(
            &DashboardTarget::Change(Box::new(d.recent_changes[0].clone())),
            &d.range,
            None,
        );
        assert_eq!(change.instance.as_deref(), Some("sql-01"));
        assert_eq!(change.category.as_deref(), Some("ddl"));
        assert_eq!(
            change.window,
            Some((
                "2026-03-05T14:30:09Z".to_string(),
                "2026-03-05T14:30:11Z".to_string()
            ))
        );
    }

    #[test]
    fn custom_window_overrides_the_preset_in_request_paths() {
        let filters = Filters {
            window: Some((
                "2026-03-04T16:00:00Z".to_string(),
                "2026-03-04T17:00:00Z".to_string(),
            )),
            range: RangePreset::Last1h,
            ..Filters::default()
        };
        let path = events_path(&filters, Utc::now(), 0);
        assert!(path.contains("from=2026-03-04T16%3A00%3A00Z"), "{path}");
        assert!(path.contains("to=2026-03-04T17%3A00%3A00Z"), "{path}");
        assert!(!filters.is_empty());
    }
}

#[cfg(test)]
mod table_tracking_api_tests {
    use super::*;

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2024-03-04T05:06:07Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn inventory_and_followed_paths_encode_parameters() {
        assert_eq!(inventory_databases_path(), "/api/inventories/databases");
        assert_eq!(
            inventory_tables_path("sql 01", "Sales DB"),
            "/api/inventories/tables?instance_id=sql%2001&database_name=Sales%20DB"
        );
        assert_eq!(
            delete_followed_table_path("sql 01", "Sales DB", "dbo", "Clientes tabla"),
            "/api/followed-tables?instance_id=sql%2001&database_name=Sales%20DB&schema_name=dbo&table_name=Clientes%20tabla"
        );
        assert_eq!(followed_tables_path(), "/api/followed-tables");
        assert_eq!(FOLLOWED_TABLES_PATH, "/api/followed-tables");
    }

    #[test]
    fn table_summary_path_ranges_and_cycle_match_the_contract() {
        assert_eq!(
            TableRange::ALL.map(TableRange::key),
            ["1h", "24h", "7d", "30d", "all"]
        );
        assert_eq!(
            TableRange::ALL.map(TableRange::label),
            ["1h", "24h", "7d", "30d", "Todo"]
        );
        assert_eq!(TableRange::default(), TableRange::Last24h);
        assert_eq!(TableRange::Last30d.next(), TableRange::All);
        assert_eq!(TableRange::All.next(), TableRange::Last1h);
        let mut range = TableRange::default();
        for _ in 0..TableRange::ALL.len() {
            range = range.next();
        }
        assert_eq!(range, TableRange::default());
        assert_eq!(
            table_summary_path("sql 01", "Sales DB", "dbo", "Clientes tabla", TableRange::All),
            "/api/followed-tables/summary?instance_id=sql%2001&database_name=Sales%20DB&schema_name=dbo&table_name=Clientes%20tabla&range=all"
        );
        assert_eq!(
            table_summary_path("sql-01", "Sales", "dbo", "Clientes", TableRange::Last1h),
            "/api/followed-tables/summary?instance_id=sql-01&database_name=Sales&schema_name=dbo&table_name=Clientes&range=1h"
        );
    }

    #[test]
    fn agents_keep_why_their_update_waits() {
        let agent = |extra: &str| -> Agent {
            serde_json::from_str(&format!(
                r#"{{"id":"1","instance_id":"a","version":"1","status":"","online":true{extra}}}"#
            ))
            .unwrap()
        };
        assert_eq!(
            agent(r#","update_blocked":"not_a_service""#).update_blocked,
            "not_a_service"
        );
        assert_eq!(agent("").update_blocked, "");
        assert_eq!(agent(r#","update_blocked":null"#).update_blocked, "");
    }

    #[test]
    fn inventory_databases_keep_the_state_and_report_time() {
        let response: InventoryDatabasesResponse = serde_json::from_str(
            r#"{"items":[{"instance_id":"a","database_name":"hr","tables":0,"columns":0,
                "updated_at":"","status":"no_permission","reported_at":"2026-05-01T10:00:00Z"},
                {"instance_id":"a","database_name":"old","status":null,"reported_at":null}]}"#,
        )
        .unwrap();
        assert_eq!(response.items[0].status, "no_permission");
        assert_eq!(
            response.items[0].reported_at.as_deref(),
            Some("2026-05-01T10:00:00Z")
        );
        assert_eq!(response.items[1].status, "");
        assert_eq!(response.items[1].reported_at, None);
    }

    #[test]
    fn inventory_databases_payload_tolerates_nulls_and_empty_arrays() {
        let response: InventoryDatabasesResponse = serde_json::from_str(
            r#"{"items":[{"instance_id":"sql-01","database_name":"Sales","tables":3,"columns":9,"updated_at":"2026-03-05T14:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(response.items.len(), 1);
        assert_eq!(response.items[0].tables, 3);
        assert_eq!(response.items[0].columns, 9);
        assert_eq!(response.items[0].updated_at, "2026-03-05T14:00:00Z");

        let empty: InventoryDatabasesResponse = serde_json::from_str(r#"{"items":[]}"#).unwrap();
        assert!(empty.items.is_empty());
        let null_items: InventoryDatabasesResponse =
            serde_json::from_str(r#"{"items":null}"#).unwrap();
        assert!(null_items.items.is_empty());
        let null_fields: InventoryDatabase = serde_json::from_str(
            r#"{"instance_id":null,"database_name":"Sales","tables":null,"columns":null,"updated_at":null}"#,
        )
        .unwrap();
        assert_eq!(null_fields.instance_id, "");
        assert_eq!(null_fields.tables, 0);
        assert_eq!(null_fields.columns, 0);
        assert_eq!(null_fields.updated_at, "");
    }

    #[test]
    fn inventory_tables_payload_parses_columns_followed_and_nulls() {
        let response: InventoryTablesResponse = serde_json::from_str(
            r#"{
                "items": [
                    {
                        "schema_name": "dbo",
                        "table_name": "Clientes",
                        "columns": [
                            {"name":"id","ordinal":1,"data_type":"int","nullable":false,"is_computed":false,
                             "sensitivity_label":"","sensitivity_information_type":"","sensitivity_rank":""},
                            {"name":"email","ordinal":2,"data_type":"nvarchar","nullable":true,"is_computed":true,
                             "sensitivity_label":"Alto","sensitivity_information_type":"Contacto","sensitivity_rank":"3"}
                        ],
                        "followed": {
                            "actions": ["DELETE", "SELECT"],
                            "label": "CRM",
                            "updated_at": "2026-03-05T14:00:00Z",
                            "status": "covered",
                            "last_event_at": "2026-03-05T14:30:00Z",
                            "events_since_followed": 4
                        }
                    },
                    {"schema_name":"dbo","table_name":"Pedidos","columns":[],"followed":null}
                ],
                "total": 2
            }"#,
        )
        .unwrap();
        assert_eq!(response.total, 2);
        assert_eq!(response.items.len(), 2);
        let first = &response.items[0];
        assert_eq!(first.columns.len(), 2);
        assert_eq!(first.columns[1].name, "email");
        assert!(first.columns[1].nullable);
        assert!(first.columns[1].is_computed);
        assert_eq!(first.columns[1].sensitivity_label, "Alto");
        assert_eq!(first.columns[1].sensitivity_information_type, "Contacto");
        assert_eq!(first.columns[1].sensitivity_rank, "3");
        let followed = first.followed.as_ref().unwrap();
        assert_eq!(followed.object_type, "table");
        assert_eq!(followed.actions, ["DELETE", "SELECT"]);
        assert_eq!(followed.label, "CRM");
        assert_eq!(followed.status, "covered");
        assert_eq!(
            followed.last_event_at.as_deref(),
            Some("2026-03-05T14:30:00Z")
        );
        assert_eq!(followed.events_since_followed, 4);
        assert!(response.items[1].followed.is_none());
        assert!(response.items[1].columns.is_empty());

        let null_items: InventoryTablesResponse =
            serde_json::from_str(r#"{"items":null}"#).unwrap();
        assert!(null_items.items.is_empty());
        assert_eq!(null_items.total, 0);
        let tolerant: InventoryTable = serde_json::from_str(
            r#"{"schema_name":"dbo","table_name":"T","columns":null,
                "followed":{"actions":null,"label":null,"status":null,"last_event_at":null}}"#,
        )
        .unwrap();
        assert!(tolerant.columns.is_empty());
        let followed = tolerant.followed.as_ref().unwrap();
        assert_eq!(followed.object_type, "table");
        assert!(followed.actions.is_empty());
        assert_eq!(followed.label, "");
        assert_eq!(followed.status, "");
        assert_eq!(followed.last_event_at, None);
        assert_eq!(followed.events_since_followed, 0);
        let null_column: InventoryColumn = serde_json::from_str(
            r#"{"name":"x","nullable":null,"is_computed":null,"sensitivity_label":null}"#,
        )
        .unwrap();
        assert!(!null_column.nullable);
        assert!(!null_column.is_computed);
        assert_eq!(null_column.sensitivity_label, "");
    }

    #[test]
    fn table_summary_payload_parses_null_and_empty_lists() {
        let summary: TableSummary = serde_json::from_str(
            r#"{
                "range":"24h",
                "events":7,
                "last_event_at":"2026-03-05T14:30:00Z",
                "by_action":[{"action":"SELECT","count":5},{"action":"UPDATE","count":2}],
                "by_principal":[{"principal":"sa","count":7}]
            }"#,
        )
        .unwrap();
        assert_eq!(summary.range, "24h");
        assert_eq!(summary.events, 7);
        assert_eq!(
            summary.last_event_at.as_deref(),
            Some("2026-03-05T14:30:00Z")
        );
        assert_eq!(summary.by_action.len(), 2);
        assert_eq!(summary.by_action[0].action, "SELECT");
        assert_eq!(summary.by_action[0].count, 5);
        assert_eq!(summary.by_principal[0].principal, "sa");
        assert_eq!(summary.by_principal[0].count, 7);

        let nulls: TableSummary = serde_json::from_str(
            r#"{"range":null,"events":0,"last_event_at":null,"by_action":null,"by_principal":[]}"#,
        )
        .unwrap();
        assert_eq!(nulls.range, "");
        assert_eq!(nulls.events, 0);
        assert_eq!(nulls.last_event_at, None);
        assert!(nulls.by_action.is_empty());
        assert!(nulls.by_principal.is_empty());
    }

    #[test]
    fn followed_bodies_send_object_type_without_actions_and_cap_label_runes() {
        let body = followed_table_body("sql-01", "Sales", "dbo", "Clientes", "  CRM  ").unwrap();
        assert_eq!(
            body,
            json!({
                "instance_id": "sql-01",
                "database_name": "Sales",
                "schema_name": "dbo",
                "table_name": "Clientes",
                "object_type": "table",
                "label": "CRM",
            })
        );
        assert!(!body.as_object().unwrap().contains_key("actions"));

        let procedure =
            followed_procedure_body("sql-01", "Sales", " dbo ", " sp_ActualizaVentas ").unwrap();
        assert_eq!(
            procedure,
            json!({
                "instance_id": "sql-01",
                "database_name": "Sales",
                "schema_name": "dbo",
                "table_name": "sp_ActualizaVentas",
                "object_type": "procedure",
            })
        );
        assert!(!procedure.as_object().unwrap().contains_key("actions"));
        assert!(!procedure.as_object().unwrap().contains_key("label"));

        assert!(
            followed_object_body("sql-01", "Sales", "dbo", "X", "bogus", "")
                .unwrap_err()
                .contains("table o procedure")
        );
        let exactly_64 = "ñ".repeat(64);
        assert!(followed_table_body("sql-01", "Sales", "dbo", "Clientes", &exactly_64).is_ok());
        let too_long = "ñ".repeat(65);
        assert_eq!(
            followed_table_body("sql-01", "Sales", "dbo", "Clientes", &too_long).unwrap_err(),
            "La etiqueta debe tener como máximo 64 caracteres"
        );

        assert!(followed_procedure_body("sql-01", "Sales", "", "sp_X")
            .unwrap_err()
            .contains("esquema"));
        assert!(followed_procedure_body("sql-01", "Sales", "dbo", "  ")
            .unwrap_err()
            .contains("procedimiento"));
        let long = "x".repeat(129);
        assert!(followed_procedure_body("sql-01", "Sales", "dbo", &long)
            .unwrap_err()
            .contains("128"));
        assert!(followed_procedure_body("sql-01", "Sales", "dbo", "sp]X")
            .unwrap_err()
            .contains("]"));
        assert!(followed_procedure_body("sql-01", "Sales", "dbo", "sp\nX")
            .unwrap_err()
            .contains("control"));
    }

    #[test]
    fn followed_objects_payload_defaults_object_type_to_table() {
        let response: FollowedObjectsResponse = serde_json::from_str(
            r#"{"items":[
                {"instance_id":"sql-01","database_name":"Sales","schema_name":"dbo","table_name":"Clientes",
                 "label":"CRM","status":"pending","events_since_followed":0},
                {"instance_id":"sql-01","database_name":"Sales","schema_name":"dbo","table_name":"sp_X",
                 "object_type":"procedure","status":"covered","last_event_at":"2026-03-05T14:30:00Z",
                 "events_since_followed":3},
                {"instance_id":"sql-01","database_name":"Sales","schema_name":"dbo","table_name":"T1",
                 "object_type":null},
                {"instance_id":"sql-01","database_name":"Sales","schema_name":"dbo","table_name":"T2",
                 "object_type":""}
            ]}"#,
        )
        .unwrap();
        assert_eq!(response.items.len(), 4);
        assert_eq!(response.items[0].object_type, "table");
        assert!(!response.items[0].is_procedure());
        assert_eq!(response.items[1].object_type, "procedure");
        assert!(response.items[1].is_procedure());
        assert_eq!(response.items[1].events_since_followed, 3);
        assert_eq!(response.items[2].object_type, "table");
        assert_eq!(response.items[3].object_type, "table");
        let empty: FollowedObjectsResponse = serde_json::from_str(r#"{"items":null}"#).unwrap();
        assert!(empty.items.is_empty());
    }

    #[test]
    fn events_path_carries_the_object_filter_but_overview_does_not() {
        let mut filters = Filters::cleared();
        filters.object = Some("dbo.Clientes".to_string());
        assert!(!filters.is_empty());
        assert_eq!(
            events_path(&filters, Utc::now(), 0),
            "/api/events?object=dbo.Clientes&grouped=1&limit=200&offset=0"
        );
        assert_eq!(overview_path(&filters, Utc::now()), "/api/overview");

        let mut scoped = Filters::cleared();
        scoped.instance = Some("sql-01".to_string());
        scoped.database = Some("Sales".to_string());
        scoped.object = Some("dbo.Clientes".to_string());
        scoped.category = Some("dml".to_string());
        let path = events_path_for_bounds(&scoped, None, None, 200);
        assert_eq!(
            path,
            "/api/events?instance=sql-01&database=Sales&object=dbo.Clientes&category=dml&grouped=1&limit=200&offset=200"
        );
    }

    #[test]
    fn events_path_supports_action_and_custom_limit() {
        let filters = Filters {
            instance: Some("sql-01".into()),
            database: Some("Sales".into()),
            object: Some("dbo.sp_X".into()),
            action: Some("EXECUTE".into()),
            limit: Some(500),
            ..Filters::default()
        };
        assert!(!filters.is_empty());
        let path = events_path_for_bounds(&filters, None, None, 0);
        assert!(path.contains("action=EXECUTE"), "{path}");
        assert!(path.contains("grouped=1"), "{path}");
        assert!(path.contains("limit=500"), "{path}");
        assert!(path.contains("offset=0"), "{path}");

        let defaulted = Filters {
            action: Some("ALTER_TABLE".into()),
            ..Filters::default()
        };
        let path = events_path_for_bounds(&defaulted, None, None, 0);
        assert!(path.contains("action=ALTER_TABLE"), "{path}");
        assert!(path.contains("grouped=1"), "{path}");
        assert!(path.contains("limit=200"), "{path}");
    }

    #[test]
    fn events_path_carries_the_label_filter_trimmed_and_encoded_only_when_filled() {
        let mut filters = Filters::cleared();
        filters.label = Some("  Datos Personales/ñ  ".to_string());
        assert!(!filters.is_empty());
        assert_eq!(
            events_path(&filters, fixed_now(), 0),
            "/api/events?label=Datos%20Personales%2F%C3%B1&grouped=1&limit=200&offset=0"
        );

        filters.label = Some("   ".to_string());
        assert!(filters.is_empty(), "a blank label is not an active filter");
        assert_eq!(
            events_path(&filters, fixed_now(), 0),
            "/api/events?grouped=1&limit=200&offset=0"
        );

        filters.label = None;
        assert_eq!(
            events_path(&filters, fixed_now(), 0),
            "/api/events?grouped=1&limit=200&offset=0"
        );
        assert_eq!(Filters::cleared().label, None);
    }

    #[test]
    fn events_path_combines_label_with_instance_database_object_and_range() {
        let mut filters = Filters::cleared();
        filters.instance = Some("sql-01".to_string());
        filters.database = Some("Sales".to_string());
        filters.object = Some("dbo.Clientes".to_string());
        filters.label = Some("  PII & confidencial  ".to_string());
        filters.range = RangePreset::Last1h;
        let now = fixed_now();
        assert_eq!(
            events_path(&filters, now, 0),
            "/api/events?instance=sql-01&database=Sales&object=dbo.Clientes&label=PII%20%26%20confidencial&grouped=1&from=2024-03-04T04%3A06%3A07Z&limit=200&offset=0"
        );
        assert_eq!(
            events_path_for_bounds(
                &filters,
                Some("2024-01-02T03:04:05Z"),
                Some("2024-01-02T04:05:06Z"),
                200
            ),
            "/api/events?instance=sql-01&database=Sales&object=dbo.Clientes&label=PII%20%26%20confidencial&grouped=1&from=2024-01-02T03%3A04%3A05Z&to=2024-01-02T04%3A05%3A06Z&limit=200&offset=200"
        );
        assert_eq!(
            overview_path(&filters, now),
            "/api/overview?instance=sql-01&database=Sales&from=2024-03-04T04%3A06%3A07Z"
        );
    }
    #[test]
    fn update_status_parses_last_apply_and_shows_only_a_failed_one() {
        let failed: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.19","latest_version":"0.1.20","update_available":true,"checked_at":"","error":"","last_apply":{"result":"failed","at":"2026-12-18T14:55:57Z","error":"cannot copy a to b: os error 32"}}"#,
        )
        .unwrap();
        let last = failed.last_apply.as_ref().unwrap();
        assert_eq!(last.result, "failed");
        assert_eq!(last.at, "2026-12-18T14:55:57Z");
        assert_eq!(
            failed.failed_apply_line().as_deref(),
            Some("última instalación falló: cannot copy a to b: os error 32")
        );

        let ok: UpdateStatus =
            serde_json::from_str(r#"{"last_apply":{"result":"ok","at":"2026-12-18T14:55:57Z"}}"#)
                .unwrap();
        assert_eq!(ok.last_apply.as_ref().unwrap().result, "ok");
        assert_eq!(ok.failed_apply_line(), None);

        let reasonless: UpdateStatus =
            serde_json::from_str(r#"{"last_apply":{"result":"failed","error":null}}"#).unwrap();
        assert_eq!(
            reasonless.failed_apply_line().as_deref(),
            Some("última instalación falló")
        );

        let none: UpdateStatus = serde_json::from_str("{}").unwrap();
        assert_eq!(none.last_apply, None);
        assert_eq!(none.failed_apply_line(), None);
    }
}

#[cfg(test)]
mod incident_detail_tests {
    use super::*;

    const DETAIL: &str = r#"{
        "id":"inc 1","rule_id":"r1","rule_name":"Burst","group_key":"EXAMPLE\\x|172.16.1.9",
        "status":"ack","event_count":7,"opened_at":"2026-03-05T10:00:00Z",
        "last_event_at":"2026-03-05T10:20:00Z","closed_at":null,
        "rule":{"name":"Burst","filter":{"category":"login","action":"LOGIN_FAILED"},
                "group_by":["principal","client_host"],"threshold":5,"window_seconds":600,
                "silence_minutes":30,"notify_channel":"email"},
        "group":{"principal":"EXAMPLE\\x","client_host":"172.16.1.9"},
        "range":{"from":"2026-03-05T09:50:00Z","to":"2026-03-05T10:20:00Z"},
        "notified_at":"2026-03-05T10:01:00Z",
        "acknowledged_at":"2026-03-05T10:05:00Z","resolved_at":null,
        "distinct_statements":4,
        "activity":[{"type":"opened","by":"sistema","at":"2026-03-05T10:00:00Z"},
                    {"type":"acknowledged","by":null,"at":"2026-03-05T10:05:00Z"}],
        "notes":[{"id":"n1","author":"ana","text":"revisando","created_at":"2026-03-05T10:06:00Z"}]
    }"#;

    #[test]
    fn detail_parses_incident_rule_group_range_activity_and_notes() {
        let detail = parse_incident_detail(DETAIL.as_bytes()).unwrap();
        assert_eq!(detail.incident.id, "inc 1");
        assert_eq!(detail.incident.status, "ack");
        assert_eq!(detail.incident.event_count, 7);
        assert_eq!(detail.rule.threshold, 5);
        assert_eq!(detail.rule.window_seconds, 600);
        assert_eq!(detail.rule.silence_minutes, 30);
        assert_eq!(detail.rule.notify_channel, "email");
        assert_eq!(detail.rule.group_by, ["principal", "client_host"]);
        assert_eq!(
            detail.rule.filter.plain_text("category").as_deref(),
            Some("login")
        );
        assert_eq!(detail.group["principal"], "EXAMPLE\\x");
        assert_eq!(detail.range.from, "2026-03-05T09:50:00Z");
        assert_eq!(detail.notified_at.as_deref(), Some("2026-03-05T10:01:00Z"));
        assert_eq!(detail.activity.len(), 2);
        assert_eq!(detail.activity[1].kind, "acknowledged");
        assert_eq!(detail.activity[1].by, None);
        assert_eq!(detail.activity[0].by.as_deref(), Some("sistema"));
        assert_eq!(detail.notes[0].author, "ana");
        assert_eq!(detail.notes[0].text, "revisando");
        assert_eq!(detail.distinct_statements, 4);
        assert_eq!(
            detail.acknowledged_at.as_deref(),
            Some("2026-03-05T10:05:00Z")
        );
        assert_eq!(detail.resolved_at, None);
    }

    #[test]
    fn detail_tolerates_null_collections_and_rejects_garbage() {
        let detail = parse_incident_detail(
            br#"{"id":"i","group":null,"activity":null,"notes":null,"changes":null,"rule":{"group_by":null}}"#,
        )
        .unwrap();
        assert!(detail.group.is_empty());
        assert!(detail.activity.is_empty());
        assert!(detail.notes.is_empty());
        assert!(detail.changes.is_empty());
        assert!(detail.rule.group_by.is_empty());
        let err = parse_incident_detail(b"nope").unwrap_err();
        assert!(err.contains("detalle de incidencia"), "{err}");
    }

    #[test]
    fn detail_parses_baseline_changes_with_null_before_after_and_rollback() {
        let detail = parse_incident_detail(
            br#"{
                "id":"inc-b","rule_id":"r1","rule_name":"Baseline changes",
                "status":"open","event_count":3,"opened_at":"2026-03-05T10:00:00Z",
                "rule":{"name":"Baseline changes","filter":{},
                        "group_by":["instance_id"],"threshold":1,"window_seconds":3600},
                "group":{"instance_id":"srv1"},
                "changes":[
                    {"id":10,"detected_at":"2026-03-05T10:00:00Z","section":"server_config",
                     "database_name":"","key":"xp_cmdshell",
                     "before":"{\"value\":0,\"value_in_use\":0,\"is_dynamic\":true,\"is_advanced\":true}",
                     "after":"{\"value\":1,\"value_in_use\":1,\"is_dynamic\":true,\"is_advanced\":true}",
                     "rollback":"EXEC sp_configure N'show advanced options', 1; RECONFIGURE; EXEC sp_configure N'xp_cmdshell', 0; RECONFIGURE;"},
                    {"id":11,"detected_at":"2026-03-05T10:01:00Z","section":"databases",
                     "database_name":"Ventas","key":"trustworthy","before":null,"after":"{\"trustworthy\":true}",
                     "rollback":"ALTER DATABASE [Ventas] SET TRUSTWORTHY OFF;"},
                    {"id":12,"detected_at":"2026-03-05T10:02:00Z","section":"server_roles",
                     "database_name":"","key":"[\"sysadmin\",\"ana\"]","before":"{\"role\":\"sysadmin\",\"member\":\"ana\"}",
                     "after":null,"rollback":null}
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(detail.changes.len(), 3);
        let first = &detail.changes[0];
        assert_eq!(first.id, 10);
        assert_eq!(first.section, "server_config");
        assert_eq!(first.database_name, "");
        assert_eq!(first.key, "xp_cmdshell");
        assert!(first.before.as_deref().unwrap().contains("\"value\":0"));
        assert!(first.after.as_deref().unwrap().contains("\"value\":1"));
        assert!(first.rollback.as_deref().unwrap().contains("sp_configure"));
        assert_eq!(detail.changes[1].before, None);
        assert_eq!(detail.changes[1].database_name, "Ventas");
        assert_eq!(detail.changes[2].after, None);
        assert_eq!(detail.changes[2].rollback, None);
        let legacy = parse_incident_detail(br#"{"id":"i"}"#).unwrap();
        assert!(legacy.changes.is_empty());
    }

    #[test]
    fn breakdown_parses_tops_and_series() {
        let breakdown = parse_incident_breakdown(
            br#"{"range":{"from":"a","to":"b"},"total":9,"distinct_statements":6,
                "tops":{"actions":[{"value":"LOGIN_FAILED","count":9}],"objects":null,
                        "databases":[],"client_hosts":[{"value":"h","count":4}],"principals":[]},
                "series":{"bucket_seconds":60,"threshold":5,
                          "points":[{"at":"2026-03-05T10:00:00Z","count":2},{"at":"2026-03-05T10:01:00Z","count":7}]}}"#,
        )
        .unwrap();
        assert_eq!(breakdown.total, 9);
        assert_eq!(breakdown.distinct_statements, 6);
        assert_eq!(breakdown.tops.actions[0].value, "LOGIN_FAILED");
        assert_eq!(breakdown.tops.client_hosts[0].count, 4);
        assert!(breakdown.tops.objects.is_empty());
        assert_eq!(breakdown.series.bucket_seconds, 60);
        assert_eq!(breakdown.series.threshold, 5);
        assert_eq!(breakdown.series.points.len(), 2);
        assert_eq!(breakdown.series.points[1].count, 7);
        let err = parse_incident_breakdown(b"nope").unwrap_err();
        assert!(err.contains("desglose"), "{err}");
    }

    #[test]
    fn related_events_page_parses_like_the_audit_log() {
        let page =
            parse_incident_events(br#"{"items":[],"total":120,"limit":50,"offset":50}"#).unwrap();
        assert_eq!(page.total, 120);
        assert!(page.items.is_empty());
        let err = parse_incident_events(b"x").unwrap_err();
        assert!(err.contains("eventos relacionados"), "{err}");
    }

    #[test]
    fn incident_paths_encode_the_id_and_page() {
        assert_eq!(incident_detail_path("a b/c"), "/api/incidents/a%20b%2Fc");
        assert_eq!(incident_breakdown_path("i1"), "/api/incidents/i1/breakdown");
        assert_eq!(incident_notes_path("i1"), "/api/incidents/i1/notes");
        assert_eq!(
            incident_events_path("i1", 100, false),
            "/api/incidents/i1/events?limit=50&offset=100"
        );
        assert_eq!(
            incident_events_path("i1", 100, true),
            "/api/incidents/i1/events?format=csv"
        );
    }

    #[test]
    fn note_validation_trims_and_enforces_one_to_2000_characters() {
        assert_eq!(validate_incident_note("  hola \n").unwrap(), "hola");
        assert_eq!(
            validate_incident_note("   ").unwrap_err(),
            "La nota no puede estar vacía"
        );
        let max = "é".repeat(MAX_INCIDENT_NOTE_CHARS);
        assert_eq!(validate_incident_note(&max).unwrap().chars().count(), 2000);
        let err = validate_incident_note(&format!("{max}x")).unwrap_err();
        assert_eq!(err, "La nota no puede superar 2000 caracteres");
    }

    #[test]
    fn events_path_carries_exact_principal_and_client_host() {
        let filters = Filters {
            principal: Some("EXAMPLE\\x".into()),
            client_host: Some("172.16.1.9".into()),
            ..Filters::default()
        };
        let path = events_path(&filters, Utc::now(), 0);
        assert!(path.contains("principal=EXAMPLE%5Cx"), "{path}");
        assert!(path.contains("client_host=172.16.1.9"), "{path}");
        assert!(!filters.is_empty());
        let plain = events_path(&Filters::default(), Utc::now(), 0);
        assert!(!plain.contains("principal") && !plain.contains("client_host"));
    }
}

#[cfg(test)]
mod update_check_tests {
    use super::*;
    use std::io::{Read, Write};

    /// Serves one canned answer per connection and returns each request line.
    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    #[test]
    fn agent_orders_are_read_and_an_older_server_hides_them() {
        let (base, seen) = serve(vec![
            (
                200,
                r#"{"agent_id":"a 1","started_at":null,"actions":{"restart":{"available":false,"code":"agent_offline","message":"m"},"read_inventory":{"available":true,"code":"","message":""}},"manual_commands":[{"os":"linux","command":"sudo x"}],"orders":[{"id":"1","action":"restart","state":"done","requested_by":"ana","requested_at":"2026-05-01T10:00:00Z","agent_started_at":"2026-05-01T10:00:40Z","received_at":null}]}"#,
            ),
            (404, r#"{"error":"not found"}"#),
        ]);
        let tls = TlsConfig::default();
        let orders = fetch_agent_orders(&base, "tok", &tls, "a 1")
            .ok()
            .flatten()
            .expect("orders");
        assert_eq!(orders.actions.restart.code, "agent_offline");
        assert!(orders.actions.read_inventory.available);
        assert_eq!(orders.manual_commands[0].command, "sudo x");
        assert_eq!(orders.orders[0].requested_by, "ana");
        assert!(matches!(
            fetch_agent_orders(&base, "tok", &tls, "a 1"),
            Ok(None)
        ));
        let requests = seen.join().unwrap();
        assert!(requests[0].starts_with("GET /api/agents/a%201/orders "));
    }

    #[test]
    fn agent_order_is_posted_and_a_refusal_keeps_its_code() {
        let (base, seen) = serve(vec![
            (202, r#"{"id":"9","action":"restart","state":"requested"}"#),
            (429, r#"{"error":"too soon","code":"restart_too_soon"}"#),
        ]);
        let tls = TlsConfig::default();
        let order = request_agent_order(&base, "tok", &tls, "a1", "restart")
            .ok()
            .expect("accepted");
        assert_eq!(order.state, "requested");
        let refused = request_agent_order(&base, "tok", &tls, "a1", "restart").err();
        assert_eq!(
            refused.and_then(|refusal| refusal.error.code).as_deref(),
            Some("restart_too_soon")
        );
        let requests = seen.join().unwrap();
        assert!(requests[0].starts_with("POST /api/agents/a1/orders "));
        assert!(requests[0].contains(r#"{"action":"restart"}"#));
    }

    #[test]
    fn a_structured_restart_blocker_is_read_from_actions_and_refusals() {
        let (base, _seen) = serve(vec![
            (
                200,
                r#"{"agent_id":"a1","actions":{"restart":{"available":false,"code":"restart_not_supported","message":"m","restart_blocker":"recovery_unverified"},"read_inventory":{"available":true,"code":"","message":""}},"manual_commands":[],"orders":[]}"#,
            ),
            (
                409,
                r#"{"error":"the agent could not verify that its service manager would start it again","code":"restart_not_supported","restart_blocker":"recovery_unverified"}"#,
            ),
            (
                409,
                r#"{"error":"the agent does not run as a service","code":"restart_not_supported"}"#,
            ),
        ]);
        let tls = TlsConfig::default();
        let orders = fetch_agent_orders(&base, "tok", &tls, "a1")
            .ok()
            .flatten()
            .expect("orders");
        assert_eq!(
            orders.actions.restart.restart_blocker.as_deref(),
            Some("recovery_unverified")
        );
        assert!(orders.actions.read_inventory.restart_blocker.is_none());
        let refused = request_agent_order(&base, "tok", &tls, "a1", "restart")
            .err()
            .expect("refused");
        assert_eq!(
            refused.error.code.as_deref(),
            Some("restart_not_supported")
        );
        assert_eq!(refused.restart_blocker.as_deref(), Some("recovery_unverified"));
        let legacy = request_agent_order(&base, "tok", &tls, "a1", "restart")
            .err()
            .expect("refused");
        assert_eq!(legacy.restart_blocker, None);
        assert_eq!(legacy.error.code.as_deref(), Some("restart_not_supported"));
    }

    fn serve_with<F>(
        answers: Vec<(u16, &'static str)>,
        format: F,
    ) -> (String, std::thread::JoinHandle<Vec<String>>)
    where
        F: Fn(&str) -> String + Send + 'static,
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut lines = Vec::new();
            for (code, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                // The whole request, body included: closing with unread
                // bytes resets the connection.
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                lines.push(format(&text));
                let response = format!(
                    "HTTP/1.1 {code} X
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            lines
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    fn serve(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        serve_with(answers, |text| {
            let mut line = text.lines().next().unwrap_or("").to_string();
            // The orders test also checks what was sent.
            if let Some((_, body)) = text
                .split_once("\r\n\r\n")
                .filter(|_| line.contains("/orders "))
            {
                line = format!("{line} {body}");
            }
            line
        })
    }

    const FRESH: &str = r#"{"current_version":"0.1.29","latest_version":"0.1.30","update_available":true,"checked_at":"2026-12-22T20:05:00Z","error":""}"#;

    #[test]
    fn check_posts_and_returns_the_fresh_status() {
        let (base, server) = serve_with(vec![(200, FRESH)], str::to_string);
        let status = check_update_status(&base, "tok", &TlsConfig::default()).unwrap();
        assert_eq!(status.latest_version, "0.1.30");
        assert_eq!(status.checked_at, "2026-12-22T20:05:00Z");
        assert_eq!(UPDATE_CHECK_PATH, "/api/update/check");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert!(
            request.starts_with("POST /api/update/check HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request
                .split_once("\r\n\r\n")
                .is_some_and(|(head, body)| head
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("content-length: 0"))
                    && body.is_empty()),
            "{request}"
        );
    }

    #[test]
    fn check_falls_back_to_the_cached_status_for_a_viewer() {
        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#), (200, FRESH)]);
        let status = check_update_status(&base, "tok", &TlsConfig::default()).unwrap();
        assert_eq!(status.latest_version, "0.1.30");
        assert_eq!(
            server.join().unwrap(),
            vec![
                "POST /api/update/check HTTP/1.1",
                "GET /api/update HTTP/1.1"
            ]
        );
    }

    #[test]
    fn the_platform_zone_is_read_saved_and_absent_on_an_older_server() {
        const ZONE: &str = r#"{"timezone":"America/Tegucigalpa","offsets_from":"2000-01-01T00:00:00Z","offsets_to":"2029-01-01T00:00:00Z","periods":[{"from":"2000-01-01T00:00:00Z","offset_seconds":-21600,"abbreviation":"CST"}]}"#;
        let tls = TlsConfig::default();
        let expected = format::Zone::new(
            "America/Tegucigalpa",
            vec![(format::parse_time("2000-01-01T00:00:00Z").unwrap(), -21600)],
        )
        .unwrap();
        let (base, server) = serve(vec![(200, ZONE)]);
        assert_eq!(
            fetch_platform_zone(&base, "tok", &tls).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            server.join().unwrap(),
            vec!["GET /api/settings/timezone HTTP/1.1"]
        );
        let (base, _server) = serve(vec![(404, r#"{"error":"not found"}"#)]);
        assert_eq!(fetch_platform_zone(&base, "tok", &tls).unwrap(), None);
        let (base, _server) = serve(vec![(500, r#"{"error":"boom"}"#)]);
        assert!(fetch_platform_zone(&base, "tok", &tls).is_err());

        let (base, server) = serve(vec![(200, ZONE)]);
        assert_eq!(
            update_platform_zone(&base, "tok", &tls, "America/Tegucigalpa"),
            Ok(expected)
        );
        assert_eq!(
            server.join().unwrap(),
            vec!["PUT /api/settings/timezone HTTP/1.1"]
        );
        let (base, _server) = serve(vec![(
            400,
            r#"{"error":"timezone must be a valid IANA time zone"}"#,
        )]);
        let error = update_platform_zone(&base, "tok", &tls, "Nope").unwrap_err();
        assert!(error.contains("valid IANA time zone"), "{error}");

        let (base, server) = serve(vec![(200, r#"[{"name":"UTC","offset_seconds":0}]"#)]);
        assert_eq!(
            fetch_time_zones(&base, "tok", &tls).unwrap(),
            vec![ZoneOption {
                name: "UTC".to_string(),
                offset_seconds: 0
            }]
        );
        assert_eq!(server.join().unwrap(), vec!["GET /api/timezones HTTP/1.1"]);
    }

    #[test]
    fn decisions_ask_for_local_times_and_accept_an_older_server() {
        const PAGE: &str = r#"{"items":[],"total":0,"limit":50,"offset":0}"#;
        const OLD: &str = r#"{"error":"unknown parameter: timezone"}"#;
        let fetch = |base: &str| {
            fetch_report_decisions(
                base,
                "tok",
                &TlsConfig::default(),
                "/api/reports/decisions?limit=50",
                "America/Tegucigalpa",
            )
        };
        let asked = "GET /api/reports/decisions?limit=50&timezone=America%2FTegucigalpa HTTP/1.1";
        let (base, server) = serve(vec![(200, PAGE)]);
        assert!(fetch(&base).is_ok());
        assert_eq!(server.join().unwrap(), vec![asked]);
        let (base, server) = serve(vec![(400, OLD), (200, PAGE)]);
        assert!(fetch(&base).is_ok());
        assert_eq!(
            server.join().unwrap(),
            vec![asked, "GET /api/reports/decisions?limit=50 HTTP/1.1"]
        );
        // Any other rejection is reported, not retried.
        let (base, server) = serve(vec![(
            400,
            r#"{"error":"timezone must be a valid IANA time zone"}"#,
        )]);
        assert!(fetch(&base).is_err());
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn check_reports_unauthorized_without_falling_back() {
        let (base, server) = serve(vec![(401, r#"{"error":"unauthorized"}"#)]);
        let err = check_update_status(&base, "tok", &TlsConfig::default()).unwrap_err();
        assert!(matches!(err, FetchError::Unauthorized));
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod bodyless_request_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve_raw(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 8192];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                seen.push(String::from_utf8_lossy(&buf[..n]).to_string());
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    fn assert_bodyless_request(raw: &str, expected_line: &str) {
        assert!(raw.starts_with(&format!("{expected_line}\r\n")), "{raw}");
        let (head, body) = raw
            .split_once("\r\n\r\n")
            .expect("request head and body");
        assert!(
            head.lines()
                .any(|line| line.eq_ignore_ascii_case("content-length: 0")),
            "{raw}"
        );
        assert!(body.is_empty(), "unexpected body: {raw}");
    }

    fn assert_no_body_headers(raw: &str, expected_line: &str) {
        assert!(raw.starts_with(&format!("{expected_line}\r\n")), "{raw}");
        let (head, body) = raw
            .split_once("\r\n\r\n")
            .expect("request head and body");
        let lower = head.to_ascii_lowercase();
        assert!(!lower.contains("content-length:"), "{raw}");
        assert!(!lower.contains("transfer-encoding:"), "{raw}");
        assert!(body.is_empty(), "unexpected body: {raw}");
    }

    #[test]
    fn bodyless_json_requests_send_content_length_zero_and_get_keeps_no_body_headers() {
        let (base, server) = serve_raw(vec![
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
        ]);
        let tls = TlsConfig::default();
        let agent = tls.agent(Duration::from_secs(5));
        for method in ["POST", "DELETE", "PUT", "PATCH"] {
            let path = format!("/api/test/{}", method.to_ascii_lowercase());
            let value: Value = request_json(method, &agent, &base, "tok", &path).unwrap();
            assert_eq!(value, json!({}));
        }
        let value: Value = request_json("GET", &agent, &base, "tok", "/api/test/get").unwrap();
        assert_eq!(value, json!({}));
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 5);
        for (raw, method) in requests[..4]
            .iter()
            .zip(["POST", "DELETE", "PUT", "PATCH"])
        {
            let expected = format!("{method} /api/test/{} HTTP/1.1", method.to_ascii_lowercase());
            assert_bodyless_request(raw, &expected);
        }
        assert_no_body_headers(&requests[4], "GET /api/test/get HTTP/1.1");
    }

    #[test]
    fn bodyless_actions_send_content_length_zero_and_body_json_keeps_its_length() {
        let (base, server) = serve_raw(vec![
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
            (200, "{}"),
        ]);
        let tls = TlsConfig::default();
        let timeout = Duration::from_secs(5);
        for method in ["POST", "DELETE", "PUT", "PATCH"] {
            let path = format!("/api/action/{}", method.to_ascii_lowercase());
            send_request(&base, "tok", &tls, method, &path, None, timeout).unwrap();
        }
        send_request(&base, "tok", &tls, "GET", "/api/action/get", None, timeout).unwrap();
        send_request(&base, "tok", &tls, "HEAD", "/api/action/head", None, timeout).unwrap();
        let body = json!({"a":1});
        send_request(
            &base,
            "tok",
            &tls,
            "POST",
            "/api/action/post-json",
            Some(&body),
            timeout,
        )
        .unwrap();
        send_request(
            &base,
            "tok",
            &tls,
            "PUT",
            "/api/action/put-json",
            Some(&body),
            timeout,
        )
        .unwrap();
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 8);
        for (raw, method) in requests[..4]
            .iter()
            .zip(["POST", "DELETE", "PUT", "PATCH"])
        {
            let expected = format!("{method} /api/action/{} HTTP/1.1", method.to_ascii_lowercase());
            assert_bodyless_request(raw, &expected);
        }
        assert_no_body_headers(&requests[4], "GET /api/action/get HTTP/1.1");
        assert_no_body_headers(&requests[5], "HEAD /api/action/head HTTP/1.1");
        for (raw, expected_line) in [
            (&requests[6], "POST /api/action/post-json HTTP/1.1"),
            (&requests[7], "PUT /api/action/put-json HTTP/1.1"),
        ] {
            assert!(raw.starts_with(&format!("{expected_line}\r\n")), "{raw}");
            let (head, sent_body) = raw.split_once("\r\n\r\n").unwrap();
            assert!(
                head.lines()
                    .any(|line| line.eq_ignore_ascii_case("content-length: 7")),
                "{raw}"
            );
            assert_eq!(sent_body, r#"{"a":1}"#);
        }
    }
}

#[cfg(test)]
mod search_archive_api_tests {
    use super::*;

    #[test]
    fn storage_parses_index_state_and_late_rows_and_old_servers_default() {
        let storage: StorageInfo = serde_json::from_str(
            r#"{"events":42,"db_bytes":1,"wal_bytes":2,"oldest_event_at":null,"newest_event_at":null,"retention_days":30,
            "search_index_state":"building","search_index_percent":37,"archive_late_rows":5}"#,
        )
        .unwrap();
        assert_eq!(storage.search_index_state, "building");
        assert_eq!(storage.search_index_percent, 37);
        assert_eq!(storage.archive_late_rows, 5);
        let old: StorageInfo = serde_json::from_str(r#"{"events":1,"retention_days":0}"#).unwrap();
        assert_eq!(old.search_index_state, "");
        assert_eq!(old.search_index_percent, 0);
        assert_eq!(old.archive_late_rows, 0);
    }

    #[test]
    fn retention_accepts_zero_to_3650_and_rejects_the_rest_without_a_body() {
        assert_eq!(parse_retention_days("3650").unwrap(), 3650);
        assert_eq!(parse_retention_days(" 0 ").unwrap(), 0);
        for bad in ["3651", "-1", "", "1.5", "abc", "99999999999999999999"] {
            let err = parse_retention_days(bad).unwrap_err();
            assert_eq!(
                err,
                "Los días en caliente deben ser un número entero entre 0 y 3650 (0 = conservar todo)",
                "{bad}"
            );
        }
        assert_eq!(
            storage_update_body(3650).unwrap(),
            json!({"retention_days": 3650})
        );
        assert_eq!(
            storage_update_body(3651).unwrap_err(),
            "Los días en caliente deben ser un número entero entre 0 y 3650 (0 = conservar todo)"
        );
        assert_eq!(
            storage_update_body(-1).unwrap_err(),
            "Los días en caliente deben ser un número entero entre 0 y 3650 (0 = conservar todo)"
        );
    }

    #[test]
    fn health_parses_followed_coverage_and_tolerates_null_or_missing() {
        let agents: Vec<Agent> = serde_json::from_str(
            r#"[{"id":"a","instance_id":"i","version":"1","status":"ok","online":true,"last_seen_at":null,
            "health":{"status":"ok","reasons":[],"audits":[],"reported_at":null,
            "followed_coverage":[{"instance":"i","database":"Sales","schema":"dbo","table":"Clientes","covered_by_spec":true},
                                 {"instance":"i","database":"Sales","schema":"dbo","table":"Pagos","covered_by_spec":false}]}},
            {"id":"b","instance_id":"i","version":"1","status":"ok","online":true,"last_seen_at":null,
            "health":{"status":"ok","reasons":[],"audits":[],"followed_coverage":null}},
            {"id":"c","instance_id":"i","version":"1","status":"ok","online":true,"last_seen_at":null,
            "health":{"status":"ok","reasons":[],"audits":[]}}]"#,
        )
        .unwrap();
        let coverage = &agents[0].health.as_ref().unwrap().followed_coverage;
        assert_eq!(coverage.len(), 2);
        assert_eq!(coverage[0].table, "Clientes");
        assert!(coverage[0].covered_by_spec);
        assert!(!coverage[1].covered_by_spec);
        assert!(agents[1]
            .health
            .as_ref()
            .unwrap()
            .followed_coverage
            .is_empty());
        assert!(agents[2]
            .health
            .as_ref()
            .unwrap()
            .followed_coverage
            .is_empty());
    }

    #[test]
    fn statement_q_is_sent_trimmed_and_encoded_and_counts_as_a_filter() {
        let filters = Filters {
            statement_q: "  drop table  ".into(),
            ..Filters::default()
        };
        let path = events_path(&filters, Utc::now(), 0);
        assert_eq!(
            path,
            "/api/events?statement_q=drop%20table&grouped=1&limit=200&offset=0"
        );
        assert!(!filters.is_empty());
        let blank = Filters {
            statement_q: "   ".into(),
            ..Filters::default()
        };
        assert_eq!(
            events_path(&blank, Utc::now(), 0),
            "/api/events?grouped=1&limit=200&offset=0"
        );
        assert!(blank.is_empty());
    }

    #[test]
    fn an_archive_session_reads_the_consult_endpoint_with_the_same_filters() {
        let filters = Filters {
            q: "login".into(),
            statement_q: "select".into(),
            archive_session: Some("abc/1".into()),
            ..Filters::default()
        };
        let path = events_path(&filters, Utc::now(), 200);
        assert_eq!(
            path,
            "/api/archive/consult/abc%2F1/events?q=login&statement_q=select&grouped=1&limit=200&offset=200"
        );
        // The session alone is not a user filter.
        let only_session = Filters {
            archive_session: Some("s".into()),
            ..Filters::default()
        };
        assert!(only_session.is_empty());
    }
}

#[cfg(test)]
mod release_notes_tests {
    use super::*;

    const NOTES: &str = r#"[{"version":"0.1.43","date":"2026-12-24","groups":[{"title":"Novedades","items":["a **b**"]}]}]"#;

    fn status(json: &str) -> UpdateStatus {
        serde_json::from_str(json).unwrap()
    }

    fn offered(extra: &str) -> UpdateStatus {
        let mut status = status(&format!(
            r#"{{"current_version":"0.1.42","latest_version":"0.1.43","update_available":true{extra}}}"#
        ));
        status.installer = Some(InstallerDescriptor {
            version: "0.1.43".into(),
            ..InstallerDescriptor::default()
        });
        status.installer_verified = true;
        status
    }

    #[test]
    fn pending_notes_need_an_offered_update_and_notes() {
        let with = offered(&format!(r#","notes":{NOTES}"#));
        let notes = with.pending_notes().expect("notes are offered");
        assert_eq!(notes[0].version, "0.1.43");
        assert_eq!(notes[0].date, "2026-12-24");
        assert_eq!(notes[0].groups[0].title, "Novedades");
        assert_eq!(notes[0].groups[0].items, ["a **b**"]);
        // An older server, an empty list and a null offer nothing.
        for extra in ["", r#","notes":[]"#, r#","notes":null"#] {
            assert_eq!(offered(extra).pending_notes(), None, "{extra}");
        }
        // A failed check never offers the update, nor its notes.
        let failed = offered(&format!(r#","error":"sin red","notes":{NOTES}"#));
        assert_eq!(failed.pending_notes(), None);
        let current = status(&format!(r#"{{"update_available":false,"notes":{NOTES}}}"#));
        assert_eq!(current.pending_notes(), None);
    }

    #[test]
    fn installed_notes_only_when_the_server_sends_some() {
        let one = &NOTES[1..NOTES.len() - 1];
        let with = status(&format!(r#"{{"current_notes":{one}}}"#));
        assert_eq!(with.installed_notes().unwrap().version, "0.1.43");
        for json in [
            "{}",
            r#"{"current_notes":null}"#,
            r#"{"current_notes":{"version":"0.1.42","date":"2026-12-23","groups":null}}"#,
        ] {
            assert_eq!(status(json).installed_notes(), None, "{json}");
        }
    }

    #[test]
    fn a_bucket_ends_where_the_server_says() {
        // A 23-hour day: the zone skips an hour.
        assert_eq!(
            bucket_window("2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z", 86_400),
            Some((
                "2026-03-08T05:00:00Z".to_string(),
                "2026-03-09T04:00:00Z".to_string()
            ))
        );
        let fallback = Some((
            "2026-03-08T05:00:00Z".to_string(),
            "2026-03-09T05:00:00Z".to_string(),
        ));
        for end in ["", "nope", "2026-03-08T05:00:00Z"] {
            assert_eq!(
                bucket_window("2026-03-08T05:00:00Z", end, 86_400),
                fallback,
                "{end}"
            );
        }
        assert_eq!(bucket_window("nope", "2026-03-09T04:00:00Z", 3600), None);
    }

    #[test]
    fn a_bar_click_uses_the_end_of_the_bucket() {
        let d: Dashboard = serde_json::from_str(
            r#"{"range":{"from":"a","to":"b","bucket_seconds":86400},
                "series":[{"t":"2026-03-08T05:00:00Z","end":"2026-03-09T04:00:00Z"},
                          {"t":"2026-03-09T04:00:00Z","end":null}]}"#,
        )
        .unwrap();
        assert_eq!(d.series[1].end, "");
        let point = &d.series[0];
        let filters = dashboard_filters(
            &DashboardTarget::Bucket {
                t: point.t.clone(),
                end: point.end.clone(),
            },
            &d.range,
            None,
        );
        assert_eq!(filters.window.unwrap().1, "2026-03-09T04:00:00Z");
    }
}

#[cfg(test)]
mod v051_api_tests {
    use super::*;

    #[test]
    fn timeline_path_carries_scope_filters_range_and_paging() {
        let q = TimelineQuery {
            principal: " CORP\\maria ".into(),
            client_host: "10.0.0.5".into(),
            instance: Some("sql-01".into()),
            range: PreviewRange::Last7d,
            offset: 200,
            limit: 200,
        };
        let path = timeline_path(&q);
        assert!(path.starts_with("/api/timeline?"), "{path}");
        assert!(path.contains("principal=CORP%5Cmaria"), "{path}");
        assert!(path.contains("client_host=10.0.0.5"), "{path}");
        assert!(path.contains("instance=sql-01"), "{path}");
        assert!(path.contains("range=7d"), "{path}");
        assert!(path.contains("limit=200"), "{path}");
        assert!(path.contains("offset=200"), "{path}");
        let empty = TimelineQuery::default();
        let default_path = timeline_path(&empty);
        assert!(default_path.contains("range=24h"), "{default_path}");
        assert!(!default_path.contains("principal="), "{default_path}");
        assert!(!default_path.contains("client_host="), "{default_path}");
        assert!(!default_path.contains("instance="), "{default_path}");
        let capped = TimelineQuery {
            limit: 5000,
            ..empty
        };
        assert!(timeline_path(&capped).contains("limit=1000"));
    }

    #[test]
    fn timeline_response_parses_items_total_and_truncated() {
        let body = br#"{"items":[{"id":"e1","occurred_at":"2026-01-01T00:00:00Z","received_at":"2026-01-01T00:00:01Z","instance_id":"i1","database_name":null,"engine":"sqlserver","category":"login","action":"LOGIN_SUCCEEDED","principal":"sa","client_host":"10.0.0.1","object_name":null,"statement":null,"success":true,"severity":"info","session_id":"s1","sequence_no":1,"raw":"{}"}],"total":2,"truncated":true}"#;
        let page: TimelineResponse = serde_json::from_slice(body).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.total, 2);
        assert!(page.truncated);
    }
}

#[cfg(test)]
mod integrity_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve_answers(
        answers: Vec<(u16, Option<&'static str>, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, disposition, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = text.split("\r\n\r\n").next().unwrap_or("");
                let line = head.lines().next().unwrap_or("").to_string();
                let sent_body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, body)| body.to_string())
                    .unwrap_or_default();
                seen.push((line, sent_body));
                let disposition = disposition
                    .map(|value| format!("Content-Disposition: {value}\r\n"))
                    .unwrap_or_default();
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{disposition}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    fn serve(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        serve_answers(
            answers
                .into_iter()
                .map(|(code, body)| (code, None, body))
                .collect(),
        )
    }

    #[test]
    fn integrity_paths_encode_instance_and_range() {
        assert_eq!(
            integrity_seals_path("sql 01"),
            "/api/integrity/seals?instance_id=sql%2001"
        );
        assert_eq!(
            integrity_reconciliation_path("sql 01"),
            "/api/integrity/reconciliation?instance_id=sql%2001"
        );
        assert_eq!(
            integrity_verify_path("sql-01", None, None),
            "/api/integrity/verify?instance_id=sql-01"
        );
        assert_eq!(
            integrity_verify_path(
                "sql-01",
                Some("2026-03-05T10:00:00Z"),
                Some("2026-03-05T12:00:00Z")
            ),
            "/api/integrity/verify?instance_id=sql-01&from=2026-03-05T10%3A00%3A00Z&to=2026-03-05T12%3A00%3A00Z"
        );
        assert_eq!(INTEGRITY_SEAL_PATH, "/api/integrity/seal");
    }

    #[test]
    fn integrity_parsers_read_exact_contracts_and_tolerate_missing_fields() {
        let seals = parse_integrity_seals(
            br#"[{"id":1,"instance_id":"sql-01","period_start":"2026-03-05T10:00:00Z",
                "period_end":"2026-03-05T11:00:00Z","event_count":7,
                "prev_hash":"0000","hash":"abcd","created_at":"2026-03-05T11:00:02Z"},
               {"id":2,"instance_id":"sql-01","period_start":"2026-03-05T11:00:00Z",
                "period_end":"2026-03-05T12:00:00Z","event_count":0,
                "prev_hash":"abcd","hash":"ef01","created_at":"2026-03-05T12:00:01Z"}]"#,
        )
        .unwrap();
        assert_eq!(seals.len(), 2);
        assert_eq!(seals[0].id, 1);
        assert_eq!(seals[0].event_count, 7);
        assert_eq!(seals[1].prev_hash, "abcd");
        let sparse = parse_integrity_seals(br#"[{}]"#).unwrap();
        assert_eq!(sparse[0], IntegritySeal::default());

        let created = parse_integrity_seal_created(br#"{"created":3}"#).unwrap();
        assert_eq!(created.created, 3);
        assert_eq!(parse_integrity_seal_created(br#"{}"#).unwrap().created, 0);

        let verify = parse_integrity_verify(
            br#"{"valid":false,"checked":2,"mismatches":[{"period_start":"2026-03-05T10:00:00Z","period_end":"2026-03-05T11:00:00Z","reason":"hash_mismatch"}]}"#,
        )
        .unwrap();
        assert!(!verify.valid);
        assert_eq!(verify.checked, 2);
        assert_eq!(verify.mismatches.len(), 1);
        assert_eq!(verify.mismatches[0].reason, "hash_mismatch");
        let valid =
            parse_integrity_verify(br#"{"valid":true,"checked":0,"mismatches":[]}"#).unwrap();
        assert!(valid.valid);
        assert!(valid.mismatches.is_empty());

        let recon = parse_integrity_reconciliation(
            br#"{"instance_id":"sql-01","started_at":"2026-03-05T08:00:00Z",
                "rows":[{"file_name":"audit1.sqlaudit","delivered":10,"stored":8,"difference":-2}],
                "summary":{"files":1,"delivered":10,"stored":8,"ok":false}}"#,
        )
        .unwrap();
        assert_eq!(recon.instance_id, "sql-01");
        assert_eq!(recon.started_at.as_deref(), Some("2026-03-05T08:00:00Z"));
        assert_eq!(recon.rows[0].difference, -2);
        assert!(!recon.summary.ok);
        let empty = parse_integrity_reconciliation(br#"{"instance_id":"i"}"#).unwrap();
        assert!(empty.rows.is_empty());
        assert_eq!(empty.summary.files, 0);
        assert!(parse_integrity_verify(br#"{"valid":"x"}"#).is_err());
        assert!(parse_integrity_seals(br#"{}"#).is_err());
    }

    #[test]
    fn integrity_requests_use_the_expected_verbs_paths_and_body() {
        let tls = TlsConfig::default();
        let seals_body = r#"[{"id":1,"instance_id":"sql 01","period_start":"2026-03-05T10:00:00Z","period_end":"2026-03-05T11:00:00Z","event_count":1,"prev_hash":"p","hash":"h","created_at":"2026-03-05T11:00:01Z"}]"#;
        let (base, server) = serve(vec![(200, seals_body)]);
        let seals = fetch_integrity_seals(&base, "tok", &tls, "sql 01").unwrap();
        assert_eq!(seals[0].hash, "h");
        assert_eq!(
            server.join().unwrap()[0].0,
            "GET /api/integrity/seals?instance_id=sql%2001 HTTP/1.1"
        );

        let (base, server) = serve(vec![(200, r#"{"created":2}"#)]);
        let created = seal_integrity_now(&base, "tok", &tls, "sql 01").unwrap();
        assert_eq!(created.created, 2);
        let seen = server.join().unwrap();
        assert_eq!(seen[0].0, "POST /api/integrity/seal HTTP/1.1");
        let body: Value = serde_json::from_str(&seen[0].1).unwrap();
        assert_eq!(body, json!({"instance_id": "sql 01"}));

        let (base, server) = serve(vec![(200, r#"{"valid":true,"checked":1,"mismatches":[]}"#)]);
        let verify = fetch_integrity_verify(
            &base,
            "tok",
            &tls,
            "sql-01",
            Some("2026-03-05T10:00:00Z"),
            Some("2026-03-05T11:00:00Z"),
        )
        .unwrap();
        assert!(verify.valid);
        assert_eq!(
            server.join().unwrap()[0].0,
            "GET /api/integrity/verify?instance_id=sql-01&from=2026-03-05T10%3A00%3A00Z&to=2026-03-05T11%3A00%3A00Z HTTP/1.1"
        );

        let (base, server) = serve(vec![(
            200,
            r#"{"instance_id":"sql-01","started_at":null,"rows":[],"summary":{"files":0,"delivered":0,"stored":0,"ok":true}}"#,
        )]);
        let recon = fetch_integrity_reconciliation(&base, "tok", &tls, "sql-01").unwrap();
        assert!(recon.summary.ok);
        assert_eq!(
            server.join().unwrap()[0].0,
            "GET /api/integrity/reconciliation?instance_id=sql-01 HTTP/1.1"
        );
    }

    #[test]
    fn integrity_seals_export_path_and_filename_follow_the_contract() {
        assert_eq!(
            integrity_seals_export_path("sql 01"),
            "/api/integrity/seals?instance_id=sql%2001&format=json"
        );
        assert_eq!(
            integrity_seals_export_path("sql/01&x=1"),
            "/api/integrity/seals?instance_id=sql%2F01%26x%3D1&format=json"
        );
        assert_eq!(
            integrity_seals_fallback_filename("sql-01"),
            "integrity-seals-sql-01.json"
        );
        assert_eq!(
            integrity_seals_export_filename(
                Some("attachment; filename=\"seals-2026.json\""),
                "sql-01"
            ),
            "seals-2026.json"
        );
        assert_eq!(
            integrity_seals_export_filename(Some("attachment"), "sql-01"),
            "integrity-seals-sql-01.json"
        );
        assert_eq!(
            integrity_seals_export_filename(None, "sql 01"),
            "integrity-seals-sql_01.json"
        );
    }

    #[test]
    fn integrity_seals_export_downloads_json_and_maps_errors() {
        let tls = TlsConfig::default();
        let (base, server) = serve_answers(vec![(
            200,
            Some("attachment; filename=\"seals-export.json\""),
            r#"[{"id":1,"hash":"h"}]"#,
        )]);
        let exported = fetch_integrity_seals_export(&base, "tok", &tls, "sql 01").unwrap();
        assert_eq!(exported.bytes, br#"[{"id":1,"hash":"h"}]"#);
        assert_eq!(exported.filename, "seals-export.json");
        assert_eq!(
            server.join().unwrap()[0].0,
            "GET /api/integrity/seals?instance_id=sql%2001&format=json HTTP/1.1"
        );

        let (base, server) = serve(vec![(401, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_integrity_seals_export(&base, "tok", &tls, "sql-01").unwrap_err();
        assert_eq!(err, unauthorized_message());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#)]);
        let err = fetch_integrity_seals_export(&base, "tok", &tls, "sql-01").unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(500, r#"{"error":"boom"}"#)]);
        let err = fetch_integrity_seals_export(&base, "tok", &tls, "sql-01").unwrap_err();
        assert!(err.contains("HTTP 500"), "{err}");
        assert!(err.contains("boom"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn integrity_requests_map_unauthorized_forbidden_and_server_errors() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![(401, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_integrity_seals(&base, "tok", &tls, "sql-01").unwrap_err();
        assert_eq!(err, unauthorized_message());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#)]);
        let err = seal_integrity_now(&base, "tok", &tls, "sql-01").unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(500, r#"{"error":"boom"}"#)]);
        let err = fetch_integrity_verify(&base, "tok", &tls, "sql-01", None, None).unwrap_err();
        assert!(err.contains("HTTP 500"), "{err}");
        assert!(err.contains("boom"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#)]);
        let err = fetch_integrity_reconciliation(&base, "tok", &tls, "sql-01").unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn localized_messages_keep_spanish_and_provide_english() {
        let entry = |table: &'static [(&'static str, &'static str)],
                     key: &str|
         -> Option<&'static str> {
            table
                .iter()
                .find(|(entry_key, _)| *entry_key == key)
                .map(|(_, value)| *value)
        };
        for (key, es, en) in [
            (
                "api.unauthorized_message",
                "No autorizado — define SQLAUDIT_TOKEN o apunta --token-file a controld-data/admin.token",
                "Unauthorized — set SQLAUDIT_TOKEN or point --token-file to controld-data/admin.token",
            ),
            (
                "api.filter_negation_help",
                "Una negación solo coincide si el campo existe",
                "A negation only matches when the field exists",
            ),
            ("api.filter_key_object", "objeto", "object"),
            (
                "api.filter_key_statement",
                "sentencia",
                "statement",
            ),
        ] {
            assert_eq!(entry(i18n::tables::api::ES, key), Some(es), "{key} ES");
            assert_eq!(entry(i18n::tables::api::EN, key), Some(en), "{key} EN");
        }
        assert_eq!(
            unauthorized_message(),
            "No autorizado — define SQLAUDIT_TOKEN o apunta --token-file a controld-data/admin.token"
        );
        assert_eq!(
            filter_negation_help(),
            "Una negación solo coincide si el campo existe"
        );
        assert_eq!(filter_key_label("object"), "objeto");
        assert_eq!(filter_key_label("statement"), "sentencia");
    }
}

#[cfg(test)]
mod maintenance_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = text.split("\r\n\r\n").next().unwrap_or("");
                let line = head.lines().next().unwrap_or("").to_string();
                let sent_body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, body)| body.to_string())
                    .unwrap_or_default();
                seen.push((line, sent_body));
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn maintenance_paths_and_encoded_ids_match_the_api() {
        assert_eq!(maintenance_windows_path(), "/api/maintenance-windows");
        assert_eq!(
            maintenance_window_path("w/1"),
            "/api/maintenance-windows/w%2F1"
        );
        assert_eq!(
            maintenance_window_path("a b"),
            "/api/maintenance-windows/a%20b"
        );
    }

    #[test]
    fn maintenance_window_struct_tolerates_missing_and_null_fields() {
        let rows = parse_maintenance_windows(
            br#"[{"id":"w1","instance_id":null,"starts_at":"2026-05-01T16:00:00Z","ends_at":"2026-05-01T17:00:00Z","note":null,"created_by":null,"created_at":null,"active":true},{"id":"w2"}]"#,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].instance_id, None);
        assert_eq!(rows[0].note, "");
        assert_eq!(rows[0].created_by, "");
        assert!(rows[0].active);
        assert_eq!(rows[1], MaintenanceWindow {
            id: "w2".into(),
            ..MaintenanceWindow::default()
        });
        assert!(parse_maintenance_windows(b"null").unwrap().is_empty());
        let err = parse_maintenance_windows(b"nope").unwrap_err();
        assert!(err.starts_with("Respuesta no válida"), "{err}");
    }

    #[test]
    fn maintenance_body_trims_normalizes_and_validates_like_the_server() {
        assert_eq!(
            maintenance_window_body(
                Some("  "),
                "2026-05-01T10:00:00-06:00",
                "2026-05-01T11:30:00-06:00",
                " Ventana ",
            )
            .unwrap(),
            json!({
                "instance_id": null,
                "starts_at": "2026-05-01T16:00:00Z",
                "ends_at": "2026-05-01T17:30:00Z",
                "note": "Ventana",
            })
        );
        assert_eq!(
            maintenance_window_body(
                Some(" i1 "),
                "2026-05-01T10:00:00Z",
                "2026-05-01T11:00:00Z",
                "",
            )
            .unwrap()["instance_id"],
            "i1"
        );
        assert_eq!(
            maintenance_window_body(None, "junk", "2026-05-01T11:00:00Z", "")
                .unwrap_err(),
            "El inicio no es una fecha válida."
        );
        assert_eq!(
            maintenance_window_body(None, "2026-05-01T10:00:00Z", "junk", "")
                .unwrap_err(),
            "El fin no es una fecha válida."
        );
        assert_eq!(
            maintenance_window_body(
                None,
                "2026-05-01T11:00:00Z",
                "2026-05-01T11:00:00Z",
                ""
            )
            .unwrap_err(),
            "El fin debe ser posterior al inicio."
        );
        let long = "x".repeat(MAINTENANCE_NOTE_MAX + 1);
        assert_eq!(
            maintenance_window_body(
                None,
                "2026-05-01T10:00:00Z",
                "2026-05-01T11:00:00Z",
                &long
            )
            .unwrap_err(),
            "La nota admite como máximo 2000 caracteres."
        );
        let max = "x".repeat(MAINTENANCE_NOTE_MAX);
        assert!(
            maintenance_window_body(
                None,
                "2026-05-01T10:00:00Z",
                "2026-05-01T11:00:00Z",
                &max
            )
            .is_ok()
        );
    }

    #[test]
    fn maintenance_requests_send_the_expected_method_path_and_body() {
        const LIST: &str = r#"[{"id":"w1","instance_id":null,"starts_at":"2026-05-01T16:00:00Z","ends_at":"2026-05-01T17:00:00Z","note":"n","created_by":"ana","created_at":"2026-05-01T10:00:00Z","active":true}]"#;
        let (base, server) = serve(vec![
            (200, LIST),
            (201, r#"{"id":"w2"}"#),
            (200, r#"{"id":"w2"}"#),
            (204, ""),
        ]);
        let tls = TlsConfig::default();
        let rows = fetch_maintenance_windows(&base, "tok", &tls).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].created_by, "ana");
        assert!(rows[0].active);
        let body = maintenance_window_body(
            Some("i1"),
            "2026-05-01T16:00:00Z",
            "2026-05-01T17:00:00Z",
            " note ",
        )
        .unwrap();
        create_maintenance_window(&base, "tok", &tls, &body).unwrap();
        update_maintenance_window(&base, "tok", &tls, "w/2", &body).unwrap();
        delete_maintenance_window(&base, "tok", &tls, "w/2").unwrap();
        let seen = server.join().unwrap();
        assert_eq!(
            seen[0].0,
            "GET /api/maintenance-windows HTTP/1.1"
        );
        assert_eq!(
            seen[1].0,
            "POST /api/maintenance-windows HTTP/1.1"
        );
        assert_eq!(
            seen[2].0,
            "PUT /api/maintenance-windows/w%2F2 HTTP/1.1"
        );
        assert_eq!(
            seen[3].0,
            "DELETE /api/maintenance-windows/w%2F2 HTTP/1.1"
        );
        let sent: Value = serde_json::from_str(&seen[1].1).unwrap();
        assert_eq!(sent["instance_id"], "i1");
        assert_eq!(sent["note"], "note");
        let updated: Value = serde_json::from_str(&seen[2].1).unwrap();
        assert_eq!(updated, sent);
    }

    #[test]
    fn maintenance_errors_map_unauthorized_forbidden_and_server_details() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![(401, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_maintenance_windows(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        assert_eq!(server.join().unwrap().len(), 1);

        let body = maintenance_window_body(
            None,
            "2026-05-01T16:00:00Z",
            "2026-05-01T17:00:00Z",
            "",
        )
        .unwrap();
        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#)]);
        let err = create_maintenance_window(&base, "tok", &tls, &body).unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(
            400,
            r#"{"error":"ends_at must be after starts_at"}"#,
        )]);
        let err = update_maintenance_window(&base, "tok", &tls, "w1", &body).unwrap_err();
        assert!(err.contains("ends_at must be after starts_at"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(
            404,
            r#"{"error":"maintenance window not found"}"#,
        )]);
        let err = delete_maintenance_window(&base, "tok", &tls, "w1").unwrap_err();
        assert!(err.contains("maintenance window not found"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

#[cfg(test)]
mod evidence_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve(
        answers: Vec<(u16, Option<&'static str>, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, disposition, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let line = text.lines().next().unwrap_or("").to_string();
                seen.push(line);
                let disposition = disposition
                    .map(|value| format!("Content-Disposition: {value}\r\n"))
                    .unwrap_or_default();
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/octet-stream\r\n{disposition}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn evidence_paths_encode_only_the_query_params_the_endpoint_accepts() {
        assert_eq!(EVIDENCE_PATH, "/api/evidence");
        assert_eq!(EVIDENCE_DEFAULT_FILENAME, "evidence.zip");
        assert_eq!(evidence_incident_path("n1"), "/api/evidence?incident_id=n1");
        assert_eq!(
            evidence_incident_path(" n/1 x "),
            "/api/evidence?incident_id=n%2F1%20x"
        );

        let from = "2026-05-01T00:00:00Z";
        let to = "2026-05-01T01:00:00Z";
        assert_eq!(
            evidence_range_path(&Filters::cleared(), from, to),
            "/api/evidence?from=2026-05-01T00%3A00%3A00Z&to=2026-05-01T01%3A00%3A00Z"
        );
        assert_eq!(
            evidence_range_path(&Filters::cleared(), "", ""),
            "/api/evidence"
        );

        let filters = Filters {
            instance: Some("i 1".into()),
            database: Some("ventas".into()),
            object: Some("dbo.T".into()),
            action: Some("LOGIN_FAILED".into()),
            label: Some("sensitive".into()),
            category: Some("ddl".into()),
            principal: Some("ana maria&co".into()),
            client_host: Some("10.0.0.9".into()),
            q: "ignored search".into(),
            statement_q: "drop".into(),
            success: Some(false),
            range: RangePreset::Last24h,
            include_batches: true,
            ..Filters::cleared()
        };
        let path = evidence_range_path(&filters, from, to);
        assert_eq!(
            path,
            "/api/evidence?from=2026-05-01T00%3A00%3A00Z&to=2026-05-01T01%3A00%3A00Z&instance_id=i%201&principal=ana%20maria%26co&client_host=10.0.0.9&category=ddl&action=LOGIN_FAILED&object=dbo.T&database=ventas&include_batches=1"
        );
        for excluded in [
            "q=",
            "statement_q=",
            "label=",
            "success=",
            "range=",
            "outcome=",
            "instance=",
        ] {
            assert!(!path.contains(excluded), "{excluded} in {path}");
        }

        let without_batches = Filters {
            include_batches: false,
            ..filters.clone()
        };
        assert!(!evidence_range_path(&without_batches, from, to).contains("include_batches"));
        let empty_values = Filters {
            instance: Some(String::new()),
            principal: Some(String::new()),
            ..Filters::cleared()
        };
        assert_eq!(
            evidence_range_path(&empty_values, from, to),
            "/api/evidence?from=2026-05-01T00%3A00%3A00Z&to=2026-05-01T01%3A00%3A00Z"
        );
    }

    #[test]
    fn evidence_filename_uses_disposition_and_falls_back_to_evidence_zip() {
        assert_eq!(
            evidence_filename(Some(
                "attachment; filename=\"evidence-2026-05-01-2026-05-02.zip\""
            )),
            "evidence-2026-05-01-2026-05-02.zip"
        );
        assert_eq!(
            evidence_filename(Some("attachment; filename=evidence-incident-n1.zip")),
            "evidence-incident-n1.zip"
        );
        assert_eq!(evidence_filename(None), "evidence.zip");
        assert_eq!(evidence_filename(Some("attachment")), "evidence.zip");
        assert_eq!(
            evidence_filename(Some("attachment; filename=\"../evil.zip\"")),
            "evidence.zip"
        );
    }

    #[test]
    fn fetch_evidence_reads_bytes_filename_and_maps_errors() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![(
            200,
            Some("attachment; filename=\"evidence-incident-n1.zip\""),
            "PK\x03\x04zip",
        )]);
        let download = fetch_evidence(&base, "tok", &tls, "/api/evidence?incident_id=n1")
            .unwrap();
        assert_eq!(download.filename, "evidence-incident-n1.zip");
        assert_eq!(download.bytes, b"PK\x03\x04zip");
        assert_eq!(
            server.join().unwrap(),
            vec!["GET /api/evidence?incident_id=n1 HTTP/1.1"]
        );

        let (base, server) = serve(vec![(200, None, "PK")]);
        let download = fetch_evidence(&base, "tok", &tls, "/api/evidence?from=a&to=b").unwrap();
        assert_eq!(download.filename, "evidence.zip");
        assert_eq!(download.bytes, b"PK");
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(401, None, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_evidence(&base, "tok", &tls, "/api/evidence?incident_id=n1").unwrap_err();
        assert_eq!(err, unauthorized_message());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(400, None, r#"{"error":"incident not found"}"#)]);
        let err = fetch_evidence(&base, "tok", &tls, "/api/evidence?incident_id=n1").unwrap_err();
        assert!(err.contains("incident not found"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

// ---- scheduled reports ---------------------------------------------------

pub const REPORT_SCHEDULES_PATH: &str = "/api/report-schedules";
pub const NOTIFICATION_CHANNELS_PATH: &str = "/api/notification-channels";
pub const REPORT_SCHEDULE_NAME_MAX: usize = 200;
pub const REPORT_SCHEDULE_CHANNELS_MAX: usize = 50;

/// One scheduled report of `/api/report-schedules` and its last run state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ReportSchedule {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub instance_id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub range: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub cadence: String,
    #[serde(default)]
    pub weekday: Option<i64>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub time_of_day: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub format: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub channel_ids: Vec<String>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub enabled: bool,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub last_status: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub last_file: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub principal: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub preset: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_by: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub updated_at: String,
}

/// A notification channel offered by the schedule form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct NotificationChannel {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_empty_string")]
    pub kind: String,
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub fn report_schedules_path() -> &'static str {
    REPORT_SCHEDULES_PATH
}

pub fn report_schedule_path(id: &str) -> String {
    format!("{}/{}", REPORT_SCHEDULES_PATH, encode_query_value(id))
}

pub fn report_schedule_latest_path(id: &str) -> String {
    format!("{}/latest", report_schedule_path(id))
}

/// Suggested file name when the download has no usable `Content-Disposition`:
/// `report-<id>.<format>` with `bin` when the format is absent.
pub fn report_schedule_fallback_filename(id: &str, format: &str) -> String {
    let id = safe_file_component(id.trim());
    let format = format.trim();
    let extension = if format.is_empty() {
        "bin".to_string()
    } else {
        safe_file_component(format)
    };
    format!("report-{id}.{extension}")
}

/// File name of a latest-report download: the server's `Content-Disposition`
/// when it carries a safe file name, otherwise the local fallback.
pub fn report_schedule_download_filename(
    disposition: Option<&str>,
    id: &str,
    format: &str,
) -> String {
    disposition
        .and_then(crate::backup::filename_from_disposition)
        .unwrap_or_else(|| report_schedule_fallback_filename(id, format))
}

fn parse_report_schedule(body: &[u8]) -> Result<ReportSchedule, String> {
    serde_json::from_slice(body)
        .map_err(|err| i18n::t_fmt("api.invalid_response", &[("err", &err.to_string())]))
}

/// `GET /api/report-schedules` (viewer readable).
pub fn fetch_report_schedules(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<ReportSchedule>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let rows: Option<Vec<ReportSchedule>> =
        get_json(&agent, base, token, report_schedules_path())?;
    Ok(rows.unwrap_or_default())
}

/// `POST /api/report-schedules` (admin only).
pub fn create_report_schedule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<ReportSchedule, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        report_schedules_path(),
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_report_schedule(&bytes)
}

/// `PUT /api/report-schedules/{id}` (admin only).
pub fn update_report_schedule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    body: &Value,
) -> Result<ReportSchedule, String> {
    let path = report_schedule_path(id);
    let bytes = send_request(
        base,
        token,
        tls,
        "PUT",
        &path,
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_report_schedule(&bytes)
}

/// `DELETE /api/report-schedules/{id}` (admin only).
pub fn delete_report_schedule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<(), String> {
    let path = report_schedule_path(id);
    send_action(base, token, tls, "DELETE", &path, None)
}

/// `GET /api/notification-channels` (admin only): choices of the schedule form.
pub fn fetch_notification_channels(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<Vec<NotificationChannel>, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let rows: Option<Vec<NotificationChannel>> =
        get_json(&agent, base, token, NOTIFICATION_CHANNELS_PATH)?;
    Ok(rows.unwrap_or_default())
}

/// Latest generated report bytes plus the suggested file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportScheduleDownload {
    pub bytes: Vec<u8>,
    pub filename: String,
}

/// `GET /api/report-schedules/{id}/latest` (viewer readable).
pub fn fetch_report_schedule_latest(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
    format: &str,
) -> Result<ReportScheduleDownload, String> {
    let path = report_schedule_latest_path(id);
    let response = send_request_full(
        base,
        token,
        tls,
        "GET",
        &path,
        None,
        Duration::from_secs(120),
    )
    .map_err(String::from)?;
    Ok(ReportScheduleDownload {
        bytes: response.bytes,
        filename: report_schedule_download_filename(response.disposition.as_deref(), id, format),
    })
}

#[cfg(test)]
mod report_schedule_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve(
        answers: Vec<(u16, Option<&'static str>, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, disposition, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = text.split("\r\n\r\n").next().unwrap_or("");
                let line = head.lines().next().unwrap_or("").to_string();
                let sent_body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, body)| body.to_string())
                    .unwrap_or_default();
                seen.push((line, sent_body));
                let disposition = disposition
                    .map(|value| format!("Content-Disposition: {value}\r\n"))
                    .unwrap_or_default();
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{disposition}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    #[test]
    fn paths_and_fallback_filenames_match_contract() {
        assert_eq!(REPORT_SCHEDULES_PATH, "/api/report-schedules");
        assert_eq!(NOTIFICATION_CHANNELS_PATH, "/api/notification-channels");
        assert_eq!(report_schedules_path(), "/api/report-schedules");
        assert_eq!(report_schedule_path("s/1"), "/api/report-schedules/s%2F1");
        assert_eq!(report_schedule_path("a b"), "/api/report-schedules/a%20b");
        assert_eq!(
            report_schedule_latest_path("s/1"),
            "/api/report-schedules/s%2F1/latest"
        );
        assert_eq!(
            report_schedule_fallback_filename("s1", "csv"),
            "report-s1.csv"
        );
        assert_eq!(
            report_schedule_fallback_filename("s1", "pdf"),
            "report-s1.pdf"
        );
        assert_eq!(
            report_schedule_fallback_filename("s1", ""),
            "report-s1.bin"
        );
        assert_eq!(
            report_schedule_download_filename(
                Some("attachment; filename=\"report-2026.csv\""),
                "s1",
                "csv"
            ),
            "report-2026.csv"
        );
        assert_eq!(
            report_schedule_download_filename(Some("attachment"), "s1", "pdf"),
            "report-s1.pdf"
        );
        assert_eq!(
            report_schedule_download_filename(None, "s1", ""),
            "report-s1.bin"
        );
    }

    #[test]
    fn schedule_and_channel_structs_tolerate_missing_and_null_fields() {
        let rows: Vec<ReportSchedule> = serde_json::from_str(
            r#"[{"id":"s1","name":"Daily","kind":"instance","instance_id":null,
                 "range":"24h","cadence":"weekly","weekday":1,"time_of_day":"08:00",
                 "format":"csv","channel_ids":null,"enabled":true,"last_run_at":null,
                 "last_status":null,"last_file":null,"principal":null,"preset":null,
                 "created_at":null,"created_by":null,"updated_at":null},
                {"id":"s2"}]"#,
        )
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].weekday, Some(1));
        assert!(rows[0].channel_ids.is_empty());
        assert_eq!(rows[0].last_run_at, None);
        assert_eq!(rows[0].last_status, "");
        assert_eq!(rows[0].last_file, "");
        assert_eq!(rows[0].instance_id, "");
        assert!(rows[0].enabled);
        assert_eq!(
            rows[1],
            ReportSchedule {
                id: "s2".into(),
                ..ReportSchedule::default()
            }
        );

        let channels: Vec<NotificationChannel> = serde_json::from_str(
            r#"[{"id":"c1","name":"Ops","type":"slack","enabled":true},
                {"id":"c2","name":null,"type":null,"enabled":false},
                {"id":"c3"}]"#,
        )
        .unwrap();
        assert_eq!(channels[0].name, "Ops");
        assert_eq!(channels[0].kind, "slack");
        assert_eq!(channels[0].enabled, Some(true));
        assert_eq!(channels[1].name, "");
        assert_eq!(channels[1].enabled, Some(false));
        assert_eq!(channels[2], NotificationChannel { id: "c3".into(), ..Default::default() });
    }

    #[test]
    fn schedule_requests_send_expected_verbs_paths_and_bodies() {
        const ONE: &str = r#"{"id":"s1","name":"Daily","kind":"instance","instance_id":"i1","range":"24h","cadence":"daily","weekday":null,"time_of_day":"08:00","format":"csv","channel_ids":["c1"],"enabled":true,"last_run_at":null,"last_status":"","last_file":"","principal":"","preset":"","created_at":"2026-05-01T00:00:00Z","created_by":"ana","updated_at":"2026-05-01T00:00:00Z"}"#;
        const LIST: &str = r#"[{"id":"s1","name":"Daily","kind":"instance","instance_id":"i1","range":"24h","cadence":"daily","weekday":null,"time_of_day":"08:00","format":"csv","channel_ids":["c1"],"enabled":true,"last_run_at":null,"last_status":"","last_file":"","principal":"","preset":"","created_at":"2026-05-01T00:00:00Z","created_by":"ana","updated_at":"2026-05-01T00:00:00Z"}]"#;
        let (base, server) = serve(vec![
            (200, None, LIST),
            (201, None, ONE),
            (200, None, ONE),
            (204, None, ""),
            (
                200,
                None,
                r#"[{"id":"c1","name":"Ops","type":"slack","enabled":true},{"id":"c2","name":"Mail","type":"email","enabled":false}]"#,
            ),
        ]);
        let tls = TlsConfig::default();
        let list = fetch_report_schedules(&base, "tok", &tls).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Daily");
        let body = serde_json::json!({"name":"Daily","kind":"instance","channel_ids":["c1"]});
        let created = create_report_schedule(&base, "tok", &tls, &body).unwrap();
        assert_eq!(created.id, "s1");
        let updated = update_report_schedule(&base, "tok", &tls, "s/1", &body).unwrap();
        assert_eq!(updated.id, "s1");
        delete_report_schedule(&base, "tok", &tls, "s/1").unwrap();
        let channels = fetch_notification_channels(&base, "tok", &tls).unwrap();
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[0].name, "Ops");
        assert_eq!(channels[1].enabled, Some(false));
        let seen = server.join().unwrap();
        assert_eq!(
            seen.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(),
            vec![
                "GET /api/report-schedules HTTP/1.1",
                "POST /api/report-schedules HTTP/1.1",
                "PUT /api/report-schedules/s%2F1 HTTP/1.1",
                "DELETE /api/report-schedules/s%2F1 HTTP/1.1",
                "GET /api/notification-channels HTTP/1.1",
            ]
        );
        let sent: Value = serde_json::from_str(&seen[1].1).unwrap();
        assert_eq!(sent, body);
        let updated_sent: Value = serde_json::from_str(&seen[2].1).unwrap();
        assert_eq!(updated_sent, body);
        assert_eq!(seen[3].1, "");
    }

    #[test]
    fn schedule_latest_download_reads_bytes_filename_and_maps_errors() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![
            (
                200,
                Some("attachment; filename=\"Daily-report.csv\""),
                "a,b\n1,2\n",
            ),
            (200, None, "PK"),
            (401, None, r#"{"error":"unauthorized"}"#),
            (403, None, r#"{"error":"forbidden"}"#),
            (404, None, r#"{"error":"generated report file not found"}"#),
        ]);
        let download = fetch_report_schedule_latest(&base, "tok", &tls, "s1", "csv").unwrap();
        assert_eq!(download.bytes, b"a,b\n1,2\n");
        assert_eq!(download.filename, "Daily-report.csv");

        let fallback = fetch_report_schedule_latest(&base, "tok", &tls, "s1", "pdf").unwrap();
        assert_eq!(fallback.bytes, b"PK");
        assert_eq!(fallback.filename, "report-s1.pdf");

        let unauthorized =
            fetch_report_schedule_latest(&base, "tok", &tls, "s1", "csv").unwrap_err();
        assert_eq!(unauthorized, unauthorized_message());
        let forbidden =
            fetch_report_schedule_latest(&base, "tok", &tls, "s1", "csv").unwrap_err();
        assert_eq!(forbidden, crate::auth::viewer_hint());
        let missing =
            fetch_report_schedule_latest(&base, "tok", &tls, "s1", "csv").unwrap_err();
        assert!(missing.contains("generated report file not found"), "{missing}");
        let seen = server.join().unwrap();
        assert_eq!(
            seen.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(),
            vec![
                "GET /api/report-schedules/s1/latest HTTP/1.1",
                "GET /api/report-schedules/s1/latest HTTP/1.1",
                "GET /api/report-schedules/s1/latest HTTP/1.1",
                "GET /api/report-schedules/s1/latest HTTP/1.1",
                "GET /api/report-schedules/s1/latest HTTP/1.1",
            ]
        );
    }

    #[test]
    fn schedule_errors_map_unauthorized_forbidden_and_server_details() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![(401, None, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_report_schedules(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        assert_eq!(server.join().unwrap().len(), 1);

        let body = serde_json::json!({"name":"Daily"});
        let (base, server) = serve(vec![(403, None, r#"{"error":"forbidden"}"#)]);
        let err = create_report_schedule(&base, "tok", &tls, &body).unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(400, None, r#"{"error":"name must be 1 to 200 characters"}"#)]);
        let err = update_report_schedule(&base, "tok", &tls, "s1", &body).unwrap_err();
        assert!(err.contains("name must be 1 to 200 characters"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(404, None, r#"{"error":"report schedule not found"}"#)]);
        let err = delete_report_schedule(&base, "tok", &tls, "s1").unwrap_err();
        assert!(err.contains("report schedule not found"), "{err}");
        assert_eq!(server.join().unwrap().len(), 1);

        let (base, server) = serve(vec![(401, None, r#"{"error":"unauthorized"}"#)]);
        let err = fetch_notification_channels(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

pub const BACKUP_SCHEDULE_PATH: &str = "/api/backup-schedule";
pub const BACKUPS_PATH: &str = "/api/backups";
pub const BACKUPS_RUN_PATH: &str = "/api/backups/run";

/// Scheduled backup settings and last run state from `GET`/`PUT`
/// `/api/backup-schedule`. The server owns the passphrase; the UI only sees
/// whether it is configured.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BackupSchedule {
    #[serde(default, deserialize_with = "null_as_false")]
    pub enabled: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub cadence: String,
    #[serde(default)]
    pub weekday: Option<i64>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub time_of_day: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub destination: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub retention_count: i64,
    #[serde(default, deserialize_with = "null_as_false")]
    pub passphrase_configured: bool,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub timezone: String,
    #[serde(default)]
    pub last_run_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub last_status: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub last_error: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub last_file: String,
}

/// One backup file of the destination folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BackupEntry {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_zero_i64")]
    pub size_bytes: i64,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
}

/// `GET /api/backups`: destination folder and its platform backups, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BackupList {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub directory: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub backups: Vec<BackupEntry>,
}

pub fn backup_schedule_path() -> &'static str {
    BACKUP_SCHEDULE_PATH
}

pub fn backups_path() -> &'static str {
    BACKUPS_PATH
}

pub fn backups_run_path() -> &'static str {
    BACKUPS_RUN_PATH
}

fn parse_backup_json<T: DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    serde_json::from_slice(body)
        .map_err(|err| i18n::t_fmt("api.invalid_response", &[("err", &err.to_string())]))
}

pub fn parse_backup_schedule(body: &[u8]) -> Result<BackupSchedule, String> {
    parse_backup_json(body)
}

pub fn parse_backup_list(body: &[u8]) -> Result<BackupList, String> {
    parse_backup_json(body)
}

pub fn parse_backup_entry(body: &[u8]) -> Result<BackupEntry, String> {
    parse_backup_json(body)
}

/// `GET /api/backup-schedule` (admin only; viewers get 403).
pub fn fetch_backup_schedule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<BackupSchedule, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, backup_schedule_path())
}

/// `PUT /api/backup-schedule` (admin only): saves the schedule and returns the
/// stored settings with the current passphrase, timezone and last run state.
pub fn update_backup_schedule(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<BackupSchedule, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "PUT",
        backup_schedule_path(),
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_backup_schedule(&bytes)
}

/// `GET /api/backups` (admin only): backups present in the destination folder.
pub fn fetch_backups(base: &str, token: &str, tls: &TlsConfig) -> Result<BackupList, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, backups_path())
}

/// `POST /api/backups/run` (admin only): starts an encrypted backup now and
/// returns the created file. 400/409/500 details are kept in the message.
pub fn run_backup_now(base: &str, token: &str, tls: &TlsConfig) -> Result<BackupEntry, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        backups_run_path(),
        None,
        Duration::from_secs(120),
    )?;
    parse_backup_entry(&bytes)
}

#[cfg(test)]
mod backup_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = text.split("\r\n\r\n").next().unwrap_or("");
                let line = head.lines().next().unwrap_or("").to_string();
                let sent_body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, body)| body.to_string())
                    .unwrap_or_default();
                seen.push((line, sent_body));
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    const SCHEDULE: &str = r#"{"enabled":true,"cadence":"weekly","weekday":2,"time_of_day":"09:30","destination":"C:\\Backups","retention_count":14,"passphrase_configured":true,"timezone":"America/Tegucigalpa","last_run_at":"2026-05-01T08:00:00Z","last_status":"ok","last_error":"","last_file":"sqlaudit-backup.sqlbackup"}"#;
    const LIST: &str = r#"{"directory":"C:\\Backups","backups":[{"name":"b.sqlbackup","size_bytes":2048,"created_at":"2026-05-02T10:00:00Z"},{"name":"a.sqlbackup","size_bytes":1024,"created_at":"2026-05-01T08:00:00Z"}]}"#;
    const ENTRY: &str = r#"{"name":"new.sqlbackup","size_bytes":4096,"created_at":"2026-05-03T11:00:00Z"}"#;

    #[test]
    fn backup_parsers_tolerate_missing_and_null_fields_and_reject_garbage() {
        let schedule: BackupSchedule = serde_json::from_str(SCHEDULE).unwrap();
        assert!(schedule.enabled);
        assert_eq!(schedule.cadence, "weekly");
        assert_eq!(schedule.weekday, Some(2));
        assert_eq!(schedule.time_of_day, "09:30");
        assert_eq!(schedule.destination, "C:\\Backups");
        assert_eq!(schedule.retention_count, 14);
        assert!(schedule.passphrase_configured);
        assert_eq!(schedule.timezone, "America/Tegucigalpa");
        assert_eq!(schedule.last_run_at.as_deref(), Some("2026-05-01T08:00:00Z"));
        assert_eq!(schedule.last_status, "ok");
        assert_eq!(schedule.last_file, "sqlaudit-backup.sqlbackup");

        let empty: BackupSchedule = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, BackupSchedule::default());
        let nulls: BackupSchedule = serde_json::from_str(
            r#"{"enabled":null,"cadence":null,"weekday":null,"time_of_day":null,
                "destination":null,"retention_count":null,"passphrase_configured":null,
                "timezone":null,"last_run_at":null,"last_status":null,
                "last_error":null,"last_file":null}"#,
        )
        .unwrap();
        assert_eq!(nulls, BackupSchedule::default());

        let list: BackupList = serde_json::from_str(LIST).unwrap();
        assert_eq!(list.directory, "C:\\Backups");
        assert_eq!(list.backups.len(), 2);
        assert_eq!(list.backups[0].name, "b.sqlbackup");
        assert_eq!(list.backups[0].size_bytes, 2048);
        assert_eq!(
            list.backups[0].created_at,
            "2026-05-02T10:00:00Z"
        );
        let empty_list: BackupList =
            serde_json::from_str(r#"{"directory":null,"backups":null}"#).unwrap();
        assert_eq!(empty_list, BackupList::default());

        let entry: BackupEntry = serde_json::from_str(ENTRY).unwrap();
        assert_eq!(entry.name, "new.sqlbackup");
        assert_eq!(entry.size_bytes, 4096);
        assert_eq!(entry.created_at, "2026-05-03T11:00:00Z");
        assert_eq!(BackupEntry::default(), BackupEntry { name: String::new(), size_bytes: 0, created_at: String::new() });

        assert!(parse_backup_schedule(b"{").is_err());
        assert!(parse_backup_list(b"not json").is_err());
        assert!(parse_backup_entry(b"").is_err());
    }

    #[test]
    fn backup_paths_and_requests_match_the_contract() {
        assert_eq!(backup_schedule_path(), "/api/backup-schedule");
        assert_eq!(backups_path(), "/api/backups");
        assert_eq!(backups_run_path(), "/api/backups/run");
        let tls = TlsConfig::default();
        let body = serde_json::json!({
            "enabled": true,
            "cadence": "weekly",
            "weekday": 2,
            "time_of_day": "09:30",
            "destination": "C:\\Backups",
            "retention_count": 14,
        });
        let (base, server) = serve(vec![
            (200, SCHEDULE),
            (200, SCHEDULE),
            (200, LIST),
            (200, ENTRY),
        ]);
        let schedule = fetch_backup_schedule(&base, "tok", &tls).unwrap();
        assert_eq!(schedule.weekday, Some(2));
        let updated = update_backup_schedule(&base, "tok", &tls, &body).unwrap();
        assert_eq!(updated.destination, "C:\\Backups");
        let list = fetch_backups(&base, "tok", &tls).unwrap();
        assert_eq!(list.backups.len(), 2);
        let entry = run_backup_now(&base, "tok", &tls).unwrap();
        assert_eq!(entry.name, "new.sqlbackup");

        let seen = server.join().unwrap();
        assert_eq!(
            seen.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(),
            vec![
                "GET /api/backup-schedule HTTP/1.1",
                "PUT /api/backup-schedule HTTP/1.1",
                "GET /api/backups HTTP/1.1",
                "POST /api/backups/run HTTP/1.1",
            ]
        );
        let sent: Value = serde_json::from_str(&seen[1].1).unwrap();
        assert_eq!(sent, body);
        assert_eq!(seen[3].1, "");
    }

    #[test]
    fn backup_errors_map_auth_forbidden_conflict_and_details() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![
            (401, r#"{"error":"unauthorized"}"#),
            (403, r#"{"error":"forbidden"}"#),
            (401, r#"{"error":"unauthorized"}"#),
        ]);
        let err = fetch_backup_schedule(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        let err = fetch_backups(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Other(crate::auth::viewer_hint().to_string()));
        let body = serde_json::json!({});
        let err = update_backup_schedule(&base, "tok", &tls, &body).unwrap_err();
        assert_eq!(err, unauthorized_message());
        assert_eq!(server.join().unwrap().len(), 3);

        let (base, server) = serve(vec![
            (403, r#"{"error":"forbidden"}"#),
            (409, r#"{"error":"backup already running"}"#),
            (400, r#"{"error":"destination is not configured"}"#),
            (500, r#"{"error":"passphrase not configured"}"#),
        ]);
        let err = fetch_backup_schedule(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Other(crate::auth::viewer_hint().to_string()));
        let err = run_backup_now(&base, "tok", &tls).unwrap_err();
        assert!(err.contains("backup already running"), "{err}");
        let err = run_backup_now(&base, "tok", &tls).unwrap_err();
        assert!(err.contains("destination is not configured"), "{err}");
        let err = run_backup_now(&base, "tok", &tls).unwrap_err();
        assert!(err.contains("passphrase not configured"), "{err}");
        assert_eq!(server.join().unwrap().len(), 4);

        let (base, server) = serve(vec![(403, r#"{"error":"forbidden"}"#)]);
        let err = update_backup_schedule(
            &base,
            "tok",
            &tls,
            &serde_json::json!({"enabled": true}),
        )
        .unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        assert_eq!(server.join().unwrap().len(), 1);
    }
}

pub const AUTH_TOKENS_PATH: &str = "/api/auth/tokens";
pub const AUTH_SESSIONS_PATH: &str = "/api/auth/sessions";
pub const AUTH_AUDIT_PATH: &str = "/api/auth/audit";
pub const AUTH_AUDIT_LIMIT: usize = 100;
pub const AUTH_AUDIT_MAX_LIMIT: usize = 500;

fn deserialize_id_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum IdValue {
        Text(String),
        Int(i64),
        Uint(u64),
    }
    Ok(match Option::<IdValue>::deserialize(deserializer)? {
        None => String::new(),
        Some(IdValue::Text(text)) => text,
        Some(IdValue::Int(value)) => value.to_string(),
        Some(IdValue::Uint(value)) => value.to_string(),
    })
}

fn deserialize_flexible_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumberValue {
        Int(i64),
        Uint(u64),
        Text(String),
    }
    Ok(match Option::<NumberValue>::deserialize(deserializer)? {
        None => 0,
        Some(NumberValue::Int(value)) => value,
        Some(NumberValue::Uint(value)) => value as i64,
        Some(NumberValue::Text(text)) => text.trim().parse().unwrap_or(0),
    })
}

/// One scoped API token returned by `GET /api/auth/tokens`. The secret is
/// never listed; it only comes back once when creating or rotating.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AuthToken {
    #[serde(default, deserialize_with = "deserialize_id_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub scope: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<String>,
    #[serde(default)]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TokenList {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub tokens: Vec<AuthToken>,
}

/// `POST /api/auth/tokens` and `POST /api/auth/tokens/{id}/rotate`: the token
/// metadata plus the plaintext secret, returned only in this answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TokenSecret {
    pub token: AuthToken,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub secret: String,
}

/// `DELETE /api/auth/tokens/{id}`: the revoked token metadata, without secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TokenEnvelope {
    pub token: AuthToken,
}

/// One active session from `GET /api/auth/sessions`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AuthSession {
    #[serde(default, deserialize_with = "deserialize_id_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub username: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub role: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub current: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SessionList {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub sessions: Vec<AuthSession>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SessionRevoke {
    #[serde(default, deserialize_with = "null_as_false")]
    pub revoked: bool,
}

/// One admin action audit row from `GET /api/auth/audit`, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AuditEntry {
    #[serde(default, deserialize_with = "deserialize_id_string")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub at: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub actor: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub method: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub path: String,
    #[serde(default, deserialize_with = "deserialize_flexible_i64")]
    pub status: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AuditPage {
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub entries: Vec<AuditEntry>,
    #[serde(default, deserialize_with = "null_as_false")]
    pub has_more: bool,
}

pub fn auth_tokens_path() -> &'static str {
    AUTH_TOKENS_PATH
}

pub fn auth_token_path(id: &str) -> String {
    format!("{}/{}", AUTH_TOKENS_PATH, encode_query_value(id))
}

pub fn auth_token_rotate_path(id: &str) -> String {
    format!("{}/rotate", auth_token_path(id))
}

pub fn auth_sessions_path() -> &'static str {
    AUTH_SESSIONS_PATH
}

pub fn auth_session_path(id: &str) -> String {
    format!("{}/{}", AUTH_SESSIONS_PATH, encode_query_value(id))
}

/// `GET /api/auth/audit` path: limit defaults to 100 and is capped at 500;
/// `before_id` is omitted when absent.
pub fn auth_audit_path(limit: usize, before_id: Option<&str>) -> String {
    let limit = if limit == 0 {
        AUTH_AUDIT_LIMIT
    } else {
        limit.min(AUTH_AUDIT_MAX_LIMIT)
    };
    let mut query = vec![format!("limit={limit}")];
    if let Some(before) = before_id.map(str::trim).filter(|value| !value.is_empty()) {
        query.push(format!("before_id={}", encode_query_value(before)));
    }
    path_with_query(AUTH_AUDIT_PATH, query)
}

fn parse_security_response<T: DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    serde_json::from_slice(body)
        .map_err(|err| i18n::t_fmt("api.invalid_response", &[("err", &err.to_string())]))
}

pub fn parse_auth_tokens(body: &[u8]) -> Result<TokenList, String> {
    parse_security_response(body)
}

pub fn parse_auth_token_secret(body: &[u8]) -> Result<TokenSecret, String> {
    let parsed: TokenSecret = parse_security_response(body)?;
    if parsed.secret.trim().is_empty() {
        return Err(i18n::t_fmt(
            "api.invalid_response",
            &[("err", "missing token secret")],
        ));
    }
    Ok(parsed)
}

pub fn parse_auth_token(body: &[u8]) -> Result<TokenEnvelope, String> {
    parse_security_response(body)
}

pub fn parse_auth_sessions(body: &[u8]) -> Result<SessionList, String> {
    parse_security_response(body)
}

pub fn parse_auth_session_revoke(body: &[u8]) -> Result<SessionRevoke, String> {
    parse_security_response(body)
}

pub fn parse_auth_audit(body: &[u8]) -> Result<AuditPage, String> {
    parse_security_response(body)
}

/// `GET /api/auth/tokens` (admin only; viewers get 403).
pub fn fetch_auth_tokens(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<TokenList, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, auth_tokens_path())
}

/// `POST /api/auth/tokens` (admin only): returns the token and its secret once.
pub fn create_auth_token(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    body: &Value,
) -> Result<TokenSecret, String> {
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        auth_tokens_path(),
        Some(body),
        ACTION_TIMEOUT,
    )?;
    parse_auth_token_secret(&bytes)
}

/// `POST /api/auth/tokens/{id}/rotate` (admin only): returns the new secret
/// once; 409 when the token is already revoked.
pub fn rotate_auth_token(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<TokenSecret, String> {
    let path = auth_token_rotate_path(id);
    let bytes = send_request(
        base,
        token,
        tls,
        "POST",
        &path,
        None,
        ACTION_TIMEOUT,
    )?;
    parse_auth_token_secret(&bytes)
}

/// `DELETE /api/auth/tokens/{id}` (admin only): revokes the token.
pub fn revoke_auth_token(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<AuthToken, String> {
    let path = auth_token_path(id);
    let bytes = send_request(
        base,
        token,
        tls,
        "DELETE",
        &path,
        None,
        ACTION_TIMEOUT,
    )?;
    parse_auth_token(&bytes).map(|envelope| envelope.token)
}

/// `GET /api/auth/sessions` (admin only).
pub fn fetch_auth_sessions(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<SessionList, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, auth_sessions_path())
}

/// `DELETE /api/auth/sessions/{id}` (admin only): revokes one session.
pub fn revoke_auth_session(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    id: &str,
) -> Result<(), String> {
    let path = auth_session_path(id);
    let bytes = send_request(
        base,
        token,
        tls,
        "DELETE",
        &path,
        None,
        ACTION_TIMEOUT,
    )?;
    let parsed = parse_auth_session_revoke(&bytes)?;
    if parsed.revoked {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "api.invalid_response",
            &[("err", "session was not revoked")],
        ))
    }
}

/// `GET /api/auth/audit?limit=&before_id=` (admin only): newest first.
pub fn fetch_auth_audit(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    limit: usize,
    before_id: Option<&str>,
) -> Result<AuditPage, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    let path = auth_audit_path(limit, before_id);
    get_json(&agent, base, token, &path)
}

pub const AUTH_MFA_PATH: &str = "/api/auth/mfa";

pub fn auth_mfa_path() -> &'static str {
    AUTH_MFA_PATH
}

pub fn auth_mfa_enroll_path() -> String {
    format!("{}/enroll", AUTH_MFA_PATH)
}

pub fn auth_mfa_confirm_path() -> String {
    format!("{}/confirm", AUTH_MFA_PATH)
}

pub fn auth_mfa_disable_path() -> String {
    format!("{}/disable", AUTH_MFA_PATH)
}

/// `GET /api/auth/mfa`: whether the directory session is enrolled and whether
/// an enrollment is pending confirmation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MfaStatus {
    #[serde(default, deserialize_with = "null_as_false")]
    pub enrolled: bool,
    #[serde(default, deserialize_with = "null_as_false")]
    pub pending: bool,
}

/// `POST /api/auth/mfa/enroll`: the secret, the otpauth URI and the recovery
/// codes, returned only once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MfaEnrollment {
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub secret: String,
    #[serde(default, deserialize_with = "null_as_empty_string")]
    pub otpauth_uri: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub recovery_codes: Vec<String>,
}

/// `POST /api/auth/mfa/confirm` and `/disable`: the resulting enrollment state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MfaEnrolled {
    #[serde(default, deserialize_with = "null_as_false")]
    pub enrolled: bool,
}

pub fn parse_auth_mfa_status(body: &[u8]) -> Result<MfaStatus, String> {
    parse_security_response(body)
}

pub fn parse_auth_mfa_enrollment(body: &[u8]) -> Result<MfaEnrollment, String> {
    let parsed: MfaEnrollment = parse_security_response(body)?;
    if parsed.secret.trim().is_empty() {
        return Err(i18n::t_fmt(
            "api.invalid_response",
            &[("err", "missing mfa secret")],
        ));
    }
    if parsed.otpauth_uri.trim().is_empty() {
        return Err(i18n::t_fmt(
            "api.invalid_response",
            &[("err", "missing otpauth uri")],
        ));
    }
    if parsed.recovery_codes.iter().all(|code| code.trim().is_empty()) {
        return Err(i18n::t_fmt(
            "api.invalid_response",
            &[("err", "missing recovery codes")],
        ));
    }
    Ok(parsed)
}

pub fn parse_auth_mfa_enrolled(body: &[u8]) -> Result<MfaEnrolled, String> {
    parse_security_response(body)
}

/// `GET /api/auth/mfa` (directory session only).
pub fn fetch_auth_mfa(base: &str, token: &str, tls: &TlsConfig) -> Result<MfaStatus, FetchError> {
    let agent = tls.agent(Duration::from_secs(8));
    get_json(&agent, base, token, auth_mfa_path())
}

/// `POST /api/auth/mfa/enroll` (directory session only): starts enrollment
/// and returns the secret material shown once.
pub fn enroll_auth_mfa(
    base: &str,
    token: &str,
    tls: &TlsConfig,
) -> Result<MfaEnrollment, String> {
    let path = auth_mfa_enroll_path();
    let bytes = send_request(base, token, tls, "POST", &path, None, ACTION_TIMEOUT)?;
    parse_auth_mfa_enrollment(&bytes)
}

/// `POST /api/auth/mfa/confirm` (directory session only). It requires the
/// account password again; request body copies of the code and password are
/// wiped before returning and never logged.
pub fn confirm_auth_mfa(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    code: &str,
    password: &str,
) -> Result<MfaEnrolled, String> {
    let path = auth_mfa_confirm_path();
    let mut body = json!({ "code": code, "password": password });
    let result = send_request(base, token, tls, "POST", &path, Some(&body), ACTION_TIMEOUT);
    crate::auth::wipe_code(&mut body);
    crate::auth::wipe_passwords(&mut body);
    let bytes = result?;
    parse_auth_mfa_enrolled(&bytes)
}

/// `POST /api/auth/mfa/disable` (directory session only). It requires the
/// account password again; request body copies of the code and password are
/// wiped before returning and never logged.
pub fn disable_auth_mfa(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    code: &str,
    password: &str,
) -> Result<MfaEnrolled, String> {
    let path = auth_mfa_disable_path();
    let mut body = json!({ "code": code, "password": password });
    let result = send_request(base, token, tls, "POST", &path, Some(&body), ACTION_TIMEOUT);
    crate::auth::wipe_code(&mut body);
    crate::auth::wipe_passwords(&mut body);
    let bytes = result?;
    parse_auth_mfa_enrolled(&bytes)
}

#[cfg(test)]
mod security_api_tests {
    use super::*;
    use std::io::{Read, Write};

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        serve_with_headers(answers.into_iter().map(|(code, body)| (code, body, "")).collect())
    }

    fn serve_with_headers(
        answers: Vec<(u16, &'static str, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<(String, String)>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (code, body, headers) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let mut n = stream.read(&mut buf).unwrap();
                while !request_complete(&buf[..n]) {
                    let more = stream.read(&mut buf[n..]).unwrap();
                    if more == 0 {
                        break;
                    }
                    n += more;
                }
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = text.split("\r\n\r\n").next().unwrap_or("");
                let line = head.lines().next().unwrap_or("").to_string();
                let sent_body = text
                    .split_once("\r\n\r\n")
                    .map(|(_, body)| body.to_string())
                    .unwrap_or_default();
                seen.push((line, sent_body));
                let response = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://127.0.0.1:{port}"), handle)
    }

    const TOKENS: &str = r#"{"tokens":[{"id":1,"name":"CI","scope":"read","created_at":"2026-05-01T08:00:00Z","expires_at":"2026-06-01T08:00:00Z","revoked_at":null,"last_used_at":null},{"id":"pat-2","name":"Ops","scope":"admin","created_at":"2026-05-02T08:00:00Z","expires_at":null,"revoked_at":"2026-05-03T08:00:00Z","last_used_at":"2026-05-02T09:00:00Z"}]}"#;
    const TOKEN_SECRET: &str = r#"{"token":{"id":1,"name":"CI","scope":"read","created_at":"2026-05-01T08:00:00Z","expires_at":"2026-06-01T08:00:00Z","revoked_at":null,"last_used_at":null},"secret":"sqlaudit_pat_abc123"}"#;
    const TOKEN_REVOKED: &str = r#"{"token":{"id":1,"name":"CI","scope":"read","created_at":"2026-05-01T08:00:00Z","expires_at":"2026-06-01T08:00:00Z","revoked_at":"2026-05-03T08:00:00Z","last_used_at":null}}"#;
    const SESSIONS: &str = r#"{"sessions":[{"id":"s-1","username":"jdoe","display_name":"Jane Doe","role":"admin","created_at":"2026-05-01T08:00:00Z","expires_at":"2026-05-01T20:00:00Z","last_seen_at":"2026-05-01T09:00:00Z","current":true},{"id":"s-2","username":"viewer","display_name":null,"role":"viewer","created_at":null,"expires_at":null,"last_seen_at":null,"current":false}]}"#;
    const SESSION_REVOKED: &str = r#"{"revoked":true}"#;
    const AUDIT: &str = r#"{"entries":[{"id":9,"at":"2026-05-03T08:00:00Z","actor":"admin","method":"POST","path":"/api/auth/tokens","status":201},{"id":8,"at":"2026-05-02T08:00:00Z","actor":null,"method":null,"path":null,"status":null}],"has_more":true}"#;
    const MFA_STATUS: &str = r#"{"enrolled":true,"pending":false}"#;
    const MFA_ENROLL: &str = r#"{"secret":"JBSWY3DPEHPK3PXP","otpauth_uri":"otpauth://totp/SQL%20Audit:jdoe?secret=JBSWY3DPEHPK3PXP&issuer=SQL%20Audit","recovery_codes":["AAAA-BBBB","CCCC-DDDD","EEEE-FFFF","GGGG-HHHH","IIII-JJJJ","KKKK-LLLL","MMMM-NNNN","OOOO-PPPP","QQQQ-RRRR","SSSS-TTTT"]}"#;
    const MFA_ENROLLED: &str = r#"{"enrolled":true}"#;
    const MFA_DISABLED: &str = r#"{"enrolled":false}"#;

    #[test]
    fn security_parsers_cover_contract_shapes_and_nulls() {
        let tokens = parse_auth_tokens(TOKENS.as_bytes()).unwrap();
        assert_eq!(tokens.tokens.len(), 2);
        assert_eq!(tokens.tokens[0].id, "1");
        assert_eq!(tokens.tokens[0].name, "CI");
        assert_eq!(tokens.tokens[0].scope, "read");
        assert_eq!(
            tokens.tokens[0].expires_at.as_deref(),
            Some("2026-06-01T08:00:00Z")
        );
        assert_eq!(tokens.tokens[0].revoked_at, None);
        assert_eq!(tokens.tokens[0].last_used_at, None);
        assert_eq!(tokens.tokens[1].id, "pat-2");
        assert_eq!(tokens.tokens[1].scope, "admin");
        assert_eq!(
            tokens.tokens[1].revoked_at.as_deref(),
            Some("2026-05-03T08:00:00Z")
        );

        let empty: TokenList = parse_auth_tokens(br#"{"tokens":null}"#).unwrap();
        assert!(empty.tokens.is_empty());
        assert!(parse_auth_tokens(b"not json").is_err());

        let secret = parse_auth_token_secret(TOKEN_SECRET.as_bytes()).unwrap();
        assert_eq!(secret.secret, "sqlaudit_pat_abc123");
        assert_eq!(secret.token.name, "CI");
        assert!(parse_auth_token_secret(br#"{"token":{},"secret":null}"#).is_err());

        let envelope = parse_auth_token(TOKEN_REVOKED.as_bytes()).unwrap();
        assert_eq!(
            envelope.token.revoked_at.as_deref(),
            Some("2026-05-03T08:00:00Z")
        );

        let sessions = parse_auth_sessions(SESSIONS.as_bytes()).unwrap();
        assert_eq!(sessions.sessions.len(), 2);
        assert_eq!(sessions.sessions[0].id, "s-1");
        assert_eq!(sessions.sessions[0].display_name, "Jane Doe");
        assert!(sessions.sessions[0].current);
        assert_eq!(sessions.sessions[1].display_name, "");
        assert!(!sessions.sessions[1].current);
        assert_eq!(sessions.sessions[1].expires_at, None);

        let revoked = parse_auth_session_revoke(SESSION_REVOKED.as_bytes()).unwrap();
        assert!(revoked.revoked);
        assert!(!parse_auth_session_revoke(br#"{"revoked":false}"#).unwrap().revoked);

        let audit = parse_auth_audit(AUDIT.as_bytes()).unwrap();
        assert_eq!(audit.entries.len(), 2);
        assert_eq!(audit.entries[0].id, "9");
        assert_eq!(audit.entries[0].status, 201);
        assert_eq!(audit.entries[1].actor, "");
        assert_eq!(audit.entries[1].method, "");
        assert_eq!(audit.entries[1].path, "");
        assert_eq!(audit.entries[1].status, 0);
        assert!(audit.has_more);
        let empty_audit: AuditPage =
            parse_auth_audit(br#"{"entries":null,"has_more":null}"#).unwrap();
        assert!(empty_audit.entries.is_empty());
        assert!(!empty_audit.has_more);
        assert!(parse_auth_audit(b"{}x").is_err());
    }

    #[test]
    fn security_paths_and_requests_match_the_contract() {
        assert_eq!(auth_tokens_path(), "/api/auth/tokens");
        assert_eq!(auth_token_path("a/b"), "/api/auth/tokens/a%2Fb");
        assert_eq!(
            auth_token_rotate_path("a b"),
            "/api/auth/tokens/a%20b/rotate"
        );
        assert_eq!(auth_sessions_path(), "/api/auth/sessions");
        assert_eq!(auth_session_path("s/1"), "/api/auth/sessions/s%2F1");
        assert_eq!(
            auth_audit_path(AUTH_AUDIT_LIMIT, None),
            "/api/auth/audit?limit=100"
        );
        assert_eq!(
            auth_audit_path(0, None),
            "/api/auth/audit?limit=100"
        );
        assert_eq!(
            auth_audit_path(9999, Some("42")),
            "/api/auth/audit?limit=500&before_id=42"
        );

        let tls = TlsConfig::default();
        let create_body = json!({"name":"CI","scope":"read"});
        let (base, server) = serve(vec![
            (200, TOKENS),
            (201, TOKEN_SECRET),
            (200, TOKEN_SECRET),
            (200, TOKEN_REVOKED),
            (200, SESSIONS),
            (200, SESSION_REVOKED),
            (200, AUDIT),
        ]);
        let tokens = fetch_auth_tokens(&base, "tok", &tls).unwrap();
        assert_eq!(tokens.tokens.len(), 2);
        let created = create_auth_token(&base, "tok", &tls, &create_body).unwrap();
        assert_eq!(created.secret, "sqlaudit_pat_abc123");
        let rotated = rotate_auth_token(&base, "tok", &tls, "1").unwrap();
        assert_eq!(rotated.token.id, "1");
        let revoked = revoke_auth_token(&base, "tok", &tls, "1").unwrap();
        assert!(revoked.revoked_at.is_some());
        let sessions = fetch_auth_sessions(&base, "tok", &tls).unwrap();
        assert_eq!(sessions.sessions.len(), 2);
        revoke_auth_session(&base, "tok", &tls, "s-1").unwrap();
        let audit = fetch_auth_audit(&base, "tok", &tls, 100, Some("42")).unwrap();
        assert!(audit.has_more);

        let seen = server.join().unwrap();
        assert_eq!(
            seen.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(),
            vec![
                "GET /api/auth/tokens HTTP/1.1",
                "POST /api/auth/tokens HTTP/1.1",
                "POST /api/auth/tokens/1/rotate HTTP/1.1",
                "DELETE /api/auth/tokens/1 HTTP/1.1",
                "GET /api/auth/sessions HTTP/1.1",
                "DELETE /api/auth/sessions/s-1 HTTP/1.1",
                "GET /api/auth/audit?limit=100&before_id=42 HTTP/1.1",
            ]
        );
        let sent: Value = serde_json::from_str(&seen[1].1).unwrap();
        assert_eq!(sent, create_body);
        assert_eq!(seen[2].1, "");
    }

    #[test]
    fn security_errors_map_auth_forbidden_conflict_and_not_found() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![
            (401, r#"{"error":"unauthorized"}"#),
            (403, r#"{"error":"forbidden"}"#),
            (401, r#"{"error":"unauthorized"}"#),
        ]);
        let err = fetch_auth_tokens(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        let err = fetch_auth_sessions(&base, "tok", &tls).unwrap_err();
        assert_eq!(err, FetchError::Other(crate::auth::viewer_hint().to_string()));
        let err = fetch_auth_audit(&base, "tok", &tls, 100, None).unwrap_err();
        assert_eq!(err, FetchError::Unauthorized);
        assert_eq!(server.join().unwrap().len(), 3);

        let (base, server) = serve(vec![
            (403, r#"{"error":"forbidden"}"#),
            (409, r#"{"error":"token is revoked"}"#),
            (404, r#"{"error":"token not found"}"#),
            (404, r#"{"error":"session not found"}"#),
        ]);
        let err = create_auth_token(&base, "tok", &tls, &json!({})).unwrap_err();
        assert_eq!(err, crate::auth::viewer_hint());
        let err = rotate_auth_token(&base, "tok", &tls, "1").unwrap_err();
        assert!(err.contains("HTTP 409"), "{err}");
        assert!(err.contains("token is revoked"), "{err}");
        let err = revoke_auth_token(&base, "tok", &tls, "1").unwrap_err();
        assert!(err.contains("token not found"), "{err}");
        let err = revoke_auth_session(&base, "tok", &tls, "s-9").unwrap_err();
        assert!(err.contains("session not found"), "{err}");
        assert_eq!(server.join().unwrap().len(), 4);
    }

    #[test]
    fn mfa_parsers_cover_contract_shapes_and_reject_missing_secrets() {
        let status = parse_auth_mfa_status(MFA_STATUS.as_bytes()).unwrap();
        assert!(status.enrolled);
        assert!(!status.pending);
        let empty: MfaStatus = parse_auth_mfa_status(br#"{"enrolled":null,"pending":null}"#).unwrap();
        assert!(!empty.enrolled && !empty.pending);
        assert!(parse_auth_mfa_status(b"nope").is_err());

        let enrollment = parse_auth_mfa_enrollment(MFA_ENROLL.as_bytes()).unwrap();
        assert_eq!(enrollment.secret, "JBSWY3DPEHPK3PXP");
        assert!(enrollment.otpauth_uri.starts_with("otpauth://totp/"));
        assert_eq!(enrollment.recovery_codes.len(), 10);
        assert_eq!(enrollment.recovery_codes[0], "AAAA-BBBB");
        assert!(parse_auth_mfa_enrollment(br#"{"secret":"","otpauth_uri":"otpauth://x","recovery_codes":["a"]}"#).is_err());
        assert!(parse_auth_mfa_enrollment(br#"{"secret":"s","otpauth_uri":"","recovery_codes":["a"]}"#).is_err());
        assert!(parse_auth_mfa_enrollment(br#"{"secret":"s","otpauth_uri":"otpauth://x","recovery_codes":null}"#).is_err());

        assert!(parse_auth_mfa_enrolled(MFA_ENROLLED.as_bytes()).unwrap().enrolled);
        assert!(!parse_auth_mfa_enrolled(MFA_DISABLED.as_bytes()).unwrap().enrolled);
        assert!(!parse_auth_mfa_enrolled(br#"{"enrolled":null}"#).unwrap().enrolled);
    }

    #[test]
    fn mfa_requests_match_the_contract() {
        assert_eq!(auth_mfa_path(), "/api/auth/mfa");
        assert_eq!(auth_mfa_enroll_path(), "/api/auth/mfa/enroll");
        assert_eq!(auth_mfa_confirm_path(), "/api/auth/mfa/confirm");
        assert_eq!(auth_mfa_disable_path(), "/api/auth/mfa/disable");

        let tls = TlsConfig::default();
        let (base, server) = serve(vec![
            (200, MFA_STATUS),
            (200, MFA_ENROLL),
            (200, MFA_ENROLLED),
            (200, MFA_DISABLED),
        ]);
        let status = fetch_auth_mfa(&base, "tok", &tls).unwrap();
        assert!(status.enrolled);
        let enrollment = enroll_auth_mfa(&base, "tok", &tls).unwrap();
        assert_eq!(enrollment.recovery_codes.len(), 10);
        let confirmed = confirm_auth_mfa(&base, "tok", &tls, "123456", " pw-confirm ").unwrap();
        assert!(confirmed.enrolled);
        let disabled = disable_auth_mfa(&base, "tok", &tls, "AAAA-BBBB", " pw-disable ").unwrap();
        assert!(!disabled.enrolled);

        let seen = server.join().unwrap();
        assert_eq!(
            seen.iter().map(|(line, _)| line.as_str()).collect::<Vec<_>>(),
            vec![
                "GET /api/auth/mfa HTTP/1.1",
                "POST /api/auth/mfa/enroll HTTP/1.1",
                "POST /api/auth/mfa/confirm HTTP/1.1",
                "POST /api/auth/mfa/disable HTTP/1.1",
            ]
        );
        assert_eq!(seen[0].1, "");
        assert_eq!(seen[1].1, "");
        assert_eq!(
            serde_json::from_str::<Value>(&seen[2].1).unwrap(),
            json!({"code":"123456","password":" pw-confirm "})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&seen[3].1).unwrap(),
            json!({"code":"AAAA-BBBB","password":" pw-disable "})
        );
    }

    #[test]
    fn mfa_reauth_errors_keep_password_failure_and_retry_after() {
        let tls = TlsConfig::default();
        let (base, server) = serve_with_headers(vec![
            (401, r#"{"error":"invalid username or password"}"#, ""),
            (
                429,
                r#"{"error":"too many failed attempts; try again later"}"#,
                "Retry-After: 90\r\n",
            ),
        ]);
        let err = confirm_auth_mfa(&base, "tok", &tls, "123456", "bad-pw").unwrap_err();
        assert!(err.contains("HTTP 401"), "{err}");
        assert!(err.contains("invalid username or password"), "{err}");
        assert!(!err.contains("bad-pw"), "password must not be echoed: {err}");
        let err = disable_auth_mfa(&base, "tok", &tls, "123456", "pw").unwrap_err();
        assert!(err.contains("HTTP 429"), "{err}");
        assert!(err.contains("Retry-After: 90"), "{err}");

        let seen = server.join().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&seen[0].1).unwrap(),
            json!({"code":"123456","password":"bad-pw"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&seen[1].1).unwrap(),
            json!({"code":"123456","password":"pw"})
        );
    }

    #[test]
    fn mfa_errors_keep_directory_session_and_invalid_code_details() {
        let tls = TlsConfig::default();
        let (base, server) = serve(vec![
            (401, r#"{"error":"unauthorized"}"#),
            (403, r#"{"error":"mfa requires a directory session"}"#),
            (409, r#"{"error":"mfa is already enrolled"}"#),
            (400, r#"{"error":"invalid code"}"#),
            (400, r#"{"error":"mfa is not enrolled"}"#),
        ]);
        assert_eq!(
            fetch_auth_mfa(&base, "tok", &tls).unwrap_err(),
            FetchError::Unauthorized
        );
        let err = enroll_auth_mfa(&base, "tok", &tls).unwrap_err();
        assert!(err.contains("mfa requires a directory session"), "{err}");
        let err = enroll_auth_mfa(&base, "tok", &tls).unwrap_err();
        assert!(err.contains("mfa is already enrolled"), "{err}");
        let err = confirm_auth_mfa(&base, "tok", &tls, "000000", "pw").unwrap_err();
        assert!(err.contains("invalid code"), "{err}");
        let err = disable_auth_mfa(&base, "tok", &tls, "000000", "pw").unwrap_err();
        assert!(err.contains("mfa is not enrolled"), "{err}");
        assert_eq!(server.join().unwrap().len(), 5);
    }
}

#[cfg(test)]
mod update_signature_tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::io::{Read, Write};

    fn test_key(seed: [u8; 32]) -> (Ed25519KeyPair, [u8; 32]) {
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let public: [u8; 32] = pair.public_key().as_ref().try_into().unwrap();
        (pair, public)
    }

    fn encode_base64(bytes: &[u8]) -> String {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            out.push(TABLE[(b[0] >> 2) as usize] as char);
            out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(b[2] & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    fn signed_descriptor(
        pair: &Ed25519KeyPair,
        key_id: &str,
        version: &str,
        body: &[u8],
    ) -> InstallerDescriptor {
        let sha256 = sha256_hex(body);
        let payload = format!("{version}\n{}\n{sha256}", body.len());
        let signature = pair.sign(payload.as_bytes());
        InstallerDescriptor {
            version: version.to_string(),
            size: body.len() as u64,
            sha256,
            key_id: key_id.to_string(),
            signature: encode_base64(signature.as_ref()),
            ..InstallerDescriptor::default()
        }
    }

    #[test]
    fn installer_signature_and_sha256_are_verified_before_saving() {
        let (pair, public) = test_key([3u8; 32]);
        let (_, other_public) = test_key([4u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let other_trust = ReleaseTrust {
            public_key: &other_public,
            key_id: "test-key",
        };
        let body = b"MZ signed installer bytes";
        let descriptor = signed_descriptor(&pair, "test-key", "0.1.7", body);

        assert!(verify_installer_download(body, Some(&descriptor), trust).is_ok());
        assert!(verify_installer_download(body, Some(&descriptor), other_trust).is_err());

        let mut tampered = descriptor.clone();
        tampered.version = "0.1.8".into();
        assert!(verify_installer_download(body, Some(&tampered), trust).is_err());
        let mut tampered = descriptor.clone();
        tampered.size += 1;
        assert!(verify_installer_download(body, Some(&tampered), trust).is_err());
        let mut tampered = descriptor.clone();
        tampered.sha256 = "00".repeat(32);
        assert!(verify_installer_download(body, Some(&tampered), trust).is_err());
        let mut tampered = descriptor.clone();
        tampered.key_id = "other-key".into();
        assert!(verify_installer_download(body, Some(&tampered), trust).is_err());
        let mut tampered = descriptor.clone();
        tampered.signature.clear();
        assert!(verify_installer_download(body, Some(&tampered), trust).is_err());
        assert!(verify_installer_download(body, None, trust).is_err());
        let mut changed_body = body.to_vec();
        changed_body[0] ^= 1;
        assert!(verify_installer_download(&changed_body, Some(&descriptor), trust).is_err());
    }

    #[test]
    fn update_status_only_offers_a_verified_installer_descriptor() {
        let (pair, public) = test_key([5u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let body = b"installer";
        let descriptor = signed_descriptor(&pair, "test-key", "0.1.7", body);
        let json = serde_json::json!({
            "current_version":"0.1.6",
            "latest_version":"0.1.7",
            "update_available":true,
            "checked_at":"2026-02-01T09:00:00Z",
            "error":"",
            "installer": descriptor,
        });
        let mut status: UpdateStatus = serde_json::from_value(json).unwrap();
        assert_eq!(status.offered_latest(), None);
        verify_update_status(&mut status, trust);
        assert_eq!(status.offered_latest(), Some("0.1.7"));

        let mut wrong_latest = status.clone();
        wrong_latest.latest_version = "0.1.8".into();
        verify_update_status(&mut wrong_latest, trust);
        assert_eq!(wrong_latest.offered_latest(), None);

        let mut bad_sig = status.clone();
        if let Some(installer) = bad_sig.installer.as_mut() {
            installer.size += 1;
        }
        verify_update_status(&mut bad_sig, trust);
        assert_eq!(bad_sig.offered_latest(), None);

        let mut unsigned: UpdateStatus = serde_json::from_str(
            r#"{"current_version":"0.1.6","latest_version":"0.1.7","update_available":true,"checked_at":"","error":""}"#,
        )
        .unwrap();
        verify_update_status(&mut unsigned, trust);
        assert_eq!(unsigned.offered_latest(), None);
    }

    fn serve_once(response: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            stream.write_all(response.as_bytes()).unwrap();
        });
        base
    }

    #[test]
    fn platform_installer_download_verifies_response_headers_and_bytes() {
        let (pair, public) = test_key([6u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let body = b"MZ signed installer";
        let descriptor = signed_descriptor(&pair, "test-key", "0.1.7", body);
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"setup.exe\"\r\nX-Update-Version: {}\r\nX-Update-Size: {}\r\nX-Update-Sha256: {}\r\nX-Update-Key-Id: {}\r\nX-Update-Signature: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            descriptor.version,
            descriptor.size,
            descriptor.sha256,
            descriptor.key_id,
            descriptor.signature,
            body.len()
        );
        let base = serve_once(format!("{response}{}", String::from_utf8_lossy(body)));
        let downloaded =
            fetch_platform_installer_trusted(&base, "tok", &TlsConfig::default(), trust).unwrap();
        assert_eq!(downloaded.bytes, body);

        let base = serve_once(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            String::from_utf8_lossy(body)
        ));
        assert!(fetch_platform_installer_trusted(&base, "tok", &TlsConfig::default(), trust).is_err());

        let tampered = b"MZ tampered installer";
        let base = serve_once(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nX-Update-Version: {}\r\nX-Update-Size: {}\r\nX-Update-Sha256: {}\r\nX-Update-Key-Id: {}\r\nX-Update-Signature: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            descriptor.version,
            descriptor.size,
            descriptor.sha256,
            descriptor.key_id,
            descriptor.signature,
            tampered.len(),
            String::from_utf8_lossy(tampered)
        ));
        assert!(fetch_platform_installer_trusted(&base, "tok", &TlsConfig::default(), trust).is_err());
    }

    #[test]
    fn update_status_fetch_verifies_the_installer_signature() {
        let (pair, public) = test_key([7u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let body = b"installer";
        let descriptor = signed_descriptor(&pair, "test-key", "0.1.7", body);
        let status_json = serde_json::json!({
            "current_version":"0.1.6",
            "latest_version":"0.1.7",
            "update_available":true,
            "checked_at":"2026-02-01T09:00:00Z",
            "error":"",
            "installer": descriptor,
        })
        .to_string();
        let base = serve_once(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status_json.len(),
            status_json
        ));
        let status =
            fetch_update_status_trusted(&base, "tok", &TlsConfig::default(), trust).unwrap();
        assert_eq!(status.offered_latest(), Some("0.1.7"));

        let mut tampered = descriptor;
        tampered.size += 2;
        let status_json = serde_json::json!({
            "current_version":"0.1.6",
            "latest_version":"0.1.7",
            "update_available":true,
            "checked_at":"2026-02-01T09:00:00Z",
            "error":"",
            "installer": tampered,
        })
        .to_string();
        let base = serve_once(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status_json.len(),
            status_json
        ));
        let status =
            fetch_update_status_trusted(&base, "tok", &TlsConfig::default(), trust).unwrap();
        assert_eq!(status.offered_latest(), None);
    }
}

#[cfg(test)]
mod update_freshness_tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::io::Write;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn temp_test_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "sql-audit-desktop-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_ca() -> (rcgen::Certificate, rcgen::KeyPair) {
        let mut dn = rcgen::DistinguishedName::new();
        dn.push(rcgen::DnType::CommonName, "SQL Audit Test CA");
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        params.distinguished_name = dn;
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyCertSign,
            rcgen::KeyUsagePurpose::CrlSign,
        ];
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        (cert, key)
    }

    fn test_key(seed: [u8; 32]) -> (Ed25519KeyPair, [u8; 32]) {
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let public: [u8; 32] = pair.public_key().as_ref().try_into().unwrap();
        (pair, public)
    }

    fn encode_base64(bytes: &[u8]) -> String {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            out.push(TABLE[(b[0] >> 2) as usize] as char);
            out.push(TABLE[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(b[2] & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    fn signed_descriptor(
        pair: &Ed25519KeyPair,
        key_id: &str,
        version: &str,
        body: &[u8],
    ) -> InstallerDescriptor {
        let sha256 = sha256_hex(body);
        let payload = format!("{version}\n{}\n{sha256}", body.len());
        let signature = pair.sign(payload.as_bytes());
        InstallerDescriptor {
            version: version.to_string(),
            size: body.len() as u64,
            sha256,
            key_id: key_id.to_string(),
            signature: encode_base64(signature.as_ref()),
            ..InstallerDescriptor::default()
        }
    }

    fn status_for(descriptor: InstallerDescriptor) -> UpdateStatus {
        serde_json::from_value(json!({
            "current_version": "0.1.6",
            "latest_version": descriptor.version,
            "update_available": true,
            "checked_at": "2026-02-01T09:00:00Z",
            "error": "",
            "installer": descriptor,
        }))
        .unwrap()
    }

    fn temp_path(tag: &str) -> (PathBuf, PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "sql-audit-update-freshness-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("next-key.json");
        (dir, path)
    }

    #[test]
    fn expired_descriptor_is_refused_and_future_expires_is_accepted() {
        let (pair, public) = test_key([13u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let body = b"installer";
        let now = DateTime::parse_from_rfc3339("2026-02-01T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let mut expired = signed_descriptor(&pair, "test-key", "0.1.7", body);
        expired.expires = "2026-01-31T09:00:00Z".into();
        let mut status = status_for(expired);
        verify_update_status_with_path(&mut status, trust, None, now);
        assert_eq!(status.offered_latest(), None);

        let mut valid = signed_descriptor(&pair, "test-key", "0.1.7", body);
        valid.expires = "2026-02-02T09:00:00Z".into();
        let mut status = status_for(valid);
        verify_update_status_with_path(&mut status, trust, None, now);
        assert_eq!(status.offered_latest(), Some("0.1.7"));

        // Top-level expiry from a newer control plane is enforced too.
        let top_level = signed_descriptor(&pair, "test-key", "0.1.7", body);
        let mut status = status_for(top_level);
        status.expires = "2026-01-31T09:00:00Z".into();
        verify_update_status_with_path(&mut status, trust, None, now);
        assert_eq!(status.offered_latest(), None);
    }

    #[test]
    fn next_key_is_persisted_after_a_valid_manifest_and_accepts_a_next_key_signed_update() {
        let (pinned_pair, pinned_public) = test_key([21u8; 32]);
        let (next_pair, next_public) = test_key([22u8; 32]);
        let trust = ReleaseTrust {
            public_key: &pinned_public,
            key_id: "test-key",
        };
        let body = b"installer";
        let now = DateTime::parse_from_rfc3339("2026-02-01T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (dir, path) = temp_path("persist");

        let mut first = signed_descriptor(&pinned_pair, "test-key", "0.1.7", body);
        first.expires = "2026-02-02T09:00:00Z".into();
        first.next_key = Some(NextKey {
            key_id: "next-key".into(),
            public_key: encode_base64(&next_public),
        });
        let mut status = status_for(first);
        verify_update_status_with_path(&mut status, trust, Some(&path), now);
        assert_eq!(status.offered_latest(), Some("0.1.7"));
        let stored: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stored["key_id"], "next-key");
        assert_eq!(stored["public_key"], encode_base64(&next_public));

        let mut rotated = signed_descriptor(&next_pair, "next-key", "0.1.8", body);
        rotated.expires = "2026-02-02T09:00:00Z".into();
        let mut status = status_for(rotated);
        verify_update_status_with_path(&mut status, trust, Some(&path), now);
        assert_eq!(status.offered_latest(), Some("0.1.8"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_key_on_a_tampered_or_expired_manifest_is_ignored() {
        let (pinned_pair, pinned_public) = test_key([31u8; 32]);
        let (_, next_public) = test_key([32u8; 32]);
        let trust = ReleaseTrust {
            public_key: &pinned_public,
            key_id: "test-key",
        };
        let body = b"installer";
        let now = DateTime::parse_from_rfc3339("2026-02-01T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let next_key = NextKey {
            key_id: "next-key".into(),
            public_key: encode_base64(&next_public),
        };

        let (dir, path) = temp_path("tampered");
        let mut tampered = signed_descriptor(&pinned_pair, "test-key", "0.1.7", body);
        tampered.version = "0.1.8".into();
        tampered.expires = "2026-02-02T09:00:00Z".into();
        tampered.next_key = Some(next_key.clone());
        let mut status = status_for(tampered);
        verify_update_status_with_path(&mut status, trust, Some(&path), now);
        assert_eq!(status.offered_latest(), None);
        assert!(!path.exists(), "tampered manifest persisted next_key");
        let _ = std::fs::remove_dir_all(&dir);

        let (dir, path) = temp_path("expired");
        let mut expired = signed_descriptor(&pinned_pair, "test-key", "0.1.7", body);
        expired.expires = "2026-01-31T09:00:00Z".into();
        expired.next_key = Some(next_key);
        let mut status = status_for(expired);
        verify_update_status_with_path(&mut status, trust, Some(&path), now);
        assert_eq!(status.offered_latest(), None);
        assert!(!path.exists(), "expired manifest persisted next_key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installer_download_refuses_an_expired_descriptor() {
        let (pair, public) = test_key([41u8; 32]);
        let trust = ReleaseTrust {
            public_key: &public,
            key_id: "test-key",
        };
        let body = b"MZ signed installer";
        let mut expired = signed_descriptor(&pair, "test-key", "0.1.7", body);
        expired.expires = "2000-01-01T00:00:00Z".into();
        assert!(verify_installer_download(body, Some(&expired), trust).is_err());
        let mut valid = signed_descriptor(&pair, "test-key", "0.1.7", body);
        valid.expires = "2099-01-01T00:00:00Z".into();
        assert!(verify_installer_download(body, Some(&valid), trust).is_ok());
    }

    fn env_lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn server_config_parse_and_write_round_trip() {
        let parsed = parse_server_config(
            "# server\n\nurl = https://cp.example:8443/\nunknown=1\nca_cert = /etc/ca.pem\nurl=https://other.example/  \n",
        );
        assert_eq!(
            parsed,
            ServerConfig {
                url: Some("https://other.example".into()),
                ca_cert: Some("/etc/ca.pem".into()),
            }
        );
        let cleared = parse_server_config("url=https://cp.example\nurl=\nca_cert=/a.pem\nca_cert=  \n");
        assert_eq!(cleared, ServerConfig::default());

        let config = ServerConfig {
            url: Some("https://cp.example:8443".into()),
            ca_cert: Some("server-ca.pem".into()),
        };
        let text = server_config_contents(&config);
        assert_eq!(
            text,
            "url=https://cp.example:8443\nca_cert=server-ca.pem\n"
        );
        assert_eq!(parse_server_config(&text), config);
        assert_eq!(server_config_contents(&ServerConfig::default()), "");
        assert_eq!(
            parse_server_config(&server_config_contents(&ServerConfig::default())),
            ServerConfig::default()
        );
    }

    #[test]
    fn server_config_paths_follow_platform_conventions() {
        let windows = env_lookup(&[("APPDATA", "C:\\Users\\ana\\AppData\\Roaming")]);
        assert_eq!(
            server_config_path_for(ApiBaseConfigPlatform::Windows, &windows),
            Some(
                PathBuf::from("C:\\Users\\ana\\AppData\\Roaming")
                    .join("SQL Audit Platform")
                    .join("server.conf")
            )
        );
        assert_eq!(
            server_config_path_for(ApiBaseConfigPlatform::Windows, env_lookup(&[])),
            None
        );
        let xdg = env_lookup(&[
            ("XDG_CONFIG_HOME", "/xdg"),
            ("HOME", "/home/ana"),
        ]);
        assert_eq!(
            server_config_path_for(ApiBaseConfigPlatform::Unix, &xdg),
            Some(PathBuf::from("/xdg").join("sql-audit").join("server.conf"))
        );
        let home = env_lookup(&[("HOME", "/home/ana")]);
        assert_eq!(
            server_config_path_for(ApiBaseConfigPlatform::Unix, &home),
            Some(
                PathBuf::from("/home/ana")
                    .join(".config")
                    .join("sql-audit")
                    .join("server.conf")
            )
        );
        assert_eq!(
            server_config_path_for(ApiBaseConfigPlatform::Unix, env_lookup(&[])),
            None
        );
    }

    #[test]
    fn server_url_validation_normalizes_and_rejects_remote_plaintext() {
        assert_eq!(
            validate_api_base("  https://cp.example:8443/  ").unwrap(),
            "https://cp.example:8443"
        );
        for loopback in [
            "http://127.0.0.1:8080/",
            "http://localhost:9000",
            "http://[::1]:8080",
        ] {
            assert!(validate_api_base(loopback).is_ok(), "{loopback}");
        }
        assert!(base_is_loopback("http://127.0.0.1:8080"));
        assert!(base_is_loopback("https://localhost:8443"));
        assert!(base_is_loopback("https://[::1]:8443"));
        assert!(!base_is_loopback("https://cp.example:8443"));
        assert!(!base_is_loopback("not a url"));

        let error = validate_api_base("http://192.0.2.10:8080/").unwrap_err();
        assert!(error.contains("192.0.2.10"), "{error}");
        assert!(error.contains("https://"), "{error}");
        assert!(!error.is_empty());
        for invalid in ["", "   ", "ftp://cp.example", "cp.example:8443", "http://"] {
            assert!(validate_api_base(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn api_base_resolution_prefers_saved_config_between_env_and_installer() {
        let saved = ServerConfig {
            url: Some("https://saved.example:8443/".into()),
            ca_cert: None,
        };
        let resolved = resolve_api_base_with_sources(
            strings(&["sql-audit-desktop"]),
            None,
            Some(&saved),
            Some("http://127.0.0.1:9999"),
        );
        assert_eq!(resolved.value, "https://saved.example:8443");
        assert_eq!(resolved.source, ApiBaseSource::ServerConfig);

        let resolved = resolve_api_base_with_sources(
            strings(&["sql-audit-desktop"]),
            Some("https://env.example:8443/".into()),
            Some(&saved),
            Some("http://127.0.0.1:9999"),
        );
        assert_eq!(resolved.value, "https://env.example:8443");
        assert_eq!(resolved.source, ApiBaseSource::Env);

        let resolved = resolve_api_base_with_sources(
            strings(&["sql-audit-desktop", "--api", "https://flag.example:9443/"]),
            Some("https://env.example:8443".into()),
            Some(&saved),
            Some("http://127.0.0.1:9999"),
        );
        assert_eq!(resolved.value, "https://flag.example:9443");
        assert_eq!(resolved.source, ApiBaseSource::Flag);

        let invalid_saved = ServerConfig {
            url: Some("http://192.0.2.10:8080".into()),
            ca_cert: None,
        };
        let resolved = resolve_api_base_with_sources(
            strings(&["sql-audit-desktop"]),
            None,
            Some(&invalid_saved),
            Some("https://installer.example:8443/"),
        );
        assert_eq!(resolved.value, "https://installer.example:8443");
        assert_eq!(resolved.source, ApiBaseSource::Installer);

        let resolved = resolve_api_base_with_sources(
            strings(&["sql-audit-desktop"]),
            None,
            None,
            None,
        );
        assert_eq!(resolved.value, DEFAULT_API_BASE);
        assert_eq!(resolved.source, ApiBaseSource::Default);
    }

    #[test]
    fn ca_resolution_prefers_explicit_then_saved_relative_to_config_dir() {
        let saved = ServerConfig {
            url: None,
            ca_cert: Some("server-ca.pem".into()),
        };
        let dir = temp_test_dir("saved-ca");
        let config_path = dir.join("server.conf");
        let expected = dir.join("server-ca.pem");
        assert_eq!(
            resolve_ca_cert_with_config(
                &strings(&["sql-audit-desktop"]),
                None,
                Some(&saved),
                Some(&config_path)
            ),
            Some(expected.display().to_string())
        );
        let absolute_path = dir.join("absolute-ca.pem");
        let absolute = ServerConfig {
            url: None,
            ca_cert: Some(absolute_path.display().to_string()),
        };
        assert_eq!(
            resolve_ca_cert_with_config(
                &strings(&["sql-audit-desktop"]),
                None,
                Some(&absolute),
                Some(&config_path)
            ),
            Some(absolute_path.display().to_string())
        );
        assert_eq!(
            resolve_ca_cert_with_config(
                &strings(&["sql-audit-desktop", "--ca-cert", "/flag.pem"]),
                Some("/env.pem".into()),
                Some(&absolute),
                Some(&config_path)
            ),
            Some("/flag.pem".to_string())
        );
        assert_eq!(
            resolve_ca_cert_with_config(
                &strings(&["sql-audit-desktop"]),
                Some(" /env.pem ".into()),
                Some(&absolute),
                Some(&config_path)
            ),
            Some("/env.pem".to_string())
        );
        assert_eq!(
            resolve_ca_cert_with_config(
                &strings(&["sql-audit-desktop"]),
                None,
                None,
                Some(&config_path)
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn server_settings_save_imports_ca_and_removes_it_when_cleared() {
        let dir = temp_test_dir("server-save");
        let source_dir = temp_test_dir("server-save-source");
        let config_path = dir.join("server.conf");
        let imported = dir.join("server-ca.pem");
        let (ca_cert, _) = test_ca();
        let pem = ca_cert.pem();
        let source_ca = source_dir.join("custom-ca.pem");
        std::fs::write(&source_ca, &pem).unwrap();

        let saved = save_server_settings(
            &config_path,
            "  https://cp.example:8443/ ",
            source_ca.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            saved,
            ServerConfig {
                url: Some("https://cp.example:8443".into()),
                ca_cert: Some("server-ca.pem".into()),
            }
        );
        assert_eq!(
            std::fs::read_to_string(&config_path).unwrap(),
            "url=https://cp.example:8443\nca_cert=server-ca.pem\n"
        );
        assert_eq!(std::fs::read(&imported).unwrap(), pem.as_bytes());
        let entries: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries.iter().all(|name| !name.ends_with(".tmp")),
            "{entries:?}"
        );

        // Invalid URL or CA keep the existing config and imported CA untouched.
        let previous_config = std::fs::read_to_string(&config_path).unwrap();
        let previous_ca = std::fs::read(&imported).unwrap();
        assert!(save_server_settings(&config_path, "http://192.0.2.10:8080", source_ca.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), previous_config);
        assert_eq!(std::fs::read(&imported).unwrap(), previous_ca);
        let junk = source_dir.join("junk.pem");
        std::fs::write(&junk, "not a certificate\n").unwrap();
        assert!(save_server_settings(&config_path, "https://cp.example:9443", junk.to_str().unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(&config_path).unwrap(), previous_config);
        assert_eq!(std::fs::read(&imported).unwrap(), previous_ca);

        // Clearing the CA removes the key and the imported file.
        let saved = save_server_settings(&config_path, "https://cp.example:8443", "  ").unwrap();
        assert_eq!(
            saved,
            ServerConfig {
                url: Some("https://cp.example:8443".into()),
                ca_cert: None,
            }
        );
        assert_eq!(
            std::fs::read_to_string(&config_path).unwrap(),
            "url=https://cp.example:8443\n"
        );
        assert!(!imported.exists());

        // A rejected first save leaves no config or CA behind.
        let fresh_dir = temp_test_dir("server-save-fresh");
        let fresh_config = fresh_dir.join("server.conf");
        assert!(save_server_settings(&fresh_config, "", "").is_err());
        assert!(!fresh_config.exists());
        assert!(!fresh_dir.join("server-ca.pem").exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&source_dir);
        let _ = std::fs::remove_dir_all(&fresh_dir);
    }

    fn token_with_platform_base(
        args: &[&str],
        platform: TokenPlatform,
        env: &[(&str, &str)],
        files: &[(&str, &str)],
        base: &str,
    ) -> Option<String> {
        let mut argv = vec!["sql-audit-desktop"];
        argv.extend_from_slice(args);
        let env_lookup = |name: &str| {
            env.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        };
        resolve_token_for_base(
            &strings(&argv),
            &env_lookup,
            platform,
            |path| {
                files
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, c)| c.to_string())
            },
            base,
        )
    }

    #[test]
    fn local_admin_token_is_only_read_for_loopback_resolved_base() {
        let appdata = "C:\\Users\\u\\AppData\\Roaming";
        let appdata_token = "C:\\Users\\u\\AppData\\Roaming\\SQL Audit Platform\\admin.token";
        let env = [("APPDATA", appdata)];
        let files = [(appdata_token, "local-admin")];

        // Remote base: local admin.token search paths are never read.
        assert_eq!(
            token_with_platform_base(
                &[],
                TokenPlatform::Windows,
                &env,
                &files,
                "https://cp.example:8443"
            ),
            None
        );
        // Explicit sources still work for a remote base.
        assert_eq!(
            token_with_platform_base(
                &["--token-file", "remote.tok"],
                TokenPlatform::Windows,
                &env,
                &[("remote.tok", " remote-token\n"), (appdata_token, "local")],
                "https://cp.example:8443"
            )
            .as_deref(),
            Some("remote-token")
        );
        assert_eq!(
            token_with_platform_base(
                &[],
                TokenPlatform::Windows,
                &[("SQLAUDIT_TOKEN_FILE", "remote.tok"), ("APPDATA", appdata)],
                &[("remote.tok", "env-file-token")],
                "https://cp.example:8443"
            )
            .as_deref(),
            Some("env-file-token")
        );
        assert_eq!(
            token_with_platform_base(
                &["--token", "explicit"],
                TokenPlatform::Windows,
                &env,
                &files,
                "https://cp.example:8443"
            )
            .as_deref(),
            Some("explicit")
        );
        // Loopback base: local paths are read as before.
        assert_eq!(
            token_with_platform_base(
                &[],
                TokenPlatform::Windows,
                &env,
                &files,
                "https://127.0.0.1:8080"
            )
            .as_deref(),
            Some("local-admin")
        );
        assert_eq!(
            token_with_platform_base(
                &[],
                TokenPlatform::Other,
                &[],
                &[(DEFAULT_TOKEN_FILE, "default-admin")],
                "https://localhost:8080"
            )
            .as_deref(),
            Some("default-admin")
        );
    }

    fn serve_https_response_once(
        cert: CertificateDer<'static>,
        key: Vec<u8>,
        status: u16,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<()>) {
        let config = rustls::ServerConfig::builder_with_provider(ring_crypto_provider().into())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert],
                rustls::pki_types::PrivateKeyDer::Pkcs8(
                    rustls::pki_types::PrivatePkcs8KeyDer::from(key),
                ),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
            let Ok(conn) = rustls::ServerConnection::new(config) else {
                return;
            };
            let mut tls = rustls::StreamOwned::new(conn, stream);
            let mut buf = [0u8; 4096];
            if tls.read(&mut buf).unwrap_or(0) == 0 {
                return;
            }
            let reason = if status == 200 { "OK" } else { "ERROR" };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = tls.write_all(response.as_bytes());
            let _ = tls.flush();
        });
        (format!("https://127.0.0.1:{port}"), handle)
    }

    fn test_server_material() -> (CertificateDer<'static>, Vec<u8>, (rcgen::Certificate, rcgen::KeyPair)) {
        let (ca_cert, ca_key) = test_ca();
        let mut server_dn = rcgen::DistinguishedName::new();
        server_dn.push(rcgen::DnType::CommonName, "localhost");
        let mut server_params =
            rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params.distinguished_name = server_dn;
        server_params
            .subject_alt_names
            .push(rcgen::SanType::IpAddress("127.0.0.1".parse().unwrap()));
        server_params.key_usages = vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::KeyEncipherment,
        ];
        server_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let server_key = rcgen::KeyPair::generate().unwrap();
        let server_cert = server_params
            .signed_by(&server_key, &ca_cert, &ca_key)
            .unwrap();
        (
            server_cert.into(),
            server_key.serialize_der(),
            (ca_cert, ca_key),
        )
    }

    #[test]
    fn probe_connection_accepts_ok_and_unauthorized_and_reports_tls_failure() {
        let (cert, key, (ca_cert, _)) = test_server_material();
        let dir = temp_test_dir("probe");
        let ca_path = dir.join("ca.pem");
        std::fs::write(&ca_path, ca_cert.pem()).unwrap();
        let tls = TlsConfig::from_ca_file(ca_path.to_str().unwrap()).unwrap();

        let (base, server) = serve_https_response_once(
            cert.clone(),
            key.clone(),
            200,
            "{\"event_count\":0,\"version\":\"0.1.73\"}",
        );
        let probe = probe_connection(&base, "", &tls).unwrap();
        assert_eq!(probe.status, 200);
        assert_eq!(probe.version.as_deref(), Some("0.1.73"));
        server.join().unwrap();

        let (base, server) = serve_https_response_once(
            cert.clone(),
            key.clone(),
            401,
            "{\"error\":\"unauthorized\"}",
        );
        let probe = probe_connection(&base, "", &tls).unwrap();
        assert_eq!(probe.status, 401);
        assert_eq!(probe.version, None);
        server.join().unwrap();

        let (base, server) = serve_https_response_once(cert, key, 200, "{\"event_count\":0}");
        let error = probe_connection(&base, "", &TlsConfig::default()).unwrap_err();
        assert!(!error.contains("token"), "{error}");
        server.join().unwrap();

        let error = probe_connection("http://192.0.2.10:8080", "", &tls).unwrap_err();
        assert!(error.contains("192.0.2.10"), "{error}");
        assert!(error.contains("https://"), "{error}");
        let error = probe_server_settings("https://cp.example:8443", "/missing/ca.pem", "")
            .unwrap_err();
        assert!(!error.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod portal_tls_api_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::path::PathBuf;
    use std::thread::JoinHandle;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sql-audit-portal-tls-{tag}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn request_complete(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        body.len() >= length
    }

    fn serve_once(
        status: &'static str,
        body: impl Into<String>,
    ) -> (String, JoinHandle<String>) {
        let body = body.into();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let read = stream.read(&mut buf).unwrap_or(0);
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if request_complete(&request) {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (base, handle)
    }

    fn requested_body(request: &str) -> Value {
        let (_, body) = request.split_once("\r\n\r\n").unwrap();
        serde_json::from_str(body).unwrap()
    }

    fn managed_json(host_matches: bool, days: i64) -> String {
        format!(
            r#"{{"managed":true,"host_matches":{host_matches},"certificate":{{"subject":"CN=portal.example","issuer":"CN=Test CA","dns_names":["portal.example","www.portal.example"],"not_before":"2026-01-01T00:00:00Z","not_after":"2026-04-01T00:00:00Z","fingerprint_sha256":"aa:bb","days_remaining":{days}}}}}"#
        )
    }

    fn expected_certificate() -> PortalTlsCertificate {
        PortalTlsCertificate {
            subject: "CN=portal.example".into(),
            issuer: "CN=Test CA".into(),
            dns_names: vec!["portal.example".into(), "www.portal.example".into()],
            not_before: "2026-01-01T00:00:00Z".into(),
            not_after: "2026-04-01T00:00:00Z".into(),
            fingerprint_sha256: "aa:bb".into(),
            days_remaining: 12,
        }
    }

    #[test]
    fn portal_tls_settings_parser_reads_managed_and_not_managed_contracts() {
        let managed = parse_portal_tls_settings(managed_json(true, 12).as_bytes()).unwrap();
        assert_eq!(
            managed,
            PortalTlsSettings::Managed(PortalTlsManaged {
                host_matches: true,
                certificate: expected_certificate(),
            })
        );

        let not_managed = parse_portal_tls_settings(
            br#"{"managed":false,"reason":"controld does not terminate TLS"}"#,
        )
        .unwrap();
        assert_eq!(
            not_managed,
            PortalTlsSettings::NotManaged {
                reason: "controld does not terminate TLS".into(),
            }
        );

        let tolerant = parse_portal_tls_settings(
            br#"{"managed":true,"host_matches":false,"certificate":{"subject":null,"dns_names":null,"days_remaining":null}}"#,
        )
        .unwrap();
        let PortalTlsSettings::Managed(tolerant) = tolerant else {
            panic!("expected managed");
        };
        assert!(!tolerant.host_matches);
        assert!(tolerant.certificate.subject.is_empty());
        assert!(tolerant.certificate.dns_names.is_empty());
        assert_eq!(tolerant.certificate.days_remaining, 0);

        let missing_certificate = parse_portal_tls_settings(br#"{"managed":true}"#).unwrap_err();
        assert!(!missing_certificate.is_empty());
        assert!(parse_portal_tls_settings(b"not json").is_err());
    }

    #[test]
    fn portal_tls_update_parser_requires_ok_and_certificate() {
        let body = format!(
            r#"{{"ok":true,"host_matches":false,"certificate":{}}}"#,
            r#"{"subject":"CN=portal.example","issuer":"CN=Test CA","dns_names":["portal.example","www.portal.example"],"not_before":"2026-01-01T00:00:00Z","not_after":"2026-04-01T00:00:00Z","fingerprint_sha256":"aa:bb","days_remaining":12}"#
        );
        let updated = parse_portal_tls_update(body.as_bytes()).unwrap();
        assert!(!updated.host_matches);
        assert_eq!(updated.certificate, expected_certificate());

        let not_ok = format!(
            r#"{{"ok":false,"host_matches":true,"certificate":{}}}"#,
            r#"{"subject":"CN=x"}"#
        );
        assert!(parse_portal_tls_update(not_ok.as_bytes()).is_err());
        assert!(parse_portal_tls_update(br#"{"ok":true}"#).is_err());
        assert!(parse_portal_tls_update(b"nope").is_err());
    }

    #[test]
    fn portal_tls_request_body_is_the_exact_contract() {
        assert_eq!(
            portal_tls_update_body("CERT PEM", "KEY PEM"),
            json!({"cert_pem": "CERT PEM", "key_pem": "KEY PEM"})
        );
        assert_eq!(PORTAL_TLS_MAX_PEM_BYTES, 128 * 1024);
        assert_eq!(PORTAL_TLS_PATH, "/api/settings/tls");
    }

    #[test]
    fn portal_tls_paths_validate_and_read_utf8_pem_with_size_limit() {
        let dir = TempDir::new("paths");
        let cert = dir.path().join("portal.crt");
        let key = dir.path().join("portal.key");
        let cert_pem = "-----BEGIN CERTIFICATE-----\nCERT\n-----END CERTIFICATE-----\n";
        let key_pem = "-----BEGIN PRIVATE KEY-----\nKEY\n-----END PRIVATE KEY-----\n";
        std::fs::write(&cert, cert_pem).unwrap();
        std::fs::write(&key, key_pem).unwrap();

        let cert_arg = format!("  {}  ", cert.display());
        let key_arg = format!("  {}  ", key.display());
        assert_eq!(
            read_portal_tls_paths(&cert_arg, &key_arg).unwrap(),
            (cert_pem.to_string(), key_pem.to_string())
        );

        let empty_cert = read_portal_tls_paths("  ", &key_arg).unwrap_err();
        assert_eq!(empty_cert, i18n::t("api.tls_cert_path_required"));
        let empty_key = read_portal_tls_paths(&cert_arg, "").unwrap_err();
        assert_eq!(empty_key, i18n::t("api.tls_key_path_required"));

        let missing = dir.path().join("missing.pem");
        let err = read_portal_tls_pem(missing.to_str().unwrap()).unwrap_err();
        assert!(err.contains("missing.pem"), "{err}");
        assert_eq!(err, i18n::t_fmt("api.tls_path_missing", &[("path", missing.to_str().unwrap())]));

        let oversized = dir.path().join("oversized.pem");
        std::fs::write(&oversized, vec![b'a'; PORTAL_TLS_MAX_PEM_BYTES + 1]).unwrap();
        let err = read_portal_tls_pem(oversized.to_str().unwrap()).unwrap_err();
        assert!(err.contains("oversized.pem"), "{err}");
        assert!(err.contains("128 KiB"), "{err}");
        assert_eq!(
            err,
            i18n::t_fmt(
                "api.tls_path_too_large",
                &[("path", oversized.to_str().unwrap()), ("limit", "128 KiB")]
            )
        );

        let invalid_utf8 = dir.path().join("binary.pem");
        std::fs::write(&invalid_utf8, [0xff, 0xfe, 0x00]).unwrap();
        let err = read_portal_tls_pem(invalid_utf8.to_str().unwrap()).unwrap_err();
        assert_eq!(
            err,
            i18n::t_fmt(
                "api.tls_path_not_utf8",
                &[("path", invalid_utf8.to_str().unwrap())]
            )
        );

        let directory = dir.path().join("folder");
        std::fs::create_dir_all(&directory).unwrap();
        let err = read_portal_tls_pem(directory.to_str().unwrap()).unwrap_err();
        assert!(err.contains("folder"), "{err}");
    }

    #[test]
    fn portal_tls_error_mapping_localizes_known_backend_errors() {
        for (detail, expected) in [
            ("invalid certificate", "El certificado no es válido (PEM X.509)"),
            ("invalid private key", "La clave privada no es válida"),
            ("certificate and key do not match", "El certificado y la clave privada no corresponden"),
            ("certificate is expired", "El certificado está vencido"),
            ("certificate is not yet valid", "El certificado todavía no es válido"),
            (
                "certificate does not match host portal.example",
                "El certificado no coincide con el host portal.example",
            ),
            (
                "portal tls is not managed by controld",
                "El TLS del portal no lo gestiona controld",
            ),
        ] {
            assert_eq!(
                map_portal_tls_error(detail).as_deref(),
                Some(expected),
                "{detail}"
            );
        }
        assert_eq!(
            map_portal_tls_error("  certificate is expired\n").as_deref(),
            Some("El certificado está vencido")
        );
        assert_eq!(map_portal_tls_error("something else"), None);
    }

    #[test]
    fn portal_tls_wire_contract_reads_and_puts_and_maps_errors() {
        let tls = TlsConfig::default();
        let (base, server) = serve_once("200 OK", managed_json(true, 12));
        let settings = fetch_portal_tls(&base, "tok", &tls).unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("GET /api/settings/tls HTTP/1.1\r\n"), "{request}");
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer tok\r\n"));
        let PortalTlsSettings::Managed(managed) = settings else {
            panic!("expected managed");
        };
        assert!(managed.host_matches);
        assert_eq!(managed.certificate, expected_certificate());

        let dir = TempDir::new("wire");
        let cert = dir.path().join("portal.crt");
        let key = dir.path().join("portal.key");
        let cert_pem = "CERT FILE\n";
        let key_pem = "KEY FILE\n";
        std::fs::write(&cert, cert_pem).unwrap();
        std::fs::write(&key, key_pem).unwrap();
        let update_body = format!(
            r#"{{"ok":true,"host_matches":false,"certificate":{}}}"#,
            r#"{"subject":"CN=portal.example","issuer":"CN=Test CA","dns_names":["portal.example","www.portal.example"],"not_before":"2026-01-01T00:00:00Z","not_after":"2026-04-01T00:00:00Z","fingerprint_sha256":"aa:bb","days_remaining":12}"#
        );
        let (base, server) = serve_once("200 OK", update_body);
        let updated = update_portal_tls(
            &base,
            "tok",
            &tls,
            cert.to_str().unwrap(),
            key.to_str().unwrap(),
        )
        .unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("PUT /api/settings/tls HTTP/1.1\r\n"), "{request}");
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer tok\r\n"));
        assert_eq!(
            requested_body(&request),
            json!({"cert_pem": cert_pem, "key_pem": key_pem})
        );
        assert!(!updated.host_matches);
        assert_eq!(updated.certificate, expected_certificate());

        let (base, server) = serve_once(
            "400 Bad Request",
            r#"{"error":"certificate and key do not match"}"#,
        );
        let err = update_portal_tls(
            &base,
            "tok",
            &tls,
            cert.to_str().unwrap(),
            key.to_str().unwrap(),
        )
        .unwrap_err();
        let request = server.join().unwrap();
        assert_eq!(err, "El certificado y la clave privada no corresponden");
        assert!(!err.contains("KEY FILE"), "{err}");
        assert!(request.starts_with("PUT /api/settings/tls HTTP/1.1\r\n"));

        let (base, server) = serve_once(
            "409 Conflict",
            r#"{"error":"portal tls is not managed by controld"}"#,
        );
        let err = update_portal_tls(
            &base,
            "tok",
            &tls,
            cert.to_str().unwrap(),
            key.to_str().unwrap(),
        )
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "El TLS del portal no lo gestiona controld");

        let (base, server) = serve_once(
            "400 Bad Request",
            r#"{"error":"certificate does not match host portal.example"}"#,
        );
        let err = update_portal_tls(
            &base,
            "tok",
            &tls,
            cert.to_str().unwrap(),
            key.to_str().unwrap(),
        )
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(err, "El certificado no coincide con el host portal.example");
    }

    #[test]
    fn portal_tls_i18n_keys_exist_in_both_locales() {
        fn value<'a>(table: &'a [(&str, &str)], key: &str) -> Option<&'a str> {
            table
                .iter()
                .find(|(entry, _)| *entry == key)
                .map(|(_, text)| *text)
        }
        for key in [
            "api.invalid_tls_response",
            "api.tls_error_invalid_certificate",
            "api.tls_error_invalid_key",
            "api.tls_error_mismatch",
            "api.tls_error_expired",
            "api.tls_error_not_yet_valid",
            "api.tls_error_host_mismatch",
            "api.tls_error_not_managed",
            "api.tls_cert_path_required",
            "api.tls_key_path_required",
            "api.tls_path_missing",
            "api.tls_path_unreadable",
            "api.tls_path_too_large",
            "api.tls_path_not_utf8",
        ] {
            assert!(
                value(crate::i18n::tables::api::ES, key).is_some_and(|text| !text.trim().is_empty()),
                "missing ES key {key}"
            );
            assert!(
                value(crate::i18n::tables::api::EN, key).is_some_and(|text| !text.trim().is_empty()),
                "missing EN key {key}"
            );
        }
    }
}
