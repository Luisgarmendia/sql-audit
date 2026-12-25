//! Audit path discovery for the installer: runs the bundled agent with
//! `--discover-audits`, parses its JSON and maps the operator's selection to
//! `agent.conf` values. Pure logic only: the process runner is injected.

use std::path::Path;

use serde::Deserialize;

use sql_audit_desktop::i18n;

use crate::conf::Conf;

/// One audit as printed by `agent-bin --discover-audits`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct DiscoveredAudit {
    pub audit_name: String,
    /// `fn_get_audit_file` pattern; empty when the audit is not backed by files.
    pub path: String,
    pub enabled: bool,
    pub file_audit: bool,
}

/// Captured result of one agent invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The operator's view of a discovery result: one checkbox per audit plus the
/// "detect new paths automatically" choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    audits: Vec<DiscoveredAudit>,
    selected: Vec<bool>,
    auto_detect: bool,
}

impl Discovery {
    /// Preselects enabled file audits; application/security log audits stay
    /// unselectable because `fn_get_audit_file` cannot read them.
    pub fn new(audits: Vec<DiscoveredAudit>) -> Discovery {
        let selected = audits
            .iter()
            .map(|audit| audit.enabled && audit.file_audit)
            .collect();
        Discovery {
            audits,
            selected,
            auto_detect: true,
        }
    }

    pub fn audits(&self) -> &[DiscoveredAudit] {
        &self.audits
    }

    pub fn selected(&self, index: usize) -> bool {
        self.selected.get(index).copied().unwrap_or(false)
    }

    pub fn auto_detect(&self) -> bool {
        self.auto_detect
    }

    pub fn toggle(&mut self, index: usize) {
        if self.audits.get(index).is_some_and(|audit| audit.file_audit) {
            self.selected[index] = !self.selected[index];
        }
    }

    pub fn select_all(&mut self) {
        for (index, audit) in self.audits.iter().enumerate() {
            if audit.file_audit {
                self.selected[index] = true;
            }
        }
    }

    pub fn select_none(&mut self) {
        for (index, audit) in self.audits.iter().enumerate() {
            if audit.file_audit {
                self.selected[index] = false;
            }
        }
    }

    pub fn toggle_auto(&mut self) {
        self.auto_detect = !self.auto_detect;
    }

    /// The `AUDIT_PATH` value this selection produces, if any.
    pub fn audit_value(&self) -> Option<String> {
        if self.auto_detect {
            return Some("AUTO".to_string());
        }
        let patterns = self.selected_patterns();
        (!patterns.is_empty()).then(|| patterns.join(";"))
    }

    fn selected_patterns(&self) -> Vec<String> {
        self.audits
            .iter()
            .zip(&self.selected)
            .filter(|(audit, selected)| **selected && !audit.path.is_empty())
            .map(|(audit, _)| audit.path.clone())
            .collect()
    }

    /// Writes the resulting `AUDIT_PATH` (and `AUDIT_EXCLUDE` in AUTO mode) into
    /// `conf`. An explicit selection with no paths leaves the manual value alone.
    pub fn apply(&self, conf: &mut Conf) {
        if self.auto_detect {
            conf.set("AUDIT_PATH", "AUTO");
            let exclude: Vec<&str> = self
                .audits
                .iter()
                .zip(&self.selected)
                .filter(|(_, selected)| !**selected)
                .map(|(audit, _)| audit.audit_name.as_str())
                .collect();
            if exclude.is_empty() {
                conf.remove("AUDIT_EXCLUDE");
            } else {
                conf.set("AUDIT_EXCLUDE", &exclude.join(";"));
            }
        } else if let Some(value) = self.audit_value() {
            conf.set("AUDIT_PATH", &value);
        }
    }
}

/// Arguments of the discovery invocation: `--discover-audits --config <file>`.
pub fn discovery_args(conf: &Path) -> Vec<String> {
    vec![
        "--discover-audits".to_string(),
        "--config".to_string(),
        conf.display().to_string(),
    ]
}

/// Parses the agent stdout JSON array.
pub fn parse_discovery(stdout: &str) -> Result<Vec<DiscoveredAudit>, String> {
    serde_json::from_str(stdout.trim()).map_err(|e| {
        i18n::t_fmt(
            "setup.discovery.invalid_response",
            &[("error", &e.to_string())],
        )
    })
}

/// Message for a failed discovery run, including the exit status.
pub fn failure_message(output: &AgentOutput) -> String {
    let status = match output.code {
        Some(code) => i18n::t_fmt(
            "setup.discovery.agent_exited_code",
            &[("code", &code.to_string())],
        ),
        None => i18n::t("setup.discovery.agent_exited_no_code").to_string(),
    };
    let detail = output.stderr.trim();
    if detail.is_empty() {
        i18n::t_fmt("setup.discovery.failed_no_detail", &[("status", &status)])
    } else {
        i18n::t_fmt(
            "setup.discovery.failed_with_detail",
            &[("status", &status), ("detail", detail)],
        )
    }
}

/// Runs discovery through `runner` and parses its stdout. The runner is a fake
/// in tests, so no SQL Server is ever contacted there.
pub fn run_with(
    runner: impl FnOnce(&Path, &[String]) -> AgentOutput,
    agent: &Path,
    conf: &Path,
) -> Result<Vec<DiscoveredAudit>, String> {
    let args = discovery_args(conf);
    let output = runner(agent, &args);
    if output.code != Some(0) {
        return Err(failure_message(&output));
    }
    parse_discovery(&output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn audit(name: &str, path: &str, enabled: bool, file_audit: bool) -> DiscoveredAudit {
        DiscoveredAudit {
            audit_name: name.into(),
            path: path.into(),
            enabled,
            file_audit,
        }
    }

    fn sample() -> Vec<DiscoveredAudit> {
        vec![
            audit("AuditA", r"F:\A\*.sqlaudit", true, true),
            audit("AuditB", r"F:\B\*.sqlaudit", false, true),
            audit("AppLog", "", true, false),
        ]
    }

    fn output(code: Option<i32>, stdout: &str, stderr: &str) -> AgentOutput {
        AgentOutput {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    #[test]
    fn enabled_file_audits_are_preselected() {
        let discovery = Discovery::new(sample());
        assert_eq!(
            (
                discovery.selected(0),
                discovery.selected(1),
                discovery.selected(2)
            ),
            (true, false, false)
        );
        assert!(discovery.auto_detect());
    }

    #[test]
    fn toggle_only_changes_supported_rows() {
        let mut discovery = Discovery::new(sample());
        discovery.toggle(0);
        discovery.toggle(2);
        discovery.toggle(1);
        assert_eq!(
            (
                discovery.selected(0),
                discovery.selected(1),
                discovery.selected(2)
            ),
            (false, true, false)
        );
    }

    #[test]
    fn select_all_and_none_cover_the_file_audits() {
        let mut discovery = Discovery::new(sample());
        discovery.select_all();
        assert_eq!(
            (
                discovery.selected(0),
                discovery.selected(1),
                discovery.selected(2)
            ),
            (true, true, false)
        );
        discovery.select_none();
        assert_eq!(
            (
                discovery.selected(0),
                discovery.selected(1),
                discovery.selected(2)
            ),
            (false, false, false)
        );
    }

    #[test]
    fn auto_mode_writes_auto_and_the_unselected_names() {
        let discovery = Discovery::new(sample());
        let mut conf = Conf::parse("");
        discovery.apply(&mut conf);
        assert_eq!(conf.get("AUDIT_PATH").as_deref(), Some("AUTO"));
        assert_eq!(conf.get("AUDIT_EXCLUDE").as_deref(), Some("AuditB;AppLog"));
    }

    #[test]
    fn auto_mode_omits_the_exclude_when_everything_is_selected() {
        let mut discovery = Discovery::new(vec![audit("AuditA", r"F:\A\*.sqlaudit", true, true)]);
        discovery.select_all();
        let mut conf = Conf::parse("AUDIT_EXCLUDE=Old\n");
        discovery.apply(&mut conf);
        assert_eq!(conf.get("AUDIT_PATH").as_deref(), Some("AUTO"));
        assert_eq!(conf.get("AUDIT_EXCLUDE"), None);
        assert!(!conf.to_text().contains("AUDIT_EXCLUDE"));
    }

    #[test]
    fn explicit_mode_writes_the_selected_patterns() {
        let mut discovery = Discovery::new(sample());
        discovery.toggle_auto();
        discovery.select_none();
        discovery.toggle(0);
        discovery.toggle(1);
        let mut conf = Conf::parse("");
        discovery.apply(&mut conf);
        assert_eq!(
            conf.get("AUDIT_PATH").as_deref(),
            Some(r"F:\A\*.sqlaudit;F:\B\*.sqlaudit")
        );
    }

    #[test]
    fn explicit_mode_without_selection_keeps_the_manual_path() {
        let mut discovery = Discovery::new(sample());
        discovery.toggle_auto();
        discovery.select_none();
        let mut conf = Conf::parse("AUDIT_PATH=F:\\manual\\*.sqlaudit\n");
        discovery.apply(&mut conf);
        assert_eq!(
            conf.get("AUDIT_PATH").as_deref(),
            Some(r"F:\manual\*.sqlaudit")
        );
    }

    #[test]
    fn audit_value_reflects_the_selection() {
        let mut discovery = Discovery::new(sample());
        assert_eq!(discovery.audit_value().as_deref(), Some("AUTO"));
        discovery.toggle_auto();
        discovery.select_none();
        assert_eq!(discovery.audit_value(), None);
        discovery.toggle(0);
        assert_eq!(discovery.audit_value().as_deref(), Some(r"F:\A\*.sqlaudit"));
    }

    #[test]
    fn parses_the_agent_discovery_json() {
        let json = r#"[
            {"audit_name":"ServerAudit","path":"F:\\SQLAudit\\*.sqlaudit","enabled":true,"file_audit":true},
            {"audit_name":"AppLog","path":"","enabled":true,"file_audit":false}
        ]"#;
        let audits = parse_discovery(json).unwrap();
        assert_eq!(audits.len(), 2);
        assert_eq!(
            audits[0],
            audit("ServerAudit", r"F:\SQLAudit\*.sqlaudit", true, true)
        );
        assert_eq!(audits[1], audit("AppLog", "", true, false));
    }

    #[test]
    fn parses_an_empty_discovery() {
        assert_eq!(parse_discovery(" [] \n").unwrap(), Vec::new());
    }

    #[test]
    fn invalid_discovery_json_is_a_spanish_error() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let err = parse_discovery("not json").unwrap_err();
        assert!(
            err.starts_with("La respuesta del descubrimiento no es válida"),
            "{err}"
        );
    }

    #[test]
    fn discovery_errors_are_english_in_english_mode() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let err = parse_discovery("not json").unwrap_err();
        assert!(err.starts_with("Discovery response is not valid"), "{err}");
        let err = run_with(
            |_, _| output(Some(3), "", "Error: login failed for user"),
            Path::new("agent-bin"),
            Path::new("work/agent.conf"),
        )
        .unwrap_err();
        assert!(err.starts_with("Could not discover audit paths"), "{err}");
        assert!(err.contains("the agent exited with code 3"), "{err}");
        assert!(
            err.contains("Detail: Error: login failed for user"),
            "{err}"
        );
        let err = run_with(
            |_, _| output(None, "", ""),
            Path::new("agent-bin"),
            Path::new("work/agent.conf"),
        )
        .unwrap_err();
        assert!(
            err.contains("the agent exited without an exit code"),
            "{err}"
        );
        assert!(!err.contains("código"), "{err}");
        assert!(!err.contains("auditoría"), "{err}");
    }

    #[test]
    fn fake_runner_success_gets_the_exact_command_and_parses_stdout() {
        let mut seen: Option<(PathBuf, Vec<String>)> = None;
        let audits = run_with(
            |agent, args| {
                seen = Some((agent.to_path_buf(), args.to_vec()));
                output(
                    Some(0),
                    r#"[{"audit_name":"A","path":"P","enabled":true,"file_audit":true}]"#,
                    "",
                )
            },
            Path::new("agent-bin"),
            Path::new("work/agent.conf"),
        )
        .unwrap();
        assert_eq!(audits, vec![audit("A", "P", true, true)]);
        let (agent, args) = seen.unwrap();
        assert_eq!(agent, PathBuf::from("agent-bin"));
        assert_eq!(
            args,
            vec!["--discover-audits", "--config", "work/agent.conf"]
        );
    }

    #[test]
    fn fake_runner_failure_reports_the_exit_status_and_stderr() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let err = run_with(
            |_, _| output(Some(3), "", "Error: login failed for user"),
            Path::new("agent-bin"),
            Path::new("work/agent.conf"),
        )
        .unwrap_err();
        assert!(err.contains("código 3"), "{err}");
        assert!(err.contains("login failed for user"), "{err}");
    }

    #[test]
    fn fake_runner_without_an_exit_status_is_reported() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let err = run_with(
            |_, _| output(None, "", ""),
            Path::new("agent-bin"),
            Path::new("work/agent.conf"),
        )
        .unwrap_err();
        assert!(err.contains("sin código de salida"), "{err}");
    }
}
