//! Per-instance SQL script catalog: API shapes, option query builder and the
//! blocking calls (`GET /api/instances/{id}/scripts[/{name}]`).

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Deserializer};

use crate::api::{self, encode_query_value, TlsConfig};

const TIMEOUT: Duration = Duration::from_secs(30);
/// Placeholder the generated agent-permissions script leaves for the password.
pub const PASSWORD_MARKER: &str = "<<SET_A_STRONG_PASSWORD>>";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScriptOption {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: String,
}

fn null_to_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<Vec<T>>::deserialize(deserializer).map(|value| value.unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ScriptInfo {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "null_to_empty_vec")]
    pub options: Vec<ScriptOption>,
}

pub fn parse_catalog(body: &[u8]) -> Result<Vec<ScriptInfo>, String> {
    serde_json::from_slice(body).map_err(|err| format!("Invalid scripts response: {err}"))
}

pub fn catalog_path(instance_id: &str) -> String {
    format!("/api/instances/{}/scripts", encode_query_value(instance_id))
}

/// `key=value` pairs (encoded, joined by `&`) for every non-blank value, in
/// option order. Blank values are omitted so the server uses its default.
pub fn options_query(options: &[ScriptOption], values: &[String]) -> String {
    options
        .iter()
        .zip(values)
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(option, value)| {
            format!(
                "{}={}",
                encode_query_value(&option.key),
                encode_query_value(value.trim())
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

pub fn script_path(
    instance_id: &str,
    name: &str,
    options: &[ScriptOption],
    values: &[String],
) -> String {
    let base = format!("{}/{}", catalog_path(instance_id), encode_query_value(name));
    let query = options_query(options, values);
    if query.is_empty() {
        base
    } else {
        format!("{base}?{query}")
    }
}

/// `sqlaudit-<id>-<name>.sql`, path-hostile characters replaced by `_`.
pub fn script_filename(instance_id: &str, name: &str) -> String {
    let safe = |value: &str| -> String {
        value
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!("sqlaudit-{}-{}.sql", safe(instance_id), safe(name))
}

/// Warnings to show next to a script (by name, and by generated text).
pub fn warnings(name: &str, generated: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if name == "rollback" {
        out.push(
            "Rollback switches the audit and its specifications off: auditing stops until you re-run the setup scripts."
                .to_string(),
        );
    }
    let placeholder =
        name == "agent-permissions" || generated.is_some_and(|text| text.contains(PASSWORD_MARKER));
    if placeholder {
        out.push(format!(
            "Replace the password placeholder {PASSWORD_MARKER} with a strong password before running the script."
        ));
    }
    out
}

pub fn fetch_catalog(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
) -> Result<Vec<ScriptInfo>, String> {
    let path = catalog_path(instance_id);
    parse_catalog(&api::send_request(
        base, token, tls, "GET", &path, None, TIMEOUT,
    )?)
}

/// Renders a script; server validation errors (400) come back as the `Err` text.
pub fn fetch_script(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance_id: &str,
    name: &str,
    options: &[ScriptOption],
    values: &[String],
) -> Result<String, String> {
    let path = script_path(instance_id, name, options, values);
    let bytes = api::send_request(base, token, tls, "GET", &path, None, TIMEOUT)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn save_script(instance_id: &str, name: &str, text: &str) -> Result<PathBuf, String> {
    api::save_download(&script_filename(instance_id, name), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(key: &str, default: &str) -> ScriptOption {
        ScriptOption {
            key: key.into(),
            label: key.into(),
            kind: "string".into(),
            default: default.into(),
        }
    }

    #[test]
    fn catalog_parses_options_and_defaults() {
        let body = br#"[
          {"name":"server-audit","title":"Create the server audit","description":"d","options":[
            {"key":"audit_dir","label":"Audit folder","type":"string","default":""},
            {"key":"max_size_mb","label":"Max","type":"int","default":"256"}]},
          {"name":"verify","title":"Verify","description":"ro"}]"#;
        let scripts = parse_catalog(body).unwrap();
        assert_eq!(scripts.len(), 2);
        assert_eq!(scripts[0].name, "server-audit");
        assert_eq!(scripts[0].options[1].kind, "int");
        assert_eq!(scripts[0].options[1].default, "256");
        assert!(scripts[1].options.is_empty());
        assert!(parse_catalog(b"{").is_err());
    }

    #[test]
    fn catalog_accepts_null_options_as_empty() {
        let body = br#"[
          {"name":"verify","title":"Verify","description":"ro","options":null},
          {"name":"rollback","title":"Roll back","description":"d","options":[]}]"#;
        let scripts = parse_catalog(body).unwrap();
        assert_eq!(scripts.len(), 2);
        assert!(scripts[0].options.is_empty());
        assert!(scripts[1].options.is_empty());
    }

    #[test]
    fn options_query_skips_blank_and_encodes() {
        let options = [
            opt("audit_dir", ""),
            opt("max_files", "50"),
            opt("exclude_principals", ""),
        ];
        let values = vec![
            r"D:\Sql Audit".to_string(),
            "  ".to_string(),
            "svc_*,a&b".to_string(),
        ];
        assert_eq!(
            options_query(&options, &values),
            "audit_dir=D%3A%5CSql%20Audit&exclude_principals=svc_%2A%2Ca%26b"
        );
        assert_eq!(options_query(&options, &[]), "");
    }

    #[test]
    fn script_path_with_and_without_query() {
        let options = [opt("schema", "dbo")];
        assert_eq!(
            script_path("sql 01", "database-spec", &options, &["sales".to_string()]),
            "/api/instances/sql%2001/scripts/database-spec?schema=sales"
        );
        assert_eq!(
            script_path("sql-01", "verify", &[], &[]),
            "/api/instances/sql-01/scripts/verify"
        );
        assert_eq!(catalog_path("a/b"), "/api/instances/a%2Fb/scripts");
    }

    #[test]
    fn filename_is_sanitized() {
        assert_eq!(
            script_filename("sql-01", "server-audit"),
            "sqlaudit-sql-01-server-audit.sql"
        );
        assert_eq!(
            script_filename("prod/db:1", "a b"),
            "sqlaudit-prod_db_1-a_b.sql"
        );
    }

    #[test]
    fn warnings_cover_rollback_and_password_placeholder() {
        assert!(warnings("server-audit", None).is_empty());
        assert!(warnings("verify", Some("SELECT 1")).is_empty());
        let rollback = warnings("rollback", Some("x"));
        assert_eq!(rollback.len(), 1);
        assert!(rollback[0].starts_with("Rollback switches"));
        let perms = warnings("agent-permissions", None);
        assert_eq!(perms.len(), 1);
        assert!(perms[0].contains(PASSWORD_MARKER));
        let generated = format!("DECLARE @p nvarchar(128) = N'{PASSWORD_MARKER}';");
        assert_eq!(warnings("agent-permissions", Some(&generated)).len(), 1);
        assert_eq!(warnings("other", Some(&generated)).len(), 1);
    }
}
