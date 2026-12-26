//! Thin I/O around the shared API client. Every request maps to one
//! `ScreenData` answer and every failure to a plain-language Spanish message.

use std::time::Duration;

use serde::de::DeserializeOwned;

use sql_audit_desktop::api::{
    self, Agent, AlarmRule, DashRange, EventsResponse, FetchError, Incident, Instance,
    LogsResponse, TlsConfig,
};
use sql_audit_desktop::i18n;

use crate::app::{LoadRequest, ScreenData};
use crate::screens::agents::AgentsData;
use crate::screens::alarms::{AlarmDetailData, AlarmsData};
use crate::screens::logs::{logs_path, LogsFilter};
use crate::screens::panel::PanelData;

const READ_TIMEOUT: Duration = Duration::from_secs(8);

/// Calls `GET /api/overview` with the given connection.
pub fn probe_overview(base: &str, token: &str, tls: &TlsConfig) -> Result<api::Overview, String> {
    api::fetch_overview(base, token, tls).map_err(plain_error)
}

pub fn plain_error(error: FetchError) -> String {
    match error {
        FetchError::Unauthorized => i18n::t("tui.client.unauthorized").to_string(),
        FetchError::Other(message) => {
            i18n::t_fmt("tui.client.connect_error", &[("message", &message)])
        }
    }
}

fn get_json<T: DeserializeOwned>(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    path: &str,
) -> Result<T, String> {
    let body = api::send_request(base, token, tls, "GET", path, None, READ_TIMEOUT)?;
    serde_json::from_slice(&body).map_err(|error| {
        i18n::t_fmt(
            "tui.client.invalid_response",
            &[("error", &error.to_string())],
        )
    })
}

fn load_panel(base: &str, token: &str, tls: &TlsConfig) -> Result<PanelData, String> {
    let overview = api::fetch_overview(base, token, tls).map_err(plain_error)?;
    let dashboard =
        api::fetch_dashboard(base, token, DashRange::Last24h, None, tls).map_err(plain_error)?;
    let instances: Vec<Instance> = get_json(base, token, tls, "/api/instances")?;
    let agents: Vec<Agent> = get_json(base, token, tls, "/api/agents")?;
    Ok(PanelData {
        overview,
        dashboard,
        agents,
        instances,
    })
}

fn load_agents(base: &str, token: &str, tls: &TlsConfig) -> Result<AgentsData, String> {
    let agents: Vec<Agent> = get_json(base, token, tls, "/api/agents")?;
    let instances: Vec<Instance> = get_json(base, token, tls, "/api/instances")?;
    Ok(AgentsData { agents, instances })
}

fn load_alarms(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    rule_id: Option<&str>,
    status: api::IncidentStatus,
) -> Result<AlarmsData, String> {
    let incidents: Vec<Incident> =
        api::fetch_incidents(base, token, tls, rule_id, status).map_err(plain_error)?;
    let rules: Vec<AlarmRule> = get_json(base, token, tls, "/api/alarm-rules")?;
    Ok(AlarmsData { incidents, rules })
}

fn load_alarm_detail(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    incident_id: &str,
) -> Result<AlarmDetailData, String> {
    let detail = api::fetch_incident_detail(base, token, tls, incident_id)?;
    let breakdown = api::fetch_incident_breakdown(base, token, tls, incident_id)?;
    let events = api::fetch_incident_events(base, token, tls, incident_id, 0)?;
    Ok(AlarmDetailData {
        detail,
        breakdown,
        events,
    })
}

fn load_logs(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    instance: Option<&str>,
    before: Option<&str>,
) -> Result<LogsResponse, String> {
    let filter = LogsFilter {
        instance: instance.map(str::to_string),
        text: String::new(),
    };
    let path = logs_path(&filter, before);
    api::fetch_agent_logs(base, token, tls, &path).map_err(plain_error)
}

fn load_incident_link(
    base: &str,
    token: &str,
    tls: &TlsConfig,
    incident_id: &str,
) -> Result<(sql_audit_desktop::api::IncidentDetail, EventsResponse), String> {
    let detail = api::fetch_incident_detail(base, token, tls, incident_id)?;
    let events = api::fetch_incident_events(base, token, tls, incident_id, 0)?;
    Ok((detail, events))
}

/// TUI audit list stays flat even when a caller built `Filters` from the
/// grouped desktop default.
pub(crate) fn flat_audit_filters(filters: &api::Filters) -> api::Filters {
    let mut flat = filters.clone();
    flat.grouped = false;
    flat
}

/// Executes one load request against the control plane.
pub fn load(base: &str, token: &str, tls: &TlsConfig, request: &LoadRequest) -> ScreenData {
    // The platform zone, so that a change shows with the next refresh. An
    // older server has none (UTC); a failed read keeps what is known.
    if let Ok(zone) = api::fetch_platform_zone(base, token, tls) {
        sql_audit_desktop::format::set_zone(zone);
    }
    match request {
        LoadRequest::Panel => ScreenData::Panel(load_panel(base, token, tls)),
        LoadRequest::Audit { filters, offset } => ScreenData::Audit(
            api::fetch_events(base, token, &flat_audit_filters(filters), *offset, tls)
                .map_err(plain_error),
        ),
        LoadRequest::AuditRelated {
            incident_id,
            offset,
        } => ScreenData::AuditRelated(api::fetch_incident_events(
            base,
            token,
            tls,
            incident_id,
            *offset,
        )),
        LoadRequest::Alarms { rule_id, status } => {
            ScreenData::Alarms(load_alarms(base, token, tls, rule_id.as_deref(), *status))
        }
        LoadRequest::AlarmDetail { incident_id } => {
            ScreenData::AlarmDetail(load_alarm_detail(base, token, tls, incident_id))
        }
        LoadRequest::AlarmEvents {
            incident_id,
            offset,
        } => ScreenData::AlarmEvents(api::fetch_incident_events(
            base,
            token,
            tls,
            incident_id,
            *offset,
        )),
        LoadRequest::Agents => ScreenData::Agents(load_agents(base, token, tls)),
        LoadRequest::AgentLogs { instance, before } => ScreenData::AgentLogs(load_logs(
            base,
            token,
            tls,
            instance.as_deref(),
            before.as_deref(),
        )),
        LoadRequest::IncidentLink { incident_id } => {
            ScreenData::IncidentLink(load_incident_link(base, token, tls, incident_id))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_audit_filters_force_the_flat_event_listing() {
        let filters = api::Filters::default();
        assert!(filters.grouped);
        let flat = flat_audit_filters(&filters);
        assert!(!flat.grouped);
        let path = api::events_path(&flat, chrono::Utc::now(), 0);
        assert!(path.contains("grouped=0"), "{path}");
    }

    #[test]
    fn errors_are_plain_spanish_and_never_echo_a_token() {
        assert_eq!(
            plain_error(FetchError::Unauthorized),
            "No autorizado: revisa el token de administrador."
        );
        assert_eq!(
            plain_error(FetchError::Other("sin conexión".into())),
            "No se pudo conectar: sin conexión"
        );
    }
}
