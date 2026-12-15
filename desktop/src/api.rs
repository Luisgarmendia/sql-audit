//! Control plane HTTP API client and data models.

use std::collections::HashMap;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;

pub const DEFAULT_API_BASE: &str = "http://127.0.0.1:8080";
pub const EVENT_PAGE_LIMIT: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    pub instance: Option<String>,
    pub database: Option<String>,
    pub category: Option<String>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.instance.is_none() && self.database.is_none() && self.category.is_none()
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
    pub success: bool,
    pub severity: String,
    pub session_id: String,
    pub sequence_no: u64,
    pub raw: String,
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

#[derive(Debug, Clone, Deserialize)]
pub struct Instance {
    pub id: String,
    #[allow(dead_code)]
    pub name: String,
    pub engine: String,
    pub host: String,
    pub port: i64,
    pub environment: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub categories: Vec<String>,
    pub event_count: i64,
    pub last_event_at: Option<String>,
    #[allow(dead_code)]
    pub agent_status: Option<String>,
    pub agent_last_seen_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Database {
    pub instance_id: String,
    pub database_name: String,
    pub event_count: i64,
    pub last_event_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Agent {
    pub id: String,
    pub instance_id: String,
    pub version: String,
    #[allow(dead_code)]
    pub status: String,
    pub online: bool,
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub overview: Overview,
    pub events: EventsResponse,
    pub instances: Vec<Instance>,
    pub databases: Vec<Database>,
    pub agents: Vec<Agent>,
}

pub fn normalize_api_base(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

pub fn resolve_api_base(
    args: impl IntoIterator<Item = String>,
    env_value: Option<String>,
) -> String {
    let mut args = args.into_iter();
    let _program = args.next();
    while let Some(arg) = args.next() {
        if arg == "--api" {
            if let Some(value) = args.next() {
                if !value.trim().is_empty() {
                    return normalize_api_base(&value);
                }
            }
        } else if let Some(value) = arg.strip_prefix("--api=") {
            if !value.trim().is_empty() {
                return normalize_api_base(value);
            }
        }
    }
    if let Some(env_value) = env_value {
        if !env_value.trim().is_empty() {
            return normalize_api_base(&env_value);
        }
    }
    DEFAULT_API_BASE.to_string()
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

pub fn events_path(filters: &Filters) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance", filters.instance.as_deref());
    push_param(&mut query, "database", filters.database.as_deref());
    push_param(&mut query, "category", filters.category.as_deref());
    query.push(format!("limit={EVENT_PAGE_LIMIT}"));
    query.push("offset=0".to_string());
    path_with_query("/api/events", query)
}

pub fn overview_path(filters: &Filters) -> String {
    let mut query = Vec::new();
    push_param(&mut query, "instance", filters.instance.as_deref());
    push_param(&mut query, "database", filters.database.as_deref());
    path_with_query("/api/overview", query)
}

pub fn unreachable_message(base: &str) -> String {
    format!("Control plane not reachable at {base} — start controld")
}

fn get_json<T: DeserializeOwned>(agent: &ureq::Agent, base: &str, path: &str) -> Result<T, String> {
    let url = format!("{base}{path}");
    match agent.get(&url).call() {
        Ok(response) => response
            .into_json::<T>()
            .map_err(|err| format!("Invalid response from control plane at {base}: {err}")),
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|value| {
                    value
                        .get("error")
                        .and_then(|error| error.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_else(|| body.trim().to_string());
            if detail.is_empty() {
                Err(format!("Control plane returned HTTP {code} for {path}"))
            } else {
                Err(format!(
                    "Control plane returned HTTP {code} for {path}: {detail}"
                ))
            }
        }
        Err(_) => Err(unreachable_message(base)),
    }
}

pub fn fetch_snapshot(base: &str, filters: &Filters) -> Result<Snapshot, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(3))
        .build();
    let overview = get_json(&agent, base, &overview_path(filters))?;
    let events = get_json(&agent, base, &events_path(filters))?;
    let instances = get_json(&agent, base, "/api/instances")?;
    let databases = get_json(&agent, base, "/api/databases")?;
    let agents = get_json(&agent, base, "/api/agents")?;
    Ok(Snapshot {
        overview,
        events,
        instances,
        databases,
        agents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn api_base_resolution_prefers_cli_then_env_then_default() {
        assert_eq!(
            resolve_api_base(
                strings(&["sql-audit-desktop", "--api", "http://localhost:9000/"]),
                Some("http://127.0.0.1:9999".into())
            ),
            "http://localhost:9000"
        );
        assert_eq!(
            resolve_api_base(
                strings(&["sql-audit-desktop", "--api=http://localhost:7000/"]),
                None
            ),
            "http://localhost:7000"
        );
        assert_eq!(
            resolve_api_base(
                strings(&["sql-audit-desktop"]),
                Some("http://127.0.0.1:9999/".into())
            ),
            "http://127.0.0.1:9999"
        );
        assert_eq!(
            resolve_api_base(strings(&["sql-audit-desktop"]), None),
            DEFAULT_API_BASE
        );
        assert_eq!(
            resolve_api_base(strings(&["sql-audit-desktop"]), Some("  ".into())),
            DEFAULT_API_BASE
        );
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode_query_value("a b&c/d=e"), "a%20b%26c%2Fd%3De");
        assert_eq!(encode_query_value("sql-prod-01"), "sql-prod-01");
    }

    #[test]
    fn event_path_applies_filters_and_paging() {
        let filters = Filters {
            instance: Some("sql-prod-01".into()),
            database: Some("Billing".into()),
            category: Some("ddl".into()),
        };
        assert_eq!(
            events_path(&filters),
            "/api/events?instance=sql-prod-01&database=Billing&category=ddl&limit=200&offset=0"
        );
        assert_eq!(
            events_path(&Filters::default()),
            "/api/events?limit=200&offset=0"
        );
    }

    #[test]
    fn overview_path_only_uses_scope_filters() {
        let filters = Filters {
            instance: Some("sql-prod-01".into()),
            database: Some("Billing".into()),
            category: Some("ddl".into()),
        };
        assert_eq!(
            overview_path(&filters),
            "/api/overview?instance=sql-prod-01&database=Billing"
        );
        assert_eq!(overview_path(&Filters::default()), "/api/overview");
    }

    #[test]
    fn unreachable_message_names_base_and_daemon() {
        assert_eq!(
            unreachable_message("http://127.0.0.1:8080"),
            "Control plane not reachable at http://127.0.0.1:8080 — start controld"
        );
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
            r#"[{"id":"sql-prod-01","name":"sql-prod-01","engine":"sqlserver","host":"10.0.1.5","port":1433,"environment":"prod","categories":["login"],"event_count":8,"last_event_at":null,"agent_status":"online","agent_last_seen_at":null}]"#,
        )
        .unwrap();
        assert_eq!(instances[0].port, 1433);
        assert_eq!(instances[0].agent_status.as_deref(), Some("online"));

        let dbs: Vec<Database> = serde_json::from_str(
            r#"[{"instance_id":"sql-prod-01","database_name":"Billing","event_count":3,"last_event_at":null}]"#,
        )
        .unwrap();
        assert_eq!(dbs[0].database_name, "Billing");

        let agents: Vec<Agent> = serde_json::from_str(
            r#"[{"id":"sql-prod-01","instance_id":"sql-prod-01","version":"0.1.0","status":"online","online":true,"last_seen_at":null}]"#,
        )
        .unwrap();
        assert!(agents[0].online);
        assert_eq!(agents[0].version, "0.1.0");
    }
}
