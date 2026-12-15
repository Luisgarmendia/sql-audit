//! Pure platform installer planning: defaults, config resolution, command arguments,
//! registry values and paths. No I/O.

use std::path::{Path, PathBuf};

use crate::args::Args;

pub const DEFAULT_INSTALL_DIR: &str = r"C:\Program Files\SQL Audit Platform";
pub const DEFAULT_DATA_DIR: &str = r"C:\ProgramData\SQL Audit Platform";
pub const DEFAULT_HTTP_ADDR: &str = "127.0.0.1:8080";
pub const DEFAULT_GRPC_ADDR: &str = "0.0.0.0:9443";
pub const DISPLAY_NAME: &str = "SQL Audit Platform";
pub const PUBLISHER: &str = "SQL Audit";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SERVICE_NAME: &str = "SqlAuditPlatformControl";
pub const CONTROLD_EXE_NAME: &str = "controld.exe";
pub const DESKTOP_EXE_NAME: &str = "sql-audit-desktop.exe";
pub const INSTALLER_EXE_NAME: &str = "sqlaudit-platform-setup.exe";
pub const ADMIN_TOKEN_NAME: &str = "admin.token";
pub const AGENT_BIN_DIR: &str = "agent-bin";
pub const APP_DIR_NAME: &str = "SQL Audit Platform";
pub const SHORTCUT_NAME: &str = "SQL Audit Platform.lnk";
pub const REG_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SqlAuditPlatform";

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
            return Err("HTTP address is required".into());
        }
        if self.grpc_addr.trim().is_empty() {
            return Err("gRPC address is required".into());
        }
        if self.install_dir.as_os_str().is_empty()
            || self.install_dir.to_string_lossy().trim().is_empty()
        {
            return Err("Install directory is required".into());
        }
        if self.data_dir.as_os_str().is_empty() || self.data_dir.to_string_lossy().trim().is_empty()
        {
            return Err("Data directory is required".into());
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
        // directory was given, use the directory it is running from.
        if !explicit_install {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(parent) = exe.parent() {
                    if parent.join(CONTROLD_EXE_NAME).is_file()
                        || parent.join(DESKTOP_EXE_NAME).is_file()
                    {
                        cfg.install_dir = parent.to_path_buf();
                    }
                }
            }
        }
        cfg
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.install_dir.as_os_str().is_empty()
            || self.install_dir.to_string_lossy().trim().is_empty()
        {
            return Err("Install directory is required".into());
        }
        if self.data_dir.as_os_str().is_empty() || self.data_dir.to_string_lossy().trim().is_empty()
        {
            return Err("Data directory is required".into());
        }
        Ok(())
    }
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

pub fn start_menu_shortcut_path_in(appdata: &Path) -> PathBuf {
    appdata
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join(SHORTCUT_NAME)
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
            PathBuf::from(r"C:\Program Files\SQL Audit Platform")
        );
        assert_eq!(
            c.data_dir,
            PathBuf::from(r"C:\ProgramData\SQL Audit Platform")
        );
        assert_eq!(c.advertise_addr, "");
        assert!(!c.launch);
        assert!(c.validate().is_ok());
        assert_eq!(
            c.agent_bin_dir(),
            PathBuf::from(r"C:\ProgramData\SQL Audit Platform\agent-bin")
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
                r"C:\Program Files\SQL Audit Platform",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform",
                "--http-addr",
                "127.0.0.1:8080",
                "--grpc-addr",
                "0.0.0.0:9443",
                "--agent-binary-dir",
                r"C:\ProgramData\SQL Audit Platform\agent-bin",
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
        let d = Path::new(r"C:\ProgramData\SQL Audit Platform");
        assert_eq!(
            uninstall_service_args(d, false),
            vec![
                "uninstall-service",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform"
            ]
        );
        assert_eq!(
            uninstall_service_args(d, true),
            vec![
                "uninstall-service",
                "--data-dir",
                r"C:\ProgramData\SQL Audit Platform",
                "--keep-data"
            ]
        );
    }

    #[test]
    fn uninstall_registry_values_match_contract() {
        let values = uninstall_values(Path::new(r"C:\Program Files\SQL Audit Platform"), "0.1.0");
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
            Some(RegValue::Str(r"C:\Program Files\SQL Audit Platform".into()))
        );
        assert_eq!(
            get("UninstallString"),
            Some(RegValue::Str(
                r#""C:\Program Files\SQL Audit Platform\sqlaudit-platform-setup.exe" /uninstall"#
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
            Path::new(r"C:\Program Files\SQL Audit Platform\sql-audit-desktop.exe"),
        );
        assert!(script.contains(r"C:\Start\SQL Audit''s.lnk"));
        assert!(script.contains(r"C:\Program Files\SQL Audit Platform\sql-audit-desktop.exe"));
        assert!(script.contains("CreateShortcut"));
    }

    #[test]
    fn self_delete_command_is_delayed_and_removes_exe_and_dir() {
        let cmd = self_delete_command(
            Path::new(r"C:\Program Files\SQL Audit Platform\sqlaudit-platform-setup.exe"),
            Path::new(r"C:\Program Files\SQL Audit Platform"),
        );
        assert!(cmd.starts_with("\"ping -n 3 127.0.0.1 >nul & del /f /q \""));
        assert!(cmd.contains(r"C:\Program Files\SQL Audit Platform\sqlaudit-platform-setup.exe"));
        assert!(cmd.contains("rmdir \"C:\\Program Files\\SQL Audit Platform\""));
    }

    #[test]
    fn console_url_derives_loopback() {
        assert_eq!(console_url("127.0.0.1:8080"), "http://127.0.0.1:8080");
        assert_eq!(console_url("0.0.0.0:8080"), "http://127.0.0.1:8080");
        assert_eq!(console_url("[::]:8080"), "http://[::1]:8080");
        assert_eq!(
            console_url("http://localhost:9000"),
            "http://localhost:9000"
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
    fn uninstall_defaults_and_overrides() {
        let mut a = Args::default();
        let c = UninstallConfig::from_args(&a);
        assert_eq!(
            c.install_dir,
            PathBuf::from(r"C:\Program Files\SQL Audit Platform")
        );
        assert_eq!(
            c.data_dir,
            PathBuf::from(r"C:\ProgramData\SQL Audit Platform")
        );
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
}
