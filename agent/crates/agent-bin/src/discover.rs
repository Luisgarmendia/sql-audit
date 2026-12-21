//! `--discover-audits`: prints the SQL Server audits as JSON for the installer.
//!
//! Read-only (`SELECT` over the catalog views), never starts the service loop and
//! never prints credentials.

use crate::config::Config;
use agent_core::{discovery_report, SqlServerDiscovery};
use anyhow::{Context, Result};

/// Discovers the audits over the configured SQL connection and prints the JSON array
/// `[{"audit_name","path","enabled","file_audit"}]`.
pub async fn run(cfg: &Config) -> Result<()> {
    let connection = cfg.sql.as_ref().context(
        "--discover-audits needs SQL connection settings (SQL_CONN or SQL_HOST/SQL_AUTH/...)",
    )?;
    let mut discovery = SqlServerDiscovery::new(connection.clone());
    let json = discovery_report(&mut discovery)
        .await
        .context("discovering SQL Server audits")?;
    println!("{json}");
    Ok(())
}
