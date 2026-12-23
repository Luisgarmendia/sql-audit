//! Path style of the SQL Server host.
//!
//! SQL Server reads and writes the audit files, so the separator of an audit pattern
//! follows the OS SQL Server runs on, never the OS of the agent. The OS is asked once
//! per connection (`sys.dm_os_host_info`, SQL Server 2017+; older servers only run on
//! Windows).

use crate::sqlserver::{run_query, text};
use tiberius::{Client, Query};
use tokio::net::TcpStream;
use tokio_util::compat::Compat;

const HOST_INFO_SQL: &str =
    "SELECT CAST(host_platform AS nvarchar(256)) AS host_platform FROM sys.dm_os_host_info";
/// Fallback when the DMV is missing or denied.
const HOST_PROPERTY_SQL: &str = "SELECT CAST(SERVERPROPERTY('HostPlatform') AS nvarchar(128)) \
    AS host_platform, CAST(@@VERSION AS nvarchar(512)) AS version";

/// The OS of the machine SQL Server runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HostOs {
    /// Windows (also the answer when the server does not say: old versions are Windows only).
    #[default]
    Windows,
    Linux,
}

impl HostOs {
    /// Maps `host_platform` (`Windows` / `Linux`) to an OS; when it is absent the
    /// `@@VERSION` banner (`... on Linux (Ubuntu ...)`) decides.
    pub fn parse(platform: Option<&str>, version: Option<&str>) -> Self {
        let platform = platform.map(str::trim).filter(|p| !p.is_empty());
        let linux = match platform {
            Some(platform) => platform.eq_ignore_ascii_case("linux"),
            None => version.is_some_and(|v| v.to_ascii_lowercase().contains("on linux")),
        };
        if linux {
            Self::Linux
        } else {
            Self::Windows
        }
    }

    /// Path separator of this host.
    pub fn separator(self) -> char {
        match self {
            Self::Windows => '\\',
            Self::Linux => '/',
        }
    }

    /// The `fn_get_audit_file` pattern of a file audit folder: `<folder><sep>*.sqlaudit`,
    /// with trailing separators normalized away (UNC prefixes are preserved on Windows).
    /// Empty when `log_file_path` is blank.
    pub fn audit_pattern(self, log_file_path: &str) -> String {
        let path = log_file_path.trim();
        let base = match self {
            Self::Windows => path.trim_end_matches(['\\', '/']),
            Self::Linux => path.trim_end_matches('/'),
        };
        if base.is_empty() && (path.is_empty() || self == Self::Windows) {
            return String::new();
        }
        format!("{base}{}*.sqlaudit", self.separator())
    }

    /// Asks the connected server for its OS; never fails (Windows when unknown).
    pub(crate) async fn detect(client: &mut Client<Compat<TcpStream>>) -> Self {
        if let Ok(rows) = run_query(client, Query::new(HOST_INFO_SQL)).await {
            if let Some(row) = rows.first() {
                return Self::parse(text(row, "host_platform").ok().flatten().as_deref(), None);
            }
        }
        match run_query(client, Query::new(HOST_PROPERTY_SQL)).await {
            Ok(rows) => rows.first().map_or(Self::Windows, |row| {
                Self::parse(
                    text(row, "host_platform").ok().flatten().as_deref(),
                    text(row, "version").ok().flatten().as_deref(),
                )
            }),
            Err(_) => Self::Windows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_platform_maps_to_the_sql_server_os() {
        assert_eq!(HostOs::parse(Some("Windows"), None), HostOs::Windows);
        assert_eq!(HostOs::parse(Some(" linux "), None), HostOs::Linux);
        assert_eq!(
            HostOs::parse(Some("Linux"), Some("Microsoft SQL Server 2022 on Windows")),
            HostOs::Linux
        );
        // Not reported: the version banner decides.
        assert_eq!(
            HostOs::parse(None, Some("Microsoft SQL Server 2019 (RTM) (X64) \n\tOct 2019 Copyright (C) Microsoft\n\ton Linux (Ubuntu 20.04.6 LTS) <X64>")),
            HostOs::Linux
        );
        assert_eq!(
            HostOs::parse(None, Some("Microsoft SQL Server 2016 (SP2) \n\ton Windows Server 2016 Standard 10.0 <X64>")),
            HostOs::Windows
        );
        // Old servers (no DMV, no banner hint) are Windows.
        assert_eq!(HostOs::parse(None, None), HostOs::Windows);
        assert_eq!(HostOs::parse(Some(""), None), HostOs::Windows);
    }

    #[test]
    fn audit_pattern_joins_with_the_host_separator() {
        let w = HostOs::Windows;
        let l = HostOs::Linux;
        assert_eq!(
            w.audit_pattern("F:\\SQLAudit\\"),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        assert_eq!(
            w.audit_pattern("  F:\\SQLAudit\\\\ "),
            "F:\\SQLAudit\\*.sqlaudit"
        );
        assert_eq!(
            w.audit_pattern("\\\\srv\\share\\"),
            "\\\\srv\\share\\*.sqlaudit"
        );
        assert_eq!(w.audit_pattern(""), "");
        assert_eq!(
            l.audit_pattern("/var/opt/mssql/audit"),
            "/var/opt/mssql/audit/*.sqlaudit"
        );
        assert_eq!(
            l.audit_pattern("/var/opt/mssql/audit/"),
            "/var/opt/mssql/audit/*.sqlaudit"
        );
        assert_eq!(
            l.audit_pattern(" /var/opt/mssql/audit// "),
            "/var/opt/mssql/audit/*.sqlaudit"
        );
        assert_eq!(l.audit_pattern("/"), "/*.sqlaudit");
        assert_eq!(l.audit_pattern(""), "");
    }

    #[test]
    fn separator_and_wildcard_hint_follow_the_os() {
        assert_eq!(HostOs::Windows.separator(), '\\');
        assert_eq!(HostOs::Linux.separator(), '/');
    }
}
