//! Pure, platform-independent planning for `install` / `uninstall`: file layout,
//! service command line, Add/Remove Programs values, systemd unit text. No I/O.

// Planning helpers of both platforms are compiled (and unit-tested) everywhere; each
// platform uses only its own half.
#![allow(dead_code)]

use crate::config;
use std::path::{Path, PathBuf};

pub const SERVICE_NAME: &str = "SqlAuditPlatformAgent";
pub const DISPLAY_NAME: &str = "SQL Audit Platform Agent";
pub const DESCRIPTION: &str =
    "Collects SQL Server audit events and reports them to the SQL Audit platform over mTLS.";
pub const PUBLISHER: &str = "SQL Audit";
pub const UNIT_NAME: &str = "sqlaudit-platform-agent.service";
pub const WINDOWS_DEFAULT_DIR: &str = r"C:\Program Files\SQL Audit Platform\agent";
pub const LEGACY_WINDOWS_DEFAULT_DIR: &str = r"C:\Program Files\SQL Audit Platform Agent";
pub const UNIX_DEFAULT_DIR: &str = "/opt/sql-audit-platform/agent";
pub const LEGACY_UNIX_DEFAULT_DIR: &str = "/opt/sqlaudit-platform-agent";
pub const CONF_NAME: &str = "agent.conf";
pub const CERT_NAME: &str = "client.crt";
pub const KEY_NAME: &str = "client.key";
pub const CA_NAME: &str = "ca.crt";
/// Marker the heartbeat line carries in the agent log (see `Reporter::connect`).
const HEARTBEAT_MARKER: &str = "connected to controld";

/// Add/Remove Programs registry key (under HKLM), named after the service.
pub fn uninstall_key() -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{SERVICE_NAME}")
}

/// Default install directory of this platform.
pub fn default_install_dir() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        WINDOWS_DEFAULT_DIR
    } else {
        UNIX_DEFAULT_DIR
    })
}

/// Default install directory used before the move under the common platform root.
/// Still recognised as ours so existing installations can be upgraded or uninstalled.
pub fn legacy_default_install_dir() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        LEGACY_WINDOWS_DEFAULT_DIR
    } else {
        LEGACY_UNIX_DEFAULT_DIR
    })
}

/// File name of the agent executable on this platform.
pub fn exe_name() -> &'static str {
    if cfg!(windows) {
        "agent-bin.exe"
    } else {
        "agent-bin"
    }
}

fn join(dir: &str, sep: char, name: &str) -> String {
    format!("{}{sep}{name}", dir.trim_end_matches(['\\', '/']))
}

/// One file to copy into the install directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// What `install` puts in the install directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub install_dir: PathBuf,
    pub copies: Vec<CopyItem>,
    /// Config file inside the install directory.
    pub installed_conf: PathBuf,
}

/// Sources of an install: the exe and the config plus the TLS files the config resolves to.
pub struct Sources<'a> {
    pub exe: &'a Path,
    pub conf: &'a Path,
    pub tls_cert: &'a Path,
    pub tls_key: &'a Path,
    pub tls_ca: &'a Path,
}

/// Lays out the install directory: every file lands directly in it under a fixed name.
pub fn plan_install(install_dir: &Path, src: &Sources<'_>) -> InstallPlan {
    let item = |from: &Path, name: &str| CopyItem {
        from: from.to_path_buf(),
        to: install_dir.join(name),
    };
    InstallPlan {
        install_dir: install_dir.to_path_buf(),
        copies: vec![
            item(src.exe, exe_name()),
            item(src.conf, CONF_NAME),
            item(src.tls_cert, CERT_NAME),
            item(src.tls_key, KEY_NAME),
            item(src.tls_ca, CA_NAME),
        ],
        installed_conf: install_dir.join(CONF_NAME),
    }
}

/// Points `TLS_CERT` / `TLS_KEY` / `TLS_CA` lines at the fixed names the files get in the
/// install directory when they say otherwise. Every other line is kept byte for byte.
pub fn rewrite_tls_paths(text: &str) -> String {
    const TARGETS: [(&str, &str); 3] = [
        ("TLS_CERT", CERT_NAME),
        ("TLS_KEY", KEY_NAME),
        ("TLS_CA", CA_NAME),
    ];
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let body = raw.trim_end_matches(['\r', '\n']);
        let eol = &raw[body.len()..];
        let rewritten = body.split_once('=').and_then(|(key, _)| {
            let key = key.trim();
            let (_, target) = TARGETS.iter().find(|(k, _)| *k == key)?;
            let current = config::parse_conf(body)
                .ok()
                .and_then(|(values, _)| values.get(key).cloned())?;
            (current != *target).then(|| format!("{key}={target}"))
        });
        out.push_str(rewritten.as_deref().unwrap_or(body));
        out.push_str(eol);
    }
    out
}

/// Windows service command line: `"<dir>\agent-bin.exe" service --config "<dir>\agent.conf"`.
pub fn windows_bin_path(dir: &str) -> String {
    format!(
        "\"{}\" service --config \"{}\"",
        join(dir, '\\', "agent-bin.exe"),
        join(dir, '\\', CONF_NAME)
    )
}

/// A registry value written under the Add/Remove Programs key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Str(String),
    Dword(u32),
}

/// Add/Remove Programs values of an install in `dir`.
pub fn uninstall_values(dir: &str, version: &str) -> Vec<(&'static str, RegValue)> {
    let uninstall = format!("\"{}\" uninstall", join(dir, '\\', "agent-bin.exe"));
    vec![
        ("DisplayName", RegValue::Str(DISPLAY_NAME.to_string())),
        ("Publisher", RegValue::Str(PUBLISHER.to_string())),
        ("DisplayVersion", RegValue::Str(version.to_string())),
        (
            "InstallLocation",
            RegValue::Str(dir.trim_end_matches('\\').to_string()),
        ),
        (
            "QuietUninstallString",
            RegValue::Str(format!("{uninstall} --quiet")),
        ),
        ("UninstallString", RegValue::Str(uninstall)),
        ("NoModify", RegValue::Dword(1)),
        ("NoRepair", RegValue::Dword(1)),
    ]
}

/// `icacls` arguments that leave only SYSTEM and Administrators (by well-known SID, so
/// localized Windows works) on `dir`, with inheritance removed.
pub fn icacls_args(dir: &str) -> Vec<String> {
    vec![
        dir.trim_end_matches('\\').to_string(),
        "/inheritance:r".to_string(),
        "/grant:r".to_string(),
        "*S-1-5-18:(OI)(CI)F".to_string(),
        "/grant:r".to_string(),
        "*S-1-5-32-544:(OI)(CI)F".to_string(),
    ]
}

/// `sc.exe create` arguments. `binPath=` and its value are separate arguments, as sc needs.
pub fn sc_create_args(dir: &str) -> Vec<String> {
    vec![
        "create".to_string(),
        SERVICE_NAME.to_string(),
        "binPath=".to_string(),
        windows_bin_path(dir),
        "start=".to_string(),
        "auto".to_string(),
        "DisplayName=".to_string(),
        DISPLAY_NAME.to_string(),
    ]
}

/// systemd unit of an install in `dir`.
pub fn systemd_unit(dir: &str) -> String {
    let exe = join(dir, '/', "agent-bin");
    let conf = join(dir, '/', CONF_NAME);
    format!(
        "[Unit]\n\
         Description={DISPLAY_NAME}\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exe} service --config {conf}\n\
         Restart=always\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n"
    )
}

/// Raw `cmd /C` argument that, after a short pause, deletes the running `exe` and then
/// `dir` (the latter fails harmlessly while kept data is left in it). The outer quotes
/// are stripped by cmd, so the inner quoted paths survive.
pub fn self_delete_command(exe: &str, dir: &str) -> String {
    format!(
        "\"ping -n 3 127.0.0.1 >nul & del /f /q \"{exe}\" & rmdir \"{}\" 2>nul\"",
        dir.trim_end_matches('\\')
    )
}

/// Install directory a unit written by [`systemd_unit`] points at (from its `ExecStart`).
pub fn unit_install_dir(unit: &str) -> Option<PathBuf> {
    let exe = unit
        .lines()
        .find_map(|l| l.strip_prefix("ExecStart="))?
        .split_whitespace()
        .next()?;
    Path::new(exe).parent().map(Path::to_path_buf)
}

fn normalize_path(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// Whether a service command line (Windows binPath or systemd `ExecStart`) starts our
/// `agent-bin` inside one of `dirs`. Case-insensitive; the executable may be quoted.
/// Anything else (another product, another directory) is not ours and must not be touched.
pub fn owns_command(command: &str, dirs: &[PathBuf]) -> bool {
    let command = command.trim();
    let (exe, rest) = match command.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some(parts) => parts,
            None => return false,
        },
        None => {
            let end = command.find(char::is_whitespace).unwrap_or(command.len());
            command.split_at(end)
        }
    };
    let exe = normalize_path(exe);
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return false;
    }
    dirs.iter().any(|d| {
        let d = normalize_path(&d.to_string_lossy());
        ["agent-bin.exe", "agent-bin"]
            .iter()
            .any(|name| exe == format!("{}\\{name}", d.trim_end_matches('\\')))
    })
}

/// Whether `name` (a top-level entry of the install dir) is buffer or cursor state that
/// `--keep-data` preserves: the buffer file, its `.tmp`, and `<buffer>.*` (the cursor).
pub fn is_data_file(name: &str, buffer_file: &str) -> bool {
    let tmp = Path::new(buffer_file).with_extension("tmp");
    let name = name.to_ascii_lowercase();
    let buffer = buffer_file.to_ascii_lowercase();
    name == buffer
        || name.starts_with(&format!("{buffer}."))
        || Some(name.as_str()) == tmp.to_str().map(str::to_ascii_lowercase).as_deref()
}

/// Last heartbeat line (the agent logs one on every successful connection) in `log_text`.
pub fn last_heartbeat(log_text: &str) -> Option<&str> {
    log_text
        .lines()
        .rev()
        .find(|l| l.contains(HEARTBEAT_MARKER))
        .map(str::trim)
}

/// Effective-UID check from the text of `/proc/self/status`.
pub fn is_root_status(status: &str) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        == Some("0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_copies_exe_conf_and_tls_files_under_fixed_names() {
        let src = Sources {
            exe: Path::new("/src/agent-bin"),
            conf: Path::new("/src/agent.conf"),
            tls_cert: Path::new("/src/certs/a.pem"),
            tls_key: Path::new("/src/certs/a.key"),
            tls_ca: Path::new("/src/certs/ca.pem"),
        };
        let plan = plan_install(Path::new("/dst"), &src);
        let got: Vec<_> = plan
            .copies
            .iter()
            .map(|c| (c.from.clone(), c.to.clone()))
            .collect();
        let want = |f: &str, t: &str| (PathBuf::from(f), Path::new("/dst").join(t));
        assert_eq!(
            got,
            vec![
                want("/src/agent-bin", exe_name()),
                want("/src/agent.conf", "agent.conf"),
                want("/src/certs/a.pem", "client.crt"),
                want("/src/certs/a.key", "client.key"),
                want("/src/certs/ca.pem", "ca.crt"),
            ]
        );
        assert_eq!(plan.installed_conf, Path::new("/dst").join("agent.conf"));
    }

    #[test]
    fn tls_rewrite_changes_only_mismatched_tls_lines() {
        let text = "# keep\r\nSOURCE=sqlserver\r\nTLS_CERT=C:\\certs\\a.pem # old\r\nTLS_KEY=\"client.key\"\r\nTLS_CA = /x/ca.pem\nSQL_PASSWORD=a#b\n";
        let want = "# keep\r\nSOURCE=sqlserver\r\nTLS_CERT=client.crt\r\nTLS_KEY=\"client.key\"\r\nTLS_CA=ca.crt\nSQL_PASSWORD=a#b\n";
        assert_eq!(rewrite_tls_paths(text), want);
    }

    #[test]
    fn tls_rewrite_leaves_text_without_tls_keys_untouched() {
        let text = "SOURCE=mock\nINSTANCE_ID=x";
        assert_eq!(rewrite_tls_paths(text), text);
    }

    #[test]
    fn bin_path_is_always_quoted() {
        assert_eq!(
            windows_bin_path(r"C:\Program Files\SQL Audit Agent"),
            r#""C:\Program Files\SQL Audit Agent\agent-bin.exe" service --config "C:\Program Files\SQL Audit Agent\agent.conf""#
        );
        assert_eq!(
            windows_bin_path(r"D:\agent\"),
            r#""D:\agent\agent-bin.exe" service --config "D:\agent\agent.conf""#
        );
    }

    #[test]
    fn sc_create_separates_option_names_from_values() {
        let args = sc_create_args(r"C:\a b");
        assert_eq!(args[..3], ["create", "SqlAuditPlatformAgent", "binPath="]);
        assert_eq!(args[3], windows_bin_path(r"C:\a b"));
        assert_eq!(
            args[4..],
            ["start=", "auto", "DisplayName=", "SQL Audit Platform Agent"]
        );
    }

    #[test]
    fn uninstall_values_match_the_contract() {
        let v = uninstall_values(WINDOWS_DEFAULT_DIR, "1.2.3");
        let s = |k: &str| match v.iter().find(|(n, _)| *n == k).map(|(_, x)| x) {
            Some(RegValue::Str(s)) => s.clone(),
            other => panic!("{k}: {other:?}"),
        };
        assert_eq!(s("DisplayName"), "SQL Audit Platform Agent");
        assert_eq!(s("Publisher"), "SQL Audit");
        assert_eq!(s("DisplayVersion"), "1.2.3");
        assert_eq!(
            s("InstallLocation"),
            r"C:\Program Files\SQL Audit Platform\agent"
        );
        assert_eq!(
            s("UninstallString"),
            r#""C:\Program Files\SQL Audit Platform\agent\agent-bin.exe" uninstall"#
        );
        assert_eq!(
            s("QuietUninstallString"),
            r#""C:\Program Files\SQL Audit Platform\agent\agent-bin.exe" uninstall --quiet"#
        );
        assert!(v.contains(&("NoModify", RegValue::Dword(1))));
        assert!(v.contains(&("NoRepair", RegValue::Dword(1))));
        assert_eq!(v.len(), 8);
        assert_eq!(
            uninstall_key(),
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditPlatformAgent"
        );
    }

    #[test]
    fn icacls_grants_only_system_and_administrators() {
        let a = icacls_args(r"C:\Program Files\SQL Audit Agent\");
        assert_eq!(a[0], r"C:\Program Files\SQL Audit Agent");
        assert_eq!(a[1], "/inheritance:r");
        let grants: Vec<_> = a.iter().filter(|x| x.starts_with('*')).collect();
        assert_eq!(grants, ["*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]);
    }

    #[test]
    fn default_install_dirs_live_under_the_common_platform_root() {
        assert_eq!(
            WINDOWS_DEFAULT_DIR,
            r"C:\Program Files\SQL Audit Platform\agent"
        );
        assert_eq!(UNIX_DEFAULT_DIR, "/opt/sql-audit-platform/agent");
        assert_eq!(
            LEGACY_WINDOWS_DEFAULT_DIR,
            r"C:\Program Files\SQL Audit Platform Agent"
        );
        assert_eq!(LEGACY_UNIX_DEFAULT_DIR, "/opt/sqlaudit-platform-agent");
    }

    #[test]
    fn systemd_unit_runs_the_service_subcommand_and_restarts_always() {
        let unit = systemd_unit(UNIX_DEFAULT_DIR);
        assert!(unit.contains(
            "ExecStart=/opt/sql-audit-platform/agent/agent-bin service --config /opt/sql-audit-platform/agent/agent.conf\n"
        ));
        assert!(unit.contains("Restart=always\n"));
        assert!(unit.contains("WantedBy=multi-user.target\n"));
    }

    #[test]
    fn self_delete_waits_then_removes_exe_and_dir() {
        assert_eq!(
            self_delete_command(r"C:\a b\agent-bin.exe", r"C:\a b\"),
            r#""ping -n 3 127.0.0.1 >nul & del /f /q "C:\a b\agent-bin.exe" & rmdir "C:\a b" 2>nul""#
        );
    }

    #[test]
    fn unit_install_dir_comes_from_exec_start() {
        let unit = systemd_unit("/srv/agent");
        assert_eq!(unit_install_dir(&unit), Some(PathBuf::from("/srv/agent")));
        assert_eq!(unit_install_dir("[Unit]\n"), None);
    }

    #[test]
    fn ownership_accepts_only_our_exe_inside_an_expected_dir() {
        let dirs = [
            PathBuf::from(WINDOWS_DEFAULT_DIR),
            PathBuf::from(LEGACY_WINDOWS_DEFAULT_DIR),
            PathBuf::from(r"D:\custom\"),
        ];
        let ours = windows_bin_path(WINDOWS_DEFAULT_DIR);
        assert!(owns_command(&ours, &dirs));
        // The legacy default directory is still ours (upgrade/uninstall of an old install).
        assert!(owns_command(
            &windows_bin_path(LEGACY_WINDOWS_DEFAULT_DIR),
            &dirs
        ));
        // Case-insensitive, trailing-slash tolerant, second expected dir.
        assert!(owns_command(
            r#""c:\PROGRAM FILES\sql audit platform agent\AGENT-BIN.EXE" service --config x"#,
            &dirs
        ));
        assert!(owns_command(&windows_bin_path(r"D:\custom"), &dirs));
        // Unquoted exe (no spaces in the path) is still recognised.
        assert!(owns_command(
            r"D:\custom\agent-bin.exe service --config x",
            &dirs
        ));
        // A different product.
        assert!(!owns_command(
            r#""C:\Program Files\SQL Audit Manager\AuditAgent.Worker.exe""#,
            &dirs
        ));
        // Our exe name in an unexpected directory.
        assert!(!owns_command(r#""C:\Other\agent-bin.exe" service"#, &dirs));
        // Prefix tricks and malformed input.
        assert!(!owns_command(
            r"D:\custom\agent-bin.exe.evil service",
            &dirs
        ));
        assert!(!owns_command(r#""D:\custom\agent-bin.exe service"#, &dirs));
        assert!(!owns_command("", &dirs));
        assert!(!owns_command(&ours, &[]));
    }

    #[test]
    fn ownership_applies_to_systemd_exec_start() {
        let dirs = [
            PathBuf::from(UNIX_DEFAULT_DIR),
            PathBuf::from(LEGACY_UNIX_DEFAULT_DIR),
        ];
        assert!(owns_command(
            "/opt/sql-audit-platform/agent/agent-bin service --config /opt/sql-audit-platform/agent/agent.conf",
            &dirs
        ));
        assert!(owns_command(
            "/opt/sqlaudit-platform-agent/agent-bin service --config /opt/sqlaudit-platform-agent/agent.conf",
            &dirs
        ));
        assert!(!owns_command("/usr/bin/other-agent --run", &dirs));
        assert!(!owns_command(
            "/opt/sql-audit-platform/agent-other/agent-bin service",
            &dirs
        ));
    }

    #[test]
    fn keep_data_matches_buffer_cursor_and_tmp_only() {
        let b = "audit-buffer.dat";
        for keep in [
            "audit-buffer.dat",
            "audit-buffer.dat.cursor",
            "audit-buffer.dat.cursor.tmp",
            "audit-buffer.tmp",
            "AUDIT-BUFFER.DAT",
        ] {
            assert!(is_data_file(keep, b), "{keep}");
        }
        for drop in [
            "agent.conf",
            "client.key",
            "agent-bin.exe",
            "logs",
            "audit-buffer.datx",
        ] {
            assert!(!is_data_file(drop, b), "{drop}");
        }
    }

    #[test]
    fn last_heartbeat_is_the_newest_matching_line() {
        let log = "a\n1 connected to controld x\nb\n2 connected to controld y\nc\n";
        assert_eq!(last_heartbeat(log), Some("2 connected to controld y"));
        assert_eq!(last_heartbeat("nothing\n"), None);
    }

    #[test]
    fn root_is_detected_from_the_effective_uid() {
        assert!(is_root_status("Name:\tx\nUid:\t1000\t0\t0\t0\n"));
        assert!(!is_root_status("Name:\tx\nUid:\t0\t1000\t1000\t1000\n"));
        assert!(!is_root_status("Name:\tx\n"));
    }
}
