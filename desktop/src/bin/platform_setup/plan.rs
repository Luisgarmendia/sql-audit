//! Pure platform installer planning: defaults, config resolution, command arguments,
//! registry values and paths. No I/O.

use std::path::{Path, PathBuf};

use sql_audit_desktop::i18n;

use crate::args::Args;

pub const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\SQL Audit Platform\platform";
pub const DEFAULT_DATA_DIR: &str = r"C:\ProgramData\SQL Audit Platform\platform";
pub const LEGACY_INSTALL_DIR: &str = r"C:\Program Files\SQL Audit Platform";
pub const LEGACY_DATA_DIR: &str = r"C:\ProgramData\SQL Audit Platform";
pub const DB_FILE_NAME: &str = "sqlaudit.db";
pub const DEFAULT_HTTP_ADDR: &str = "127.0.0.1:8080";
pub const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:9443";
pub const DISPLAY_NAME: &str = "SQL Audit Platform";
pub const PUBLISHER: &str = "SQL Audit";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SERVICE_NAME: &str = "SqlAuditPlatformControl";
pub const CONTROLD_EXE_NAME: &str = "controld.exe";
pub const DESKTOP_EXE_NAME: &str = "sql-audit-desktop.exe";
pub const TUI_EXE_NAME: &str = "sqlaudit-tui.exe";
pub const INSTALLER_EXE_NAME: &str = "sqlaudit-platform-setup.exe";
pub const ADMIN_TOKEN_NAME: &str = "admin.token";
pub const API_BASE_FILE: &str = "api-base.txt";
pub const AGENT_BIN_DIR: &str = "agent-bin";
pub const APP_DIR_NAME: &str = "SQL Audit Platform";
pub const SHORTCUT_NAME: &str = "SQL Audit Platform.lnk";
pub const REG_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditPlatform";
pub const SERVICE_STATE_STOPPED: u32 = 1;
pub const SERVICE_STATE_STOP_PENDING: u32 = 3;

/// Localized Start Menu shortcut name for the TUI console.
pub fn tui_shortcut_name() -> &'static str {
    i18n::t("platform_plan.tui_shortcut_name")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceStatus {
    pub bin_path: String,
    pub state: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceDecision {
    Absent,
    Foreign { bin_path: String },
    AlreadyStopped,
    Stop,
    WaitStop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallConfig {
    pub http_addr: String,
    pub grpc_addr: String,
    pub install_dir: PathBuf,
    pub data_dir: PathBuf,
    pub advertise_addr: String,
    pub launch: bool,
}

impl Default for InstallConfig {
    fn default() -> Self {
        InstallConfig {
            http_addr: DEFAULT_HTTP_ADDR.to_string(),
            grpc_addr: DEFAULT_GRPC_ADDR.to_string(),
            install_dir: PathBuf::from(DEFAULT_INSTALL_DIR),
            data_dir: PathBuf::from(DEFAULT_DATA_DIR),
            advertise_addr: String::new(),
            launch: false,
        }
    }
}

impl InstallConfig {
    pub fn from_args(args: &Args) -> Self {
        let mut cfg = InstallConfig::default();
        for (key, value) in &args.overrides {
            match key.as_str() {
                "HTTP_ADDR" => cfg.http_addr = value.trim().to_string(),
                "GRPC_ADDR" => cfg.grpc_addr = value.trim().to_string(),
                "INSTALL_DIR" => cfg.install_dir = PathBuf::from(value.trim()),
                "DATA_DIR" => cfg.data_dir = PathBuf::from(value.trim()),
                "ADVERTISE_ADDR" => cfg.advertise_addr = value.trim().to_string(),
                "LAUNCH" => cfg.launch = value.trim() == "1",
                _ => {}
            }
        }
        if let Some(dir) = &args.install_dir {
            cfg.install_dir = dir.clone();
        }
        if let Some(dir) = &args.data_dir {
            cfg.data_dir = dir.clone();
        }
        cfg
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.http_addr.trim().is_empty() {
            return Err(i18n::t("platform_plan.validate.http_required").to_string());
        }
        if self.grpc_addr.trim().is_empty() {
            return Err(i18n::t("platform_plan.validate.grpc_required").to_string());
        }
        if self.install_dir.as_os_str().is_empty()
            || self.install_dir.to_string_lossy().trim().is_empty()
        {
            return Err(i18n::t("platform_plan.validate.install_dir_required").to_string());
        }
        if self.data_dir.as_os_str().is_empty() || self.data_dir.to_string_lossy().trim().is_empty()
        {
            return Err(i18n::t("platform_plan.validate.data_dir_required").to_string());
        }
        Ok(())
    }

    pub fn agent_bin_dir(&self) -> PathBuf {
        self.data_dir.join(AGENT_BIN_DIR)
    }

    pub fn controld_exe(&self) -> PathBuf {
        self.install_dir.join(CONTROLD_EXE_NAME)
    }

    pub fn desktop_exe(&self) -> PathBuf {
        self.install_dir.join(DESKTOP_EXE_NAME)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UninstallConfig {
    pub install_dir: PathBuf,
    pub data_dir: PathBuf,
    pub keep_data: bool,
}

impl UninstallConfig {
    pub fn from_args(args: &Args) -> Self {
        let mut cfg = UninstallConfig {
            install_dir: PathBuf::from(DEFAULT_INSTALL_DIR),
            data_dir: PathBuf::from(DEFAULT_DATA_DIR),
            keep_data: args.keep_data,
        };
        let mut explicit_install = false;
        for (key, value) in &args.overrides {
            match key.as_str() {
                "INSTALL_DIR" => {
                    cfg.install_dir = PathBuf::from(value.trim());
                    explicit_install = true;
                }
                "DATA_DIR" => cfg.data_dir = PathBuf::from(value.trim()),
                _ => {}
            }
        }
        if let Some(dir) = &args.install_dir {
            cfg.install_dir = dir.clone();
            explicit_install = true;
        }
        if let Some(dir) = &args.data_dir {
            cfg.data_dir = dir.clone();
        }
        // The copied uninstaller lives in the install directory; when no explicit
        // directory was given, use the directory it is running from (current or legacy).
        if !explicit_install {
            let current_exe = std::env::current_exe().ok();
            cfg.install_dir = uninstall_install_dir(None, current_exe.as_deref(), |p| p.is_file());
        }
        cfg
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.install_dir.as_os_str().is_empty()
            || self.install_dir.to_string_lossy().trim().is_empty()
        {
            return Err(i18n::t("platform_plan.validate.install_dir_required").to_string());
        }
        if self.data_dir.as_os_str().is_empty() || self.data_dir.to_string_lossy().trim().is_empty()
        {
            return Err(i18n::t("platform_plan.validate.data_dir_required").to_string());
        }
        Ok(())
    }
}

fn normalize_windows_path(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// True when the service command line's executable lives under `install_dir`.
pub fn bin_path_under_install_dir(bin_path: &str, install_dir: &Path) -> bool {
    let raw = bin_path.trim();
    if raw.is_empty() {
        return false;
    }
    let dir = normalize_windows_path(&install_dir.to_string_lossy());
    if dir.is_empty() {
        return false;
    }
    let prefix = format!("{dir}\\");
    if let Some(rest) = raw.strip_prefix('"') {
        let Some(end) = rest.find('"') else {
            return false;
        };
        let exe = normalize_windows_path(&rest[..end]);
        exe.starts_with(&prefix)
    } else {
        // Unquoted command lines may contain spaces in the path; compare the whole
        // command prefix instead of splitting at the first whitespace.
        normalize_windows_path(raw).starts_with(&prefix)
    }
}

fn command_exe_matches(bin_path: &str, exe: &Path) -> bool {
    let raw = bin_path.trim();
    if raw.is_empty() {
        return false;
    }
    let exe_norm = normalize_windows_path(&exe.to_string_lossy());
    if let Some(rest) = raw.strip_prefix('"') {
        let Some(end) = rest.find('"') else {
            return false;
        };
        normalize_windows_path(&rest[..end]) == exe_norm
    } else {
        let norm = normalize_windows_path(raw);
        norm == exe_norm || norm.starts_with(&format!("{exe_norm} "))
    }
}

/// True when the service command points at the legacy root's controld.exe.
pub fn bin_path_is_legacy_service(bin_path: &str) -> bool {
    let legacy = Path::new(LEGACY_INSTALL_DIR).join(CONTROLD_EXE_NAME);
    command_exe_matches(bin_path, &legacy)
}

/// Picks the legacy data dir when the new data dir has no database yet and the
/// legacy data dir has one.
pub fn legacy_data_migration_source(
    new_data_dir: &Path,
    new_has_db: bool,
    legacy_data_dir: &Path,
    legacy_has_db: bool,
) -> Option<PathBuf> {
    if new_has_db || !legacy_has_db {
        return None;
    }
    if normalize_windows_path(&new_data_dir.to_string_lossy())
        == normalize_windows_path(&legacy_data_dir.to_string_lossy())
    {
        return None;
    }
    Some(legacy_data_dir.to_path_buf())
}

/// Chooses the uninstall install dir: explicit wins, else the directory of the running
/// setup when it contains install markers (current or legacy layout), else the default.
pub fn uninstall_install_dir(
    explicit: Option<&Path>,
    current_exe: Option<&Path>,
    file_exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(dir) = explicit {
        return dir.to_path_buf();
    }
    if let Some(parent) = current_exe.and_then(Path::parent) {
        if file_exists(&parent.join(CONTROLD_EXE_NAME))
            || file_exists(&parent.join(DESKTOP_EXE_NAME))
        {
            return parent.to_path_buf();
        }
    }
    PathBuf::from(DEFAULT_INSTALL_DIR)
}

/// Decides what to do with a `SqlAuditPlatformControl` service before an install.
pub fn service_decision(service: Option<&ServiceStatus>, install_dir: &Path) -> ServiceDecision {
    match service {
        None => ServiceDecision::Absent,
        Some(status)
            if !bin_path_under_install_dir(&status.bin_path, install_dir)
                && !bin_path_is_legacy_service(&status.bin_path) =>
        {
            ServiceDecision::Foreign {
                bin_path: status.bin_path.clone(),
            }
        }
        Some(status) if status.state == SERVICE_STATE_STOPPED => ServiceDecision::AlreadyStopped,
        Some(status) if status.state == SERVICE_STATE_STOP_PENDING => ServiceDecision::WaitStop,
        Some(_) => ServiceDecision::Stop,
    }
}

/// Extracts the numeric state code from `sc.exe query` output.
pub fn parse_sc_state(output: &str) -> Option<u32> {
    for line in output.lines() {
        let Some((_, rhs)) = line.split_once(':') else {
            continue;
        };
        let Some(token) = rhs.split_whitespace().next() else {
            continue;
        };
        let Ok(state) = token.parse::<u32>() else {
            continue;
        };
        if (1..=7).contains(&state) {
            return Some(state);
        }
    }
    None
}

/// True when `tasklist` CSV output lists `sql-audit-desktop.exe`.
pub fn tasklist_has_desktop_process(output: &str) -> bool {
    output.lines().any(|line| {
        line.split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .eq_ignore_ascii_case(DESKTOP_EXE_NAME)
    })
}

pub fn taskkill_args() -> Vec<String> {
    vec![
        "/IM".to_string(),
        DESKTOP_EXE_NAME.to_string(),
        "/F".to_string(),
    ]
}

pub fn install_service_args(cfg: &InstallConfig) -> Vec<String> {
    let mut args = vec![
        "install-service".to_string(),
        "--install-dir".to_string(),
        cfg.install_dir.display().to_string(),
        "--data-dir".to_string(),
        cfg.data_dir.display().to_string(),
        "--http-addr".to_string(),
        cfg.http_addr.trim().to_string(),
        "--grpc-addr".to_string(),
        cfg.grpc_addr.trim().to_string(),
        "--agent-binary-dir".to_string(),
        cfg.agent_bin_dir().display().to_string(),
    ];
    let advertise = cfg.advertise_addr.trim();
    if !advertise.is_empty() {
        args.push("--advertise-addr".to_string());
        args.push(advertise.to_string());
    }
    args
}

pub fn uninstall_service_args(data_dir: &Path, keep_data: bool) -> Vec<String> {
    let mut args = vec![
        "uninstall-service".to_string(),
        "--data-dir".to_string(),
        data_dir.display().to_string(),
    ];
    if keep_data {
        args.push("--keep-data".to_string());
    }
    args
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Str(String),
    Dword(u32),
}

pub fn uninstall_values(install_dir: &Path, version: &str) -> Vec<(&'static str, RegValue)> {
    let dir = install_dir.display().to_string();
    let dir = dir.trim_end_matches(['\\', '/']);
    let uninstall_exe = install_dir.join(INSTALLER_EXE_NAME).display().to_string();
    vec![
        ("DisplayName", RegValue::Str(DISPLAY_NAME.to_string())),
        ("Publisher", RegValue::Str(PUBLISHER.to_string())),
        ("DisplayVersion", RegValue::Str(version.to_string())),
        ("InstallLocation", RegValue::Str(dir.to_string())),
        (
            "UninstallString",
            RegValue::Str(format!("\"{uninstall_exe}\" /uninstall")),
        ),
        ("NoModify", RegValue::Dword(1)),
        ("NoRepair", RegValue::Dword(1)),
    ]
}

pub fn icacls_args(token_file: &Path, user: &str) -> Vec<String> {
    vec![
        token_file.display().to_string(),
        "/inheritance:r".to_string(),
        "/grant:r".to_string(),
        format!("{user}:F"),
        "/grant:r".to_string(),
        "*S-1-5-32-544:F".to_string(),
        "/grant:r".to_string(),
        "*S-1-5-18:F".to_string(),
    ]
}

pub fn shortcut_script(lnk: &Path, target: &Path) -> String {
    let escape = |p: &Path| p.display().to_string().replace('\'', "''");
    let lnk = escape(lnk);
    let target_escaped = escape(target);
    let workdir = escape(target.parent().unwrap_or_else(|| Path::new("")));
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $ws = New-Object -ComObject WScript.Shell\n\
         $s = $ws.CreateShortcut('{lnk}')\n\
         $s.TargetPath = '{target_escaped}'\n\
         $s.WorkingDirectory = '{workdir}'\n\
         $s.Description = '{DISPLAY_NAME}'\n\
         $s.Save()"
    )
}

pub fn self_delete_command(exe: &Path, dir: &Path) -> String {
    let exe = exe.display().to_string();
    let dir = dir.display().to_string();
    let dir = dir.trim_end_matches(['\\', '/']);
    format!("\"ping -n 3 127.0.0.1 >nul & del /f /q \"{exe}\" & rmdir \"{dir}\" 2>nul\"")
}

pub fn console_url(http_addr: &str) -> String {
    let addr = http_addr.trim();
    if addr.starts_with("http://") || addr.starts_with("https://") {
        return addr.to_string();
    }
    let addr = if let Some(rest) = addr.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{rest}")
    } else if let Some(rest) = addr.strip_prefix("[::]:") {
        format!("[::1]:{rest}")
    } else if addr == "0.0.0.0" {
        "127.0.0.1".to_string()
    } else {
        addr.to_string()
    };
    format!("http://{addr}")
}

pub fn user_token_dir_in(appdata: &Path) -> PathBuf {
    appdata.join(APP_DIR_NAME)
}

pub fn user_token_path_in(appdata: &Path) -> PathBuf {
    user_token_dir_in(appdata).join(ADMIN_TOKEN_NAME)
}

pub fn user_api_base_path_in(appdata: &Path) -> PathBuf {
    user_token_dir_in(appdata).join(API_BASE_FILE)
}

/// Contents of the installer-defined API base file: trimmed URL plus a trailing newline.
pub fn api_base_file_contents(console_url: &str) -> String {
    format!("{}\n", console_url.trim())
}

pub fn start_menu_shortcut_path_in(appdata: &Path) -> PathBuf {
    appdata
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join(SHORTCUT_NAME)
}

pub fn tui_shortcut_path_in(appdata: &Path) -> PathBuf {
    start_menu_shortcut_path_in(appdata).with_file_name(tui_shortcut_name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_with(list: &[(&str, &str)]) -> Args {
        Args {
            overrides: list
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn defaults_match_contract() {
        let c = InstallConfig::default();
        assert_eq!(c.http_addr, "127.0.0.1:8080");
        assert_eq!(c.grpc_addr, "0.0.0.0:9443");
        assert_eq!(
            c.install_dir,
            PathBuf::from(r"C:\Program Files\SQL Audit Platform\platform")
        );
        assert_eq!(
            c.data_dir,
            PathBuf::from(r"C:\ProgramData\SQL Audit Platform\platform")
        );
        assert_eq!(c.advertise_addr, "");
        assert!(!c.launch);
        assert!(c.validate().is_ok());
        assert_eq!(
            c.agent_bin_dir(),
            PathBuf::from(r"C:\ProgramData\SQL Audit Platform\platform\agent-bin")
        );
        assert_eq!(
            c.desktop_exe(),
            PathBuf::from(r"C:\Program Files\SQL Audit Platform\platform\sql-audit-desktop.exe")
        );
        let lnk = Path::new(r"C:\Start\SQL Audit Platform.lnk");
        assert!(shortcut_script(lnk, &c.desktop_exe())
            .contains(r"C:\Program Files\SQL Audit Platform\platform\sql-audit-desktop.exe"));
        let values = uninstall_values(&c.install_dir, VERSION);
        let get = |name: &str| {
            values
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get("InstallLocation"),
            Some(RegValue::Str(
                r"C:\Program Files\SQL Audit Platform\platform".into()
            ))
        );
        assert_eq!(
            get("UninstallString"),
            Some(RegValue::Str(
                r#""C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe" /uninstall"#
                    .into()
            ))
        );
        assert!(
            self_delete_command(&c.install_dir.join(INSTALLER_EXE_NAME), &c.install_dir).contains(
                r"C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe"
            )
        );
    }

    #[test]
    fn overrides_apply_and_flags_win() {
        let mut a = args_with(&[
            ("HTTP_ADDR", "127.0.0.1:9090"),
            ("GRPC_ADDR", "0.0.0.0:9555"),
            ("INSTALL_DIR", r"C:\FromOverride"),
            ("DATA_DIR", r"C:\DataOverride"),
            ("ADVERTISE_ADDR", "https://ctl.example:9443"),
            ("LAUNCH", "1"),
        ]);
        let c = InstallConfig::from_args(&a);
        assert_eq!(c.http_addr, "127.0.0.1:9090");
        assert_eq!(c.grpc_addr, "0.0.0.0:9555");
        assert_eq!(c.install_dir, PathBuf::from(r"C:\FromOverride"));
        assert_eq!(c.data_dir, PathBuf::from(r"C:\DataOverride"));
        assert_eq!(c.advertise_addr, "https://ctl.example:9443");
        assert!(c.launch);

        a.install_dir = Some(PathBuf::from(r"C:\FromFlag"));
        a.data_dir = Some(PathBuf::from(r"C:\DataFlag"));
        let c = InstallConfig::from_args(&a);
        assert_eq!(c.install_dir, PathBuf::from(r"C:\FromFlag"));
        assert_eq!(c.data_dir, PathBuf::from(r"C:\DataFlag"));
    }

    #[test]
    fn validate_rejects_empty_required_fields() {
        let c = InstallConfig {
            http_addr: " ".into(),
            ..InstallConfig::default()
        };
        assert!(c.validate().is_err());
        let c = InstallConfig {
            grpc_addr: "".into(),
            ..InstallConfig::default()
        };
        assert!(c.validate().is_err());
        let c = InstallConfig {
            install_dir: PathBuf::new(),
            ..InstallConfig::default()
        };
        assert!(c.validate().is_err());
        let c = InstallConfig {
            data_dir: PathBuf::new(),
            ..InstallConfig::default()
        };
        assert!(c.validate().is_err());
    }

    #[test]
    fn install_service_args_are_exact() {
        let cfg = InstallConfig::default();
        assert_eq!(
            install_service_args(&cfg),
            vec![
                "install-service",
                "--install-dir",
                r"C:\Program Files\SQL Audit Platform\platform",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform\platform",
                "--http-addr",
                "127.0.0.1:8080",
                "--grpc-addr",
                "0.0.0.0:9443",
                "--agent-binary-dir",
                r"C:\ProgramData\SQL Audit Platform\platform\agent-bin",
            ]
        );
        let cfg = InstallConfig {
            advertise_addr: "https://ctl.example:9443".into(),
            ..InstallConfig::default()
        };
        let args = install_service_args(&cfg);
        assert_eq!(
            &args[args.len() - 2..],
            &["--advertise-addr", "https://ctl.example:9443"]
        );
    }

    #[test]
    fn uninstall_service_args_keep_data_flag() {
        let d = Path::new(r"C:\ProgramData\SQL Audit Platform\platform");
        assert_eq!(
            uninstall_service_args(d, false),
            vec![
                "uninstall-service",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform\platform"
            ]
        );
        assert_eq!(
            uninstall_service_args(d, true),
            vec![
                "uninstall-service",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform\platform",
                "--keep-data"
            ]
        );
    }

    #[test]
    fn uninstall_registry_values_match_contract() {
        let values = uninstall_values(
            Path::new(r"C:\Program Files\SQL Audit Platform\platform"),
            "0.1.0",
        );
        let get = |name: &str| {
            values
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get("DisplayName"),
            Some(RegValue::Str("SQL Audit Platform".into()))
        );
        assert_eq!(get("Publisher"), Some(RegValue::Str("SQL Audit".into())));
        assert_eq!(get("DisplayVersion"), Some(RegValue::Str("0.1.0".into())));
        assert_eq!(
            get("InstallLocation"),
            Some(RegValue::Str(
                r"C:\Program Files\SQL Audit Platform\platform".into()
            ))
        );
        assert_eq!(
            get("UninstallString"),
            Some(RegValue::Str(
                r#""C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe" /uninstall"#
                    .into()
            ))
        );
        assert_eq!(get("NoModify"), Some(RegValue::Dword(1)));
        assert_eq!(get("NoRepair"), Some(RegValue::Dword(1)));
        assert_eq!(values.len(), 7);
    }

    #[test]
    fn icacls_limits_to_user_administrators_and_system() {
        let args = icacls_args(
            Path::new(r"C:\Users\u\AppData\Roaming\SQL Audit Platform\admin.token"),
            r"PC\user",
        );
        assert_eq!(
            args[0],
            r"C:\Users\u\AppData\Roaming\SQL Audit Platform\admin.token"
        );
        assert!(args.contains(&"/inheritance:r".to_string()));
        assert!(args.contains(&r"PC\user:F".to_string()));
        assert!(args.contains(&"*S-1-5-32-544:F".to_string()));
        assert!(args.contains(&"*S-1-5-18:F".to_string()));
        assert_eq!(args.iter().filter(|a| a.as_str() == "/grant:r").count(), 3);
    }

    #[test]
    fn shortcut_script_escapes_single_quotes() {
        let script = shortcut_script(
            Path::new(r"C:\Start\SQL Audit's.lnk"),
            Path::new(r"C:\Program Files\SQL Audit Platform\platform\sql-audit-desktop.exe"),
        );
        assert!(script.contains(r"C:\Start\SQL Audit''s.lnk"));
        assert!(
            script.contains(r"C:\Program Files\SQL Audit Platform\platform\sql-audit-desktop.exe")
        );
        assert!(script.contains("CreateShortcut"));
    }

    #[test]
    fn self_delete_command_is_delayed_and_removes_exe_and_dir() {
        let cmd = self_delete_command(
            Path::new(r"C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe"),
            Path::new(r"C:\Program Files\SQL Audit Platform\platform"),
        );
        assert!(cmd.starts_with("\"ping -n 3 127.0.0.1 >nul & del /f /q \""));
        assert!(cmd
            .contains(r"C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe"));
        assert!(cmd.contains("rmdir \"C:\\Program Files\\SQL Audit Platform\\platform\""));
    }

    #[test]
    fn console_url_derives_loopback() {
        assert_eq!(console_url("127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(console_url("127.0.0.1:9090"), "http://127.0.0.1:9090");
        assert_eq!(console_url("0.0.0.0:8080"), "http://127.0.0.1:8080");
        assert_eq!(console_url("[::]:8080"), "http://[::1]:8080");
        assert_eq!(console_url(" 127.0.0.1:8080 "), "http://127.0.0.1:8080");
        assert_eq!(
            console_url("http://localhost:9000"),
            "http://localhost:9000"
        );
        assert_eq!(
            console_url("https://ctl.example:9443"),
            "https://ctl.example:9443"
        );
    }

    #[test]
    fn api_base_path_and_contents_match_contract() {
        let appdata = Path::new(r"C:\Users\u\AppData\Roaming");
        assert_eq!(
            user_api_base_path_in(appdata),
            PathBuf::from(r"C:\Users\u\AppData\Roaming\SQL Audit Platform\api-base.txt")
        );
        assert_eq!(
            user_api_base_path_in(appdata),
            user_token_dir_in(appdata).join(API_BASE_FILE)
        );
        for (addr, expected) in [
            ("127.0.0.1:8080", "http://127.0.0.1:8080\n"),
            ("127.0.0.1:9090", "http://127.0.0.1:9090\n"),
            ("0.0.0.0:8080", "http://127.0.0.1:8080\n"),
            ("[::]:8080", "http://[::1]:8080\n"),
            ("  https://ctl.example:9443  ", "https://ctl.example:9443\n"),
        ] {
            assert_eq!(
                api_base_file_contents(&console_url(addr)),
                expected,
                "{addr}"
            );
        }
        assert_eq!(
            api_base_file_contents("  http://127.0.0.1:8080  "),
            "http://127.0.0.1:8080\n"
        );
    }

    #[test]
    fn appdata_paths_match_contract() {
        let appdata = Path::new(r"C:\Users\u\AppData\Roaming");
        assert_eq!(
            user_token_path_in(appdata),
            PathBuf::from(r"C:\Users\u\AppData\Roaming\SQL Audit Platform\admin.token")
        );
        assert_eq!(
            start_menu_shortcut_path_in(appdata),
            PathBuf::from(
                r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\SQL Audit Platform.lnk"
            )
        );
    }

    #[test]
    fn service_decision_absent_foreign_owned_states() {
        let dir = Path::new(DEFAULT_INSTALL_DIR);
        assert_eq!(service_decision(None, dir), ServiceDecision::Absent);

        let foreign = ServiceStatus {
            bin_path: r#""D:\Other\controld.exe" service"#.into(),
            state: 4,
        };
        assert_eq!(
            service_decision(Some(&foreign), dir),
            ServiceDecision::Foreign {
                bin_path: foreign.bin_path.clone()
            }
        );

        let prefix_trap = ServiceStatus {
            bin_path: r#""C:\Program Files\SQL Audit Platform Agent\agent-bin.exe" service"#.into(),
            state: SERVICE_STATE_STOPPED,
        };
        assert!(matches!(
            service_decision(Some(&prefix_trap), dir),
            ServiceDecision::Foreign { .. }
        ));

        let agent_bin = ServiceStatus {
            bin_path: r#""C:\Program Files\SQL Audit Platform\agent\agent-bin.exe" service"#.into(),
            state: 4,
        };
        assert!(matches!(
            service_decision(Some(&agent_bin), dir),
            ServiceDecision::Foreign { .. }
        ));

        let running = ServiceStatus {
            bin_path: r#""C:\Program Files\SQL Audit Platform\platform\controld.exe" service --install-dir "C:\Program Files\SQL Audit Platform\platform""#
                .into(),
            state: 4,
        };
        assert_eq!(service_decision(Some(&running), dir), ServiceDecision::Stop);

        let unquoted = ServiceStatus {
            bin_path: r"C:\Program Files\SQL Audit Platform\platform\controld.exe service".into(),
            state: 2,
        };
        assert_eq!(
            service_decision(Some(&unquoted), dir),
            ServiceDecision::Stop
        );

        let stopping = ServiceStatus {
            bin_path: r#""c:/program files/sql audit platform/platform/controld.exe" service"#
                .into(),
            state: SERVICE_STATE_STOP_PENDING,
        };
        assert_eq!(
            service_decision(Some(&stopping), dir),
            ServiceDecision::WaitStop
        );

        let stopped = ServiceStatus {
            bin_path: running.bin_path.clone(),
            state: SERVICE_STATE_STOPPED,
        };
        assert_eq!(
            service_decision(Some(&stopped), dir),
            ServiceDecision::AlreadyStopped
        );
    }

    #[test]
    fn legacy_service_bin_path_is_accepted_for_upgrade() {
        let dir = Path::new(DEFAULT_INSTALL_DIR);
        assert!(bin_path_is_legacy_service(
            r#""C:\Program Files\SQL Audit Platform\controld.exe" service --data-dir "C:\ProgramData\SQL Audit Platform""#
        ));
        assert!(bin_path_is_legacy_service(
            r"C:\Program Files\SQL Audit Platform\controld.exe service"
        ));
        assert!(!bin_path_is_legacy_service(
            r#""C:\Program Files\SQL Audit Platform Agent\controld.exe" service"#
        ));
        assert!(!bin_path_is_legacy_service(
            r#""C:\Program Files\SQL Audit Platform\agent\agent-bin.exe" service"#
        ));

        let running = ServiceStatus {
            bin_path: r#""C:\Program Files\SQL Audit Platform\controld.exe" service"#.into(),
            state: 4,
        };
        assert_eq!(service_decision(Some(&running), dir), ServiceDecision::Stop);
        let stopped = ServiceStatus {
            state: SERVICE_STATE_STOPPED,
            ..running.clone()
        };
        assert_eq!(
            service_decision(Some(&stopped), dir),
            ServiceDecision::AlreadyStopped
        );
        let stopping = ServiceStatus {
            state: SERVICE_STATE_STOP_PENDING,
            ..running
        };
        assert_eq!(
            service_decision(Some(&stopping), dir),
            ServiceDecision::WaitStop
        );
    }

    #[test]
    fn legacy_data_migration_decision() {
        let new_dir = Path::new(DEFAULT_DATA_DIR);
        let legacy_dir = Path::new(LEGACY_DATA_DIR);
        assert_eq!(
            legacy_data_migration_source(new_dir, false, legacy_dir, true),
            Some(legacy_dir.to_path_buf())
        );
        assert_eq!(
            legacy_data_migration_source(new_dir, true, legacy_dir, true),
            None
        );
        assert_eq!(
            legacy_data_migration_source(new_dir, false, legacy_dir, false),
            None
        );
        assert_eq!(
            legacy_data_migration_source(legacy_dir, false, legacy_dir, true),
            None
        );
    }

    #[test]
    fn uninstall_detects_legacy_or_new_install_dir() {
        let markers = |p: &Path| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            s.starts_with(r"c:\program files\sql audit platform\")
                && (s.ends_with(r"\controld.exe") || s.ends_with(r"\sql-audit-desktop.exe"))
        };
        let legacy_exe =
            Path::new(r"C:\Program Files\SQL Audit Platform\sqlaudit-platform-setup.exe");
        assert_eq!(
            uninstall_install_dir(None, Some(legacy_exe), markers),
            PathBuf::from(LEGACY_INSTALL_DIR)
        );
        let new_exe =
            Path::new(r"C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe");
        assert_eq!(
            uninstall_install_dir(None, Some(new_exe), markers),
            PathBuf::from(DEFAULT_INSTALL_DIR)
        );
        assert_eq!(
            uninstall_install_dir(
                None,
                Some(Path::new(r"C:\Downloads\sqlaudit-platform-setup.exe")),
                markers
            ),
            PathBuf::from(DEFAULT_INSTALL_DIR)
        );
        let explicit = Path::new(r"D:\Custom");
        assert_eq!(
            uninstall_install_dir(Some(explicit), Some(legacy_exe), markers),
            explicit
        );
    }

    #[test]
    fn parses_sc_query_state_even_with_localized_labels() {
        let english = "SERVICE_NAME: SqlAuditPlatformControl\n        TYPE               : 10  WIN32_OWN_PROCESS\n        STATE              : 4  RUNNING\n        WIN32_EXIT_CODE    : 0  (0x0)\n";
        assert_eq!(parse_sc_state(english), Some(4));
        assert_eq!(
            parse_sc_state(
                "NOMBRE_SERVICIO: SqlAuditPlatformControl\nTIPO : 10\nESTADO : 1 DETENIDO\n"
            ),
            Some(1)
        );
        assert_eq!(parse_sc_state("STATE : 3 STOP_PENDING"), Some(3));
        assert_eq!(parse_sc_state("no state here"), None);
        assert_eq!(parse_sc_state("TYPE : 20 SOMETHING\nEXIT : 0"), None);
    }

    #[test]
    fn tasklist_process_detection_and_taskkill_args() {
        assert!(!tasklist_has_desktop_process(
            "INFO: No tasks are running which match the specified criteria.\n"
        ));
        assert!(tasklist_has_desktop_process(
            "\"sql-audit-desktop.exe\",\"1234\",\"Console\",\"1\",\"1,000 K\"\n"
        ));
        assert!(tasklist_has_desktop_process(
            "\"SQL-AUDIT-DESKTOP.EXE\",\"1234\",\"Console\"\n"
        ));
        assert_eq!(taskkill_args(), vec!["/IM", "sql-audit-desktop.exe", "/F"]);
    }

    #[test]
    fn uninstall_defaults_and_overrides() {
        let mut a = Args::default();
        let c = UninstallConfig::from_args(&a);
        assert_eq!(c.install_dir, PathBuf::from(DEFAULT_INSTALL_DIR));
        assert_eq!(c.data_dir, PathBuf::from(DEFAULT_DATA_DIR));
        assert!(!c.keep_data);

        a.keep_data = true;
        a.overrides = vec![
            ("INSTALL_DIR".into(), r"D:\Platform".into()),
            ("DATA_DIR".into(), r"D:\PlatformData".into()),
        ];
        let c = UninstallConfig::from_args(&a);
        assert_eq!(c.install_dir, PathBuf::from(r"D:\Platform"));
        assert_eq!(c.data_dir, PathBuf::from(r"D:\PlatformData"));
        assert!(c.keep_data);
    }

    #[test]
    fn tui_shortcut_name_follows_locale() {
        let appdata = Path::new(r"C:\Users\u\AppData\Roaming");
        {
            let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
            assert_eq!(tui_shortcut_name(), "SQL Audit - Consola TUI.lnk");
            assert_eq!(
                tui_shortcut_path_in(appdata),
                PathBuf::from(
                    r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\SQL Audit - Consola TUI.lnk"
                )
            );
        }
        {
            let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
            assert_eq!(tui_shortcut_name(), "SQL Audit - TUI Console.lnk");
            assert_eq!(
                tui_shortcut_path_in(appdata),
                PathBuf::from(
                    r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\SQL Audit - TUI Console.lnk"
                )
            );
        }
    }

    #[test]
    fn validation_messages_follow_locale() {
        for lang in [sql_audit_desktop::i18n::Lang::Es, sql_audit_desktop::i18n::Lang::En] {
            let _locale = crate::test_locale(lang);
            let install =
                |http: &str, grpc: &str, dir: Option<&str>, data: Option<&str>| InstallConfig {
                    http_addr: http.into(),
                    grpc_addr: grpc.into(),
                    install_dir: dir.map(PathBuf::from).unwrap_or_default(),
                    data_dir: data.map(PathBuf::from).unwrap_or_default(),
                    ..InstallConfig::default()
                };
            assert_eq!(
                install(" ", "0.0.0.0:9443", Some(r"C:\I"), Some(r"C:\D"))
                    .validate()
                    .unwrap_err(),
                "HTTP address is required"
            );
            assert_eq!(
                install("127.0.0.1:8080", "", Some(r"C:\I"), Some(r"C:\D"))
                    .validate()
                    .unwrap_err(),
                "gRPC address is required"
            );
            assert_eq!(
                install("127.0.0.1:8080", "0.0.0.0:9443", None, Some(r"C:\D"))
                    .validate()
                    .unwrap_err(),
                "Install directory is required"
            );
            assert_eq!(
                install("127.0.0.1:8080", "0.0.0.0:9443", Some(r"C:\I"), None)
                    .validate()
                    .unwrap_err(),
                "Data directory is required"
            );
            assert_eq!(
                UninstallConfig {
                    install_dir: PathBuf::new(),
                    data_dir: PathBuf::from(r"C:\D"),
                    keep_data: false,
                }
                .validate()
                .unwrap_err(),
                "Install directory is required"
            );
            assert_eq!(
                UninstallConfig {
                    install_dir: PathBuf::from(r"C:\I"),
                    data_dir: PathBuf::new(),
                    keep_data: false,
                }
                .validate()
                .unwrap_err(),
                "Data directory is required"
            );
        }
    }
}
