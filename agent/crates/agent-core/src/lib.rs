//! Core library of the SQL Audit agent: collect, buffer and report only (ADR A1).
//!
//! Pipeline: [`Source`] -> [`DiskBuffer`] (S8) -> [`Reporter`] (gRPC to controld).

mod apply;
mod audit_health;
mod audit_paths;
mod audit_spec;
mod buffer;
mod categories;
mod client;
mod exclusions;
mod host_os;
mod logs;
mod mock;
mod orders;
mod renewal;
pub mod safefs;
mod secret;
mod source;
mod sqlserver;
mod sqlserver_baseline;
mod sqlserver_cursor;
mod sqlserver_files;
mod sqlserver_inventory;
mod sqlserver_map;
mod sqlserver_paging;
mod turn;
mod update;

pub use apply::{
    is_rejected, record_rejected, record_staged, staged_file_path, Applier, ApplyError, Clock,
    FileOps, RealFs, RealVersionProbe, StartupAction, SystemClock, VersionProbe,
    CONFIRMATION_TIMEOUT, MAX_ATTEMPTS, VERSION_PROBE_TIMEOUT,
};
pub use audit_health::{
    build_health, parse_error_code, AuditHealthCollector, AuditHealthProvider, CatalogAudit,
    FixedDrive, PathObservation, SharedPollHealth, SqlHealth,
};
pub use audit_paths::{
    audit_entries, discover_audits, discovery_json, discovery_report, path_state_path,
    selected_paths, AuditCatalogRow, AuditDiscovery, AuditEntry, AuditPathSetting, MultiPathConfig,
    MultiPathSource, PathChange, PathSet, SqlServerDiscovery, REDISCOVERY_INTERVAL,
};
pub use audit_spec::{
    build_database_specs, build_server_specs, build_spec_state, AuditSpecProvider, SpecRow,
    MAX_DATABASES, PLATFORM_SPEC_PREFIX, SPEC_EVERY_HEARTBEATS,
};
pub use buffer::{AsyncBuffer, BufferError, DiskBuffer};
pub use categories::{from_proto as categories_from_proto, SharedCategories};
pub use client::{
    probe_endpoint, Backoff, ClientConfig, ClientError, HeartbeatObserver, Reporter, TlsConfig,
    HEARTBEAT_INTERVAL,
};
pub use exclusions::{
    build_predicates, clamp_refresh, glob_to_like, FileRuleStore, Predicates, RuleSource,
    RuleStore, SharedExclusions, SELF_APPLICATION,
};
pub use host_os::HostOs;
pub use logs::{
    now_unix_ms, redact, truncate_utf8, LogBuffer, LogEntry, LOG_BATCH_ENTRIES, LOG_FLUSH_ENTRIES,
    MAX_LOG_BYTES, MAX_LOG_ENTRIES, MAX_LOG_MESSAGE_BYTES, MAX_SPOOL_BYTES,
};
pub use mock::MockSource;
pub use orders::{
    empty_inventory_state, failed_read_state, listed_state, OrderLedger, RemoteActions,
    RestartGuard,
};
pub use renewal::{
    generate_csr, install_renewal, parse_client_certificate, renewal_check_delay, renewal_needed,
    validate_renewal_response, ClientCertificate, NewKey, RenewalError, ValidatedRenewal,
    RENEWAL_CHECK_INTERVAL, RENEWAL_CHECK_JITTER, RENEWAL_TIMEOUT, RENEWAL_WINDOW,
};
pub use secret::{
    decrypt as decrypt_secret, encrypt as encrypt_secret, load_or_create_key, read_key,
    SecretError, ENC_PREFIX, KEY_FILE_NAME,
};
pub use source::{Source, SourceError};
pub use sqlserver::{
    check_sql_server, AuditFiles, Peek, Secret, SqlAuth, SqlCheck, SqlConnection, SqlServerConfig,
    SqlServerSource,
};
pub use sqlserver_baseline::{
    batch_baseline, database_items, database_principal_items, login_items, permission_items,
    role_items, send_baseline_snapshot, server_config_items, BaselineError, BaselineGroup,
    BaselineSendOutcome, ConfigRow, DatabasePrincipalRow, DatabaseRow, LoginRow, PermissionRow,
    RoleMemberRow, BASELINE_BATCH_ITEMS, BASELINE_INTERVAL, BASELINE_MAX_ITEMS,
    BASELINE_MAX_KEY_BYTES, BASELINE_MAX_VALUE_BYTES, BASELINE_TIMEOUT,
};
pub use sqlserver_cursor::{initial_cursor, Cursor, Position, StartFrom};
pub use sqlserver_inventory::{
    batch_inventory, map_inventory, ClassificationRow, InventoryBatchTooLarge, InventoryColumnRow,
    INVENTORY_BATCH_TABLES, INVENTORY_INTERVAL, INVENTORY_TIMEOUT,
};
pub use sqlserver_map::{category_selected, classify, normalize, AuditRow};
pub use turn::{PathReader, Turn};
pub use update::{
    staging_dir, AgentUpdater, ApplyOutcome, ApplyRequest, ApplyStep, StagedUpdate, UpdateError,
    UPDATE_CHECK_INTERVAL,
};

/// Generated gRPC/protobuf types for the `audit.v1` contract.
#[allow(clippy::all, clippy::pedantic)]
pub mod pb {
    tonic::include_proto!("audit.v1");
}

/// Product version compiled into the agent: `SQLAUDIT_VERSION` at build time,
/// falling back to the crate version when it is unset.
pub const VERSION: &str = env!("SQLAUDIT_VERSION");

/// Returns the crate name.
pub fn name() -> &'static str {
    "agent-core"
}

#[cfg(test)]
mod tests {
    use super::pb::{AuditEvent, Category, Engine};
    use prost::Message;

    #[test]
    fn audit_event_round_trips() {
        let event = AuditEvent {
            id: "evt-1".into(),
            instance_id: "inst-1".into(),
            database_name: Some("orders".into()),
            engine: Engine::SqlServer as i32,
            category: Category::Login as i32,
            action: "LOGIN_FAILED".into(),
            principal: "sa".into(),
            sequence_no: 42,
            ..Default::default()
        };

        let decoded = AuditEvent::decode(event.encode_to_vec().as_slice()).unwrap();

        assert_eq!(decoded, event);
        assert_eq!(decoded.database_name.as_deref(), Some("orders"));
        assert_eq!(decoded.client_host, None);
        assert_eq!(decoded.received_at, None);
    }

    #[test]
    fn agent_log_entry_round_trips() {
        let entry =
            crate::logs::LogEntry::new(1_764_000_000_123, "warn", "agent_core::client", "x");
        let pb = entry.to_pb();
        let decoded = crate::pb::AgentLogEntry::decode(pb.encode_to_vec().as_slice()).unwrap();
        assert_eq!(decoded, pb);
        assert_eq!(decoded.timestamp_unix_ms, 1_764_000_000_123);
        assert_eq!(decoded.level, "warn");
        assert_eq!(decoded.target, "agent_core::client");
        assert_eq!(decoded.message, "x");
    }

    #[test]
    fn version_is_injected_or_falls_back_to_crate_version() {
        assert!(!super::VERSION.is_empty());
        match std::env::var("SQLAUDIT_VERSION") {
            Ok(injected) if !injected.trim().is_empty() => {
                assert_eq!(super::VERSION, injected.trim());
            }
            _ => assert_eq!(super::VERSION, env!("CARGO_PKG_VERSION")),
        }
    }
}
