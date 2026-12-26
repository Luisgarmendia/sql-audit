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
    // Attribution columns kept only in `raw`. `None` when NULL or when the server's
    // `fn_get_audit_file` lacks the column (older SQL Server versions).
    pub session_server_principal_name: Option<String>,
    pub server_principal_sid: Option<Vec<u8>>,
    pub database_principal_name: Option<String>,
    pub target_server_principal_name: Option<String>,
    pub target_database_principal_name: Option<String>,
    pub permission_bitmask: Option<Vec<u8>>,
    pub is_column_permission: Option<bool>,
    pub transaction_id: Option<i64>,
    pub affected_rows: Option<i64>,
    pub response_rows: Option<i64>,
    pub duration_milliseconds: Option<i64>,
    pub host_name: Option<String>,
    /// Shared by the records SQL Server split one long audit record into.
    pub sequence_group_id: Option<Vec<u8>>,
    pub connection_id: Option<String>,
    /// Columns that could not be read or converted; empty for a readable row.
    pub unreadable: Vec<&'static str>,
    /// The half of a surrogate pair the statement starts or ends with.
    pub statement_head_surrogate: Option<u16>,
    pub statement_tail_surrogate: Option<u16>,
}

fn clean(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Longest statement text kept in one event, in UTF-8 bytes: a full audit record
/// (4,000 UTF-16 units) needs up to three bytes per unit.
const STATEMENT_MAX_BYTES: usize = 12_000;
/// Characters of `statement` / `additional_information` the SQL read asks for: one more
/// than [`STATEMENT_MAX_BYTES`]. Every character is at least one UTF-8 byte, so a text
/// cut by the read is always over the byte cap and [`truncate_statement`] marks it,
/// while a row never carries more than this many characters (bounded memory).
#[cfg(test)]
pub(crate) const STATEMENT_READ_CHARS: usize = STATEMENT_MAX_BYTES + 1;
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

/// Lowercase hex of a binary column (`sid`, `permission_bitmask`).
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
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
    // Authentication and session events.
    ("AUTH", Category::Login, Name::Fixed("AUTHENTICATE")),
    ("CO", Category::Login, Name::Fixed("CONNECT")),
    (
        "DBAF",
        Category::Login,
        Name::Fixed("DATABASE_AUTHENTICATION_FAILED"),
    ),
    (
        "DBAS",
        Category::Login,
        Name::Fixed("DATABASE_AUTHENTICATION_SUCCEEDED"),
    ),
    ("DBL", Category::Login, Name::Fixed("DATABASE_LOGOUT")),
    ("LGB", Category::Login, Name::Fixed("BROKER_LOGIN")),
    (
        "LGG",
        Category::Login,
        Name::Fixed("GLOBAL_TRANSACTIONS_LOGIN"),
    ),
    (
        "LGM",
        Category::Login,
        Name::Fixed("DATABASE_MIRRORING_LOGIN"),
    ),
    ("LGS", Category::Login, Name::Fixed("STORAGE_LOGIN")),
    // Permission changes, membership, ownership and principal credentials.
    ("APRL", Category::Permission, Name::Fixed("ADD_MEMBER")),
    (
        "CCLG",
        Category::Permission,
        Name::Fixed("CHANGE_LOGIN_CREDENTIAL"),
    ),
    (
        "CMLG",
        Category::Permission,
        Name::Fixed("CREDENTIAL_MAP_TO_LOGIN"),
    ),
    ("DPRL", Category::Permission, Name::Fixed("DROP_MEMBER")),
    (
        "DWC",
        Category::Permission,
        Name::Fixed("DENY_WITH_CASCADE"),
    ),
    ("IMP", Category::Permission, Name::Fixed("IMPERSONATE")),
    ("LGDA", Category::Permission, Name::Fixed("DISABLE_LOGIN")),
    (
        "LGDB",
        Category::Permission,
        Name::Fixed("CHANGE_DEFAULT_DATABASE"),
    ),
    ("LGEA", Category::Permission, Name::Fixed("ENABLE_LOGIN")),
    (
        "LGLG",
        Category::Permission,
        Name::Fixed("CHANGE_DEFAULT_LANGUAGE"),
    ),
    (
        "LGNM",
        Category::Permission,
        Name::Fixed("LOGIN_NAME_CHANGE"),
    ),
    (
        "NMLG",
        Category::Permission,
        Name::Fixed("NO_CREDENTIAL_MAP_TO_LOGIN"),
    ),
    ("PWC", Category::Permission, Name::Fixed("CHANGE_PASSWORD")),
    (
        "PWCS",
        Category::Permission,
        Name::Fixed("CHANGE_OWN_PASSWORD"),
    ),
    (
        "PWEX",
        Category::Permission,
        Name::Fixed("PASSWORD_EXPIRATION"),
    ),
    (
        "PWMC",
        Category::Permission,
        Name::Fixed("MUST_CHANGE_PASSWORD"),
    ),
    ("PWPL", Category::Permission, Name::Fixed("PASSWORD_POLICY")),
    ("PWR", Category::Permission, Name::Fixed("RESET_PASSWORD")),
    (
        "PWRS",
        Category::Permission,
        Name::Fixed("RESET_OWN_PASSWORD"),
    ),
    ("PWU", Category::Permission, Name::Fixed("UNLOCK_ACCOUNT")),
    (
        "RWC",
        Category::Permission,
        Name::Fixed("REVOKE_WITH_CASCADE"),
    ),
    ("TO", Category::Permission, Name::Fixed("TAKE_OWNERSHIP")),
    ("TRO", Category::Permission, Name::Fixed("TRANSFER")),
    (
        "USAF",
        Category::Permission,
        Name::Fixed("CHANGE_USERS_LOGIN_AUTO"),
    ),
    (
        "USLG",
        Category::Permission,
        Name::Fixed("CHANGE_USERS_LOGIN"),
    ),
    ("USTC", Category::Permission, Name::Fixed("COPY_PASSWORD")),
    // Definition changes of objects, databases and security objects.
    (
        "ADSC",
        Category::Ddl,
        Name::Fixed("ADD_SENSITIVITY_CLASSIFICATION"),
    ),
    ("ALLR", Category::Ddl, Name::Fixed("ALTER_LEDGER")),
    (
        "ALRC",
        Category::Ddl,
        Name::Fixed("ALTER_LEDGER_CONFIGURATION"),
    ),
    (
        "DRSC",
        Category::Ddl,
        Name::Fixed("DROP_SENSITIVITY_CLASSIFICATION"),
    ),
    ("ENLR", Category::Ddl, Name::Fixed("ENABLE_LEDGER")),
    // Statement execution and object access.
    ("AS", Category::Dml, Name::Fixed("ACCESS")),
    ("EX", Category::Dml, Name::Fixed("EXECUTE")),
    ("RC", Category::Dml, Name::Fixed("RECEIVE")),
    ("RCM", Category::Dml, Name::Fixed("RPC_COMPLETED")),
    ("RF", Category::Dml, Name::Fixed("REFERENCES")),
    ("RST", Category::Dml, Name::Fixed("RPC_STARTED")),
    ("SN", Category::Dml, Name::Fixed("SEND")),
    ("SPLN", Category::Dml, Name::Fixed("SHOW_PLAN")),
    ("SRC", Category::Dml, Name::Fixed("SENSITIVE_RPC_COMPLETED")),
    ("VW", Category::Dml, Name::Fixed("VIEW")),
    ("VWCT", Category::Dml, Name::Fixed("VIEW_CHANGETRACKING")),
    // Server configuration and state, backups, transactions, audit/trace and
    // maintenance (the catch-all category).
    ("ADBO", Category::Admin, Name::Fixed("BULK_ADMIN")),
    ("ALCN", Category::Admin, Name::Fixed("ALTER_CONNECTION")),
    ("ALRS", Category::Admin, Name::Fixed("ALTER_RESOURCES")),
    ("ALSS", Category::Admin, Name::Fixed("ALTER_SERVER_STATE")),
    ("ALTR", Category::Admin, Name::Fixed("ALTER_TRACE")),
    (
        "AUSC",
        Category::Admin,
        Name::Fixed("AUDIT_SESSION_CHANGED"),
    ),
    (
        "AUSF",
        Category::Admin,
        Name::Fixed("AUDIT_SHUTDOWN_ON_FAILURE"),
    ),
    ("BA", Category::Admin, Name::Fixed("BACKUP")),
    ("BAL", Category::Admin, Name::Fixed("BACKUP_LOG")),
    ("BCM", Category::Admin, Name::Fixed("BATCH_COMPLETED")),
    ("BST", Category::Admin, Name::Fixed("BATCH_STARTED")),
    ("C2OF", Category::Admin, Name::Fixed("TRACE_AUDIT_C2OFF")),
    ("C2ON", Category::Admin, Name::Fixed("TRACE_AUDIT_C2ON")),
    ("CP", Category::Admin, Name::Fixed("CHECKPOINT")),
    ("DABO", Category::Admin, Name::Fixed("DATABASE_BULK_ADMIN")),
    ("DBCC", Category::Admin, Name::Fixed("DBCC")),
    (
        "EGDP",
        Category::Admin,
        Name::Fixed("EXTERNAL_GOVERNANCE_POLICY_DELTA_PULL"),
    ),
    (
        "EGFP",
        Category::Admin,
        Name::Fixed("EXTERNAL_GOVERNANCE_POLICY_FULL_PULL"),
    ),
    ("FT", Category::Admin, Name::Fixed("FULLTEXT")),
    (
        "GDLR",
        Category::Admin,
        Name::Fixed("GENERATE_LEDGER_DIGEST"),
    ),
    ("MNDO", Category::Admin, Name::Fixed("FIREWALL_CHANGE")),
    ("OP", Category::Admin, Name::Fixed("OPEN_MASTER_KEY")),
    ("RS", Category::Admin, Name::Fixed("RESTORE")),
    (
        "SBC",
        Category::Admin,
        Name::Fixed("SENSITIVE_BATCH_COMPLETED"),
    ),
    (
        "SUQN",
        Category::Admin,
        Name::Fixed("SUBSCRIBE_QUERY_NOTIFICATION"),
    ),
    ("SVCN", Category::Admin, Name::Fixed("SERVER_CONTINUE")),
    ("SVPD", Category::Admin, Name::Fixed("SERVER_PAUSED")),
    ("SVSD", Category::Admin, Name::Fixed("SERVER_SHUTDOWN")),
    ("SVSR", Category::Admin, Name::Fixed("SERVER_STARTED")),
    ("TASA", Category::Admin, Name::Fixed("TRACE_AUDIT_START")),
    ("TASP", Category::Admin, Name::Fixed("TRACE_AUDIT_STOP")),
    (
        "TRBC",
        Category::Admin,
        Name::Fixed("TRANSACTION_BEGIN_COMPLETED"),
    ),
    (
        "TRBS",
        Category::Admin,
        Name::Fixed("TRANSACTION_BEGIN_STARTING"),
    ),
    (
        "TRCC",
        Category::Admin,
        Name::Fixed("TRANSACTION_COMMIT_COMPLETED"),
    ),
    (
        "TRCS",
        Category::Admin,
        Name::Fixed("TRANSACTION_COMMIT_STARTING"),
    ),
    (
        "TRGC",
        Category::Admin,
        Name::Fixed("TRANSACTION_PROPAGATE_COMPLETED"),
    ),
    (
        "TRGS",
        Category::Admin,
        Name::Fixed("TRANSACTION_PROPAGATE_STARTING"),
    ),
    (
        "TRPC",
        Category::Admin,
        Name::Fixed("TRANSACTION_PROMOTE_COMPLETED"),
    ),
    (
        "TRPS",
        Category::Admin,
        Name::Fixed("TRANSACTION_PROMOTE_STARTING"),
    ),
    (
        "TRRC",
        Category::Admin,
        Name::Fixed("TRANSACTION_ROLLBACK_COMPLETED"),
    ),
    (
        "TRRS",
        Category::Admin,
        Name::Fixed("TRANSACTION_ROLLBACK_STARTING"),
    ),
    (
        "TRSC",
        Category::Admin,
        Name::Fixed("TRANSACTION_SAVEPOINT_COMPLETED"),
    ),
    (
        "TRSS",
        Category::Admin,
        Name::Fixed("TRANSACTION_SAVEPOINT_STARTING"),
    ),
    ("TXBG", Category::Admin, Name::Fixed("TRANSACTION_BEGIN")),
    ("TXCM", Category::Admin, Name::Fixed("TRANSACTION_COMMIT")),
    ("TXRB", Category::Admin, Name::Fixed("TRANSACTION_ROLLBACK")),
    ("UDAU", Category::Admin, Name::Fixed("USER_DEFINED_AUDIT")),
    ("UNDO", Category::Admin, Name::Fixed("STATEMENT_ROLLBACK")),
    ("VDST", Category::Admin, Name::Fixed("VIEW_DATABASE_STATE")),
    ("VFLR", Category::Admin, Name::Fixed("VERIFY_LEDGER")),
    ("VSST", Category::Admin, Name::Fixed("VIEW_SERVER_STATE")),
    (
        "XA",
        Category::Admin,
        Name::Fixed("EXTERNAL_ACCESS_ASSEMBLY"),
    ),
    ("XU", Category::Admin, Name::Fixed("UNSAFE_ASSEMBLY")),
];

/// Audit action groups from `sys.dm_audit_actions` that are never a row
/// `action_id`: an audit specification names the group, but the audit file
/// records the member action (for example `LGIS`, not `SUCCESSFUL_LOGIN_GROUP`).
/// The group only appears as another action's `containing_group_name`. The
/// second field is the catalog group name, the reason it is not an event.
/// Every catalog id is either in [`KNOWN`] or here (see the catalog test).
#[cfg(test)]
const NOT_ROW_ACTIONS: &[(&str, &str)] = &[
    ("ACDO", "DATABASE_OBJECT_ACCESS_GROUP"),
    ("ACO", "SCHEMA_OBJECT_ACCESS_GROUP"),
    ("ADDP", "DATABASE_ROLE_MEMBER_CHANGE_GROUP"),
    ("ADSP", "SERVER_ROLE_MEMBER_CHANGE_GROUP"),
    ("BCMG", "BATCH_COMPLETED_GROUP"),
    ("BRDB", "BACKUP_RESTORE_GROUP"),
    ("BSTG", "BATCH_STARTED_GROUP"),
    ("CNAU", "AUDIT_CHANGE_GROUP"),
    ("DAGF", "FAILED_DATABASE_AUTHENTICATION_GROUP"),
    ("DAGL", "DATABASE_LOGOUT_GROUP"),
    ("DAGS", "SUCCESSFUL_DATABASE_AUTHENTICATION_GROUP"),
    ("DBCG", "DBCC_GROUP"),
    ("EGOG", "EXTGOV_OPERATION_GROUP"),
    ("FTG", "FULLTEXT_GROUP"),
    ("GRDB", "DATABASE_PERMISSION_CHANGE_GROUP"),
    ("GRDO", "DATABASE_OBJECT_PERMISSION_CHANGE_GROUP"),
    ("GRO", "SCHEMA_OBJECT_PERMISSION_CHANGE_GROUP"),
    ("GRSO", "SERVER_OBJECT_PERMISSION_CHANGE_GROUP"),
    ("GRSV", "SERVER_PERMISSION_CHANGE_GROUP"),
    ("IMDP", "DATABASE_PRINCIPAL_IMPERSONATION_GROUP"),
    ("IMSP", "SERVER_PRINCIPAL_IMPERSONATION_GROUP"),
    ("LGBG", "BROKER_LOGIN_GROUP"),
    ("LGFL", "FAILED_LOGIN_GROUP"),
    ("LGGG", "GLOBAL_TRANSACTIONS_LOGIN_GROUP"),
    ("LGMG", "DATABASE_MIRRORING_LOGIN_GROUP"),
    ("LGSD", "SUCCESSFUL_LOGIN_GROUP"),
    ("LGSG", "STORAGE_LOGIN_GROUP"),
    ("LO", "LOGOUT_GROUP"),
    ("MNDB", "DATABASE_CHANGE_GROUP"),
    ("MNDP", "DATABASE_PRINCIPAL_CHANGE_GROUP"),
    ("MNO", "SCHEMA_OBJECT_CHANGE_GROUP"),
    ("MNSO", "SERVER_OBJECT_CHANGE_GROUP"),
    ("MNSP", "SERVER_PRINCIPAL_CHANGE_GROUP"),
    ("OPDB", "DATABASE_OPERATION_GROUP"),
    ("OPLR", "LEDGER_OPERATION_GROUP"),
    ("OPSV", "SERVER_OPERATION_GROUP"),
    ("PWAR", "APPLICATION_ROLE_CHANGE_PASSWORD_GROUP"),
    ("PWCG", "LOGIN_CHANGE_PASSWORD_GROUP"),
    ("SBCG", "SENSITIVE_BATCH_COMPLETED_GROUP"),
    ("SCCG", "SENSITIVITY_CLASSIFICATION_CHANGE_GROUP"),
    ("STSV", "SERVER_STATE_CHANGE_GROUP"),
    ("TODB", "DATABASE_OWNERSHIP_CHANGE_GROUP"),
    ("TODO", "DATABASE_OBJECT_OWNERSHIP_CHANGE_GROUP"),
    ("TOO", "SCHEMA_OBJECT_OWNERSHIP_CHANGE_GROUP"),
    ("TOSO", "SERVER_OBJECT_OWNERSHIP_CHANGE_GROUP"),
    ("TRCG", "TRACE_CHANGE_GROUP"),
    ("TX", "TRANSACTION_GROUP"),
    ("TXCG", "TRANSACTION_COMMIT_GROUP"),
    ("TXGG", "TRANSACTION_BEGIN_GROUP"),
    ("TXRG", "TRANSACTION_ROLLBACK_GROUP"),
    ("UCGP", "USER_CHANGE_PASSWORD_GROUP"),
    ("UDAG", "USER_DEFINED_AUDIT_GROUP"),
    ("UNDG", "STATEMENT_ROLLBACK_GROUP"),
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

/// What the console shows instead of a statement that could not be read.
fn unreadable_note(row: &AuditRow) -> Option<String> {
    (!row.unreadable.is_empty())
        .then(|| format!("[unreadable audit record: {}]", row.unreadable.join(", ")))
}

/// Builds the canonical event for `row`. `sequence_no` is assigned by the caller.
/// The event id is `<instance_id>-<sequence_no>`, so a replayed row keeps its id.
pub fn normalize(row: &AuditRow, instance_id: &str, sequence_no: u64) -> AuditEvent {
    let (category, mut action) = classify(row.action_id.as_deref(), row.class_type.as_deref());
    let unknown = |column: &str| {
        row.unreadable
            .iter()
            .any(|c| *c == column || *c == "record")
    };
    // Without the action or its result, no rule about either may match it.
    if unknown("action_id")
        || unknown("succeeded")
        || (row.action_id.is_none() && !row.unreadable.is_empty())
    {
        action = "UNREADABLE_RECORD".into();
    }
    let object_name = match (clean(&row.schema_name), clean(&row.object_name)) {
        (Some(s), Some(o)) => Some(format!("{s}.{o}")),
        (None, Some(o)) => Some(o.to_string()),
        (Some(s), None) => Some(s.to_string()),
        (None, None) => None,
    };
    let mut raw = serde_json::json!({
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
        "additional_information": row.additional_information.as_deref().map(truncate_statement),
        "file_name": row.file_name,
        "audit_file_offset": row.audit_file_offset,
        "sequence_number": row.sequence_number,
    });
    // Attribution columns: present only when the server returned a value.
    if let Some(fields) = raw.as_object_mut() {
        let mut put = |key: &str, value: Option<serde_json::Value>| {
            if let Some(v) = value {
                fields.insert(key.to_string(), v);
            }
        };
        let text = |v: &Option<String>| v.as_deref().map(serde_json::Value::from);
        let bin = |v: &Option<Vec<u8>>| v.as_deref().map(|b| serde_json::Value::from(hex(b)));
        put(
            "session_server_principal_name",
            text(&row.session_server_principal_name),
        );
        put("server_principal_sid", bin(&row.server_principal_sid));
        put(
            "database_principal_name",
            text(&row.database_principal_name),
        );
        put(
            "target_server_principal_name",
            text(&row.target_server_principal_name),
        );
        put(
            "target_database_principal_name",
            text(&row.target_database_principal_name),
        );
        put("permission_bitmask", bin(&row.permission_bitmask));
        put(
            "is_column_permission",
            row.is_column_permission.map(serde_json::Value::from),
        );
        put("transaction_id", row.transaction_id.map(Into::into));
        put("affected_rows", row.affected_rows.map(Into::into));
        put("response_rows", row.response_rows.map(Into::into));
        put(
            "duration_milliseconds",
            row.duration_milliseconds.map(Into::into),
        );
        put("host_name", text(&row.host_name));
        put("sequence_group_id", bin(&row.sequence_group_id));
        put("connection_id", text(&row.connection_id));
        // Halves of a surrogate pair cut by SQL Server: the control plane joins
        // them again.
        let half = |u: Option<u16>| u.map(|u| serde_json::Value::from(format!("{u:04x}")));
        put(
            "statement_head_surrogate",
            half(row.statement_head_surrogate),
        );
        put(
            "statement_tail_surrogate",
            half(row.statement_tail_surrogate),
        );
        if !row.unreadable.is_empty() {
            put("unreadable", Some(row.unreadable.clone().into()));
        }
    }
    // Nothing is stated that was not read: a default value is not a fact.
    if let Some(fields) = raw.as_object_mut() {
        let all = unknown("record");
        for (key, value) in fields.iter_mut() {
            if key != "unreadable" && (all || row.unreadable.contains(&key.as_str())) {
                *value = serde_json::Value::Null;
            }
        }
    }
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
        // Never trimmed: it may be one part of a split statement.
        statement: row
            .statement
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(truncate_statement)
            .or_else(|| unreadable_note(row)),
        object_name,
        // The contract has no "unknown": an unread result must not count as
        // denied. `raw.succeeded` is null and the action UNREADABLE_RECORD.
        success: row.succeeded || unknown("succeeded"),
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

    /// Every `action_id` in `sys.dm_audit_actions` on SQL Server 2022
    /// (Developer Edition, 16.0), sorted. Taken once with
    /// `SELECT DISTINCT RTRIM(action_id) FROM sys.dm_audit_actions`, so the
    /// test needs no live server.
    const CATALOG_ACTION_IDS: &[&str] = &[
        "ACDO", "ACO", "ADBO", "ADDP", "ADSC", "ADSP", "AL", "ALCN", "ALLR", "ALRC", "ALRS",
        "ALSS", "ALST", "ALTR", "APRL", "AS", "AUSC", "AUSF", "AUTH", "BA", "BAL", "BCM", "BCMG",
        "BRDB", "BST", "BSTG", "C2OF", "C2ON", "CCLG", "CMLG", "CNAU", "CO", "CP", "CR", "D",
        "DABO", "DAGF", "DAGL", "DAGS", "DBAF", "DBAS", "DBCC", "DBCG", "DBL", "DL", "DPRL", "DR",
        "DRSC", "DWC", "EGDP", "EGFP", "EGOG", "ENLR", "EX", "FT", "FTG", "G", "GDLR", "GRDB",
        "GRDO", "GRO", "GRSO", "GRSV", "GWG", "IMDP", "IMP", "IMSP", "IN", "LGB", "LGBG", "LGDA",
        "LGDB", "LGEA", "LGFL", "LGG", "LGGG", "LGIF", "LGIS", "LGLG", "LGM", "LGMG", "LGNM",
        "LGO", "LGS", "LGSD", "LGSG", "LO", "MNDB", "MNDO", "MNDP", "MNO", "MNSO", "MNSP", "NMLG",
        "OP", "OPDB", "OPLR", "OPSV", "PWAR", "PWC", "PWCG", "PWCS", "PWEX", "PWMC", "PWPL", "PWR",
        "PWRS", "PWU", "R", "RC", "RCM", "RF", "RS", "RST", "RWC", "RWG", "SBC", "SBCG", "SCCG",
        "SL", "SN", "SPLN", "SRC", "STSV", "SUQN", "SVCN", "SVPD", "SVSD", "SVSR", "TASA", "TASP",
        "TO", "TODB", "TODO", "TOO", "TOSO", "TRBC", "TRBS", "TRCC", "TRCG", "TRCS", "TRGC",
        "TRGS", "TRO", "TRPC", "TRPS", "TRRC", "TRRS", "TRSC", "TRSS", "TX", "TXBG", "TXCG",
        "TXCM", "TXGG", "TXRB", "TXRG", "UCGP", "UDAG", "UDAU", "UNDG", "UNDO", "UP", "USAF",
        "USLG", "USTC", "VDST", "VFLR", "VSST", "VW", "VWCT", "XA", "XU",
    ];

    #[test]
    fn every_catalog_action_is_mapped_or_a_documented_group() {
        assert_eq!(CATALOG_ACTION_IDS.len(), 173);
        assert!(
            CATALOG_ACTION_IDS.windows(2).all(|w| w[0] < w[1]),
            "catalog list must stay sorted and free of duplicates"
        );
        let known = known_action_ids();
        let groups: Vec<&str> = NOT_ROW_ACTIONS.iter().map(|(id, _)| *id).collect();
        for id in CATALOG_ACTION_IDS {
            let mapped = known.contains(id);
            let group = groups.contains(id);
            assert!(
                mapped != group,
                "{id} must be in exactly one of KNOWN and NOT_ROW_ACTIONS \
                 (known={mapped}, group={group})"
            );
        }
        // No invented ids. DWG predates the catalog and stays for compatibility;
        // SQL Server 2022 lists its cascade forms as DWC/RWC instead.
        for id in known.iter().chain(groups.iter()) {
            assert!(
                CATALOG_ACTION_IDS.contains(id) || *id == "DWG",
                "{id} is not in the catalog"
            );
        }
        assert!(
            NOT_ROW_ACTIONS.iter().all(|(_, reason)| !reason.is_empty()),
            "every group needs its reason"
        );
    }

    #[test]
    fn catalog_actions_are_classified_by_kind() {
        // Names are the SQL Server 2022 catalog names; class types are the audit
        // file's codes. Each case is representative of its catalog family.
        let cases = [
            // Authentication and session events.
            ("AUTH", "DB", Category::Login, "AUTHENTICATE"),
            ("CO", "DB", Category::Login, "CONNECT"),
            (
                "DBAF",
                "DB",
                Category::Login,
                "DATABASE_AUTHENTICATION_FAILED",
            ),
            (
                "DBAS",
                "DB",
                Category::Login,
                "DATABASE_AUTHENTICATION_SUCCEEDED",
            ),
            ("DBL", "DB", Category::Login, "DATABASE_LOGOUT"),
            ("LGB", "SV", Category::Login, "BROKER_LOGIN"),
            // Grants, memberships, ownership and principal credentials.
            ("APRL", "RL", Category::Permission, "ADD_MEMBER"),
            ("DPRL", "RL", Category::Permission, "DROP_MEMBER"),
            ("TO", "A ", Category::Permission, "TAKE_OWNERSHIP"),
            ("TRO", "OB", Category::Permission, "TRANSFER"),
            ("IMP", "LX", Category::Permission, "IMPERSONATE"),
            (
                "CMLG",
                "CR",
                Category::Permission,
                "CREDENTIAL_MAP_TO_LOGIN",
            ),
            ("DWC", "OB", Category::Permission, "DENY_WITH_CASCADE"),
            ("RWC", "OB", Category::Permission, "REVOKE_WITH_CASCADE"),
            ("PWC", "AR", Category::Permission, "CHANGE_PASSWORD"),
            ("PWEX", "LX", Category::Permission, "PASSWORD_EXPIRATION"),
            // Definition changes of objects, databases and security objects.
            (
                "ADSC",
                "DB",
                Category::Ddl,
                "ADD_SENSITIVITY_CLASSIFICATION",
            ),
            (
                "DRSC",
                "DB",
                Category::Ddl,
                "DROP_SENSITIVITY_CLASSIFICATION",
            ),
            ("ALLR", "OB", Category::Ddl, "ALTER_LEDGER"),
            ("ALRC", "DB", Category::Ddl, "ALTER_LEDGER_CONFIGURATION"),
            ("ENLR", "OB", Category::Ddl, "ENABLE_LEDGER"),
            // Statement execution and object access.
            ("AS", "OB", Category::Dml, "ACCESS"),
            ("EX", "DB", Category::Dml, "EXECUTE"),
            ("RC", "DB", Category::Dml, "RECEIVE"),
            ("SN", "SV", Category::Dml, "SEND"),
            ("VW", "CEK", Category::Dml, "VIEW"),
            ("VWCT", "DB", Category::Dml, "VIEW_CHANGETRACKING"),
            ("RCM", "DB", Category::Dml, "RPC_COMPLETED"),
            ("SPLN", "DB", Category::Dml, "SHOW_PLAN"),
            // Server state, backups, transactions, audit/trace and maintenance.
            ("BA", "DB", Category::Admin, "BACKUP"),
            ("BAL", "DB", Category::Admin, "BACKUP_LOG"),
            ("RS", "DB", Category::Admin, "RESTORE"),
            ("ALSS", "SV", Category::Admin, "ALTER_SERVER_STATE"),
            ("AUSC", "SA", Category::Admin, "AUDIT_SESSION_CHANGED"),
            ("SVSD", "SV", Category::Admin, "SERVER_SHUTDOWN"),
            ("OP", "MK", Category::Admin, "OPEN_MASTER_KEY"),
            ("CP", "DB", Category::Admin, "CHECKPOINT"),
            ("DBCC", "DB", Category::Admin, "DBCC"),
            ("MNDO", "DB", Category::Admin, "FIREWALL_CHANGE"),
            ("TRBC", "DB", Category::Admin, "TRANSACTION_BEGIN_COMPLETED"),
            (
                "SUQN",
                "DB",
                Category::Admin,
                "SUBSCRIBE_QUERY_NOTIFICATION",
            ),
        ];
        for (id, class, cat, action) in cases {
            let (c, a) = classify(Some(id), Some(class));
            assert_eq!((c, a.as_str()), (cat, action), "{id}/{class}");
        }
        // Group ids are not invented as events: they stay admin through the
        // catch-all, and keep their raw id as the action name.
        for id in ["BRDB", "DBCG", "MNDB", "ACDO"] {
            assert_eq!(
                classify(Some(id), Some("DB")),
                (Category::Admin, id.to_string()),
                "{id}"
            );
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
            ("BA", "DB", Category::Admin, "BACKUP"),
            ("ALST", "SERVER", Category::Admin, "ALTER_SETTINGS"),
        ];
        for (id, class, cat, action) in cases {
            let (c, a) = classify(Some(id), Some(class));
            assert_eq!((c, a.as_str()), (cat, action), "{id}/{class}");
        }
    }

    #[test]
    fn action_id_sets_come_from_the_mapping_table() {
        // The original ids keep their position at the front of each category.
        assert_eq!(&action_ids(Category::Login)[..3], ["LGIS", "LGIF", "LGO"]);
        assert_eq!(&action_ids(Category::Ddl)[..3], ["CR", "AL", "DR"]);
        assert_eq!(
            &action_ids(Category::Permission)[..6],
            ["G", "GWG", "R", "RWG", "D", "DWG"]
        );
        assert_eq!(&action_ids(Category::Dml)[..4], ["SL", "IN", "UP", "DL"]);
        assert_eq!(action_ids(Category::Admin)[0], "ALST");
        // Catalog actions join the set of their category.
        assert!(action_ids(Category::Login).contains(&"AUTH"));
        assert!(action_ids(Category::Permission).contains(&"PWEX"));
        assert!(action_ids(Category::Ddl).contains(&"ENLR"));
        assert!(action_ids(Category::Dml).contains(&"VWCT"));
        assert!(action_ids(Category::Admin).contains(&"TRBC"));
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
        assert_eq!(known_action_ids().len(), 121);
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
        assert!(!e.recovered);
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
        // The statement is exact: it may be a part made of spaces only.
        assert_eq!(e.statement.as_deref(), Some("  "));
        assert_eq!(e.database_name, None);
        assert_eq!(e.object_name, None);
        assert_eq!(e.client_host, None);
        assert_eq!(e.principal, "");
        assert_eq!(e.session_id, "");
        assert!(!e.success);
        assert_eq!(e.action, "LOGIN_FAILED");
    }

    #[test]
    fn statement_is_truncated_to_12000_bytes_on_a_char_boundary() {
        // 11999 ASCII bytes, then a 2-byte char straddling the 12000-byte cap.
        let text = format!("{}é{}", "a".repeat(11_999), "b".repeat(100));
        let mut r = row("SL", "U ");
        r.statement = Some(text.clone());
        let e = normalize(&r, "inst", 1);
        let statement = e.statement.expect("statement");
        assert_eq!(statement, format!("{} [truncated]", "a".repeat(11_999)));
        let body = statement.strip_suffix(" [truncated]").unwrap();
        assert!(body.len() <= 12_000);
        // Nothing of the original text is lost up to the cut.
        assert!(text.starts_with(body));
    }

    #[test]
    fn statement_counts_bytes_not_chars() {
        // 7000 two-byte chars = 14000 bytes: the cut lands exactly on 12000 bytes.
        let mut r = row("SL", "U ");
        r.statement = Some("á".repeat(7000));
        let e = normalize(&r, "inst", 1);
        let statement = e.statement.expect("statement");
        assert_eq!(statement, format!("{} [truncated]", "á".repeat(6000)));
    }

    #[test]
    fn statement_at_the_cap_is_kept_whole() {
        let text = "á".repeat(6000);
        assert_eq!(text.len(), 12_000);
        let mut r = row("SL", "U ");
        r.statement = Some(text.clone());
        assert_eq!(normalize(&r, "inst", 1).statement, Some(text));
    }

    #[test]
    fn raw_carries_the_attribution_columns_with_binary_as_lowercase_hex() {
        let mut r = row("G", "U ");
        r.session_server_principal_name = Some("DOM\\alice".into());
        r.server_principal_sid = Some(vec![0x01, 0x05, 0xAB, 0xFF, 0x00]);
        r.database_principal_name = Some("dbuser".into());
        r.target_server_principal_name = Some("bob".into());
        r.target_database_principal_name = Some("bobdb".into());
        r.permission_bitmask = Some(vec![0x00, 0x10, 0xCD]);
        r.is_column_permission = Some(true);
        r.transaction_id = Some(1234);
        r.affected_rows = Some(7);
        r.response_rows = Some(3);
        r.duration_milliseconds = Some(42);
        r.host_name = Some("WS01".into());
        let e = normalize(&r, "inst", 1);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["session_server_principal_name"], "DOM\\alice");
        assert_eq!(raw["server_principal_sid"], "0105abff00");
        assert_eq!(raw["database_principal_name"], "dbuser");
        assert_eq!(raw["target_server_principal_name"], "bob");
        assert_eq!(raw["target_database_principal_name"], "bobdb");
        assert_eq!(raw["permission_bitmask"], "0010cd");
        assert_eq!(raw["is_column_permission"], true);
        assert_eq!(raw["transaction_id"], 1234);
        assert_eq!(raw["affected_rows"], 7);
        assert_eq!(raw["response_rows"], 3);
        assert_eq!(raw["duration_milliseconds"], 42);
        assert_eq!(raw["host_name"], "WS01");
        // Promoted fields do not change.
        assert_eq!(e.principal, "");
        assert_eq!(e.action, "GRANT");
    }

    #[test]
    fn raw_says_how_records_are_split_and_which_connection_ran_them() {
        let mut r = row("SL", "U ");
        r.sequence_number = 2;
        r.sequence_group_id = Some(vec![0x0A, 0xFF, 0x00, 0x91]);
        r.connection_id = Some("9F1C2D3E-0000-4000-8000-0123456789AB".into());
        let e = normalize(&r, "inst", 7);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["sequence_group_id"], "0aff0091");
        assert_eq!(raw["sequence_number"], 2);
        assert_eq!(raw["connection_id"], "9F1C2D3E-0000-4000-8000-0123456789AB");

        // A server without the columns: only the sequence number, which every
        // version has; the event identity does not depend on any of them.
        r.sequence_group_id = None;
        r.connection_id = None;
        let older = normalize(&r, "inst", 7);
        let raw: serde_json::Value = serde_json::from_str(&older.raw).unwrap();
        let fields = raw.as_object().unwrap();
        assert!(!fields.contains_key("sequence_group_id"));
        assert!(!fields.contains_key("connection_id"));
        assert_eq!(raw["sequence_number"], 2);
        assert_eq!((older.id, older.sequence_no), (e.id, e.sequence_no));
    }

    #[test]
    fn raw_omits_attribution_columns_that_are_null() {
        let e = normalize(&row("G", "U "), "inst", 1);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        let fields = raw.as_object().unwrap();
        for key in [
            "session_server_principal_name",
            "server_principal_sid",
            "database_principal_name",
            "target_server_principal_name",
            "target_database_principal_name",
            "permission_bitmask",
            "is_column_permission",
            "transaction_id",
            "affected_rows",
            "response_rows",
            "duration_milliseconds",
            "host_name",
        ] {
            assert!(!fields.contains_key(key), "{key} must be absent");
        }
        // Existing keys keep their shape.
        assert!(fields.contains_key("statement") && fields.contains_key("audit_file_offset"));
    }

    #[test]
    fn text_cut_by_the_sql_read_is_marked_truncated() {
        // The SQL read returns at most STATEMENT_READ_CHARS characters: a longer text
        // arrives as 12001 characters, which is over the byte cap and gets the marker.
        let cut = "a".repeat(STATEMENT_READ_CHARS);
        let mut r = row("SL", "U ");
        r.statement = Some(cut.clone());
        r.additional_information = Some(cut);
        let e = normalize(&r, "inst", 1);
        let expected = format!("{} [truncated]", "a".repeat(12_000));
        assert_eq!(e.statement.as_deref(), Some(expected.as_str()));
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["additional_information"], expected.as_str());
        // A text of 4000 chars or fewer is untouched.
        let mut r = row("SL", "U ");
        r.additional_information = Some("x".repeat(4000));
        let raw: serde_json::Value = serde_json::from_str(&normalize(&r, "inst", 1).raw).unwrap();
        assert_eq!(raw["additional_information"].as_str().unwrap().len(), 4000);
    }

    #[test]
    fn a_statement_longer_than_the_cap_gets_the_marker() {
        // 6001 two-byte chars are 12002 bytes: cut at 12000 with the marker.
        let mut r = row("SL", "U ");
        r.statement = Some("á".repeat(6001));
        let statement = normalize(&r, "inst", 1).statement.unwrap();
        assert_eq!(statement, format!("{} [truncated]", "á".repeat(6000)));
    }

    #[test]
    fn stage1_group_actions_map_to_their_s2_category() {
        // Action ids the stage 1 server audit groups emit (sys.dm_audit_actions /
        // "SQL Server Audit Action Groups and Actions"). Ids shared by several
        // object classes (CR/AL/DR) are named by class_type and stay ddl.
        let cases = [
            // AUDIT_CHANGE_GROUP, TRACE_CHANGE_GROUP, DBCC_GROUP,
            // USER_DEFINED_AUDIT_GROUP: admin.
            ("AUSC", Category::Admin),
            ("AUSF", Category::Admin),
            ("ALTR", Category::Admin),
            ("C2ON", Category::Admin),
            ("C2OF", Category::Admin),
            ("DBCC", Category::Admin),
            ("UDAU", Category::Admin),
            // Principal change, ownership and impersonation groups: permission.
            ("APRL", Category::Permission),
            ("DPRL", Category::Permission),
            ("LGDA", Category::Permission),
            ("LGEA", Category::Permission),
            ("LGNM", Category::Permission),
            ("PWC", Category::Permission),
            ("TO", Category::Permission),
            ("TRO", Category::Permission),
            ("IMP", Category::Permission),
            // SENSITIVITY_CLASSIFICATION_CHANGE_GROUP; CR/AL/DR of server object,
            // principal and audit changes: ddl.
            ("ADSC", Category::Ddl),
            ("DRSC", Category::Ddl),
            ("CR", Category::Ddl),
            ("AL", Category::Ddl),
            ("DR", Category::Ddl),
        ];
        let known = known_action_ids();
        for (id, category) in cases {
            assert!(known.contains(&id), "{id} must be in KNOWN");
            assert!(action_ids(category).contains(&id), "{id} -> {category:?}");
            assert_eq!(classify(Some(id), Some("SV")).0, category, "{id}");
        }
    }

    #[test]
    fn a_full_part_is_kept_whole_and_untrimmed() {
        // 4,000 UTF-16 units need up to 12,000 bytes; a part may start or end
        // with spaces and line breaks that belong to the joined statement.
        for part in [
            "\u{6F22}".repeat(4000),
            format!("  \n{}\r\n  ", "\u{e1}".repeat(3993)),
            " ".repeat(4000),
        ] {
            let mut r = row("SL", "U ");
            r.statement = Some(part.clone());
            assert_eq!(normalize(&r, "inst", 1).statement, Some(part));
        }
    }

    #[test]
    fn raw_keeps_the_untruncated_statement() {
        let mut r = row("SL", "U ");
        r.statement = Some("x".repeat(13_000));
        let e = normalize(&r, "inst", 1);
        let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
        assert_eq!(raw["statement"].as_str().unwrap().len(), 13_000);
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
