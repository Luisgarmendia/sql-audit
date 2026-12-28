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
pub const DEFAULT_HTTPS_ADDR: &str = "0.0.0.0:443";
pub const DEFAULT_IIS_SITE_NAME: &str = "SQL Audit Platform";
pub const IIS_SITE_DIR_NAME: &str = "iis-site";
pub const IIS_POOL_SUFFIX: &str = " Pool";
pub const INSTALL_STATE_FILE: &str = "install-state.txt";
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
pub const SERVER_CONF_FILE: &str = "server.conf";
pub const SERVER_CA_FILE: &str = "server-ca.pem";
pub const ROLE_FILE_NAME: &str = "install-role.txt";
pub const PORTAL_TLS_CERT_FILE: &str = "portal-tls.crt";
pub const PORTAL_TLS_KEY_FILE: &str = "portal-tls.key";
pub const PORTAL_SELFSIGNED_CERT_FILE: &str = "portal-selfsigned.pem";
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstallRole {
    #[default]
    Full,
    Server,
    Client,
}

impl InstallRole {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "full" => Some(Self::Full),
            "server" => Some(Self::Server),
            "client" => Some(Self::Client),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Server => "server",
            Self::Client => "client",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PortalMode {
    #[default]
    Local,
    Direct,
    Iis,
}

impl PortalMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "local" | "solo-local" | "solo local" | "solo_local" | "local-only" => {
                Some(Self::Local)
            }
            "direct" | "directo" | "direct-tls" | "direct_tls" => Some(Self::Direct),
            "iis" | "iis-proxy" | "iis_proxy" | "iis-proxy-https" => Some(Self::Iis),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Direct => "direct",
            Self::Iis => "iis",
        }
    }
}

pub fn derive_portal_mode(tls_enabled: bool, public_url: &str) -> PortalMode {
    if tls_enabled || public_url.trim().to_ascii_lowercase().starts_with("https://") {
        PortalMode::Direct
    } else {
        PortalMode::Local
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallRule {
    pub name: String,
    pub port: u16,
}

pub fn install_role_path_in(install_dir: &Path) -> PathBuf {
    install_dir.join(ROLE_FILE_NAME)
}

pub fn portal_tls_cert_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(PORTAL_TLS_CERT_FILE)
}

pub fn portal_tls_key_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(PORTAL_TLS_KEY_FILE)
}

pub fn portal_selfsigned_cert_path_in(data_dir: &Path) -> PathBuf {
    if data_dir.to_string_lossy().trim().is_empty() {
        return PathBuf::from(DEFAULT_DATA_DIR).join(PORTAL_SELFSIGNED_CERT_FILE);
    }
    data_dir.join(PORTAL_SELFSIGNED_CERT_FILE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UninstallScope {
    pub service: bool,
    pub desktop_shortcuts: bool,
    pub admin_token: bool,
    pub api_base: bool,
    pub client_config: bool,
    pub client_ca: bool,
    pub data_dir: bool,
    pub appdata: bool,
}

/// What uninstall removes for each recorded role.
pub fn uninstall_scope(role: InstallRole) -> UninstallScope {
    match role {
        InstallRole::Full => UninstallScope {
            service: true,
            desktop_shortcuts: true,
            admin_token: true,
            api_base: true,
            client_config: true,
            client_ca: true,
            data_dir: true,
            appdata: true,
        },
        InstallRole::Server => UninstallScope {
            service: true,
            desktop_shortcuts: false,
            admin_token: false,
            api_base: false,
            client_config: false,
            client_ca: false,
            data_dir: true,
            appdata: false,
        },
        InstallRole::Client => UninstallScope {
            service: false,
            desktop_shortcuts: true,
            admin_token: false,
            api_base: true,
            client_config: true,
            client_ca: true,
            data_dir: false,
            appdata: true,
        },
    }
}

pub fn role_file_contents(role: InstallRole) -> String {
    format!("{}\n", role.as_str())
}

pub fn parse_role_file(text: &str) -> Option<InstallRole> {
    text.lines().next().and_then(InstallRole::parse)
}

pub fn read_recorded_role(install_dir: &Path) -> Option<InstallRole> {
    let path = install_role_path_in(install_dir);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_role_file(&text))
}

/// Resolves the installed role for an install/upgrade. A legacy installation without
/// a record counts as Full; changing roles on an existing install is rejected.
pub fn resolve_install_role(
    requested: Option<InstallRole>,
    recorded: Option<InstallRole>,
    existing_install: bool,
) -> Result<InstallRole, String> {
    let recorded_role = recorded.unwrap_or(InstallRole::Full);
    match requested {
        None => Ok(recorded_role),
        Some(role) if !existing_install => Ok(role),
        Some(role) if role == recorded_role => Ok(role),
        Some(role) => Err(i18n::t_fmt(
            "platform_setup.role.transition_unsupported",
            &[
                ("current", recorded_role.as_str()),
                ("requested", role.as_str()),
            ],
        )),
    }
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
    pub role: InstallRole,
    pub role_explicit: bool,
    pub http_addr: String,
    pub grpc_addr: String,
    pub install_dir: PathBuf,
    pub data_dir: PathBuf,
    pub advertise_addr: String,
    pub launch: bool,
    pub server_url: String,
    pub ca_cert: PathBuf,
    pub public_url: String,
    pub portal_mode: PortalMode,
    pub portal_mode_explicit: bool,
    pub iis_site_name: String,
    pub iis_cert_thumbprint: String,
    pub http_tls_cert: PathBuf,
    pub http_tls_key: PathBuf,
    pub http_tls_hosts: String,
    pub client_ca_cert: PathBuf,
    pub platform_timezone: String,
}

impl Default for InstallConfig {
    fn default() -> Self {
        InstallConfig {
            role: InstallRole::Full,
            role_explicit: false,
            http_addr: DEFAULT_HTTP_ADDR.to_string(),
            grpc_addr: DEFAULT_GRPC_ADDR.to_string(),
            install_dir: PathBuf::from(DEFAULT_INSTALL_DIR),
            data_dir: PathBuf::from(DEFAULT_DATA_DIR),
            advertise_addr: String::new(),
            launch: false,
            server_url: String::new(),
            ca_cert: PathBuf::new(),
            public_url: String::new(),
            portal_mode: PortalMode::Local,
            portal_mode_explicit: false,
            iis_site_name: DEFAULT_IIS_SITE_NAME.to_string(),
            iis_cert_thumbprint: String::new(),
            http_tls_cert: PathBuf::new(),
            http_tls_key: PathBuf::new(),
            http_tls_hosts: String::new(),
            client_ca_cert: PathBuf::new(),
            platform_timezone: String::new(),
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
                "SERVER_URL" => cfg.server_url = value.trim().to_string(),
                "CA_CERT" => cfg.ca_cert = PathBuf::from(value.trim()),
                "PUBLIC_URL" => cfg.public_url = value.trim().to_string(),
                "PORTAL_MODE" => {
                    if let Some(mode) = PortalMode::parse(value) {
                        cfg.portal_mode = mode;
                        cfg.portal_mode_explicit = true;
                    }
                }
                "IIS_SITE_NAME" => cfg.iis_site_name = value.trim().to_string(),
                "IIS_CERT_THUMBPRINT" => cfg.iis_cert_thumbprint = value.trim().to_string(),
                "HTTP_TLS_CERT" => cfg.http_tls_cert = PathBuf::from(value.trim()),
                "HTTP_TLS_KEY" => cfg.http_tls_key = PathBuf::from(value.trim()),
                "HTTP_HOSTS" | "HTTP_TLS_HOSTS" => {
                    cfg.http_tls_hosts = value.trim().to_string()
                }
                "CLIENT_CA_CERT" => cfg.client_ca_cert = PathBuf::from(value.trim()),
                "PLATFORM_TIMEZONE" => cfg.platform_timezone = value.trim().to_string(),
                "ROLE" => {
                    if let Some(role) = InstallRole::parse(value) {
                        cfg.role = role;
                        cfg.role_explicit = true;
                    }
                }
                _ => {}
            }
        }
        if let Some(role) = args.role {
            cfg.role = role;
            cfg.role_explicit = true;
        }
        if let Some(dir) = &args.install_dir {
            cfg.install_dir = dir.clone();
        }
        if let Some(dir) = &args.data_dir {
            cfg.data_dir = dir.clone();
        }
        if !cfg.portal_mode_explicit && cfg.role != InstallRole::Client {
            cfg.portal_mode = derive_portal_mode(cfg.http_tls_enabled(), &cfg.public_url);
        }
        cfg
    }

    pub fn effective_portal_mode(&self) -> PortalMode {
        if self.role == InstallRole::Client {
            return PortalMode::Local;
        }
        match self.portal_mode {
            PortalMode::Local if !self.portal_mode_explicit => {
                derive_portal_mode(self.http_tls_enabled(), &self.public_url)
            }
            other => other,
        }
    }

    pub fn iis_physical_path(&self) -> PathBuf {
        self.data_dir.join(IIS_SITE_DIR_NAME)
    }

    pub fn iis_app_pool(&self) -> String {
        format!("{}{}", self.iis_site_name.trim(), IIS_POOL_SUFFIX)
    }

    /// Public host and port of an IIS HTTPS publication URL (443 implicit).
    pub fn iis_public_endpoint(&self) -> Result<(String, u16), String> {
        let url = self.public_url.trim();
        if url.is_empty() {
            return Err(i18n::t("platform_setup.validate.iis_public_url_required").to_string());
        }
        let Some((https, host, port)) = parse_http_url_parts(url) else {
            return Err(i18n::t("platform_setup.validate.public_url_invalid").to_string());
        };
        if !https {
            return Err(
                i18n::t("platform_setup.validate.iis_public_url_https_required").to_string(),
            );
        }
        if !is_valid_public_host(&host) {
            return Err(
                i18n::t_fmt(
                    "platform_setup.validate.iis_public_host_invalid",
                    &[("host", &host)],
                ),
            );
        }
        Ok((host, port.unwrap_or(443)))
    }

    pub fn http_tls_enabled(&self) -> bool {
        !self.http_tls_cert.as_os_str().to_string_lossy().trim().is_empty()
            && !self.http_tls_key.as_os_str().to_string_lossy().trim().is_empty()
    }

    pub fn portal_url(&self) -> String {
        let public = self.public_url.trim();
        if public.is_empty() {
            console_url_with_tls(&self.http_addr, self.http_tls_enabled())
        } else {
            normalize_server_url(public)
        }
    }

    pub fn effective_http_hosts(&self) -> String {
        effective_http_hosts(&self.public_url, &self.http_tls_hosts)
    }

    pub fn validate(&self) -> Result<(), String> {
        match self.role {
            InstallRole::Client => {
                validate_server_url(&self.server_url)?;
                if self.install_dir.as_os_str().is_empty()
                    || self.install_dir.to_string_lossy().trim().is_empty()
                {
                    return Err(i18n::t("platform_plan.validate.install_dir_required").to_string());
                }
                if !self.ca_cert.as_os_str().to_string_lossy().trim().is_empty() {
                    validate_ca_cert(&self.ca_cert)?;
                }
            }
            InstallRole::Full | InstallRole::Server => {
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
                if self.data_dir.as_os_str().is_empty()
                    || self.data_dir.to_string_lossy().trim().is_empty()
                {
                    return Err(i18n::t("platform_plan.validate.data_dir_required").to_string());
                }
                match self.effective_portal_mode() {
                    PortalMode::Iis => self.validate_iis()?,
                    PortalMode::Direct => self.validate_direct()?,
                    PortalMode::Local => self.validate_local()?,
                }
                if !self.client_ca_cert.as_os_str().to_string_lossy().trim().is_empty() {
                    validate_ca_cert(&self.client_ca_cert)?;
                }
                if !self.platform_timezone.trim().is_empty() {
                    validate_iana_timezone(&self.platform_timezone)?;
                }
            }
        }
        Ok(())
    }

    fn validate_direct(&self) -> Result<(), String> {
        validate_http_tls_pair(&self.http_tls_cert, &self.http_tls_key)?;
        if !self.http_tls_enabled() {
            return Err(i18n::t("platform_setup.validate.direct_tls_required").to_string());
        }
        if !self.http_tls_hosts.trim().is_empty() {
            validate_http_hosts(&self.http_tls_hosts)?;
        }
        if !self.public_url.trim().is_empty() {
            validate_public_url(&self.public_url, true)?;
        }
        let loopback_bind = parse_bind_addr(&self.http_addr)
            .as_ref()
            .is_some_and(|(host, _)| is_loopback_host(host));
        if !loopback_bind {
            if self.public_url.trim().is_empty() {
                return Err(i18n::t(
                    "platform_setup.validate.public_url_required_remote",
                )
                .to_string());
            }
            if !matches!(parse_http_url(self.public_url.trim()), Some((true, _))) {
                return Err(i18n::t(
                    "platform_setup.validate.public_url_https_required",
                )
                .to_string());
            }
        }
        Ok(())
    }

    fn validate_local(&self) -> Result<(), String> {
        if self.portal_mode_explicit && self.any_tls_paths_set() {
            return Err(i18n::t("platform_setup.validate.local_tls_not_allowed").to_string());
        }
        validate_http_tls_pair(&self.http_tls_cert, &self.http_tls_key)?;
        if !self.http_tls_hosts.trim().is_empty() {
            validate_http_hosts(&self.http_tls_hosts)?;
        }
        if !self.public_url.trim().is_empty() {
            validate_public_url(&self.public_url, self.http_tls_enabled())?;
        }
        let loopback_bind = parse_bind_addr(&self.http_addr)
            .as_ref()
            .is_some_and(|(host, _)| is_loopback_host(host));
        if !loopback_bind {
            if !self.http_tls_enabled() {
                return Err(i18n::t_fmt(
                    "platform_setup.validate.http_bind_tls_required",
                    &[("addr", self.http_addr.trim())],
                ));
            }
            if self.public_url.trim().is_empty() {
                return Err(i18n::t(
                    "platform_setup.validate.public_url_required_remote",
                )
                .to_string());
            }
            if !matches!(parse_http_url(self.public_url.trim()), Some((true, _))) {
                return Err(i18n::t(
                    "platform_setup.validate.public_url_https_required",
                )
                .to_string());
            }
        }
        Ok(())
    }

    fn validate_iis(&self) -> Result<(), String> {
        if self.any_tls_paths_set() {
            return Err(i18n::t("platform_setup.validate.iis_tls_not_allowed").to_string());
        }
        validate_thumbprint(&self.iis_cert_thumbprint)?;
        validate_iis_site_name(&self.iis_site_name)?;
        self.iis_public_endpoint()?;
        let bind = parse_bind_addr(&self.http_addr);
        let loopback_with_port = bind
            .as_ref()
            .is_some_and(|(host, port)| is_loopback_host(host) && port.is_some());
        if !loopback_with_port {
            return Err(i18n::t_fmt(
                "platform_setup.validate.iis_http_loopback_required",
                &[("addr", self.http_addr.trim())],
            ));
        }
        if !self.http_tls_hosts.trim().is_empty() {
            validate_http_hosts(&self.http_tls_hosts)?;
        }
        Ok(())
    }

    fn any_tls_paths_set(&self) -> bool {
        !self.http_tls_cert.as_os_str().to_string_lossy().trim().is_empty()
            || !self.http_tls_key.as_os_str().to_string_lossy().trim().is_empty()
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
    pub role: InstallRole,
    pub install_dir: PathBuf,
    pub data_dir: PathBuf,
    pub keep_data: bool,
}

impl UninstallConfig {
    pub fn from_args(args: &Args) -> Self {
        let mut cfg = UninstallConfig {
            role: InstallRole::Full,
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
        cfg.role = read_recorded_role(&cfg.install_dir).unwrap_or(InstallRole::Full);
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

pub fn normalize_server_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

fn parse_http_url(raw: &str) -> Option<(bool, String)> {
    parse_http_url_parts(raw).map(|(https, host, _)| (https, host))
}

fn parse_http_url_parts(raw: &str) -> Option<(bool, String, Option<u16>)> {
    let url = raw.trim();
    if url.is_empty()
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let (https, rest) = if lower.starts_with("https://") {
        (true, &url[8..])
    } else if lower.starts_with("http://") {
        (false, &url[7..])
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host_port = authority;
    let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        if host.is_empty() {
            return None;
        }
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else {
            let port = after.strip_prefix(':')?;
            Some(validate_port(port)?)
        };
        (host.to_string(), port)
    } else {
        if host_port.matches(':').count() > 1 {
            return None;
        }
        match host_port.split_once(':') {
            Some((host, port)) => {
                if host.is_empty() {
                    return None;
                }
                (host.to_string(), Some(validate_port(port)?))
            }
            None => {
                if host_port.is_empty() {
                    return None;
                }
                (host_port.to_string(), None)
            }
        }
    };
    Some((https, host.to_ascii_lowercase(), port))
}

/// Validated host of an IIS HTTPS public URL, or None while empty/invalid.
pub fn iis_public_host(public_url: &str) -> Option<String> {
    let url = public_url.trim();
    let (https, host, _) = parse_http_url_parts(url)?;
    (https && is_valid_public_host(&host)).then_some(host)
}

pub fn is_valid_public_host(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']);
    if host.is_empty() || host.contains('*') || host.len() > 253 {
        return false;
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok()
        || host.parse::<std::net::Ipv6Addr>().is_ok()
    {
        return true;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Normalizes a LocalMachine\My certificate thumbprint (SHA-1 or SHA-256).
pub fn validate_thumbprint(raw: &str) -> Result<Option<String>, String> {
    let compact: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect();
    if compact.is_empty() {
        return Ok(None);
    }
    let normalized = compact.to_ascii_uppercase();
    let valid_len = normalized.len() == 40 || normalized.len() == 64;
    if valid_len && normalized.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(Some(normalized))
    } else {
        Err(i18n::t_fmt(
            "platform_setup.validate.iis_thumbprint_invalid",
            &[("value", raw.trim())],
        ))
    }
}

pub fn validate_iis_site_name(raw: &str) -> Result<(), String> {
    let name = raw.trim();
    let valid = !name.is_empty()
        && name.len() <= 64
        && !matches!(name, "." | "..")
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if valid {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "platform_setup.validate.iis_site_name_invalid",
            &[("value", name)],
        ))
    }
}

fn validate_port(port: &str) -> Option<u16> {
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port > 0).then_some(port)
}

fn parse_bind_addr(addr: &str) -> Option<(String, Option<u16>)> {
    let addr = addr.trim();
    if addr.is_empty() {
        return None;
    }
    if let Some(rest) = addr.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        if host.is_empty() {
            return None;
        }
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else {
            let port = after.strip_prefix(':')?;
            Some(validate_port(port)?)
        };
        return Some((host.to_ascii_lowercase(), port));
    }
    if let Some((host, port)) = addr.rsplit_once(':') {
        if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() {
            return Some((host.to_ascii_lowercase(), Some(validate_port(port)?)));
        }
    }
    Some((addr.to_ascii_lowercase(), None))
}

pub fn is_loopback_host(host: &str) -> bool {
    let host = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1")
}

pub fn validate_server_url(raw: &str) -> Result<(), String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(i18n::t("platform_setup.validate.server_url_required").to_string());
    }
    let Some((https, host)) = parse_http_url(url) else {
        return Err(i18n::t("platform_setup.validate.server_url_invalid").to_string());
    };
    if !https && !is_loopback_host(&host) {
        return Err(
            i18n::t("platform_setup.validate.server_url_remote_http").to_string(),
        );
    }
    Ok(())
}

pub fn validate_public_url(raw: &str, tls_enabled: bool) -> Result<(), String> {
    let url = raw.trim();
    let Some((https, host)) = parse_http_url(url) else {
        return Err(i18n::t("platform_setup.validate.public_url_invalid").to_string());
    };
    if !https && !is_loopback_host(&host) {
        return Err(
            i18n::t("platform_setup.validate.server_url_remote_http").to_string(),
        );
    }
    if https && !tls_enabled {
        return Err(i18n::t("platform_setup.validate.public_url_tls_required").to_string());
    }
    Ok(())
}

pub fn normalize_http_hosts(raw: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    if raw.trim().is_empty() {
        return Ok(out);
    }
    for part in raw.split(',') {
        let entry = part.trim();
        let invalid = || {
            i18n::t_fmt(
                "platform_setup.validate.http_hosts_invalid",
                &[("value", entry)],
            )
        };
        if entry.is_empty()
            || entry.contains("://")
            || entry.contains(['/', '\\', '?', '#'])
            || entry.chars().any(|c| c.is_whitespace() || c.is_control())
            || entry.contains('@')
        {
            return Err(invalid());
        }
        let host = if let Some(rest) = entry.strip_prefix('[') {
            let end = rest.find(']').ok_or_else(invalid)?;
            let host = &rest[..end];
            if host.is_empty() {
                return Err(invalid());
            }
            let after = &rest[end + 1..];
            if !after.is_empty() {
                let port = after.strip_prefix(':').ok_or_else(invalid)?;
                validate_port(port).ok_or_else(invalid)?;
            }
            host.to_string()
        } else if entry.matches(':').count() == 1 {
            let (host, port) = entry.split_once(':').unwrap();
            if host.is_empty() {
                return Err(invalid());
            }
            validate_port(port).ok_or_else(invalid)?;
            host.to_string()
        } else if entry.matches(':').count() > 1 {
            if entry.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(invalid());
            }
            entry.to_string()
        } else {
            entry.to_string()
        };
        let host = host.to_ascii_lowercase();
        if !out.contains(&host) {
            out.push(host);
        }
    }
    Ok(out)
}

pub fn validate_http_hosts(raw: &str) -> Result<(), String> {
    normalize_http_hosts(raw).map(|_| ())
}

pub fn effective_http_hosts(public_url: &str, raw_hosts: &str) -> String {
    let mut hosts = normalize_http_hosts(raw_hosts).unwrap_or_else(|_| {
        raw_hosts
            .split(',')
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect()
    });
    if let Some((_, host)) = parse_http_url(public_url) {
        if !is_loopback_host(&host) && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts.join(",")
}

/// Keeps PEM CA bundles as-is and converts a single DER certificate to PEM.
pub fn ca_bytes_to_pem(bytes: &[u8]) -> Vec<u8> {
    if contains_bytes(bytes, b"-----BEGIN CERTIFICATE-----") {
        return bytes.to_vec();
    }
    if bytes.first() == Some(&0x30) {
        return der_cert_to_pem(bytes).into_bytes();
    }
    bytes.to_vec()
}

pub fn validate_ca_cert(path: &Path) -> Result<(), String> {
    if path.as_os_str().to_string_lossy().trim().is_empty() {
        return Ok(());
    }
    let readable = std::fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
        && std::fs::File::open(path).is_ok();
    if readable {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "platform_setup.validate.ca_cert_unreadable",
            &[("path", &path.display().to_string())],
        ))
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn der_cert_to_pem(der: &[u8]) -> String {
    let encoded = base64_encode(der);
    let mut out = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push('\n');
    }
    out.push_str("-----END CERTIFICATE-----\n");
    out
}

/// Returns a PEM certificate when the input is DER and needs conversion; already-PEM
/// input returns `None`. PKCS#12 files are rejected with an actionable message.
pub fn convert_tls_cert_to_pem(path: &Path) -> Result<Option<String>, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "p12" | "pfx") {
        return Err(i18n::t("platform_setup.validate.tls_pkcs12_unsupported").to_string());
    }
    let bytes = std::fs::read(path).map_err(|_| {
        i18n::t_fmt(
            "platform_setup.validate.tls_cert_unreadable",
            &[("path", &path.display().to_string())],
        )
    })?;
    if contains_bytes(&bytes, b"-----BEGIN CERTIFICATE-----") {
        return Ok(None);
    }
    if bytes.first() == Some(&0x30) {
        return Ok(Some(der_cert_to_pem(&bytes)));
    }
    Err(i18n::t_fmt(
        "platform_setup.validate.tls_cert_invalid",
        &[("path", &path.display().to_string())],
    ))
}

pub fn validate_tls_key_file(path: &Path) -> Result<(), String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "p12" | "pfx") {
        return Err(i18n::t("platform_setup.validate.tls_pkcs12_unsupported").to_string());
    }
    let bytes = std::fs::read(path).map_err(|_| {
        i18n::t_fmt(
            "platform_setup.validate.tls_key_unreadable",
            &[("path", &path.display().to_string())],
        )
    })?;
    if contains_bytes(&bytes, b"-----BEGIN ") && contains_bytes(&bytes, b"PRIVATE KEY-----") {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "platform_setup.validate.tls_key_not_pem",
            &[("path", &path.display().to_string())],
        ))
    }
}

pub fn validate_http_tls_pair(cert: &Path, key: &Path) -> Result<(), String> {
    let cert_set = !cert.as_os_str().to_string_lossy().trim().is_empty();
    let key_set = !key.as_os_str().to_string_lossy().trim().is_empty();
    if cert_set != key_set {
        return Err(i18n::t("platform_setup.validate.tls_pair_required").to_string());
    }
    if cert_set {
        convert_tls_cert_to_pem(cert)?;
        validate_tls_key_file(key)?;
    }
    Ok(())
}

/// True when the wizard fields ask for HTTPS (an https PUBLIC_URL or any TLS path).
pub fn https_requested(public_url: &str, tls_cert: &str, tls_key: &str) -> bool {
    public_url.trim().to_ascii_lowercase().starts_with("https://")
        || !tls_cert.trim().is_empty()
        || !tls_key.trim().is_empty()
}

/// Switches the untouched default HTTP bind to the default HTTPS bind (0.0.0.0:443).
/// A user-edited custom bind is never overwritten.
pub fn auto_https_bind(http_addr: &str, https_requested: bool) -> String {
    if https_requested && http_addr.trim() == DEFAULT_HTTP_ADDR {
        DEFAULT_HTTPS_ADDR.to_string()
    } else {
        http_addr.to_string()
    }
}

pub fn validate_iana_timezone(raw: &str) -> Result<(), String> {
    let name = raw.trim();
    let valid = !name.is_empty()
        && name.len() <= 64
        && name != "Local"
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.contains("//")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'));
    if valid {
        Ok(())
    } else {
        Err(i18n::t_fmt(
            "platform_setup.validate.invalid_timezone",
            &[("value", name)],
        ))
    }
}

pub fn firewall_rule_name(port: u16, tls: bool) -> String {
    format!(
        "SQL Audit Platform portal ({} {port})",
        if tls { "HTTPS" } else { "HTTP" }
    )
}

pub fn firewall_rule_for_bind(http_addr: &str, tls: bool) -> Option<FirewallRule> {
    let (host, port) = parse_bind_addr(http_addr)?;
    let port = port?;
    if is_loopback_host(&host) {
        return None;
    }
    Some(FirewallRule {
        name: firewall_rule_name(port, tls),
        port,
    })
}

pub fn portal_firewall_rule(cfg: &InstallConfig) -> Option<FirewallRule> {
    if cfg.effective_portal_mode() == PortalMode::Iis {
        let port = cfg.iis_public_endpoint().ok().map(|(_, port)| port).unwrap_or(443);
        return Some(FirewallRule {
            name: firewall_rule_name(port, true),
            port,
        });
    }
    firewall_rule_for_bind(&cfg.http_addr, cfg.http_tls_enabled())
}

pub fn firewall_add_args(rule: &FirewallRule) -> Vec<String> {
    vec![
        "advfirewall".to_string(),
        "firewall".to_string(),
        "add".to_string(),
        "rule".to_string(),
        format!("name={}", rule.name),
        "dir=in".to_string(),
        "action=allow".to_string(),
        "protocol=TCP".to_string(),
        format!("localport={}", rule.port),
        "enable=yes".to_string(),
    ]
}

pub fn firewall_delete_args(rule: &FirewallRule) -> Vec<String> {
    vec![
        "advfirewall".to_string(),
        "firewall".to_string(),
        "delete".to_string(),
        "rule".to_string(),
        format!("name={}", rule.name),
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
    let tls_direct = cfg.effective_portal_mode() == PortalMode::Direct;
    let cert = cfg.http_tls_cert.as_os_str().to_string_lossy();
    if tls_direct && !cert.trim().is_empty() {
        args.push("--http-tls-cert".to_string());
        args.push(portal_tls_cert_path_in(&cfg.data_dir).display().to_string());
    }
    let key = cfg.http_tls_key.as_os_str().to_string_lossy();
    if tls_direct && !key.trim().is_empty() {
        args.push("--http-tls-key".to_string());
        args.push(portal_tls_key_path_in(&cfg.data_dir).display().to_string());
    }
    let hosts = cfg.effective_http_hosts();
    if !hosts.is_empty() {
        args.push("--http-hosts".to_string());
        args.push(hosts);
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

#[allow(dead_code)] // kept for callers/tests that only need the plain HTTP mapping
pub fn console_url(http_addr: &str) -> String {
    console_url_with_tls(http_addr, false)
}

pub fn console_url_with_tls(http_addr: &str, tls: bool) -> String {
    let addr = http_addr.trim();
    let already_http = addr.starts_with("http://");
    let already_https = addr.starts_with("https://");
    if !tls && (already_http || already_https) {
        return addr.to_string();
    }
    let without_scheme = if already_http {
        &addr[7..]
    } else if already_https {
        &addr[8..]
    } else {
        addr
    };
    let mapped = if let Some(rest) = without_scheme.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{rest}")
    } else if let Some(rest) = without_scheme.strip_prefix("[::]:") {
        format!("[::1]:{rest}")
    } else if without_scheme == "0.0.0.0" {
        "127.0.0.1".to_string()
    } else if without_scheme == "[::]" {
        "[::1]".to_string()
    } else {
        without_scheme.to_string()
    };
    let scheme = if tls || already_https { "https" } else { "http" };
    format!("{scheme}://{mapped}")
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

pub fn server_conf_path_in(appdata: &Path) -> PathBuf {
    user_token_dir_in(appdata).join(SERVER_CONF_FILE)
}

pub fn server_ca_path_in(appdata: &Path) -> PathBuf {
    user_token_dir_in(appdata).join(SERVER_CA_FILE)
}

/// Contents of `server.conf`: normalized server URL and optional CA trust filename.
pub fn server_conf_contents(server_url: &str, with_ca: bool) -> String {
    let mut out = format!("url={}\n", normalize_server_url(server_url));
    if with_ca {
        out.push_str(&format!("ca_cert={SERVER_CA_FILE}\n"));
    }
    out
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
                    role: InstallRole::Full,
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
                    role: InstallRole::Full,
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

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-platform-plan-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn from_args_maps_role_and_portal_and_client_fields() {
        let mut a = args_with(&[
            ("SERVER_URL", "https://ctl.example:9443"),
            ("CA_CERT", r"C:\certs\ca.pem"),
            ("PUBLIC_URL", "https://portal.example/"),
            ("HTTP_TLS_CERT", r"C:\certs\http.crt"),
            ("HTTP_TLS_KEY", r"C:\certs\http.pem"),
            ("HTTP_HOSTS", "portal.example, extra.example"),
            ("CLIENT_CA_CERT", r"C:\certs\client-ca.pem"),
            ("PLATFORM_TIMEZONE", "America/Tegucigalpa"),
        ]);
        a.role = Some(InstallRole::Client);
        let cfg = InstallConfig::from_args(&a);
        assert_eq!(cfg.role, InstallRole::Client);
        assert!(cfg.role_explicit);
        assert_eq!(cfg.server_url, "https://ctl.example:9443");
        assert_eq!(cfg.ca_cert, PathBuf::from(r"C:\certs\ca.pem"));
        assert_eq!(cfg.public_url, "https://portal.example/");
        assert_eq!(cfg.http_tls_cert, PathBuf::from(r"C:\certs\http.crt"));
        assert_eq!(cfg.http_tls_key, PathBuf::from(r"C:\certs\http.pem"));
        assert_eq!(cfg.http_tls_hosts, "portal.example, extra.example");
        assert_eq!(cfg.client_ca_cert, PathBuf::from(r"C:\certs\client-ca.pem"));
        assert_eq!(cfg.platform_timezone, "America/Tegucigalpa");
        let alias = args_with(&[("HTTP_TLS_HOSTS", "legacy.example")]);
        assert_eq!(
            InstallConfig::from_args(&alias).http_tls_hosts,
            "legacy.example"
        );
    }

    #[test]
    fn role_parsing_defaults_and_round_trip() {
        assert_eq!(InstallRole::default(), InstallRole::Full);
        assert_eq!(InstallRole::parse(" full "), Some(InstallRole::Full));
        assert_eq!(InstallRole::parse("SERVER"), Some(InstallRole::Server));
        assert_eq!(InstallRole::parse("client"), Some(InstallRole::Client));
        assert_eq!(InstallRole::parse("nope"), None);
        assert_eq!(InstallRole::Full.as_str(), "full");
        assert_eq!(parse_role_file("server\n"), Some(InstallRole::Server));
        assert_eq!(parse_role_file("client\n"), Some(InstallRole::Client));
        assert_eq!(parse_role_file("bogus"), None);
        assert_eq!(role_file_contents(InstallRole::Client), "client\n");
        let root = temp_dir("role-file");
        assert_eq!(read_recorded_role(&root), None);
        let path = install_role_path_in(&root);
        std::fs::write(&path, role_file_contents(InstallRole::Server)).unwrap();
        assert_eq!(read_recorded_role(&root), Some(InstallRole::Server));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uninstall_scope_branches_by_role() {
        let full = uninstall_scope(InstallRole::Full);
        assert!(full.service && full.desktop_shortcuts && full.admin_token && full.api_base);
        assert!(full.client_config && full.client_ca && full.data_dir && full.appdata);
        let server = uninstall_scope(InstallRole::Server);
        assert!(server.service && server.data_dir);
        assert!(!server.desktop_shortcuts && !server.admin_token && !server.api_base);
        assert!(!server.client_config && !server.client_ca && !server.appdata);
        let client = uninstall_scope(InstallRole::Client);
        assert!(client.desktop_shortcuts && client.api_base && client.appdata);
        assert!(client.client_config && client.client_ca);
        assert!(!client.service && !client.admin_token && !client.data_dir);
    }

    #[test]
    fn role_resolution_keeps_same_role_and_rejects_transitions() {
        assert_eq!(
            resolve_install_role(None, None, false).unwrap(),
            InstallRole::Full
        );
        assert_eq!(
            resolve_install_role(None, Some(InstallRole::Client), true).unwrap(),
            InstallRole::Client
        );
        assert_eq!(
            resolve_install_role(Some(InstallRole::Server), None, false).unwrap(),
            InstallRole::Server
        );
        assert_eq!(
            resolve_install_role(Some(InstallRole::Server), Some(InstallRole::Server), true)
                .unwrap(),
            InstallRole::Server
        );
        assert_eq!(
            resolve_install_role(Some(InstallRole::Client), None, true)
                .map_err(|e| e.contains("full") && e.contains("client")),
            Err(true)
        );
        let err = resolve_install_role(Some(InstallRole::Client), Some(InstallRole::Full), true)
            .unwrap_err();
        assert!(err.contains("full") && err.contains("client"), "{err}");
        let err = resolve_install_role(Some(InstallRole::Server), Some(InstallRole::Client), true)
            .unwrap_err();
        assert!(err.contains("client") && err.contains("server"), "{err}");
    }

    #[test]
    fn client_validation_allows_loopback_http_and_https_and_rejects_remote_http() {
        let cfg = InstallConfig {
            role: InstallRole::Client,
            http_addr: String::new(),
            grpc_addr: String::new(),
            data_dir: PathBuf::new(),
            server_url: "https://ctl.example:9443".into(),
            ..InstallConfig::default()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let cfg = InstallConfig {
            server_url: "http://127.0.0.1:8080".into(),
            ..cfg.clone()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let cfg = InstallConfig {
            server_url: "http://localhost:8080".into(),
            ..cfg.clone()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let cfg = InstallConfig {
            server_url: "http://[::1]:8080".into(),
            ..cfg.clone()
        };
        assert_eq!(cfg.validate(), Ok(()));
        let cfg = InstallConfig {
            server_url: "http://10.0.0.5:8080".into(),
            ..cfg.clone()
        };
        assert!(cfg.validate().is_err());
        let cfg = InstallConfig {
            server_url: "ftp://host".into(),
            ..cfg.clone()
        };
        assert!(cfg.validate().is_err());
        let cfg = InstallConfig {
            server_url: " ".into(),
            ..cfg.clone()
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn client_ca_must_be_a_readable_file_when_provided() {
        let root = temp_dir("client-ca");
        let missing = root.join("missing.pem");
        let cfg = InstallConfig {
            role: InstallRole::Client,
            server_url: "https://ctl.example:9443".into(),
            ca_cert: missing,
            ..InstallConfig::default()
        };
        assert!(cfg.validate().is_err());
        let ca = root.join("ca.pem");
        std::fs::write(&ca, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        let cfg = InstallConfig {
            ca_cert: ca.clone(),
            ..cfg
        };
        assert_eq!(cfg.validate(), Ok(()));
        let der_ca = ca_bytes_to_pem(&[0x30, 0x82, 0x01, 0x02]);
        assert!(String::from_utf8(der_ca)
            .unwrap()
            .starts_with("-----BEGIN CERTIFICATE-----"));
        let pem_ca = b"-----BEGIN CERTIFICATE-----\n";
        assert_eq!(ca_bytes_to_pem(pem_ca), pem_ca);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn portal_tls_managed_paths_live_under_data_dir() {
        let data_dir = Path::new(r"C:\ProgramData\SQL Audit Platform\platform");
        assert_eq!(PORTAL_TLS_CERT_FILE, "portal-tls.crt");
        assert_eq!(PORTAL_TLS_KEY_FILE, "portal-tls.key");
        assert_eq!(
            portal_tls_cert_path_in(data_dir),
            data_dir.join("portal-tls.crt")
        );
        assert_eq!(
            portal_tls_key_path_in(data_dir),
            data_dir.join("portal-tls.key")
        );
    }

    #[test]
    fn portal_selfsigned_cert_path_uses_data_dir_with_default_fallback() {
        let data_dir = Path::new(r"C:\ProgramData\SQL Audit Platform\platform");
        assert_eq!(PORTAL_SELFSIGNED_CERT_FILE, "portal-selfsigned.pem");
        assert_eq!(
            portal_selfsigned_cert_path_in(data_dir),
            data_dir.join("portal-selfsigned.pem")
        );
        assert_eq!(
            portal_selfsigned_cert_path_in(Path::new("")),
            PathBuf::from(DEFAULT_DATA_DIR).join("portal-selfsigned.pem")
        );
        assert_eq!(
            portal_selfsigned_cert_path_in(Path::new("   ")),
            PathBuf::from(DEFAULT_DATA_DIR).join("portal-selfsigned.pem")
        );
    }

    #[test]
    fn tls_args_are_passed_only_when_set_and_public_host_is_added() {
        let cfg = InstallConfig::default();
        let args = install_service_args(&cfg);
        assert!(!args.iter().any(|a| a == "--http-tls-cert"));
        assert!(!args.iter().any(|a| a == "--http-hosts"));

        let root = temp_dir("tls-args");
        let cert = root.join("http.crt");
        let key = root.join("http.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\n").unwrap();
        let data_dir = root.join("data");
        let cfg = InstallConfig {
            data_dir: data_dir.clone(),
            http_addr: "0.0.0.0:443".into(),
            public_url: "https://portal.example/".into(),
            http_tls_cert: cert.clone(),
            http_tls_key: key.clone(),
            http_tls_hosts: "extra.example".into(),
            ..InstallConfig::default()
        };
        assert_eq!(cfg.validate(), Ok(()));
        assert_eq!(cfg.portal_url(), "https://portal.example");
        let args = install_service_args(&cfg);
        let pos = |flag: &str| args.iter().position(|a| a == flag).unwrap();
        assert_eq!(
            args[pos("--http-tls-cert") + 1],
            portal_tls_cert_path_in(&data_dir).display().to_string()
        );
        assert_eq!(
            args[pos("--http-tls-key") + 1],
            portal_tls_key_path_in(&data_dir).display().to_string()
        );
        assert_eq!(args[pos("--http-hosts") + 1], "extra.example,portal.example");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn server_validation_requires_tls_for_non_loopback_and_public_url() {
        let base = InstallConfig {
            http_addr: "0.0.0.0:443".into(),
            ..InstallConfig::default()
        };
        assert!(base.validate().is_err(), "non-loopback plain http refused");
        let root = temp_dir("server-tls");
        let cert = root.join("http.crt");
        let key = root.join("http.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\n").unwrap();
        let with_tls = InstallConfig {
            http_tls_cert: cert.clone(),
            http_tls_key: key.clone(),
            ..base.clone()
        };
        assert!(with_tls.validate().is_err(), "remote needs PUBLIC_URL");
        let with_public = InstallConfig {
            public_url: "https://audit.example.com".into(),
            ..with_tls.clone()
        };
        assert_eq!(with_public.validate(), Ok(()));
        let bad_public = InstallConfig {
            public_url: "http://audit.example.com".into(),
            ..with_tls.clone()
        };
        assert!(bad_public.validate().is_err());
        let loopback_public = InstallConfig {
            public_url: "http://127.0.0.1:8080".into(),
            ..with_tls.clone()
        };
        assert!(loopback_public.validate().is_err());
        let https_without_tls = InstallConfig {
            http_addr: "127.0.0.1:8080".into(),
            public_url: "https://audit.example.com".into(),
            ..InstallConfig::default()
        };
        assert!(https_without_tls.validate().is_err());
        let one_sided = InstallConfig {
            http_tls_cert: cert,
            ..base.clone()
        };
        assert!(one_sided.validate().is_err());
        let bad_hosts = InstallConfig {
            http_addr: "127.0.0.1:8080".into(),
            http_tls_hosts: "https://bad.example".into(),
            ..InstallConfig::default()
        };
        assert!(bad_hosts.validate().is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tls_cert_accepts_pem_and_der_and_rejects_pkcs12_and_bad_key() {
        let root = temp_dir("cert-format");
        let der = root.join("server.cer");
        std::fs::write(&der, [0x30, 0x82, 0x01, 0x02, 0x03]).unwrap();
        let pem = convert_tls_cert_to_pem(&der).unwrap().unwrap();
        assert!(pem.starts_with("-----BEGIN CERTIFICATE-----\n"));
        assert!(pem.contains("-----END CERTIFICATE-----\n"));
        let pem_file = root.join("server.pem");
        std::fs::write(&pem_file, &pem).unwrap();
        assert_eq!(convert_tls_cert_to_pem(&pem_file).unwrap(), None);
        let p12 = root.join("bundle.p12");
        std::fs::write(&p12, [0x30, 0x82]).unwrap();
        let err = convert_tls_cert_to_pem(&p12).unwrap_err();
        assert!(err.contains("PKCS#12"), "{err}");
        let bad_key = root.join("server.key");
        std::fs::write(&bad_key, [0x30, 0x82]).unwrap();
        assert!(validate_tls_key_file(&bad_key).is_err());
        let key = root.join("good.key");
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\n").unwrap();
        assert_eq!(validate_tls_key_file(&key), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn client_config_contents_and_paths() {
        let appdata = Path::new(r"C:\Users\u\AppData\Roaming");
        assert_eq!(
            server_conf_path_in(appdata),
            PathBuf::from(r"C:\Users\u\AppData\Roaming\SQL Audit Platform\server.conf")
        );
        assert_eq!(
            server_ca_path_in(appdata),
            PathBuf::from(r"C:\Users\u\AppData\Roaming\SQL Audit Platform\server-ca.pem")
        );
        assert_eq!(
            server_conf_contents("https://ctl.example:9443/", false),
            "url=https://ctl.example:9443\n"
        );
        assert_eq!(
            server_conf_contents(" https://ctl.example:9443 ", true),
            "url=https://ctl.example:9443\nca_cert=server-ca.pem\n"
        );
    }

    #[test]
    fn firewall_model_opens_non_loopback_ports_only() {
        assert_eq!(firewall_rule_for_bind("127.0.0.1:8080", false), None);
        assert_eq!(firewall_rule_for_bind("localhost:8080", false), None);
        assert_eq!(firewall_rule_for_bind("[::1]:443", true), None);
        let rule = firewall_rule_for_bind("0.0.0.0:443", true).unwrap();
        assert_eq!(rule.port, 443);
        assert!(rule.name.contains("HTTPS") && rule.name.contains("443"), "{}", rule.name);
        let args = firewall_add_args(&rule);
        assert!(args.contains(&"advfirewall".to_string()));
        assert!(args.contains(&"add".to_string()));
        assert!(args.contains(&"protocol=TCP".to_string()));
        assert!(args.contains(&"localport=443".to_string()));
        let del = firewall_delete_args(&rule);
        assert!(del.contains(&"delete".to_string()));
        assert!(del.contains(&format!("name={}", rule.name)));
        let custom = firewall_rule_for_bind("0.0.0.0:8443", true).unwrap();
        assert_eq!(custom.port, 8443);
        assert!(custom.name.contains("8443"));
        let rule = firewall_rule_for_bind("[::]:8080", false).unwrap();
        assert_eq!(rule.port, 8080);
        assert!(rule.name.contains("HTTP"));
    }

    #[test]
    fn https_auto_bind_uses_443_only_for_auto_http_addr() {
        assert_eq!(DEFAULT_HTTPS_ADDR, "0.0.0.0:443");
        assert_eq!(auto_https_bind(DEFAULT_HTTP_ADDR, true), "0.0.0.0:443");
        assert_eq!(auto_https_bind(DEFAULT_HTTP_ADDR, false), DEFAULT_HTTP_ADDR);
        assert_eq!(auto_https_bind("0.0.0.0:8443", true), "0.0.0.0:8443");
        assert_eq!(auto_https_bind("127.0.0.1:9090", true), "127.0.0.1:9090");
        assert_eq!(auto_https_bind("0.0.0.0:443", true), "0.0.0.0:443");
        assert!(https_requested("https://portal.example", "", ""));
        assert!(https_requested("", "cert.pem", ""));
        assert!(https_requested("", "", "key.pem"));
        assert!(!https_requested("http://127.0.0.1:8080", "", ""));
        assert!(!https_requested("", "", ""));
    }

    #[test]
    fn timezone_names_are_parsed_and_invalid_names_rejected() {
        for ok in ["UTC", "America/Tegucigalpa", "Europe/Madrid", "Etc/GMT+5"] {
            assert_eq!(validate_iana_timezone(ok), Ok(()), "{ok}");
        }
        for bad in ["", "Local", "America//Bogota", "/UTC", "not a zone", "A/B;C"] {
            assert!(validate_iana_timezone(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn console_url_with_tls_maps_wildcard_hosts() {
        assert_eq!(
            console_url_with_tls("0.0.0.0:443", true),
            "https://127.0.0.1:443"
        );
        assert_eq!(
            console_url_with_tls("[::]:443", true),
            "https://[::1]:443"
        );
        assert_eq!(
            console_url_with_tls("0.0.0.0:8443", true),
            "https://127.0.0.1:8443"
        );
        assert_eq!(
            console_url_with_tls("http://127.0.0.1:8080", true),
            "https://127.0.0.1:8080"
        );
    }

    #[test]
    fn portal_mode_parses_aliases_and_round_trips() {
        assert_eq!(PortalMode::default(), PortalMode::Local);
        assert_eq!(PortalMode::parse("local"), Some(PortalMode::Local));
        assert_eq!(PortalMode::parse(" SOLO-LOCAL "), Some(PortalMode::Local));
        assert_eq!(PortalMode::parse("direct"), Some(PortalMode::Direct));
        assert_eq!(PortalMode::parse("Directo"), Some(PortalMode::Direct));
        assert_eq!(PortalMode::parse("iis"), Some(PortalMode::Iis));
        assert_eq!(PortalMode::parse("IIS-PROXY"), Some(PortalMode::Iis));
        assert_eq!(PortalMode::parse("nope"), None);
        assert_eq!(PortalMode::Local.as_str(), "local");
        assert_eq!(PortalMode::Direct.as_str(), "direct");
        assert_eq!(PortalMode::Iis.as_str(), "iis");
    }

    #[test]
    fn from_args_maps_portal_mode_and_iis_fields_with_existing_defaults() {
        let local = InstallConfig::from_args(&args_with(&[]));
        assert_eq!(local.effective_portal_mode(), PortalMode::Local);
        assert!(!local.portal_mode_explicit);
        assert_eq!(local.iis_site_name, DEFAULT_IIS_SITE_NAME);
        assert_eq!(local.iis_cert_thumbprint, "");

        let root = temp_dir("mode-direct");
        let cert = root.join("http.crt");
        let key = root.join("http.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\n").unwrap();
        let derived_direct = InstallConfig::from_args(&args_with(&[
            ("PUBLIC_URL", "https://portal.example"),
            ("HTTP_TLS_CERT", cert.to_str().unwrap()),
            ("HTTP_TLS_KEY", key.to_str().unwrap()),
        ]));
        assert_eq!(derived_direct.effective_portal_mode(), PortalMode::Direct);
        let https_public = InstallConfig::from_args(&args_with(&[(
            "PUBLIC_URL",
            "https://portal.example",
        )]));
        assert_eq!(https_public.effective_portal_mode(), PortalMode::Direct);

        let iis = InstallConfig::from_args(&args_with(&[
            ("PORTAL_MODE", "iis"),
            ("PUBLIC_URL", "https://portal.example"),
            ("IIS_SITE_NAME", "Custom Portal"),
            ("IIS_CERT_THUMBPRINT", "abcdef0123456789abcdef0123456789abcdef01"),
        ]));
        assert_eq!(iis.effective_portal_mode(), PortalMode::Iis);
        assert!(iis.portal_mode_explicit);
        assert_eq!(iis.iis_site_name, "Custom Portal");
        assert_eq!(
            iis.iis_cert_thumbprint,
            "abcdef0123456789abcdef0123456789abcdef01"
        );
        assert_eq!(iis.iis_app_pool(), "Custom Portal Pool");
        assert_eq!(iis.iis_physical_path(), iis.data_dir.join("iis-site"));

        let client = InstallConfig {
            role: InstallRole::Client,
            portal_mode: PortalMode::Iis,
            portal_mode_explicit: true,
            server_url: "https://ctl.example:9443".into(),
            ..InstallConfig::default()
        };
        assert_eq!(client.effective_portal_mode(), PortalMode::Local);
        assert_eq!(client.validate(), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn iis_validation_requires_https_public_url_and_loopback_http_without_tls_flags() {
        let base = InstallConfig {
            portal_mode: PortalMode::Iis,
            portal_mode_explicit: true,
            public_url: "https://portal.example".into(),
            ..InstallConfig::default()
        };
        assert_eq!(base.validate(), Ok(()));
        assert_eq!(base.portal_url(), "https://portal.example");
        assert_eq!(base.effective_http_hosts(), "portal.example");
        assert_eq!(base.iis_public_endpoint().unwrap(), ("portal.example".into(), 443));

        let custom_port = InstallConfig {
            public_url: "https://portal.example:8443".into(),
            ..base.clone()
        };
        assert_eq!(custom_port.validate(), Ok(()));
        assert_eq!(custom_port.iis_public_endpoint().unwrap(), ("portal.example".into(), 8443));

        for (public_url, want_err) in [
            ("", true),
            ("http://portal.example", true),
            ("ftp://portal.example", true),
            ("https://bad host.example", true),
            ("https://*.example.com", true),
            ("https://portal.example:99999", true),
        ] {
            let cfg = InstallConfig {
                public_url: public_url.into(),
                ..base.clone()
            };
            assert_eq!(cfg.validate().is_err(), want_err, "{public_url}");
        }

        let non_loopback = InstallConfig {
            http_addr: "0.0.0.0:8080".into(),
            ..base.clone()
        };
        let err = non_loopback.validate().unwrap_err();
        assert!(err.contains("0.0.0.0:8080"), "{err}");
        let custom_loopback = InstallConfig {
            http_addr: "127.0.0.1:9090".into(),
            ..base.clone()
        };
        assert_eq!(custom_loopback.validate(), Ok(()));

        let with_tls = InstallConfig {
            http_tls_cert: PathBuf::from("http.crt"),
            http_tls_key: PathBuf::from("http.key"),
            ..base.clone()
        };
        assert!(with_tls.validate().is_err());

        let bad_site = InstallConfig {
            iis_site_name: "bad/name".into(),
            ..base.clone()
        };
        assert!(bad_site.validate().is_err());
        let empty_site = InstallConfig {
            iis_site_name: " ".into(),
            ..base.clone()
        };
        assert!(empty_site.validate().is_err());
        for bad_thumb in ["xyz", "1234", &"g".repeat(40)] {
            let cfg = InstallConfig {
                iis_cert_thumbprint: bad_thumb.into(),
                ..base.clone()
            };
            assert!(cfg.validate().is_err(), "{bad_thumb}");
        }
        let spaced_thumb = InstallConfig {
            iis_cert_thumbprint: "ab cd ef 01 23 45 67 89 ab cd ef 01 23 45 67 89 ab cd ef 01".into(),
            ..base.clone()
        };
        assert_eq!(spaced_thumb.validate(), Ok(()));
        assert_eq!(
            validate_thumbprint(&spaced_thumb.iis_cert_thumbprint)
                .unwrap()
                .unwrap(),
            "ABCDEF0123456789ABCDEF0123456789ABCDEF01"
        );

        let direct_without_tls = InstallConfig {
            portal_mode: PortalMode::Direct,
            portal_mode_explicit: true,
            public_url: "https://portal.example".into(),
            ..InstallConfig::default()
        };
        assert!(direct_without_tls.validate().is_err());
        let local_with_tls = InstallConfig {
            portal_mode: PortalMode::Local,
            portal_mode_explicit: true,
            http_tls_cert: PathBuf::from("http.crt"),
            http_tls_key: PathBuf::from("http.key"),
            ..InstallConfig::default()
        };
        assert!(local_with_tls.validate().is_err());
    }

    #[test]
    fn iis_install_service_args_use_loopback_public_hosts_no_tls_and_firewall_public_port() {
        let cfg = InstallConfig {
            portal_mode: PortalMode::Iis,
            portal_mode_explicit: true,
            http_addr: "127.0.0.1:8080".into(),
            public_url: "https://portal.example".into(),
            http_tls_hosts: "extra.example".into(),
            ..InstallConfig::default()
        };
        let args = install_service_args(&cfg);
        let pos = |flag: &str| args.iter().position(|a| a == flag).unwrap();
        assert_eq!(args[pos("--http-addr") + 1], "127.0.0.1:8080");
        assert_eq!(args[pos("--http-hosts") + 1], "extra.example,portal.example");
        assert!(!args.iter().any(|a| a == "--http-tls-cert"));
        assert!(!args.iter().any(|a| a == "--http-tls-key"));
        let rule = portal_firewall_rule(&cfg).unwrap();
        assert_eq!(rule.port, 443);
        assert!(rule.name.contains("HTTPS") && rule.name.contains("443"));
        assert!(firewall_add_args(&rule).contains(&"localport=443".to_string()));

        let custom = InstallConfig {
            public_url: "https://portal.example:8443".into(),
            ..cfg
        };
        assert_eq!(portal_firewall_rule(&custom).unwrap().port, 8443);
        assert_eq!(portal_firewall_rule(&InstallConfig::default()), None);
    }

    #[test]
    fn http_hosts_are_normalized_and_validated() {
        assert_eq!(
            normalize_http_hosts("CTL.Example, 10.0.0.5, ctl.example").unwrap(),
            vec!["ctl.example".to_string(), "10.0.0.5".to_string()]
        );
        assert!(normalize_http_hosts("https://bad").is_err());
        assert!(normalize_http_hosts("host/path").is_err());
        assert!(normalize_http_hosts("host:99999").is_err());
        assert!(normalize_http_hosts("bad host").is_err());
        assert_eq!(
            effective_http_hosts("https://portal.example", "extra.example"),
            "extra.example,portal.example"
        );
        assert_eq!(
            effective_http_hosts("http://127.0.0.1:8080", ""),
            ""
        );
    }
}
