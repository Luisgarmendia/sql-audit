//! `--check`: read-only diagnostics of the local setup. Never prints secrets.

use crate::config::{Config, SourceKind};
use agent_core::{check_sql_server, probe_endpoint, SqlAuth, SqlConnection, TlsConfig};
use std::path::Path;
use std::time::Duration;

const CONTROLD_TIMEOUT: Duration = Duration::from_secs(10);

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

    match (cfg.source, cfg.sql.as_ref(), cfg.audit_path.as_deref()) {
        (SourceKind::SqlServer, Some(conn), Some(audit_path)) => {
            match check_sql_server(conn, audit_path).await {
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
                        Ok(a) => match a.newest_file {
                            Some(f) => println!(
                                "[OK]   audit path {audit_path}: readable; newest file {f} has {} rows",
                                a.newest_file_rows
                            ),
                            None => println!(
                                "[OK]   audit path {audit_path}: readable, no audit records yet"
                            ),
                        },
                        Err(e) => {
                            ok = false;
                            println!("[FAIL] audit path {audit_path}: {e}");
                        }
                    }
                }
            }
        }
        _ => println!("[INFO] SQL Server: skipped (source is mock)"),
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
