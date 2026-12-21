//! `--discover-audits`: prints the SQL Server audits as JSON for the installer.
//!
//! Read-only (`SELECT` over the catalog views), never starts the service loop and
//! never prints credentials. Stdout carries only the JSON document; diagnostics go
//! to stderr (see `main::log_stream`).

use crate::config::Config;
use agent_core::{discovery_report, AuditDiscovery, SqlServerDiscovery};
use anyhow::{Context, Result};
use std::io::Write;

/// The exact stdout document: the JSON array plus one newline.
fn document(json: &str) -> String {
    format!("{json}\n")
}

/// Writes the discovery JSON for `discovery` to `out` (stdout in production).
async fn write_report(out: &mut impl Write, discovery: &mut impl AuditDiscovery) -> Result<()> {
    let json = discovery_report(discovery)
        .await
        .context("discovering SQL Server audits")?;
    out.write_all(document(&json).as_bytes())
        .context("writing the discovery report")?;
    Ok(())
}

/// Discovers the audits over the configured SQL connection and prints the JSON array
/// `[{"audit_name","path","enabled","file_audit"}]`.
pub async fn run(cfg: &Config) -> Result<()> {
    let connection = cfg.sql.as_ref().context(
        "--discover-audits needs SQL connection settings (SQL_CONN or SQL_HOST/SQL_AUTH/...)",
    )?;
    let mut discovery = SqlServerDiscovery::new(connection.clone());
    write_report(&mut std::io::stdout(), &mut discovery).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::{AuditEntry, SourceError};
    use std::collections::VecDeque;

    struct MockDiscovery {
        results: VecDeque<Result<Vec<AuditEntry>, SourceError>>,
    }

    impl AuditDiscovery for MockDiscovery {
        async fn discover(&mut self) -> Result<Vec<AuditEntry>, SourceError> {
            self.results.pop_front().unwrap_or_else(|| Ok(Vec::new()))
        }
    }

    #[tokio::test]
    async fn stdout_is_only_the_json_document_for_empty_and_mocked_results() {
        let entry = AuditEntry {
            audit_name: "TEST".into(),
            path: "F:\\SQLAudit\\*.sqlaudit".into(),
            enabled: true,
            file_audit: true,
        };
        for entries in [Vec::new(), vec![entry]] {
            let mut out = Vec::new();
            let mut discovery = MockDiscovery {
                results: VecDeque::from([Ok(entries.clone())]),
            };
            write_report(&mut out, &mut discovery).await.unwrap();
            let text = String::from_utf8(out).unwrap();
            assert_eq!(text, format!("{}\n", agent_core::discovery_json(&entries)));
            // No log line before or after the document: exactly one line, JSON only.
            assert!(text.starts_with('['), "{text}");
            assert!(text.ends_with("]\n"), "{text}");
            assert_eq!(text.matches('\n').count(), 1, "{text}");
            assert!(!text.contains("INFO") && !text.contains("WARN"), "{text}");
        }
    }
}
