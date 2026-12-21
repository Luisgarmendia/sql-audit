//! `--check`: read-only diagnostics of the local setup. Never prints secrets.

use crate::config::{Config, SourceKind};
use agent_core::{
    check_sql_server, discover_audits, probe_endpoint, selected_paths, AuditFiles,
    AuditPathSetting, SqlAuth, SqlConnection, TlsConfig,
};
use std::path::Path;
use std::time::Duration;

const CONTROLD_TIMEOUT: Duration = Duration::from_secs(10);

fn audit_path_line(audit_path: &str, audit: &AuditFiles) -> String {
    if audit.total_rows == 0 {
        return format!("[OK]   audit path {audit_path}: readable, no audit records yet");
    }
    match &audit.newest_file {
        Some(file) => format!(
            "[OK]   audit path {audit_path}: readable; {} records (newest file {file}: {})",
            audit.total_rows, audit.newest_file_rows
        ),
        None => format!(
            "[OK]   audit path {audit_path}: readable; {} records",
            audit.total_rows
        ),
    }
}

fn describe(conn: &SqlConnection) -> String {
    match conn {
        SqlConnection::ConnectionString(_) => "connection string".to_string(),
        SqlConnection::Direct {
            host, port, auth, ..
        } => {
            let auth = match auth {
                SqlAuth::Windows => "windows".to_string(),
                SqlAuth::Sql { user, .. } => format!("sql login {user}"),
            };
            format!("{host}:{port} (auth: {auth})")
        }
    }
}

/// Checks every audit path of the setting; AUTO discovers them first.
async fn check_sql(conn: &SqlConnection, setting: &AuditPathSetting) -> bool {
    let paths = match setting {
        AuditPathSetting::Patterns(paths) => paths.clone(),
        AuditPathSetting::Auto { exclude } => match discover_audits(conn).await {
            Ok(entries) => selected_paths(&entries, exclude),
            Err(e) => {
                println!("[FAIL] audit discovery: {e}");
                return false;
            }
        },
    };
    if paths.is_empty() {
        println!("[WARN] no enabled file audits to check");
        return true;
    }
    let mut ok = true;
    for audit_path in paths {
        match check_sql_server(conn, &audit_path).await {
            Err(e) => {
                ok = false;
                println!("[FAIL] SQL Server {}: {e}", describe(conn));
            }
            Ok(r) => {
                println!(
                    "[OK]   SQL Server {}: connected as {}",
                    describe(conn),
                    r.login
                );
                match r.audit {
                    Ok(a) => println!("{}", audit_path_line(&audit_path, &a)),
                    Err(e) => {
                        ok = false;
                        println!("[FAIL] audit path {audit_path}: {e}");
                    }
                }
            }
        }
    }
    ok
}

/// Runs every check, prints a summary and returns whether all passed.
pub async fn run(cfg: &Config, config_file: Option<&Path>, warnings: &[String]) -> bool {
    let mut ok = true;
    println!("SQL Audit agent check");
    match config_file {
        Some(p) => println!("[OK]   config file: {}", p.display()),
        None => println!("[INFO] config file: none (flags, env and defaults only)"),
    }
    for w in warnings {
        println!("[WARN] {w}");
    }
    println!("[INFO] instance id: {}", cfg.instance_id);

    if cfg.source == SourceKind::SqlServer {
        match (cfg.sql.as_ref(), cfg.audit_path.as_ref()) {
            (Some(conn), Some(setting)) => ok &= check_sql(conn, setting).await,
            _ => {
                ok = false;
                println!("[FAIL] SQL Server: missing SQL connection settings or AUDIT_PATH");
            }
        }
    } else {
        println!("[INFO] SQL Server: skipped (source is mock)");
    }

    let tls = TlsConfig {
        client_cert: cfg.tls_cert.clone(),
        client_key: cfg.tls_key.clone(),
        ca_cert: cfg.tls_ca.clone(),
        domain: cfg.tls_domain.clone(),
    };
    let probe = tokio::time::timeout(CONTROLD_TIMEOUT, probe_endpoint(&cfg.controld_addr, &tls));
    match probe.await {
        Ok(Ok(())) => println!("[OK]   controld {}: mTLS reachable", cfg.controld_addr),
        Ok(Err(e)) => {
            ok = false;
            println!("[FAIL] controld {}: unreachable: {e}", cfg.controld_addr);
        }
        Err(_) => {
            ok = false;
            println!("[FAIL] controld {}: timed out", cfg.controld_addr);
        }
    }
    println!("Result: {}", if ok { "OK" } else { "FAILED" });
    ok
}

#[cfg(test)]
mod tests {
    use super::audit_path_line;
    use agent_core::AuditFiles;

    #[test]
    fn audit_summary_reports_total_and_newest_file_rows() {
        let audit = AuditFiles {
            total_rows: 455_795,
            newest_file: Some("TEST_20240101.sqlaudit".into()),
            newest_file_rows: 0,
        };
        assert_eq!(
            audit_path_line("F:\\SQLAudit\\*.sqlaudit", &audit),
            "[OK]   audit path F:\\SQLAudit\\*.sqlaudit: readable; 455795 records (newest file TEST_20240101.sqlaudit: 0)"
        );
    }

    #[test]
    fn audit_summary_keeps_no_records_wording_when_total_is_zero() {
        let audit = AuditFiles {
            total_rows: 0,
            newest_file: None,
            newest_file_rows: 0,
        };
        assert_eq!(
            audit_path_line("F:\\SQLAudit\\*.sqlaudit", &audit),
            "[OK]   audit path F:\\SQLAudit\\*.sqlaudit: readable, no audit records yet"
        );
    }

    #[test]
    fn audit_summary_handles_missing_newest_file_with_total_rows() {
        let audit = AuditFiles {
            total_rows: 12,
            newest_file: None,
            newest_file_rows: 0,
        };
        assert_eq!(
            audit_path_line("F:\\SQLAudit\\*.sqlaudit", &audit),
            "[OK]   audit path F:\\SQLAudit\\*.sqlaudit: readable; 12 records"
        );
    }
}
