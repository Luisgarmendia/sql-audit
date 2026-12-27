//! Pure, platform-independent planning for `install` / `uninstall`: file layout,
//! service command line, Add/Remove Programs values, systemd unit text. No I/O.

// Planning helpers of both platforms are compiled (and unit-tested) everywhere; each
// platform uses only its own half.
#![allow(dead_code)]

use crate::config;
use crate::instance_suffix;
use std::path::{Path, PathBuf};

pub use crate::instance_suffix::SERVICE_PREFIX;
use crate::instance_suffix::UNIT_PREFIX;
pub const DISPLAY_NAME: &str = "SQL Audit Platform Agent";
pub const DESCRIPTION: &str =
    "Collects SQL Server audit events and reports them to the SQL Audit platform over mTLS.";
pub const PUBLISHER: &str = "SQL Audit";
pub const WINDOWS_DEFAULT_DIR: &str = r"C:\Program Files\SQL Audit Platform\agent";
pub const LEGACY_WINDOWS_DEFAULT_DIR: &str = r"C:\Program Files\SQL Audit Platform Agent";
pub const UNIX_DEFAULT_DIR: &str = "/opt/sql-audit-platform/agent";
pub const LEGACY_UNIX_DEFAULT_DIR: &str = "/opt/sqlaudit-platform-agent";
/// Service, unit and directory of the shared single-instance install that factory
/// bundles created before there was one service per instance.
const BUNDLE_LEGACY_SERVICE: &str = "SqlAuditAgent";
const BUNDLE_LEGACY_UNIT: &str = "sqlaudit-agent.service";
const BUNDLE_LEGACY_WINDOWS_DIR: &str = r"C:\Program Files\SQLAuditAgent";
const BUNDLE_LEGACY_UNIX_DIR: &str = "/opt/sqlaudit-agent";
/// Top-level entries of an install directory that hold state worth keeping when an old
/// shared install is upgraded into its per-instance directory (besides the buffer files).
pub const STATE_ENTRIES: [&str; 3] = ["exclusions.json", "agent-logs.dat", "logs"];
pub const CONF_NAME: &str = "agent.conf";
pub const CERT_NAME: &str = "client.crt";
pub const KEY_NAME: &str = "client.key";
pub const CA_NAME: &str = "ca.crt";
/// Marker the heartbeat line carries in the agent log (see `Reporter::connect`).
const HEARTBEAT_MARKER: &str = "connected to controld";

/// The names one agent install registers: service, unit, Add/Remove Programs entry.
/// Derived from the instance id, so each instance is an independent install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Naming {
    /// Windows service name.
    pub service: String,
    pub display: String,
    /// systemd unit file name.
    pub unit: String,
}

impl Naming {
    /// Names of the install of `instance_id` (`None` for an empty id).
    pub fn for_instance(instance_id: &str) -> Option<Self> {
        let suffix = instance_suffix::service_suffix(instance_id)?;
        Some(Self {
            service: format!("{SERVICE_PREFIX}{suffix}"),
            display: format!("{DISPLAY_NAME} ({instance_id})"),
            unit: format!("{UNIT_PREFIX}{suffix}.service"),
        })
    }

    /// Add/Remove Programs registry key (under HKLM), named after the service.
    pub fn uninstall_key(&self) -> String {
        format!(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}",
            self.service
        )
    }
}

/// An install made before there was one service per instance. It is only ever upgraded
/// when its `agent.conf` carries the instance id being installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyInstall {
    pub naming: Naming,
    /// Directories such an install may live in.
    pub dirs: Vec<PathBuf>,
}

/// Every layout older versions installed: the platform agent (`SqlAuditPlatformAgent`)
/// and the factory bundle scripts (`SqlAuditAgent`).
pub fn legacy_installs() -> Vec<LegacyInstall> {
    let platform = LegacyInstall {
        naming: Naming {
            service: "SqlAuditPlatformAgent".to_string(),
            display: DISPLAY_NAME.to_string(),
            unit: "sqlaudit-platform-agent.service".to_string(),
        },
        dirs: vec![default_install_dir(), legacy_default_install_dir()],
    };
    let bundle = LegacyInstall {
        naming: Naming {
            service: BUNDLE_LEGACY_SERVICE.to_string(),
            display: "SQL Audit Agent".to_string(),
            unit: BUNDLE_LEGACY_UNIT.to_string(),
        },
        dirs: vec![PathBuf::from(if cfg!(windows) {
            BUNDLE_LEGACY_WINDOWS_DIR
        } else {
            BUNDLE_LEGACY_UNIX_DIR
        })],
    };
    vec![platform, bundle]
}

/// Common root of the per-instance directories of this platform.
pub fn default_install_dir() -> PathBuf {
    PathBuf::from(if cfg!(windows) {
        WINDOWS_DEFAULT_DIR
    } else {
        UNIX_DEFAULT_DIR
    })
}

/// Default install directory of `instance_id`: `<root>\<suffix>`.
pub fn instance_install_dir(instance_id: &str) -> Option<PathBuf> {
    Some(default_install_dir().join(instance_suffix::service_suffix(instance_id)?))
}

/// Instance id an `agent.conf` (text) declares, if any.
pub fn conf_instance_id(text: &str) -> Option<String> {
    let (values, _) = config::parse_conf(text).ok()?;
    values.get("INSTANCE_ID").cloned().filter(|v| !v.is_empty())
}

/// Whether `name` (a top-level entry of an old install dir) is state the upgrade moves:
/// buffer and cursor files plus [`STATE_ENTRIES`].
pub fn is_state_entry(name: &str, buffer_file: &str) -> bool {
    is_data_file(name, buffer_file) || STATE_ENTRIES.iter().any(|s| s.eq_ignore_ascii_case(name))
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
pub fn uninstall_values(
    naming: &Naming,
    dir: &str,
    version: &str,
) -> Vec<(&'static str, RegValue)> {
    let uninstall = format!("\"{}\" uninstall", join(dir, '\\', "agent-bin.exe"));
    vec![
        ("DisplayName", RegValue::Str(naming.display.clone())),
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

/// `icacls` runs that make `dir` writable by SYSTEM and Administrators only.
pub fn restrict_commands(dir: &str) -> Vec<Vec<String>> {
    let dir = dir.trim_end_matches('\\');
    let run = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
    // The owner can always rewrite the ACL, and a folder someone else made may carry
    // entries of its own: take ownership and reset before granting.
    vec![
        run(&[dir, "/setowner", "*S-1-5-32-544"]),
        run(&[dir, "/reset"]),
        icacls_args(dir),
    ]
}

/// `icacls` run that hands `path` to the Administrators group: its owner may rewrite its
/// permissions, so no single account should be it.
pub fn owner_args(path: &str) -> Vec<String> {
    [path, "/setowner", "*S-1-5-32-544"]
        .map(String::from)
        .to_vec()
}

/// `sc.exe create` arguments. `binPath=` and its value are separate arguments, as sc needs.
pub fn sc_create_args(naming: &Naming, dir: &str) -> Vec<String> {
    vec![
        "create".to_string(),
        naming.service.clone(),
        "binPath=".to_string(),
        windows_bin_path(dir),
        "start=".to_string(),
        "auto".to_string(),
        "DisplayName=".to_string(),
        naming.display.clone(),
    ]
}

/// Service account of the Linux unit; also the factory template's (`install-systemd.sh`).
pub const SERVICE_USER: &str = "sqlaudit";

/// Wait before the Windows service manager starts a stopped agent again, the
/// same as the systemd unit's `RestartSec` and the factory install script.
#[cfg_attr(not(windows), allow(dead_code))]
pub const RECOVERY_DELAY: std::time::Duration = std::time::Duration::from_secs(5);

/// systemd unit of an install in `dir`. Its `[Service]` hardening is the factory
/// template's (pinned by `systemd_unit_test.go`); only `ExecStart` differs because the
/// installed binary is started through its `service` subcommand.
pub fn systemd_unit(naming: &Naming, dir: &str) -> String {
    let display = &naming.display;
    let dir = dir.trim_end_matches('/');
    let exe = join(dir, '/', "agent-bin");
    let conf = join(dir, '/', CONF_NAME);
    format!(
        "[Unit]\n\
         Description={display}\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         User={SERVICE_USER}\n\
         Group={SERVICE_USER}\n\
         WorkingDirectory={dir}\n\
         ExecStart={exe} service --config {conf}\n\
         Restart=always\n\
         RestartSec=5\n\
         NoNewPrivileges=true\n\
         PrivateTmp=true\n\
         ProtectSystem=strict\n\
         ProtectHome=true\n\
         ReadWritePaths={dir}\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n"
    )
}

/// Paths a unit lets the service write under `ProtectSystem=strict`.
pub fn unit_read_write_paths(unit: &str) -> Vec<PathBuf> {
    unit.lines()
        .filter_map(|l| l.strip_prefix("ReadWritePaths="))
        .flat_map(str::split_whitespace)
        .map(PathBuf::from)
        .collect()
}

/// Commands (program first) that create the `sqlaudit` group and user when missing: the
/// factory script's account, a system user without login whose home is `dir`.
pub fn account_commands(dir: &str, group_exists: bool, user_exists: bool) -> Vec<Vec<String>> {
    let cmd = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut out = Vec::new();
    if !group_exists {
        out.push(cmd(&["groupadd", "--system", SERVICE_USER]));
    }
    if !user_exists {
        out.push(cmd(&[
            "useradd",
            "--system",
            "--gid",
            SERVICE_USER,
            "--home-dir",
            dir,
            "--shell",
            "/usr/sbin/nologin",
            SERVICE_USER,
        ]));
    }
    out
}

/// `chown` commands (program first) that hand an install directory to the service
/// account: the directory itself, then every entry in it (recursively, without following
/// links) except the executable, which stays root-owned. `entries` are the names found in
/// `dir`, so the config, certificates, keys (`client.key`, `agent.key.secret`), buffer,
/// cursor, update staging and logs all follow. Idempotent: run before the restart it
/// migrates a root-run install in place.
pub fn ownership_commands(dir: &Path, entries: &[String]) -> Vec<Vec<String>> {
    let owner = format!("{SERVICE_USER}:{SERVICE_USER}");
    let mut out = vec![vec![
        "chown".to_string(),
        owner.clone(),
        dir.to_string_lossy().into_owned(),
    ]];
    for name in entries.iter().filter(|n| n.as_str() != "agent-bin") {
        out.push(vec![
            "chown".to_string(),
            "-R".to_string(),
            "-h".to_string(),
            owner.clone(),
            dir.join(name).to_string_lossy().into_owned(),
        ]);
    }
    out
}

/// Escapes `%` so cmd.exe cannot expand environment variables in an embedded path.
fn escape_cmd_percent(path: &str) -> String {
    path.replace('%', "%%")
}

/// Raw `cmd /C` argument that, after a short pause, deletes the running `exe` and then
/// `dir` (the latter fails harmlessly while kept data is left in it). The outer quotes
/// are stripped by cmd, so the inner quoted paths survive. Percent signs in both paths
/// are doubled so cmd.exe never expands them as environment variables.
pub fn self_delete_command(exe: &str, dir: &str) -> String {
    let exe = escape_cmd_percent(exe);
    let dir = escape_cmd_percent(dir.trim_end_matches('\\'));
    format!("\"ping -n 3 127.0.0.1 >nul & del /f /q \"{exe}\" & rmdir \"{dir}\" 2>nul\"")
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

/// Executable path of a service command line (Windows binPath or systemd `ExecStart`):
/// the quoted first token, else the first whitespace-delimited one. `None` when malformed.
pub fn command_exe(command: &str) -> Option<&str> {
    let command = command.trim();
    let (exe, rest) = match command.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => {
            let end = command.find(char::is_whitespace).unwrap_or(command.len());
            command.split_at(end)
        }
    };
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(exe)
}

/// Directory of the executable a service command line starts, whatever it is called.
pub fn command_dir(command: &str) -> Option<PathBuf> {
    let exe = command_exe(command)?;
    let end = exe.rfind(['\\', '/'])?;
    Some(PathBuf::from(&exe[..end]))
}

/// Whether two directory paths are the same (case-insensitive, either separator,
/// trailing separators ignored).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        normalize_path(&p.to_string_lossy())
            .trim_end_matches('\\')
            .to_string()
    };
    norm(a) == norm(b)
}

/// The directory among `dirs` whose `agent-bin` a service command line starts.
/// Case-insensitive; the executable may be quoted. Anything else (another product,
/// another directory) is not ours and must not be touched.
pub fn owning_dir(command: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let exe = normalize_path(command_exe(command)?);
    dirs.iter()
        .find(|d| {
            let d = normalize_path(&d.to_string_lossy());
            ["agent-bin.exe", "agent-bin"]
                .iter()
                .any(|name| exe == format!("{}\\{name}", d.trim_end_matches('\\')))
        })
        .cloned()
}

/// Whether a service command line starts our `agent-bin` inside one of `dirs`.
pub fn owns_command(command: &str, dirs: &[PathBuf]) -> bool {
    owning_dir(command, dirs).is_some()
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
    #[test]
    fn windows_recovery_waits_as_long_as_systemd() {
        assert_eq!(super::RECOVERY_DELAY.as_secs(), 5);
    }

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
        let n = Naming::for_instance("sql-01").unwrap();
        let args = sc_create_args(&n, r"C:\a b");
        assert_eq!(args[..3], ["create", "SqlAuditAgent$sql-01", "binPath="]);
        assert_eq!(args[3], windows_bin_path(r"C:\a b"));
        assert_eq!(
            args[4..],
            [
                "start=",
                "auto",
                "DisplayName=",
                "SQL Audit Platform Agent (sql-01)"
            ]
        );
    }

    #[test]
    fn uninstall_values_match_the_contract() {
        let n = Naming::for_instance("sql-01").unwrap();
        let v = uninstall_values(&n, WINDOWS_DEFAULT_DIR, "1.2.3");
        let s = |k: &str| match v.iter().find(|(n, _)| *n == k).map(|(_, x)| x) {
            Some(RegValue::Str(s)) => s.clone(),
            other => panic!("{k}: {other:?}"),
        };
        assert_eq!(s("DisplayName"), "SQL Audit Platform Agent (sql-01)");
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
            n.uninstall_key(),
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditAgent$sql-01"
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
    fn restricting_takes_ownership_and_drops_planted_entries_first() {
        let runs = restrict_commands(r"D:\Agents\a\");
        assert_eq!(
            runs,
            [
                vec![r"D:\Agents\a", "/setowner", "*S-1-5-32-544"],
                vec![r"D:\Agents\a", "/reset"],
                icacls_args(r"D:\Agents\a")
                    .iter()
                    .map(String::as_str)
                    .collect(),
            ]
        );
    }

    #[test]
    fn installed_files_are_handed_to_the_administrators_group() {
        assert_eq!(
            owner_args(r"D:\a b\agent-bin.exe"),
            [r"D:\a b\agent-bin.exe", "/setowner", "*S-1-5-32-544"]
        );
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
        let n = Naming::for_instance("sql-01").unwrap();
        let unit = systemd_unit(&n, "/opt/sql-audit-platform/agent/sql-01");
        assert!(unit.contains(
            "ExecStart=/opt/sql-audit-platform/agent/sql-01/agent-bin service --config /opt/sql-audit-platform/agent/sql-01/agent.conf\n"
        ));
        assert!(unit.contains("Description=SQL Audit Platform Agent (sql-01)\n"));
        assert!(unit.contains("Restart=always\n"));
        assert!(unit.contains("WantedBy=multi-user.target\n"));
    }

    /// Expected `[Service]` section of the agent unit. Copied from the factory reference
    /// `control-plane/internal/factory/systemd_unit_test.go` (TestSystemdUnitHardeningIsPinned);
    /// update both together. `ExecStart` differs on purpose (`service` subcommand).
    const FACTORY_SERVICE: [&str; 12] = [
        "Type=simple",
        "User=sqlaudit",
        "Group=sqlaudit",
        "WorkingDirectory=/opt/sql-audit-platform/agent/inst-01",
        "ExecStart=/opt/sql-audit-platform/agent/inst-01/agent-bin --config /opt/sql-audit-platform/agent/inst-01/agent.conf",
        "Restart=always",
        "RestartSec=5",
        "NoNewPrivileges=true",
        "PrivateTmp=true",
        "ProtectSystem=strict",
        "ProtectHome=true",
        "ReadWritePaths=/opt/sql-audit-platform/agent/inst-01",
    ];

    fn service_section(unit: &str) -> Vec<String> {
        let mut inside = false;
        let mut out = Vec::new();
        for l in unit.lines() {
            if l.starts_with('[') {
                inside = l == "[Service]";
            } else if inside && !l.is_empty() {
                out.push(l.to_string());
            }
        }
        out
    }

    #[test]
    fn systemd_unit_hardening_equals_the_factory_reference() {
        let n = Naming::for_instance("inst-01").unwrap();
        let unit = systemd_unit(&n, "/opt/sql-audit-platform/agent/inst-01");
        let not_exec = |l: &String| !l.starts_with("ExecStart=");
        let got: Vec<String> = service_section(&unit)
            .into_iter()
            .filter(not_exec)
            .collect();
        let want: Vec<String> = FACTORY_SERVICE
            .iter()
            .map(ToString::to_string)
            .filter(not_exec)
            .collect();
        assert_eq!(got, want);
        assert!(unit.contains(
            "ExecStart=/opt/sql-audit-platform/agent/inst-01/agent-bin service --config /opt/sql-audit-platform/agent/inst-01/agent.conf\n"
        ));
    }

    #[test]
    fn account_commands_create_only_what_is_missing() {
        let dir = "/opt/sql-audit-platform/agent/a";
        let both = account_commands(dir, false, false);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0], ["groupadd", "--system", "sqlaudit"]);
        assert_eq!(
            both[1],
            [
                "useradd",
                "--system",
                "--gid",
                "sqlaudit",
                "--home-dir",
                dir,
                "--shell",
                "/usr/sbin/nologin",
                "sqlaudit"
            ]
        );
        assert_eq!(account_commands(dir, true, false), vec![both[1].clone()]);
        assert!(account_commands(dir, true, true).is_empty());
    }

    #[test]
    fn ownership_covers_the_dir_and_every_state_file_but_the_exe() {
        let dir = Path::new("/opt/x");
        let entries: Vec<String> = [
            "agent-bin",
            "agent.conf",
            "client.crt",
            "client.key",
            "ca.crt",
            "agent.key.secret",
            "audit-buffer.dat",
            "audit-buffer.dat.cursor",
            "exclusions.json",
            "agent-update",
            "logs",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let cmds = ownership_commands(dir, &entries);
        assert_eq!(cmds[0], ["chown", "sqlaudit:sqlaudit", "/opt/x"]);
        let targets: Vec<&str> = cmds[1..]
            .iter()
            .map(|c| {
                assert_eq!(c[..4], ["chown", "-R", "-h", "sqlaudit:sqlaudit"]);
                c[4].as_str()
            })
            .collect();
        let want: Vec<String> = entries[1..]
            .iter()
            .map(|n| Path::new("/opt/x").join(n).to_string_lossy().into_owned())
            .collect();
        assert_eq!(targets, want);
    }

    #[test]
    fn read_write_paths_cover_the_update_swap_and_staging() {
        let dir = "/opt/sql-audit-platform/agent/a";
        let unit = systemd_unit(&Naming::for_instance("a").unwrap(), dir);
        let allowed = unit_read_write_paths(&unit);
        assert_eq!(allowed, [PathBuf::from(dir)]);
        // update.rs stages under <buffer dir>/agent-update (runner.rs data_dir); the buffer
        // sits next to agent.conf, so staging is inside the install dir.
        let buffer = Path::new(dir).join("audit-buffer.dat");
        let staging = agent_core::staging_dir(buffer.parent().unwrap());
        let staged = agent_core::staged_file_path(&staging);
        assert!(allowed.iter().any(|p| staged.starts_with(p)), "{staged:?}");
        // The swap renames the exe to sibling files (.previous, .replaced, .restore.tmp).
        let exe = Path::new(dir).join("agent-bin");
        assert!(allowed.iter().any(|p| exe.parent() == Some(p.as_path())));
    }

    #[test]
    fn each_instance_gets_its_own_service_unit_and_directory() {
        let a = Naming::for_instance("sql-01").unwrap();
        let b = Naming::for_instance("sql-02").unwrap();
        assert_eq!(a.service, "SqlAuditAgent$sql-01");
        assert_eq!(a.unit, "sqlaudit-agent-sql-01.service");
        assert_ne!(a.service, b.service);
        assert_ne!(a.unit, b.unit);
        assert_ne!(a.uninstall_key(), b.uninstall_key());
        assert_eq!(
            instance_install_dir("sql-01"),
            Some(default_install_dir().join("sql-01"))
        );
        assert_ne!(
            instance_install_dir("sql-01"),
            instance_install_dir("sql-02")
        );
        // An unsafe id is made safe and stays distinct from its sanitised twin.
        let odd = Naming::for_instance("Sql.01").unwrap();
        assert!(!odd.service.contains('.') && odd.service != "SqlAuditAgent$sql_01");
        assert_eq!(Naming::for_instance(""), None);
        assert_eq!(instance_install_dir(""), None);
    }

    #[test]
    fn legacy_installs_cover_the_platform_and_bundle_layouts() {
        let legacy = legacy_installs();
        let names: Vec<_> = legacy.iter().map(|l| l.naming.service.as_str()).collect();
        assert_eq!(names, ["SqlAuditPlatformAgent", "SqlAuditAgent"]);
        assert_eq!(legacy[0].naming.unit, "sqlaudit-platform-agent.service");
        assert_eq!(legacy[1].naming.unit, "sqlaudit-agent.service");
        assert!(legacy[0].dirs.contains(&default_install_dir()));
        // No per-instance name collides with a legacy one.
        let n = Naming::for_instance("sql-01").unwrap();
        assert!(legacy.iter().all(|l| l.naming.service != n.service));
    }

    #[test]
    fn conf_instance_id_reads_the_declared_instance() {
        assert_eq!(
            conf_instance_id("# c\nINSTANCE_ID=sql-01 # x\nSOURCE=mock\n").as_deref(),
            Some("sql-01")
        );
        assert_eq!(
            conf_instance_id("INSTANCE_ID=\"sql-02\"\n").as_deref(),
            Some("sql-02")
        );
        assert_eq!(conf_instance_id("SOURCE=mock\n"), None);
        assert_eq!(conf_instance_id("INSTANCE_ID=\n"), None);
    }

    #[test]
    fn state_entries_are_buffer_cursor_rules_and_logs_only() {
        let b = "audit-buffer.dat";
        for keep in [
            "audit-buffer.dat",
            "audit-buffer.dat.cursor",
            "exclusions.json",
            "agent-logs.dat",
            "logs",
            "Logs",
        ] {
            assert!(is_state_entry(keep, b), "{keep}");
        }
        for other in [
            "agent.conf",
            "client.key",
            "agent-bin.exe",
            "sql-02",
            "ca.crt",
        ] {
            assert!(!is_state_entry(other, b), "{other}");
        }
    }

    #[test]
    fn command_dir_is_the_executable_directory_whatever_its_name() {
        assert_eq!(
            command_dir(r#""C:\Program Files\SQLAuditAgent\custom-agent.exe" --config "x""#),
            Some(PathBuf::from(r"C:\Program Files\SQLAuditAgent"))
        );
        assert_eq!(
            command_dir("/opt/sqlaudit-agent/my-agent --config /opt/x"),
            Some(PathBuf::from("/opt/sqlaudit-agent"))
        );
        assert_eq!(command_dir(r#""C:\broken"#), None);
        assert_eq!(command_dir("agent"), None);
        assert!(same_dir(
            Path::new(r"c:\PROGRAM Files\X\"),
            Path::new("C:/Program Files/X")
        ));
        assert!(!same_dir(Path::new(r"C:\a"), Path::new(r"C:\b")));
    }

    #[test]
    fn owning_dir_names_the_matching_directory() {
        let dirs = [PathBuf::from(r"C:\one"), PathBuf::from(r"D:\two\")];
        assert_eq!(
            owning_dir(r#""d:\TWO\agent-bin.exe" service"#, &dirs),
            Some(PathBuf::from(r"D:\two\"))
        );
        assert_eq!(owning_dir(r#""E:\x\agent-bin.exe""#, &dirs), None);
    }

    #[test]
    fn self_delete_waits_then_removes_exe_and_dir() {
        assert_eq!(
            self_delete_command(r"C:\a b\agent-bin.exe", r"C:\a b\"),
            r#""ping -n 3 127.0.0.1 >nul & del /f /q "C:\a b\agent-bin.exe" & rmdir "C:\a b" 2>nul""#
        );
    }

    #[test]
    fn self_delete_escapes_percent_signs_for_cmd() {
        assert_eq!(
            self_delete_command(r"C:\100%\agent-bin.exe", r"C:\100%\"),
            r#""ping -n 3 127.0.0.1 >nul & del /f /q "C:\100%%\agent-bin.exe" & rmdir "C:\100%%" 2>nul""#
        );
    }

    #[test]
    fn unit_install_dir_comes_from_exec_start() {
        let unit = systemd_unit(&Naming::for_instance("x").unwrap(), "/srv/agent");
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
