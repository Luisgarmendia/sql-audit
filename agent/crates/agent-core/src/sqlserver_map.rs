//! Pure normalization of SQL Server Audit rows into the canonical event (ADR A5).
//!
//! No I/O and no business logic: only the mapping table from `action_id` /
//! `class_type` to category and action name, and the field promotion.

use crate::pb::{AuditEvent, Category, Engine};
use chrono::NaiveDateTime;
use prost_types::Timestamp;

/// One row of `sys.fn_get_audit_file`, restricted to the columns the agent reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditRow {
    pub event_time: NaiveDateTime,
    pub action_id: Option<String>,
    pub class_type: Option<String>,
    pub succeeded: bool,
    pub session_id: Option<i32>,
    pub server_principal_name: Option<String>,
    pub database_name: Option<String>,
    pub schema_name: Option<String>,
    pub object_name: Option<String>,
    pub client_ip: Option<String>,
    pub statement: Option<String>,
    pub additional_information: Option<String>,
    pub file_name: Option<String>,
    pub audit_file_offset: i64,
    /// Row within one audit record (records with many statements span several rows).
    pub sequence_number: i64,
}

fn clean(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn object_kind(class_type: Option<&str>) -> &'static str {
    match class_type.map(|c| c.trim().to_ascii_uppercase()).as_deref() {
        Some("U") => "TABLE",
        Some("V") => "VIEW",
        Some("P" | "PC") => "PROCEDURE",
        Some("FN" | "IF" | "TF") => "FUNCTION",
        Some("TR") => "TRIGGER",
        Some("SC") => "SCHEMA",
        Some("DB") => "DATABASE",
        Some("LX") => "LOGIN",
        Some("US") => "USER",
        Some("RL") => "ROLE",
        Some("SO") => "SEQUENCE",
        _ => "OBJECT",
    }
}

/// Maps `action_id` and `class_type` to the canonical category and action name.
/// Unknown actions are `admin` and keep their `action_id` as the name.
pub fn classify(action_id: Option<&str>, class_type: Option<&str>) -> (Category, String) {
    let id = action_id
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_uppercase();
    let fixed = |c, a: &str| (c, a.to_string());
    match id.as_str() {
        "LGIS" => fixed(Category::Login, "LOGIN_SUCCEEDED"),
        "LGIF" => fixed(Category::Login, "LOGIN_FAILED"),
        "LGO" => fixed(Category::Login, "LOGOUT"),
        "CR" => (Category::Ddl, format!("CREATE_{}", object_kind(class_type))),
        "AL" => (Category::Ddl, format!("ALTER_{}", object_kind(class_type))),
        "DR" => (Category::Ddl, format!("DROP_{}", object_kind(class_type))),
        "G" | "GWG" => fixed(Category::Permission, "GRANT"),
        "R" | "RWG" => fixed(Category::Permission, "REVOKE"),
        "D" | "DWG" => fixed(Category::Permission, "DENY"),
        "SL" => fixed(Category::Dml, "SELECT"),
        "IN" => fixed(Category::Dml, "INSERT"),
        "UP" => fixed(Category::Dml, "UPDATE"),
        "DL" => fixed(Category::Dml, "DELETE"),
        "" => fixed(Category::Admin, "UNKNOWN"),
        other => (Category::Admin, other.to_string()),
    }
}

/// Collection scope: whether `category` is emitted. An empty `allowed` list means all.
pub fn category_selected(allowed: &[Category], category: Category) -> bool {
    allowed.is_empty() || allowed.contains(&category)
}

/// Builds the canonical event for `row`. `sequence_no` is assigned by the caller.
/// The event id is `<instance_id>-<sequence_no>`, so a replayed row keeps its id.
pub fn normalize(row: &AuditRow, instance_id: &str, sequence_no: u64) -> AuditEvent {
    let (category, action) = classify(row.action_id.as_deref(), row.class_type.as_deref());
    let object_name = match (clean(&row.schema_name), clean(&row.object_name)) {
        (Some(s), Some(o)) => Some(format!("{s}.{o}")),
        (None, Some(o)) => Some(o.to_string()),
        (Some(s), None) => Some(s.to_string()),
        (None, None) => None,
    };
    let raw = serde_json::json!({
        "event_time": row.event_time.format("%Y-%m-%dT%H:%M:%S%.9f").to_string(),
        "action_id": row.action_id,
        "class_type": row.class_type,
        "succeeded": row.succeeded,
        "session_id": row.session_id,
        "server_principal_name": row.server_principal_name,
        "database_name": row.database_name,
        "schema_name": row.schema_name,
        "object_name": row.object_name,
        "client_ip": row.client_ip,
        "statement": row.statement,
        "additional_information": row.additional_information,
        "file_name": row.file_name,
        "audit_file_offset": row.audit_file_offset,
    });
    let utc = row.event_time.and_utc();
    AuditEvent {
        id: format!("{instance_id}-{sequence_no}"),
        occurred_at: Some(Timestamp {
            seconds: utc.timestamp(),
            nanos: i32::try_from(utc.timestamp_subsec_nanos()).unwrap_or(0),
        }),
        instance_id: instance_id.to_string(),
        database_name: clean(&row.database_name).map(str::to_string),
        engine: Engine::SqlServer as i32,
        category: category as i32,
        action,
        principal: clean(&row.server_principal_name)
            .unwrap_or_default()
            .to_string(),
        client_host: clean(&row.client_ip).map(str::to_string),
        object_name,
        success: row.succeeded,
        severity: "info".into(),
        session_id: row.session_id.map(|s| s.to_string()).unwrap_or_default(),
        sequence_no,
        raw: raw.to_string(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn t() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2024, 3, 1)
            .unwrap()
            .and_hms_nano_opt(10, 20, 30, 123_456_700)
            .unwrap()
    }

    fn row(action: &str, class: &str) -> AuditRow {
        AuditRow {
            event_time: t(),
            action_id: Some(action.into()),
            class_type: Some(class.into()),
            succeeded: true,
            ..Default::default()
        }
    }

    #[test]
    fn mapping_table_covers_every_category() {
        let cases = [
            ("LGIS", "LX", Category::Login, "LOGIN_SUCCEEDED"),
            ("LGIF", "LX", Category::Login, "LOGIN_FAILED"),
            ("LGO", "LX", Category::Login, "LOGOUT"),
            ("CR", "U ", Category::Ddl, "CREATE_TABLE"),
            ("AL", "U ", Category::Ddl, "ALTER_TABLE"),
            ("DR", "U ", Category::Ddl, "DROP_TABLE"),
            ("CR", "V ", Category::Ddl, "CREATE_VIEW"),
            ("DR", "P ", Category::Ddl, "DROP_PROCEDURE"),
            ("AL", "XX", Category::Ddl, "ALTER_OBJECT"),
            ("G  ", "U ", Category::Permission, "GRANT"),
            ("GWG", "U ", Category::Permission, "GRANT"),
            ("R  ", "U ", Category::Permission, "REVOKE"),
            ("D  ", "U ", Category::Permission, "DENY"),
            ("SL", "U ", Category::Dml, "SELECT"),
            ("IN", "U ", Category::Dml, "INSERT"),
            ("UP", "U ", Category::Dml, "UPDATE"),
            ("DL", "U ", Category::Dml, "DELETE"),
            ("BA", "DB", Category::Admin, "BA"),
        ];
        for (id, class, cat, action) in cases {
            let (c, a) = classify(Some(id), Some(class));
            assert_eq!((c, a.as_str()), (cat, action), "{id}/{class}");
        }
    }

    #[test]
    fn category_selection_empty_means_all() {
        assert!(category_selected(&[], Category::Dml));
        assert!(category_selected(&[Category::Login], Category::Login));
        assert!(!category_selected(&[Category::Login], Category::Ddl));
    }

    #[test]
    fn unknown_and_missing_action_is_admin() {
        assert_eq!(
            classify(Some("ZZZZ"), None),
            (Category::Admin, "ZZZZ".to_string())
        );
        assert_eq!(
            classify(None, None),
            (Category::Admin, "UNKNOWN".to_string())
        );
        assert_eq!(
            classify(Some("  "), None),
            (Category::Admin, "UNKNOWN".to_string())
        );
    }

    #[test]
    fn normalize_promotes_fields() {
        let mut r = row("CR", "U ");
        r.server_principal_name = Some("alice".into());
        r.database_name = Some("orders".into());
        r.schema_name = Some("dbo".into());
        r.object_name = Some("t1".into());
        r.client_ip = Some("10.0.0.5".into());
        r.session_id = Some(57);
        let e = normalize(&r, "inst", 9);
        assert_eq!(e.id, "inst-9");
        assert_eq!(e.sequence_no, 9);
        assert_eq!(e.instance_id, "inst");
        assert_eq!(e.engine, Engine::SqlServer as i32);
        assert_eq!(e.category, Category::Ddl as i32);
        assert_eq!(e.action, "CREATE_TABLE");
        assert_eq!(e.principal, "alice");
        assert_eq!(e.database_name.as_deref(), Some("orders"));
        assert_eq!(e.object_name.as_deref(), Some("dbo.t1"));
        assert_eq!(e.client_host.as_deref(), Some("10.0.0.5"));
        assert!(e.success);
        assert_eq!(e.session_id, "57");
        assert_eq!(e.received_at, None);
        let ts = e.occurred_at.unwrap();
        assert_eq!(ts.seconds, t().and_utc().timestamp());
        assert_eq!(ts.nanos, 123_456_700);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["server_principal_name"], "alice");
        assert_eq!(raw["audit_file_offset"], 0);
    }

    #[test]
    fn null_and_blank_fields_become_absent() {
        let mut r = row("LGIF", "LX");
        r.succeeded = false;
        r.database_name = Some(String::new());
        r.schema_name = Some("  ".into());
        r.object_name = None;
        r.client_ip = Some(String::new());
        let e = normalize(&r, "inst", 1);
        assert_eq!(e.database_name, None);
        assert_eq!(e.object_name, None);
        assert_eq!(e.client_host, None);
        assert_eq!(e.principal, "");
        assert_eq!(e.session_id, "");
        assert!(!e.success);
        assert_eq!(e.action, "LOGIN_FAILED");
    }

    #[test]
    fn object_name_without_schema_keeps_object() {
        let mut r = row("CR", "DB");
        r.object_name = Some("orders".into());
        assert_eq!(normalize(&r, "i", 1).object_name.as_deref(), Some("orders"));
    }
}
