//! Core library of the SQL Audit agent: collect, buffer and report only (ADR A1).
//!
//! Pipeline: [`Source`] -> [`DiskBuffer`] (S8) -> [`Reporter`] (gRPC to controld).

mod buffer;
mod client;
mod mock;
mod source;
mod sqlserver;
mod sqlserver_cursor;
mod sqlserver_map;

pub use buffer::{AsyncBuffer, BufferError, DiskBuffer};
pub use client::{Backoff, ClientConfig, ClientError, Reporter, TlsConfig};
pub use mock::MockSource;
pub use source::{Source, SourceError};
pub use sqlserver::{SqlServerConfig, SqlServerSource};
pub use sqlserver_cursor::{Cursor, Position};
pub use sqlserver_map::{classify, normalize, AuditRow};

/// Generated gRPC/protobuf types for the `audit.v1` contract.
#[allow(clippy::all, clippy::pedantic)]
pub mod pb {
    tonic::include_proto!("audit.v1");
}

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
}
