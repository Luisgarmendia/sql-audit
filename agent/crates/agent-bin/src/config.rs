//! Agent configuration from flags and environment (flags win over env over defaults).

use anyhow::{bail, Context, Result};
use std::path::PathBuf;

const DEFAULT_CONTROLD_ADDR: &str = "https://127.0.0.1:50051";
const DEFAULT_TLS_CERT: &str = "client.crt";
const DEFAULT_TLS_KEY: &str = "client.key";
const DEFAULT_TLS_CA: &str = "ca.crt";
const DEFAULT_INSTANCE_ID: &str = "mock-instance";
const DEFAULT_BUFFER_PATH: &str = "audit-buffer.dat";
const DEFAULT_BUFFER_MAX_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_POLL_SECONDS: u64 = 5;

/// Which audit source feeds the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Mock,
    SqlServer,
}

/// A value that never appears in `Debug` output (connection strings hold passwords).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Runtime settings of the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub controld_addr: String,
    pub instance_id: String,
    pub buffer_path: PathBuf,
    pub buffer_max_bytes: u64,
    /// Client certificate written by `controld issue-agent`.
    pub tls_cert: PathBuf,
    /// Client private key written by `controld issue-agent`.
    pub tls_key: PathBuf,
    /// CA certificate written by `controld issue-agent`.
    pub tls_ca: PathBuf,
    /// Name checked against the server certificate SAN; the controld host when unset.
    pub tls_domain: Option<String>,
    pub source: SourceKind,
    /// ADO-style SQL Server connection string; set when `source` is `SqlServer`.
    pub sql_conn: Option<Secret>,
    /// `sys.fn_get_audit_file` file pattern, e.g. `C:\\SQLAudit\\*.sqlaudit`.
    pub audit_path: Option<String>,
    pub poll_seconds: u64,
}

impl Config {
    /// Parses `args` (without the program name) and `env`, a lookup of env vars.
    ///
    /// Flags: `--controld-addr` (must be `https://`), `--instance-id`, `--buffer-path`,
    /// `--buffer-max-bytes`, `--tls-cert`, `--tls-key`, `--tls-ca`, `--tls-domain`,
    /// `--source mock|sqlserver` (default mock), `--sql-conn`, `--audit-path`, `--poll-seconds`.
    /// Env: `SQLAUDIT_CONTROLD_ADDR`, `SQLAUDIT_INSTANCE_ID`, `SQLAUDIT_BUFFER_PATH`,
    /// `SQLAUDIT_BUFFER_MAX_BYTES`, `SQLAUDIT_TLS_CERT`, `SQLAUDIT_TLS_KEY`, `SQLAUDIT_TLS_CA`,
    /// `SQLAUDIT_TLS_DOMAIN`, `SQLAUDIT_SOURCE`, `SQLAUDIT_SQL_CONN`, `SQLAUDIT_AUDIT_PATH`,
    /// `SQLAUDIT_POLL_SECONDS`. mTLS is mandatory; there is no plaintext option.
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let mut controld_addr = env("SQLAUDIT_CONTROLD_ADDR");
        let mut instance_id = env("SQLAUDIT_INSTANCE_ID");
        let mut buffer_path = env("SQLAUDIT_BUFFER_PATH");
        let mut max_bytes = env("SQLAUDIT_BUFFER_MAX_BYTES");
        let mut tls_cert = env("SQLAUDIT_TLS_CERT");
        let mut tls_key = env("SQLAUDIT_TLS_KEY");
        let mut tls_ca = env("SQLAUDIT_TLS_CA");
        let mut tls_domain = env("SQLAUDIT_TLS_DOMAIN");
        let mut source = env("SQLAUDIT_SOURCE");
        let mut sql_conn = env("SQLAUDIT_SQL_CONN");
        let mut audit_path = env("SQLAUDIT_AUDIT_PATH");
        let mut poll_seconds = env("SQLAUDIT_POLL_SECONDS");

        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let slot = match flag.as_str() {
                "--controld-addr" => &mut controld_addr,
                "--instance-id" => &mut instance_id,
                "--buffer-path" => &mut buffer_path,
                "--buffer-max-bytes" => &mut max_bytes,
                "--tls-cert" => &mut tls_cert,
                "--tls-key" => &mut tls_key,
                "--tls-ca" => &mut tls_ca,
                "--tls-domain" => &mut tls_domain,
                "--source" => &mut source,
                "--sql-conn" => &mut sql_conn,
                "--audit-path" => &mut audit_path,
                "--poll-seconds" => &mut poll_seconds,
                other => bail!("unknown argument: {other}"),
            };
            *slot = Some(
                args.next()
                    .with_context(|| format!("missing value for {flag}"))?,
            );
        }

        let instance_id = instance_id.unwrap_or_else(|| DEFAULT_INSTANCE_ID.into());
        if instance_id.trim().is_empty() {
            bail!("instance id must not be empty");
        }
        let buffer_max_bytes = match max_bytes {
            Some(v) => v
                .parse()
                .context("buffer max bytes must be a positive integer")?,
            None => DEFAULT_BUFFER_MAX_BYTES,
        };
        if buffer_max_bytes == 0 {
            bail!("buffer max bytes must be greater than zero");
        }
        let controld_addr = controld_addr.unwrap_or_else(|| DEFAULT_CONTROLD_ADDR.into());
        if !controld_addr.starts_with("https://") {
            bail!("controld address must start with https:// (mTLS is mandatory)");
        }
        let source = match source.as_deref() {
            None | Some("mock") => SourceKind::Mock,
            Some("sqlserver") => SourceKind::SqlServer,
            Some(_) => bail!("source must be mock or sqlserver"),
        };
        let sql_conn = sql_conn.filter(|v| !v.trim().is_empty()).map(Secret);
        let audit_path = audit_path.filter(|v| !v.trim().is_empty());
        if source == SourceKind::SqlServer {
            if sql_conn.is_none() {
                bail!("--sql-conn (or SQLAUDIT_SQL_CONN) is required for the sqlserver source");
            }
            if audit_path.is_none() {
                bail!("--audit-path is required for the sqlserver source");
            }
        }
        let poll_seconds = match poll_seconds {
            Some(v) => v
                .parse()
                .context("poll seconds must be a positive integer")?,
            None => DEFAULT_POLL_SECONDS,
        };
        if poll_seconds == 0 {
            bail!("poll seconds must be greater than zero");
        }
        let path =
            |v: Option<String>, default: &str| PathBuf::from(v.unwrap_or_else(|| default.into()));
        Ok(Self {
            controld_addr,
            tls_cert: path(tls_cert, DEFAULT_TLS_CERT),
            tls_key: path(tls_key, DEFAULT_TLS_KEY),
            tls_ca: path(tls_ca, DEFAULT_TLS_CA),
            tls_domain: tls_domain.filter(|d| !d.trim().is_empty()),
            instance_id,
            source,
            sql_conn,
            audit_path,
            poll_seconds,
            buffer_path: buffer_path
                .unwrap_or_else(|| DEFAULT_BUFFER_PATH.into())
                .into(),
            buffer_max_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str], env: &[(&str, &str)]) -> Result<Config> {
        Config::parse(args.iter().map(ToString::to_string), |k| {
            env.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        })
    }

    #[test]
    fn defaults() {
        let c = parse(&[], &[]).unwrap();
        assert_eq!(c.controld_addr, "https://127.0.0.1:50051");
        assert_eq!(c.tls_cert, PathBuf::from("client.crt"));
        assert_eq!(c.tls_key, PathBuf::from("client.key"));
        assert_eq!(c.tls_ca, PathBuf::from("ca.crt"));
        assert_eq!(c.tls_domain, None);
        assert_eq!(c.instance_id, "mock-instance");
        assert_eq!(c.buffer_max_bytes, 64 * 1024 * 1024);
        assert_eq!(c.source, SourceKind::Mock);
        assert_eq!(c.sql_conn, None);
        assert_eq!(c.poll_seconds, 5);
    }

    #[test]
    fn sqlserver_source_from_flags_and_env() {
        let c = parse(
            &[
                "--source",
                "sqlserver",
                "--audit-path",
                "C:\\a\\*.sqlaudit",
                "--poll-seconds",
                "2",
            ],
            &[("SQLAUDIT_SQL_CONN", "Server=h;Password=hunter2")],
        )
        .unwrap();
        assert_eq!(c.source, SourceKind::SqlServer);
        assert_eq!(c.audit_path.as_deref(), Some("C:\\a\\*.sqlaudit"));
        assert_eq!(c.poll_seconds, 2);
        assert_eq!(
            c.sql_conn.as_ref().unwrap().expose(),
            "Server=h;Password=hunter2"
        );
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn sqlserver_source_requires_connection_and_path() {
        let conn = [("SQLAUDIT_SQL_CONN", "Server=h")];
        assert!(parse(&["--source", "sqlserver", "--audit-path", "p"], &[]).is_err());
        assert!(parse(&["--source", "sqlserver"], &conn).is_err());
        assert!(parse(&["--source", "oracle"], &[]).is_err());
        assert!(parse(&["--poll-seconds", "0"], &[]).is_err());
        assert!(parse(&["--poll-seconds", "x"], &[]).is_err());
    }

    #[test]
    fn flags_override_env() {
        let c = parse(
            &["--instance-id", "from-flag", "--buffer-max-bytes", "10"],
            &[
                ("SQLAUDIT_INSTANCE_ID", "from-env"),
                ("SQLAUDIT_CONTROLD_ADDR", "https://h:1"),
            ],
        )
        .unwrap();
        assert_eq!(c.instance_id, "from-flag");
        assert_eq!(c.controld_addr, "https://h:1");
        assert_eq!(c.buffer_max_bytes, 10);
    }

    #[test]
    fn tls_paths_come_from_flags_and_env() {
        let c = parse(
            &[
                "--tls-key",
                "/k/client.key",
                "--tls-domain",
                "controld.local",
            ],
            &[
                ("SQLAUDIT_TLS_KEY", "/env/key"),
                ("SQLAUDIT_TLS_CERT", "/env/client.crt"),
                ("SQLAUDIT_TLS_CA", "/env/ca.crt"),
            ],
        )
        .unwrap();
        assert_eq!(c.tls_key, PathBuf::from("/k/client.key"));
        assert_eq!(c.tls_cert, PathBuf::from("/env/client.crt"));
        assert_eq!(c.tls_ca, PathBuf::from("/env/ca.crt"));
        assert_eq!(c.tls_domain.as_deref(), Some("controld.local"));
    }

    #[test]
    fn plaintext_controld_address_is_rejected() {
        assert!(parse(&["--controld-addr", "http://127.0.0.1:1"], &[]).is_err());
        assert!(parse(&["--controld-addr", "127.0.0.1:1"], &[]).is_err());
        assert!(parse(&[], &[("SQLAUDIT_CONTROLD_ADDR", "http://h:1")]).is_err());
    }

    #[test]
    fn invalid_input_is_rejected() {
        assert!(parse(&["--nope"], &[]).is_err());
        assert!(parse(&["--instance-id"], &[]).is_err());
        assert!(parse(&["--instance-id", " "], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "abc"], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "0"], &[]).is_err());
    }
}
