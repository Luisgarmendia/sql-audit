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
    pub application_name: Option<String>,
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

/// Longest statement text kept in one event, in UTF-8 bytes.
const STATEMENT_MAX_BYTES: usize = 4096;
/// Appended to a statement that had to be cut at [`STATEMENT_MAX_BYTES`].
const STATEMENT_TRUNCATION_MARKER: &str = " [truncated]";

/// Caps `statement` at [`STATEMENT_MAX_BYTES`] UTF-8 bytes, cutting only on a
/// character boundary, and appends [`STATEMENT_TRUNCATION_MARKER`] when cut.
fn truncate_statement(statement: &str) -> String {
    if statement.len() <= STATEMENT_MAX_BYTES {
        return statement.to_string();
    }
    let mut end = STATEMENT_MAX_BYTES;
    while !statement.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + STATEMENT_TRUNCATION_MARKER.len());
    out.push_str(&statement[..end]);
    out.push_str(STATEMENT_TRUNCATION_MARKER);
    out
}

/// Object kinds and the `class_type` codes that give them. Any other code is `OBJECT`.
const OBJECT_KINDS: &[(&str, &[&str])] = &[
    ("TABLE", &["U"]),
    ("VIEW", &["V"]),
    ("PROCEDURE", &["P", "PC"]),
    ("FUNCTION", &["FN", "IF", "TF"]),
    ("TRIGGER", &["TR"]),
    ("SCHEMA", &["SC"]),
    ("DATABASE", &["DB"]),
    ("LOGIN", &["LX"]),
    ("USER", &["US"]),
    ("ROLE", &["RL"]),
    ("SEQUENCE", &["SO"]),
];

fn object_kind(class_type: Option<&str>) -> &'static str {
    let code = class_type.map(|c| c.trim().to_ascii_uppercase());
    OBJECT_KINDS
        .iter()
        .find(|(_, codes)| code.as_deref().is_some_and(|c| codes.contains(&c)))
        .map_or("OBJECT", |(kind, _)| kind)
}

/// Every `class_type` code that names a specific object kind.
pub fn known_class_types() -> Vec<&'static str> {
    OBJECT_KINDS
        .iter()
        .flat_map(|(_, codes)| codes.iter().copied())
        .collect()
}

/// Which `class_type`s give an action its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassTypes {
    /// The name does not depend on the class type.
    Any,
    /// Only these codes.
    Only(&'static [&'static str]),
    /// Any code not in [`known_class_types`] (including none): the `OBJECT` kind.
    Other,
}

/// A canonical action name with the `action_id` (and class types) that yield it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionName {
    pub name: String,
    pub action_id: &'static str,
    pub class_types: ClassTypes,
}

/// Every canonical name [`classify`] can give a known `action_id`, with its source.
pub fn action_names() -> Vec<ActionName> {
    let mut out = Vec::new();
    for (id, _, name) in KNOWN {
        match name {
            Name::Fixed(n) => out.push(ActionName {
                name: (*n).to_string(),
                action_id: id,
                class_types: ClassTypes::Any,
            }),
            Name::OnObject(prefix) => {
                for (kind, codes) in OBJECT_KINDS {
                    out.push(ActionName {
                        name: format!("{prefix}_{kind}"),
                        action_id: id,
                        class_types: ClassTypes::Only(codes),
                    });
                }
                out.push(ActionName {
                    name: format!("{prefix}_OBJECT"),
                    action_id: id,
                    class_types: ClassTypes::Other,
                });
            }
        }
    }
    out
}

/// How a known `action_id` is named in the canonical event.
#[derive(Clone, Copy)]
enum Name {
    Fixed(&'static str),
    /// `<prefix>_<object kind of class_type>`, e.g. `CREATE_TABLE`.
    OnObject(&'static str),
}

/// The mapping table: every known `action_id` with its category and action name.
/// Single source of truth for [`classify`] and for the SQL category filter
/// ([`action_ids`], [`known_action_ids`]). Anything not listed is `admin`.
const KNOWN: &[(&str, Category, Name)] = &[
    ("LGIS", Category::Login, Name::Fixed("LOGIN_SUCCEEDED")),
    ("LGIF", Category::Login, Name::Fixed("LOGIN_FAILED")),
    ("LGO", Category::Login, Name::Fixed("LOGOUT")),
    ("CR", Category::Ddl, Name::OnObject("CREATE")),
    ("AL", Category::Ddl, Name::OnObject("ALTER")),
    ("DR", Category::Ddl, Name::OnObject("DROP")),
    ("G", Category::Permission, Name::Fixed("GRANT")),
    ("GWG", Category::Permission, Name::Fixed("GRANT")),
    ("R", Category::Permission, Name::Fixed("REVOKE")),
    ("RWG", Category::Permission, Name::Fixed("REVOKE")),
    ("D", Category::Permission, Name::Fixed("DENY")),
    ("DWG", Category::Permission, Name::Fixed("DENY")),
    ("SL", Category::Dml, Name::Fixed("SELECT")),
    ("IN", Category::Dml, Name::Fixed("INSERT")),
    ("UP", Category::Dml, Name::Fixed("UPDATE")),
    ("DL", Category::Dml, Name::Fixed("DELETE")),
    ("ALST", Category::Admin, Name::Fixed("ALTER_SETTINGS")),
];

/// `action_id`s that map to `category` by the table. `admin` lists the ids the table
/// maps to it explicitly; every id not in the table is admin too.
pub fn action_ids(category: Category) -> Vec<&'static str> {
    KNOWN
        .iter()
        .filter(|(_, c, _)| *c == category)
        .map(|(id, _, _)| *id)
        .collect()
}

/// Every `action_id` in the table.
pub fn known_action_ids() -> Vec<&'static str> {
    KNOWN.iter().map(|(id, _, _)| *id).collect()
}

/// Maps `action_id` and `class_type` to the canonical category and action name.
/// Unknown actions are `admin` and keep their `action_id` as the name.
pub fn classify(action_id: Option<&str>, class_type: Option<&str>) -> (Category, String) {
    let id = action_id
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_uppercase();
    if id.is_empty() {
        return (Category::Admin, "UNKNOWN".to_string());
    }
    match KNOWN.iter().find(|(known, _, _)| *known == id) {
        Some((_, category, Name::Fixed(name))) => (*category, (*name).to_string()),
        Some((_, category, Name::OnObject(prefix))) => {
            (*category, format!("{prefix}_{}", object_kind(class_type)))
        }
        None => (Category::Admin, id),
    }
}

/// Collection scope: whether `category` is emitted. An empty `allowed` list means all.
pub fn category_selected(allowed: &[Category], category: Category) -> bool {
    allowed.is_empty() || allowed.contains(&category)
}

/// Canonical event id: `<instance_id>-<sequence_no>`, stable across replays.
pub(crate) fn event_id(instance_id: &str, sequence_no: u64) -> String {
    format!("{instance_id}-{sequence_no}")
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
        id: event_id(instance_id, sequence_no),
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
        application_name: clean(&row.application_name).map(str::to_string),
        statement: clean(&row.statement).map(truncate_statement),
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
            ("ALST", "SERVER", Category::Admin, "ALTER_SETTINGS"),
        ];
        for (id, class, cat, action) in cases {
            let (c, a) = classify(Some(id), Some(class));
            assert_eq!((c, a.as_str()), (cat, action), "{id}/{class}");
        }
    }

    #[test]
    fn action_id_sets_come_from_the_mapping_table() {
        assert_eq!(action_ids(Category::Login), ["LGIS", "LGIF", "LGO"]);
        assert_eq!(action_ids(Category::Ddl), ["CR", "AL", "DR"]);
        assert_eq!(
            action_ids(Category::Permission),
            ["G", "GWG", "R", "RWG", "D", "DWG"]
        );
        assert_eq!(action_ids(Category::Dml), ["SL", "IN", "UP", "DL"]);
        assert_eq!(action_ids(Category::Admin), ["ALST"]);
        // Every listed id classifies back to its category.
        for category in [
            Category::Login,
            Category::Ddl,
            Category::Permission,
            Category::Dml,
            Category::Admin,
        ] {
            for id in action_ids(category) {
                assert_eq!(classify(Some(id), None).0, category, "{id}");
            }
        }
        assert_eq!(known_action_ids().len(), 17);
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
    fn alter_settings_is_a_known_admin_action() {
        assert_eq!(
            classify(Some("ALST"), Some("SERVER")),
            (Category::Admin, "ALTER_SETTINGS".to_string())
        );
        // The id is normalized like every other one.
        assert_eq!(
            classify(Some(" alst "), None),
            (Category::Admin, "ALTER_SETTINGS".to_string())
        );
        assert!(action_names()
            .iter()
            .any(|a| a.action_id == "ALST" && a.name == "ALTER_SETTINGS"));
    }

    #[test]
    fn normalize_promotes_fields() {
        let mut r = row("CR", "U ");
        r.server_principal_name = Some("alice".into());
        r.database_name = Some("orders".into());
        r.schema_name = Some("dbo".into());
        r.object_name = Some("t1".into());
        r.client_ip = Some("10.0.0.5".into());
        r.application_name = Some("Azure Data Studio".into());
        r.statement = Some("SELECT 1".into());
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
        assert_eq!(e.application_name.as_deref(), Some("Azure Data Studio"));
        assert_eq!(e.statement.as_deref(), Some("SELECT 1"));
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
        r.application_name = Some("  ".into());
        r.statement = Some("  ".into());
        let e = normalize(&r, "inst", 1);
        assert_eq!(e.application_name, None);
        assert_eq!(e.statement, None);
        assert_eq!(e.database_name, None);
        assert_eq!(e.object_name, None);
        assert_eq!(e.client_host, None);
        assert_eq!(e.principal, "");
        assert_eq!(e.session_id, "");
        assert!(!e.success);
        assert_eq!(e.action, "LOGIN_FAILED");
    }

    #[test]
    fn statement_is_truncated_to_4096_bytes_on_a_char_boundary() {
        // 4095 ASCII bytes, then a 2-byte char straddling the 4096-byte cap.
        let text = format!("{}é{}", "a".repeat(4095), "b".repeat(100));
        let mut r = row("SL", "U ");
        r.statement = Some(text.clone());
        let e = normalize(&r, "inst", 1);
        let statement = e.statement.expect("statement");
        assert_eq!(statement, format!("{} [truncated]", "a".repeat(4095)));
        let body = statement.strip_suffix(" [truncated]").unwrap();
        assert!(body.len() <= 4096);
        // Nothing of the original text is lost up to the cut.
        assert!(text.starts_with(body));
    }

    #[test]
    fn statement_counts_bytes_not_chars() {
        // 3000 two-byte chars = 6000 bytes: the cut lands exactly on 4096 bytes.
        let mut r = row("SL", "U ");
        r.statement = Some("á".repeat(3000));
        let e = normalize(&r, "inst", 1);
        let statement = e.statement.expect("statement");
        assert_eq!(statement, format!("{} [truncated]", "á".repeat(2048)));
    }

    #[test]
    fn statement_at_the_cap_is_kept_whole() {
        let text = "á".repeat(2048);
        assert_eq!(text.len(), 4096);
        let mut r = row("SL", "U ");
        r.statement = Some(text.clone());
        assert_eq!(normalize(&r, "inst", 1).statement, Some(text));
    }

    #[test]
    fn raw_keeps_the_untruncated_statement() {
        let mut r = row("SL", "U ");
        r.statement = Some("x".repeat(5000));
        let e = normalize(&r, "inst", 1);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["statement"].as_str().unwrap().len(), 5000);
        assert!(e.statement.unwrap().ends_with(" [truncated]"));
    }

    #[test]
    fn action_names_agree_with_classify() {
        for a in action_names() {
            let classes: Vec<Option<&str>> = match a.class_types {
                ClassTypes::Any => vec![None],
                ClassTypes::Only(codes) => codes.iter().map(|c| Some(*c)).collect(),
                ClassTypes::Other => vec![None, Some("ZZ")],
            };
            for class in classes {
                assert_eq!(classify(Some(a.action_id), class).1, a.name);
            }
        }
        // Every known id is reachable by at least one name.
        for id in known_action_ids() {
            assert!(action_names().iter().any(|a| a.action_id == id), "{id}");
        }
    }

    #[test]
    fn object_name_without_schema_keeps_object() {
        let mut r = row("CR", "DB");
        r.object_name = Some("orders".into());
        assert_eq!(normalize(&r, "i", 1).object_name.as_deref(), Some("orders"));
    }
}
