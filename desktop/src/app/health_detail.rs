//! Evasion-detection details of the Agents health: severity of each reason
//! code (offline, drift), the followed-table coverage list and its filter.
//! Pure (no GPUI), unit tested; the rendering stays in `health_view`.

use super::health_view::HealthStatus;
use crate::api::{Agent, FollowedCoverage};
use crate::i18n;

/// Severity of one reason code. The control plane sorts reasons worst first
/// and sends only the overall status, so the detail colours each line itself.
pub fn reason_severity(code: &str) -> HealthStatus {
    match code {
        "agent_offline" | "audit_drift" | "audit_disabled" | "audit_stopped" | "read_error"
        | "coverage_exceeded" => HealthStatus::Critical,
        "no_data" => HealthStatus::Unknown,
        "audit_script_outdated" => HealthStatus::Ok,
        "exclusions_degraded"
        | "coverage_at_risk"
        | "reading_degraded"
        | "audit_notice"
        | "audit_drift_extra"
        | "drift_unknown"
        | "lag"
        | "disk_low" => HealthStatus::Warn,
        _ => HealthStatus::Warn,
    }
}

/// Text of one reason line. An outdated audit script is not a failure: it is
/// said calmly, with what to do. Other reasons keep the server message (it
/// carries hours and rule counts) and fall back to a descriptor when absent.
pub fn reason_label<'a>(code: &str, message: &'a str) -> &'a str {
    if code == "audit_script_outdated" {
        i18n::t("health_detail.outdated_script")
    } else if message.trim().is_empty() {
        if code == "reading_degraded" {
            i18n::t("health_view.reading_degraded")
        } else {
            crate::api::health_reason_fallback(code)
        }
    } else {
        message
    }
}

/// Localized label of one audit's reading mode; `None` when empty (old
/// agents). Unknown values are shown as sent.
pub fn reading_mode_label(mode: &str) -> Option<String> {
    match mode.trim() {
        "" => None,
        "per_file" => Some(i18n::t("health_view.reading_per_file").to_string()),
        "whole_pattern" => Some(i18n::t("health_view.reading_whole_pattern").to_string()),
        "full_scan_fallback" => Some(
            i18n::t("health_view.reading_full_scan_fallback").to_string(),
        ),
        other => Some(other.to_string()),
    }
}

/// "modo de lectura: ..." line for the audit detail; `None` when empty.
pub fn reading_mode_line(mode: &str) -> Option<String> {
    let label = reading_mode_label(mode)?;
    Some(i18n::t_fmt(
        "health_view.reading_mode_line",
        &[("value", &label)],
    ))
}

/// "aviso: ..." line for the audit detail; `None` when empty (old agents).
pub fn notice_line(notice: &str) -> Option<String> {
    let notice = notice.trim();
    if notice.is_empty() {
        None
    } else {
        Some(i18n::t_fmt(
            "health_view.notice_line",
            &[("value", notice)],
        ))
    }
}

/// Reason codes that come from the configuration-drift comparison.
pub fn is_drift(code: &str) -> bool {
    matches!(code, "audit_drift" | "audit_drift_extra" | "drift_unknown")
}

/// Whether the Agents view has something to expand: any reason other than
/// "sin datos" (a silent agent has reasons but may carry no audits), audits
/// or followed-table coverage.
pub fn has_detail(agent: &Agent) -> bool {
    agent.health.as_ref().is_some_and(|health| {
        !health.audits.is_empty()
            || !health.followed_coverage.is_empty()
            || health.reasons.iter().any(|reason| reason.code != "no_data")
    })
}

/// "Tablas seguidas: N cubierta(s) por especificación · M sin cubrir"; `None`
/// while the agent has not reported its specifications.
pub fn coverage_summary(coverage: &[FollowedCoverage]) -> Option<String> {
    if coverage.is_empty() {
        return None;
    }
    let covered = coverage.iter().filter(|item| item.covered_by_spec).count();
    let uncovered = coverage.len() - covered;
    let noun = if covered == 1 {
        i18n::t("health_detail.covered_one")
    } else {
        i18n::t("health_detail.covered_many")
    };
    Some(i18n::t_fmt(
        "health_detail.coverage_summary",
        &[
            ("covered", &covered.to_string()),
            ("noun", noun),
            ("uncovered", &uncovered.to_string()),
        ],
    ))
}

/// `(label, covered)` per followed table, optionally only the uncovered ones.
pub fn coverage_rows(coverage: &[FollowedCoverage], uncovered_only: bool) -> Vec<(String, bool)> {
    coverage
        .iter()
        .filter(|item| !uncovered_only || !item.covered_by_spec)
        .map(|item| {
            let name: Vec<&str> = [&item.database, &item.schema, &item.table]
                .into_iter()
                .map(String::as_str)
                .filter(|part| !part.is_empty())
                .collect();
            let state = if item.covered_by_spec {
                i18n::t("health_detail.row_covered")
            } else {
                i18n::t("health_detail.row_uncovered")
            };
            (
                format!("{} — {state}", name.join(".")),
                item.covered_by_spec,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outdated_audit_script_is_calm_and_says_what_to_do() {
        assert_eq!(reason_severity("audit_script_outdated"), HealthStatus::Ok);
        let text = reason_label("audit_script_outdated", "mensaje del servidor");
        assert!(text.starts_with("Informativo · "), "{text}");
        assert!(text.contains("server-spec"), "{text}");
        assert_eq!(reason_label("lag", "atraso"), "atraso");
    }
    use crate::api::{Agent, FollowedCoverage};
    use crate::app::health_view::HealthStatus;
    use serde_json::json;

    fn agent(health: serde_json::Value) -> Agent {
        serde_json::from_value(json!({
            "id": "a", "instance_id": "i", "version": "1", "status": "ok",
            "online": true, "last_seen_at": null, "health": health
        }))
        .unwrap()
    }

    fn cov(table: &str, covered: bool) -> FollowedCoverage {
        FollowedCoverage {
            instance: "i".into(),
            database: "Sales".into(),
            schema: "dbo".into(),
            table: table.into(),
            covered_by_spec: covered,
        }
    }

    #[test]
    fn reason_codes_have_a_severity() {
        for code in [
            "agent_offline",
            "audit_drift",
            "audit_disabled",
            "audit_stopped",
            "read_error",
            "coverage_exceeded",
        ] {
            assert_eq!(reason_severity(code), HealthStatus::Critical, "{code}");
        }
        for code in [
            "audit_drift_extra",
            "drift_unknown",
            "lag",
            "disk_low",
            "exclusions_degraded",
            "coverage_at_risk",
            "reading_degraded",
        ] {
            assert_eq!(reason_severity(code), HealthStatus::Warn, "{code}");
        }
        assert_eq!(reason_severity("no_data"), HealthStatus::Unknown);
        assert_eq!(reason_severity("something_new"), HealthStatus::Warn);
    }

    #[test]
    fn coverage_and_degraded_reasons_keep_the_server_message_and_have_a_fallback() {
        for (code, message) in [
            (
                "exclusions_degraded",
                "Reglas de exclusión reducidas: 3 aplican; se reintentará el conjunto completo en 10 min",
            ),
            (
                "coverage_at_risk",
                "Cobertura de auditoría: ~10.0 h; el agente está atrasado 6.0 h",
            ),
            (
                "coverage_exceeded",
                "Cobertura de auditoría: ~10.0 h; el agente está atrasado 11.0 h",
            ),
        ] {
            assert_eq!(reason_label(code, message), message, "{code}");
            let fallback = reason_label(code, "");
            assert!(!fallback.trim().is_empty(), "{code}");
            assert_ne!(fallback, message, "{code}");
            assert_eq!(fallback, reason_label(code, "   "), "{code}");
        }
        assert!(reason_label("exclusions_degraded", "").contains("exclusión"));
        assert!(reason_label("coverage_at_risk", "").contains("riesgo"));
        assert!(reason_label("coverage_exceeded", "").contains("superada"));
        assert!(reason_label("reading_degraded", "").contains("lectura degradada"));
        assert_eq!(reason_label("reading_degraded", "Mensaje propio"), "Mensaje propio");
        assert_eq!(reason_label("new_thing", "Algo nuevo"), "Algo nuevo");
    }

    #[test]
    fn audit_notice_is_a_warn_reason_with_a_localized_fallback() {
        assert_eq!(reason_severity("audit_notice"), HealthStatus::Warn);
        assert!(reason_label("audit_notice", "").contains("aviso"));
        assert_eq!(
            reason_label("audit_notice", "Mensaje del servidor"),
            "Mensaje del servidor"
        );
        assert_eq!(
            super::super::health_view::audit_detail(&crate::api::AuditHealth {
                notice: "Registros ilegibles".into(),
                ..Default::default()
            })
            .last()
            .map(String::as_str),
            Some("aviso: Registros ilegibles")
        );
        assert!(super::super::health_view::audit_detail(&crate::api::AuditHealth::default())
            .iter()
            .all(|line| !line.contains("aviso:")));
    }

    #[test]
    fn reading_mode_labels_known_modes_and_hides_the_empty_one() {
        assert_eq!(reading_mode_label(""), None);
        assert_eq!(reading_mode_label("   "), None);
        assert_eq!(
            reading_mode_label("per_file").as_deref(),
            Some("Por archivo")
        );
        assert_eq!(
            reading_mode_label("whole_pattern").as_deref(),
            Some("Patrón completo")
        );
        assert_eq!(
            reading_mode_label("full_scan_fallback").as_deref(),
            Some("Respaldo de lectura completa")
        );
        assert_eq!(
            reading_mode_label("future_mode").as_deref(),
            Some("future_mode")
        );
        assert_eq!(reading_mode_line(""), None);
        assert_eq!(
            reading_mode_line("per_file").as_deref(),
            Some("modo de lectura: Por archivo")
        );
    }

    #[test]
    fn drift_reasons_are_recognised() {
        assert!(is_drift("audit_drift"));
        assert!(is_drift("audit_drift_extra"));
        assert!(is_drift("drift_unknown"));
        assert!(!is_drift("agent_offline"));
        assert!(!is_drift("lag"));
    }

    #[test]
    fn detail_is_shown_for_reasons_even_without_audits_but_not_for_no_data() {
        let offline = agent(json!({"status":"critical","reasons":[
            {"code":"agent_offline","message":"Agente sin reportar desde hace 12 min","path":""}],
            "audits":[],"reported_at":null}));
        assert!(has_detail(&offline));
        let no_data = agent(json!({"status":"unknown","reasons":[
            {"code":"no_data","message":"sin datos de salud","path":""}],"audits":[]}));
        assert!(!has_detail(&no_data));
        let audits_only = agent(json!({"status":"ok","reasons":[],"audits":[{"path":"D:/a"}]}));
        assert!(has_detail(&audits_only));
        let coverage_only = agent(json!({"status":"ok","reasons":[],"audits":[],
            "followed_coverage":[{"instance":"i","database":"d","schema":"s","table":"t","covered_by_spec":true}]}));
        assert!(has_detail(&coverage_only));
    }

    #[test]
    fn coverage_summary_counts_covered_and_uncovered() {
        assert_eq!(coverage_summary(&[]), None);
        let list = [cov("A", true), cov("B", false), cov("C", false)];
        assert_eq!(
            coverage_summary(&list).as_deref(),
            Some("Tablas seguidas: 1 cubierta por especificación · 2 sin cubrir")
        );
        assert_eq!(
            coverage_summary(&[cov("A", true)]).as_deref(),
            Some("Tablas seguidas: 1 cubierta por especificación · 0 sin cubrir")
        );
    }

    #[test]
    fn coverage_rows_can_be_filtered_to_the_uncovered_ones() {
        let list = [cov("A", true), cov("B", false)];
        let all = coverage_rows(&list, false);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, "Sales.dbo.A — cubierta por especificación");
        assert!(all[0].1);
        assert_eq!(all[1].0, "Sales.dbo.B — sin cubrir por especificación");
        assert!(!all[1].1);
        let uncovered = coverage_rows(&list, true);
        assert_eq!(uncovered.len(), 1);
        assert_eq!(
            uncovered[0].0,
            "Sales.dbo.B — sin cubrir por especificación"
        );
        // Without schema or database the label stays readable.
        let bare = FollowedCoverage {
            instance: "i".into(),
            database: String::new(),
            schema: String::new(),
            table: "T".into(),
            covered_by_spec: false,
        };
        assert_eq!(
            coverage_rows(&[bare], false)[0].0,
            "T — sin cubrir por especificación"
        );
    }
}
