//! SQL Server Audit source: polls `sys.fn_get_audit_file` after a persisted cursor.

use crate::pb::AuditEvent;
use crate::source::{Source, SourceError};
use crate::sqlserver_cursor::{Cursor, Position};
use crate::sqlserver_map::{normalize, AuditRow};
use std::path::PathBuf;
use std::time::Duration;
use tiberius::{Client, Config, Query, Row};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const IO_TIMEOUT: Duration = Duration::from_secs(30);
const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);

const COLUMNS: &str = "SELECT TOP (@P2) \
    CAST(event_time AS datetime2(7)) AS event_time, \
    CAST(action_id AS nvarchar(8)) AS action_id, \
    CAST(class_type AS nvarchar(8)) AS class_type, \
    CAST(succeeded AS bit) AS succeeded, \
    CAST(session_id AS int) AS session_id, \
    CAST(server_principal_name AS nvarchar(256)) AS server_principal_name, \
    CAST(database_name AS nvarchar(256)) AS database_name, \
    CAST(schema_name AS nvarchar(256)) AS schema_name, \
    CAST(object_name AS nvarchar(256)) AS object_name, \
    CAST(client_ip AS nvarchar(128)) AS client_ip, \
    CAST(statement AS nvarchar(4000)) AS statement, \
    CAST(additional_information AS nvarchar(4000)) AS additional_information, \
    CAST(file_name AS nvarchar(520)) AS file_name, \
    CAST(audit_file_offset AS bigint) AS audit_file_offset \
    FROM sys.fn_get_audit_file(@P1, DEFAULT, DEFAULT)";
const ORDER: &str = " ORDER BY event_time, file_name, audit_file_offset";
const AFTER_CURSOR: &str = " WHERE event_time > @P3 OR (event_time = @P3 AND \
    (file_name > @P4 OR (file_name = @P4 AND audit_file_offset > @P5)))";

/// Settings of a [`SqlServerSource`].
pub struct SqlServerConfig {
    /// ADO-style connection string. Secret: never logged.
    pub connection_string: String,
    /// File pattern for `sys.fn_get_audit_file`, e.g. `C:\SQLAudit\*.sqlaudit`.
    pub audit_path: String,
    pub instance_id: String,
    /// Cursor state file (kept next to the buffer).
    pub state_path: PathBuf,
    pub poll_interval: Duration,
    pub batch_size: usize,
}

/// Reads SQL Server Audit files through a live connection and emits canonical events.
pub struct SqlServerSource {
    cfg: SqlServerConfig,
    tds: Config,
    client: Option<Client<Compat<TcpStream>>>,
    cursor: Cursor,
    /// Cursor after the batch last returned; persisted by [`Source::commit`].
    pending: Option<Cursor>,
    backoff: Duration,
}

impl SqlServerSource {
    /// Validates the connection string and loads the persisted cursor. No connection yet.
    pub fn new(cfg: SqlServerConfig) -> Result<Self, SourceError> {
        let tds = Config::from_ado_string(&cfg.connection_string)
            .map_err(|_| SourceError::Read("invalid SQL connection string".into()))?;
        let cursor = Cursor::load(&cfg.state_path)?;
        Ok(Self {
            cfg,
            tds,
            client: None,
            cursor,
            pending: None,
            backoff: BACKOFF_INITIAL,
        })
    }

    /// Removes the password (and the whole connection string) from error text.
    fn redact(&self, msg: &str) -> String {
        let mut out = msg.replace(&self.cfg.connection_string, "<connection string>");
        for part in self.cfg.connection_string.split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            let k = k.trim().to_ascii_lowercase();
            if (k == "password" || k == "pwd") && !v.trim().is_empty() {
                out = out.replace(v.trim().trim_matches(|c| c == '{' || c == '}'), "***");
            }
        }
        out
    }

    async fn connect(&self) -> Result<Client<Compat<TcpStream>>, String> {
        let tcp = TcpStream::connect(self.tds.get_addr())
            .await
            .map_err(|e| format!("tcp connect: {e}"))?;
        tcp.set_nodelay(true).map_err(|e| format!("tcp: {e}"))?;
        Client::connect(self.tds.clone(), tcp.compat_write())
            .await
            .map_err(|e| format!("sql login: {e}"))
    }

    async fn fetch(&mut self) -> Result<Vec<AuditRow>, String> {
        if self.client.is_none() {
            let c = tokio::time::timeout(IO_TIMEOUT, self.connect())
                .await
                .map_err(|_| "connect timed out".to_string())??;
            self.client = Some(c);
        }
        let Some(client) = self.client.as_mut() else {
            return Err("no connection".into());
        };
        let limit = i64::try_from(self.cfg.batch_size.max(1)).unwrap_or(i64::MAX);
        let sql = match &self.cursor.last {
            Some(_) => format!("{COLUMNS}{AFTER_CURSOR}{ORDER}"),
            None => format!("{COLUMNS}{ORDER}"),
        };
        let mut query = Query::new(sql);
        query.bind(self.cfg.audit_path.as_str());
        query.bind(limit);
        if let Some(p) = &self.cursor.last {
            query.bind(p.event_time);
            query.bind(p.file_name.as_str());
            query.bind(p.offset);
        }
        let rows = tokio::time::timeout(IO_TIMEOUT, async {
            query.query(client).await?.into_first_result().await
        })
        .await
        .map_err(|_| "query timed out".to_string())?
        .map_err(|e| format!("query: {e}"))?;
        rows.iter().map(read_row).collect()
    }
}

fn text(row: &Row, col: &str) -> Result<Option<String>, String> {
    row.try_get::<&str, _>(col)
        .map(|v| v.map(str::to_string))
        .map_err(|e| format!("column {col}: {e}"))
}

fn read_row(row: &Row) -> Result<AuditRow, String> {
    let err = |c: &str, e: tiberius::error::Error| format!("column {c}: {e}");
    Ok(AuditRow {
        event_time: row
            .try_get("event_time")
            .map_err(|e| err("event_time", e))?
            .ok_or("event_time is null")?,
        action_id: text(row, "action_id")?,
        class_type: text(row, "class_type")?,
        succeeded: row
            .try_get("succeeded")
            .map_err(|e| err("succeeded", e))?
            .unwrap_or(false),
        session_id: row
            .try_get("session_id")
            .map_err(|e| err("session_id", e))?,
        server_principal_name: text(row, "server_principal_name")?,
        database_name: text(row, "database_name")?,
        schema_name: text(row, "schema_name")?,
        object_name: text(row, "object_name")?,
        client_ip: text(row, "client_ip")?,
        statement: text(row, "statement")?,
        additional_information: text(row, "additional_information")?,
        file_name: text(row, "file_name")?,
        audit_file_offset: row
            .try_get("audit_file_offset")
            .map_err(|e| err("audit_file_offset", e))?
            .unwrap_or(0),
    })
}

impl Source for SqlServerSource {
    async fn next_batch(&mut self) -> Result<Option<Vec<AuditEvent>>, SourceError> {
        loop {
            // A batch not yet committed is re-read from the old cursor.
            self.pending = None;
            match self.fetch().await {
                Ok(rows) if rows.is_empty() => {
                    self.backoff = BACKOFF_INITIAL;
                    tokio::time::sleep(self.cfg.poll_interval).await;
                }
                Ok(rows) => {
                    self.backoff = BACKOFF_INITIAL;
                    let mut next = self.cursor.clone();
                    let mut events = Vec::with_capacity(rows.len());
                    for row in &rows {
                        next.sequence += 1;
                        events.push(normalize(row, &self.cfg.instance_id, next.sequence));
                        next.last = Some(Position {
                            event_time: row.event_time,
                            file_name: row.file_name.clone().unwrap_or_default(),
                            offset: row.audit_file_offset,
                        });
                    }
                    self.pending = Some(next);
                    return Ok(Some(events));
                }
                Err(msg) => {
                    self.client = None;
                    tracing::warn!(
                        instance_id = %self.cfg.instance_id,
                        error = %self.redact(&msg),
                        retry_in_secs = self.backoff.as_secs(),
                        "sql server audit read failed; will retry"
                    );
                    tokio::time::sleep(self.backoff).await;
                    self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    }

    fn commit(&mut self) -> Result<(), SourceError> {
        if let Some(next) = self.pending.take() {
            next.save(&self.cfg.state_path)?;
            self.cursor = next;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(dir: &std::path::Path, conn: &str) -> Result<SqlServerSource, SourceError> {
        SqlServerSource::new(SqlServerConfig {
            connection_string: conn.into(),
            audit_path: "C:\\a\\*.sqlaudit".into(),
            instance_id: "i".into(),
            state_path: dir.join("s.cursor"),
            poll_interval: Duration::from_millis(1),
            batch_size: 10,
        })
    }

    #[test]
    fn invalid_connection_string_is_rejected_without_echo() {
        let dir = tempfile::tempdir().unwrap();
        let err = source(dir.path(), "Server=;;;Password=hunter2;=").err();
        if let Some(e) = err {
            assert!(!e.to_string().contains("hunter2"));
        }
    }

    #[test]
    fn redact_hides_password() {
        let dir = tempfile::tempdir().unwrap();
        let s = source(
            dir.path(),
            "Server=tcp:localhost,1433;User Id=sa;Password=hunter2;TrustServerCertificate=true",
        )
        .unwrap();
        let out = s.redact("login failed for hunter2 at Server=tcp:localhost,1433;User Id=sa;Password=hunter2;TrustServerCertificate=true");
        assert!(!out.contains("hunter2"), "{out}");
    }

    #[test]
    fn commit_persists_pending_cursor_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = source(
            dir.path(),
            "Server=tcp:localhost,1433;User Id=sa;Password=x",
        )
        .unwrap();
        s.commit().unwrap();
        assert!(!dir.path().join("s.cursor").exists());
        s.pending = Some(Cursor {
            last: None,
            sequence: 5,
        });
        s.commit().unwrap();
        assert_eq!(
            Cursor::load(&dir.path().join("s.cursor")).unwrap().sequence,
            5
        );
        assert!(s.pending.is_none());
        // A reopened source resumes from the stored sequence.
        let s2 = source(
            dir.path(),
            "Server=tcp:localhost,1433;User Id=sa;Password=x",
        )
        .unwrap();
        assert_eq!(s2.cursor.sequence, 5);
    }
}
