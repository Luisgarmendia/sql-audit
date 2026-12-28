//! IIS publication mode: preflight, certificate validation and provisioning model.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sql_audit_desktop::i18n;

use crate::plan::{self, InstallConfig, PortalMode};

pub const APPCMD_EXE: &str = r"C:\Windows\System32\inetsrv\appcmd.exe";
pub const POWERSHELL_EXE: &str = "powershell.exe";
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const IIS_OWNER_MARKER: &str = ".sqlaudit-iis-owner";
pub const IIS_SSL_APP_ID: &str = "{8f6c2d1e-5b1a-4c7e-9d3a-2f4b6c8d0e1f}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    pub fn success(&self) -> bool {
        self.code == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IisCommand {
    pub program: String,
    pub args: Vec<String>,
}

impl IisCommand {
    pub fn new(program: &str, args: &[&str]) -> Self {
        Self {
            program: program.to_string(),
            args: args.iter().map(|s| s.to_string()).collect(),
        }
    }
}

pub trait CommandRunner {
    fn run(&mut self, cmd: &IisCommand) -> Result<CmdOutput, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrProxyState {
    pub enabled: bool,
    pub preserve_host_header: bool,
    pub reverse_rewrite_host_header: bool,
    pub response_buffer_limit: String,
}

impl Default for ArrProxyState {
    fn default() -> Self {
        Self {
            enabled: false,
            preserve_host_header: false,
            reverse_rewrite_host_header: true,
            response_buffer_limit: "0".to_string(),
        }
    }
}

pub fn desired_arr_proxy() -> ArrProxyState {
    ArrProxyState {
        enabled: true,
        preserve_host_header: true,
        reverse_rewrite_host_header: false,
        response_buffer_limit: "0".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CertProbe {
    pub found: bool,
    pub subject: String,
    pub thumbprint: String,
    pub has_private_key: bool,
    pub not_before: String,
    pub not_after: String,
    pub eku: String,
    pub san: String,
    pub cn: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IisPreflight {
    pub host: String,
    pub port: u16,
    pub site_name: String,
    pub app_pool: String,
    pub physical_path: PathBuf,
    pub cert_thumbprint: String,
    pub cert_subject: String,
    pub binding_reused: bool,
    pub site_exists: bool,
    pub pool_exists: bool,
    pub w3svc_stopped: bool,
    pub arr_previous: ArrProxyState,
    pub existing_binding_thumbprint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisionEffect {
    StartW3svc,
    ArrProxy,
    CreatePool,
    UpdatePool,
    CreateSite,
    UpdateSite,
    SetAppPool,
    AddSslCert,
    SetBindingFlags,
    EnableAnonymous,
    DisableWindowsAuth,
    GrantAcl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionStep {
    pub effect: ProvisionEffect,
    pub command: IisCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionPlan {
    pub physical_path: PathBuf,
    pub web_config: String,
    pub marker_contents: String,
    pub steps: Vec<ProvisionStep>,
    pub arr_previous: Option<ArrProxyState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvisionTracker {
    pub site_created: bool,
    pub pool_created: bool,
    pub dir_created: bool,
    pub sslcert_created: bool,
    pub arr_previous: Option<ArrProxyState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IisOwnershipState {
    pub site_name: String,
    pub app_pool: String,
    pub physical_path: PathBuf,
    pub host: String,
    pub port: u16,
    pub cert_thumbprint: String,
    pub site_owned: bool,
    pub pool_owned: bool,
    pub dir_owned: bool,
    pub sslcert_owned: bool,
    pub arr_previous: Option<ArrProxyState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallState {
    pub portal_mode: PortalMode,
    pub iis: Option<IisOwnershipState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IisUninstallPlan {
    pub steps: Vec<ProvisionStep>,
    pub remove_dir: Option<PathBuf>,
    pub firewall_rule: Option<plan::FirewallRule>,
}

// ---- command builders ----

fn appcmd(args: &[&str]) -> IisCommand {
    IisCommand::new(APPCMD_EXE, args)
}

fn netsh(args: &[&str]) -> IisCommand {
    IisCommand::new("netsh.exe", args)
}

pub fn appcmd_list_sites_cmd() -> IisCommand {
    appcmd(&["list", "site"])
}

pub fn appcmd_list_site_cmd(site: &str) -> IisCommand {
    appcmd(&["list", "site", &format!("/name:{site}")])
}

pub fn appcmd_list_pool_cmd(pool: &str) -> IisCommand {
    appcmd(&["list", "apppool", &format!("/name:{pool}")])
}

pub fn appcmd_list_vdir_cmd(site: &str) -> IisCommand {
    appcmd(&["list", "vdir", &format!("{site}/"), "/text:physicalPath"])
}

pub fn appcmd_list_module_cmd() -> IisCommand {
    appcmd(&["list", "module"])
}

pub fn appcmd_list_rewrite_section_cmd() -> IisCommand {
    appcmd(&["list", "config", "-section:system.webServer/rewrite"])
}

pub fn appcmd_list_proxy_section_cmd() -> IisCommand {
    appcmd(&["list", "config", "-section:system.webServer/proxy"])
}

pub fn sc_query_w3svc_cmd() -> IisCommand {
    IisCommand::new("sc.exe", &["query", "W3SVC"])
}

pub fn sc_start_w3svc_cmd() -> IisCommand {
    IisCommand::new("sc.exe", &["start", "W3SVC"])
}

pub fn netsh_show_sslcert_cmd(host: &str, port: u16) -> IisCommand {
    netsh(&["http", "show", "sslcert", &format!("hostnameport={host}:{port}")])
}

pub fn netsh_add_sslcert_cmd(host: &str, port: u16, thumbprint: &str) -> IisCommand {
    netsh(&[
        "http",
        "add",
        "sslcert",
        &format!("hostnameport={host}:{port}"),
        &format!("certhash={thumbprint}"),
        "certstorename=MY",
        &format!("appid={IIS_SSL_APP_ID}"),
    ])
}

pub fn netsh_delete_sslcert_cmd(host: &str, port: u16) -> IisCommand {
    netsh(&[
        "http",
        "delete",
        "sslcert",
        &format!("hostnameport={host}:{port}"),
    ])
}

pub fn appcmd_add_apppool_cmd(cfg: &InstallConfig) -> IisCommand {
    let pool = cfg.iis_app_pool();
    appcmd(&[
        "add",
        "apppool",
        &format!("/name:{pool}"),
        "/managedRuntimeVersion:",
        "/managedPipelineMode:Integrated",
    ])
}

pub fn appcmd_set_apppool_cmd(cfg: &InstallConfig) -> IisCommand {
    let pool = cfg.iis_app_pool();
    appcmd(&[
        "set",
        "apppool",
        &format!("/apppool.name:{pool}"),
        "/managedRuntimeVersion:",
        "/managedPipelineMode:Integrated",
    ])
}

pub fn appcmd_add_site_cmd(cfg: &InstallConfig, host: &str, port: u16) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    let path = cfg.iis_physical_path().display().to_string();
    appcmd(&[
        "add",
        "site",
        &format!("/name:{site}"),
        &format!("/bindings:https/*:{port}:{host}"),
        &format!("/physicalPath:{path}"),
    ])
}

pub fn appcmd_set_site_bindings_cmd(cfg: &InstallConfig, host: &str, port: u16) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    appcmd(&[
        "set",
        "site",
        &format!("/site.name:{site}"),
        &format!("/bindings:https/*:{port}:{host}"),
    ])
}

pub fn appcmd_set_vdir_cmd(cfg: &InstallConfig) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    let path = cfg.iis_physical_path().display().to_string();
    appcmd(&[
        "set",
        "vdir",
        &format!("{site}/"),
        &format!("/physicalPath:{path}"),
    ])
}

pub fn appcmd_set_app_pool_cmd(cfg: &InstallConfig) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    let pool = cfg.iis_app_pool();
    appcmd(&[
        "set",
        "app",
        &format!("/app.name:{site}/"),
        &format!("/applicationPool:{pool}"),
    ])
}

pub fn appcmd_set_ssl_flags_cmd(cfg: &InstallConfig, host: &str, port: u16) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    appcmd(&[
        "set",
        "site",
        &format!("/site.name:{site}"),
        &format!(
            "/bindings.[protocol='https',bindingInformation='*:{port}:{host}'].sslFlags:1"
        ),
    ])
}

pub fn appcmd_anonymous_auth_cmd(cfg: &InstallConfig) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    appcmd(&[
        "set",
        "config",
        site,
        "-section:system.webServer/security/authentication/anonymousAuthentication",
        "/enabled:true",
        "/commit:apphost",
    ])
}

pub fn appcmd_windows_auth_cmd(cfg: &InstallConfig) -> IisCommand {
    let site = cfg.iis_site_name.trim();
    appcmd(&[
        "set",
        "config",
        site,
        "-section:system.webServer/security/authentication/windowsAuthentication",
        "/enabled:false",
        "/commit:apphost",
    ])
}

pub fn appcmd_delete_site_cmd(site: &str) -> IisCommand {
    appcmd(&["delete", "site", &format!("/site.name:{site}")])
}

pub fn appcmd_delete_pool_cmd(pool: &str) -> IisCommand {
    appcmd(&["delete", "apppool", &format!("/app.name:{pool}")])
}

pub fn icacls_iis_site_cmd(path: &Path) -> IisCommand {
    IisCommand::new(
        "icacls.exe",
        &[
            &path.display().to_string(),
            "/grant",
            "IIS_IUSRS:(OI)(CI)RX",
            "/T",
            "/C",
            "/Q",
        ],
    )
}

pub fn arr_proxy_set_cmd(state: &ArrProxyState) -> IisCommand {
    let bool_str = |v: bool| if v { "true" } else { "false" };
    appcmd(&[
        "set",
        "config",
        "-section:system.webServer/proxy",
        &format!("/enabled:{}", bool_str(state.enabled)),
        &format!("/preserveHostHeader:{}", bool_str(state.preserve_host_header)),
        &format!(
            "/reverseRewriteHostInResponseHeaders:{}",
            bool_str(state.reverse_rewrite_host_header)
        ),
        &format!("/responseBufferLimit:{}", state.response_buffer_limit),
    ])
}

pub fn web_config_xml(cfg: &InstallConfig) -> String {
    let backend = cfg.http_addr.trim();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <configuration>\n\
           <system.webServer>\n\
             <rewrite>\n\
               <rules>\n\
                 <rule name=\"SQL Audit Platform proxy\" stopProcessing=\"true\">\n\
                   <match url=\"(.*)\" />\n\
                   <action type=\"Rewrite\" url=\"http://{backend}/{{R:1}}\" appendQueryString=\"true\" />\n\
                 </rule>\n\
               </rules>\n\
             </rewrite>\n\
           </system.webServer>\n\
         </configuration>\n"
    )
}

pub fn marker_contents(cfg: &InstallConfig) -> String {
    format!(
        "SQL Audit Platform IIS site owner\nsite={}\n",
        cfg.iis_site_name.trim()
    )
}

pub fn marker_path(cfg: &InstallConfig) -> PathBuf {
    cfg.iis_physical_path().join(IIS_OWNER_MARKER)
}

pub fn cert_probe_script(thumbprint: &str) -> String {
    let t = thumbprint.replace('\'', "''");
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $thumb = '{t}'\n\
         $cert = Get-ChildItem Cert:\\LocalMachine\\My | Where-Object {{ $_.Thumbprint -eq $thumb }} | Select-Object -First 1\n\
         if (-not $cert) {{ Write-Output 'FOUND=0'; exit 0 }}\n\
         Write-Output 'FOUND=1'\n\
         Write-Output ('SUBJECT=' + $cert.Subject)\n\
         Write-Output ('THUMBPRINT=' + $cert.Thumbprint)\n\
         Write-Output ('HAS_PRIVATE_KEY=' + [bool]$cert.HasPrivateKey)\n\
         Write-Output ('NOT_BEFORE=' + $cert.NotBefore.ToUniversalTime().ToString('o'))\n\
         Write-Output ('NOT_AFTER=' + $cert.NotAfter.ToUniversalTime().ToString('o'))\n\
         $eku = ''\n\
         $ekuExt = $cert.Extensions | Where-Object {{ $_.Oid.Value -eq '2.5.29.37' }} | Select-Object -First 1\n\
         if ($ekuExt) {{ $eku = (($ekuExt.EnhancedKeyUsages | ForEach-Object {{ $_.Value }}) -join ';') }}\n\
         Write-Output ('EKU=' + $eku)\n\
         $san = ''\n\
         $sanExt = $cert.Extensions | Where-Object {{ $_.Oid.Value -eq '2.5.29.17' }} | Select-Object -First 1\n\
         if ($sanExt) {{ $san = $sanExt.Format($false) }}\n\
         Write-Output ('SAN=' + $san)\n\
         $cn = ''\n\
         if ($cert.Subject -match 'CN=([^,]+)') {{ $cn = $matches[1].Trim('\"') }}\n\
         Write-Output ('CN=' + $cn)\n"
    )
}

pub fn cert_probe_cmd(thumbprint: &str) -> IisCommand {
    let script = cert_probe_script(thumbprint);
    IisCommand::new(
        POWERSHELL_EXE,
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ],
    )
}

const CERT_LIST_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$certs = Get-ChildItem Cert:\LocalMachine\My | Sort-Object NotAfter
foreach ($cert in $certs) {
    Write-Output 'BEGIN_CERT'
    Write-Output 'FOUND=1'
    Write-Output ('SUBJECT=' + $cert.Subject)
    Write-Output ('THUMBPRINT=' + $cert.Thumbprint)
    Write-Output ('HAS_PRIVATE_KEY=' + [bool]$cert.HasPrivateKey)
    Write-Output ('NOT_BEFORE=' + $cert.NotBefore.ToUniversalTime().ToString('o'))
    Write-Output ('NOT_AFTER=' + $cert.NotAfter.ToUniversalTime().ToString('o'))
    $eku = ''
    $ekuExt = $cert.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.37' } | Select-Object -First 1
    if ($ekuExt) { $eku = (($ekuExt.EnhancedKeyUsages | ForEach-Object { $_.Value }) -join ';') }
    Write-Output ('EKU=' + $eku)
    $san = ''
    $sanExt = $cert.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.17' } | Select-Object -First 1
    if ($sanExt) { $san = $sanExt.Format($false) }
    Write-Output ('SAN=' + $san)
    $cn = ''
    if ($cert.Subject -match 'CN=([^,]+)') { $cn = $matches[1].Trim('"') }
    Write-Output ('CN=' + $cn)
    Write-Output 'END_CERT'
}
"#;

/// Lists LocalMachine\My certificate metadata without ever touching private key material.
pub fn cert_list_script() -> &'static str {
    CERT_LIST_SCRIPT
}

pub fn cert_list_cmd() -> IisCommand {
    IisCommand::new(
        POWERSHELL_EXE,
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            cert_list_script(),
        ],
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfSignedCertResult {
    pub thumbprint: String,
    pub pem_path: PathBuf,
    pub export_warning: Option<String>,
}

pub fn self_signed_friendly_name(host: &str) -> String {
    format!("SQL Audit Platform {}", host.trim())
}

fn powershell_hidden_cmd(script: &str) -> IisCommand {
    IisCommand::new(
        POWERSHELL_EXE,
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ],
    )
}

fn ps_single_quote(value: &str) -> String {
    value.trim().replace('\'', "''")
}

/// PowerShell script that creates a server-auth self-signed certificate for `host`
/// in LocalMachine\My and prints only its thumbprint (never private key material).
pub fn create_self_signed_script(host: &str) -> String {
    let dns = ps_single_quote(host);
    let friendly = ps_single_quote(&self_signed_friendly_name(host));
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $dnsName = '{dns}'\n\
         $friendly = '{friendly}'\n\
         $cert = New-SelfSignedCertificate -DnsName $dnsName -CertStoreLocation 'Cert:\\LocalMachine\\My' -Type SSLServerAuthentication -KeyExportPolicy Exportable -FriendlyName $friendly -NotAfter (Get-Date).AddYears(1)\n\
         if (-not $cert) {{ throw 'New-SelfSignedCertificate did not return a certificate' }}\n\
         Write-Output ('THUMBPRINT=' + $cert.Thumbprint)\n"
    )
}

pub fn create_self_signed_cmd(host: &str) -> IisCommand {
    let script = create_self_signed_script(host);
    powershell_hidden_cmd(&script)
}

pub fn parse_self_signed_thumbprint(output: &str) -> Option<String> {
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("THUMBPRINT") {
            continue;
        }
        let thumb = normalize_thumbprint(value);
        let valid_hex = thumb.chars().all(|c| c.is_ascii_hexdigit());
        if (thumb.len() == 40 || thumb.len() == 64) && valid_hex {
            return Some(thumb);
        }
    }
    None
}

/// PowerShell script that exports only the public certificate as PEM (no private key).
pub fn export_public_cert_script(thumbprint: &str, path: &Path) -> String {
    let thumb = ps_single_quote(&normalize_thumbprint(thumbprint));
    let out = ps_single_quote(&path.display().to_string());
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $thumb = '{thumb}'\n\
         $out = '{out}'\n\
         $cert = Get-ChildItem Cert:\\LocalMachine\\My | Where-Object {{ $_.Thumbprint -eq $thumb }} | Select-Object -First 1\n\
         if (-not $cert) {{ throw 'Certificate not found in LocalMachine\\My' }}\n\
         $raw = $cert.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert)\n\
         if (-not $raw) {{ throw 'Could not export public certificate' }}\n\
         $b64 = [Convert]::ToBase64String($raw, [Base64FormattingOptions]::InsertLineBreaks)\n\
         $pem = \"-----BEGIN CERTIFICATE-----`n\" + $b64 + \"`n-----END CERTIFICATE-----`n\"\n\
         $dir = Split-Path -Parent $out\n\
         if ($dir -and -not (Test-Path -LiteralPath $dir)) {{ New-Item -ItemType Directory -Path $dir -Force | Out-Null }}\n\
         [System.IO.File]::WriteAllText($out, $pem, [System.Text.Encoding]::ASCII)\n\
         Write-Output ('EXPORTED=' + $out)\n"
    )
}

pub fn export_public_cert_cmd(thumbprint: &str, path: &Path) -> IisCommand {
    let script = export_public_cert_script(thumbprint, path);
    powershell_hidden_cmd(&script)
}

pub fn create_self_signed_cert_with_runner(
    host: &str,
    pem_path: &Path,
    runner: &mut dyn CommandRunner,
) -> Result<SelfSignedCertResult, String> {
    let host = host.trim().to_ascii_lowercase();
    if !plan::is_valid_public_host(&host) {
        return Err(i18n::t("platform_setup.iis.selfsigned_invalid_host").to_string());
    }
    let out = match runner.run(&create_self_signed_cmd(&host)) {
        Ok(out) if out.success() => out,
        Ok(out) => {
            return Err(i18n::t_fmt(
                "platform_setup.iis.selfsigned_create_failed",
                &[("host", &host), ("error", &output_text(&out))],
            ))
        }
        Err(error) => {
            return Err(i18n::t_fmt(
                "platform_setup.iis.selfsigned_create_failed",
                &[("host", &host), ("error", &error)],
            ))
        }
    };
    let thumbprint = parse_self_signed_thumbprint(&out.stdout).ok_or_else(|| {
        i18n::t_fmt(
            "platform_setup.iis.selfsigned_no_thumbprint",
            &[("host", &host), ("error", &output_text(&out))],
        )
    })?;
    let pem_path = pem_path.to_path_buf();
    let export_warning = match runner.run(&export_public_cert_cmd(&thumbprint, &pem_path)) {
        Ok(export_out) if export_out.success() => None,
        Ok(export_out) => Some(i18n::t_fmt(
            "platform_setup.iis.selfsigned_export_warning",
            &[
                ("path", &pem_path.display().to_string()),
                ("error", &output_text(&export_out)),
            ],
        )),
        Err(error) => Some(i18n::t_fmt(
            "platform_setup.iis.selfsigned_export_warning",
            &[
                ("path", &pem_path.display().to_string()),
                ("error", &error),
            ],
        )),
    };
    Ok(SelfSignedCertResult {
        thumbprint,
        pem_path,
        export_warning,
    })
}

// ---- parsers and certificate validation ----

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn output_text(out: &CmdOutput) -> String {
    let mut text = out.stdout.trim().to_string();
    let err = out.stderr.trim();
    if !err.is_empty() {
        if !text.is_empty() {
            text.push_str(" | ");
        }
        text.push_str(err);
    }
    text
}

pub fn discover_certs_with_runner(
    runner: &mut dyn CommandRunner,
) -> Result<Vec<CertProbe>, String> {
    match runner.run(&cert_list_cmd()) {
        Ok(out) if out.success() => Ok(parse_cert_list(&out.stdout)),
        Ok(out) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_scan_failed",
            &[("error", &output_text(&out))],
        )),
        Err(error) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_scan_failed",
            &[("error", &error)],
        )),
    }
}

pub fn discover_local_machine_certs() -> Result<Vec<CertProbe>, String> {
    let mut runner = RealCommandRunner;
    discover_certs_with_runner(&mut runner)
}

pub fn parse_cert_list(output: &str) -> Vec<CertProbe> {
    let mut probes = Vec::new();
    let mut block = String::new();
    let mut in_block = false;
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN_CERT") {
            block.clear();
            in_block = true;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END_CERT") {
            if in_block {
                let probe = parse_cert_probe(&block);
                if probe.found || !probe.thumbprint.is_empty() {
                    probes.push(probe);
                }
            }
            block.clear();
            in_block = false;
            continue;
        }
        if in_block {
            block.push_str(line);
            block.push('\n');
        }
    }
    probes
}

pub fn parse_cert_probe(output: &str) -> CertProbe {
    let mut probe = CertProbe::default();
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().to_string();
        match key.trim().to_ascii_uppercase().as_str() {
            "FOUND" => {
                probe.found = matches!(
                    value.to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes"
                )
            }
            "SUBJECT" => probe.subject = value,
            "THUMBPRINT" => probe.thumbprint = value.to_ascii_uppercase(),
            "HAS_PRIVATE_KEY" => {
                probe.has_private_key = matches!(
                    value.to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes"
                )
            }
            "NOT_BEFORE" => probe.not_before = value,
            "NOT_AFTER" => probe.not_after = value,
            "EKU" => probe.eku = value,
            "SAN" => probe.san = value,
            "CN" => probe.cn = value,
            _ => {}
        }
    }
    if probe.cn.is_empty() {
        if let Some(cn) = extract_cn(&probe.subject) {
            probe.cn = cn;
        }
    }
    probe
}

fn extract_cn(subject: &str) -> Option<String> {
    let start = subject.to_ascii_uppercase().find("CN=")?;
    let rest = &subject[start + 3..];
    let end = rest.find(',').unwrap_or(rest.len());
    let value = rest[..end].trim().trim_matches('"').to_string();
    (!value.is_empty()).then_some(value)
}

fn parse_time(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(raw.trim(), "%Y-%m-%dT%H:%M:%S%.f")
                .ok()
                .map(|d| d.and_utc())
        })
}

fn san_tokens(san: &str) -> Vec<String> {
    san.split([',', ';'])
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            let value = part
                .rsplit_once('=')
                .map(|(_, v)| v)
                .unwrap_or(part)
                .trim()
                .trim_matches('"')
                .to_string();
            (!value.is_empty()).then_some(value)
        })
        .collect()
}

fn host_matches_pattern(pattern: &str, host: &str) -> bool {
    let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if pattern.is_empty() || host.is_empty() {
        return false;
    }
    if pattern == host {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix('*') {
        if let Some(rest) = host.strip_suffix(suffix) {
            return !rest.is_empty() && !rest.contains('.');
        }
    }
    false
}

fn cert_matches_host(probe: &CertProbe, host: &str) -> bool {
    let san = san_tokens(&probe.san);
    if !san.is_empty() {
        return san
            .iter()
            .any(|pattern| host_matches_pattern(pattern, host));
    }
    let cn = probe.cn.trim().trim_matches('"');
    !cn.is_empty() && host_matches_pattern(cn, host)
}

fn normalize_thumbprint(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect::<String>()
        .to_ascii_uppercase()
}

pub fn thumbprint_matches(a: &str, b: &str) -> bool {
    let a = normalize_thumbprint(a);
    !a.is_empty() && a == normalize_thumbprint(b)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertRejectReason {
    NotFound,
    ThumbprintMismatch,
    NoPrivateKey,
    InvalidDates,
    NotYetValid { not_before: String },
    Expired { not_after: String },
    EkuMismatch,
    HostMismatch { host: String },
}

impl CertRejectReason {
    pub fn short_reason(&self) -> String {
        match self {
            Self::NotFound => i18n::t("platform_setup.ui.iis_cert_reason_not_found").to_string(),
            Self::ThumbprintMismatch => {
                i18n::t("platform_setup.ui.iis_cert_reason_thumbprint_mismatch").to_string()
            }
            Self::NoPrivateKey => {
                i18n::t("platform_setup.ui.iis_cert_reason_no_private_key").to_string()
            }
            Self::InvalidDates => {
                i18n::t("platform_setup.ui.iis_cert_reason_invalid_dates").to_string()
            }
            Self::NotYetValid { .. } => {
                i18n::t("platform_setup.ui.iis_cert_reason_not_yet_valid").to_string()
            }
            Self::Expired { .. } => {
                i18n::t("platform_setup.ui.iis_cert_reason_expired").to_string()
            }
            Self::EkuMismatch => i18n::t("platform_setup.ui.iis_cert_reason_eku").to_string(),
            Self::HostMismatch { .. } => {
                i18n::t("platform_setup.ui.iis_cert_reason_host_mismatch").to_string()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertCandidate {
    pub probe: CertProbe,
    pub reject_reason: Option<CertRejectReason>,
}

impl CertCandidate {
    pub fn eligible(&self) -> bool {
        self.reject_reason.is_none()
    }
}

fn check_cert_probe(
    probe: &CertProbe,
    host: &str,
    expected_thumbprint: &str,
    now_rfc3339: &str,
) -> Result<(), CertRejectReason> {
    let expected = expected_thumbprint.trim().to_ascii_uppercase();
    if !probe.found {
        return Err(CertRejectReason::NotFound);
    }
    let actual = normalize_thumbprint(&probe.thumbprint);
    if !expected.is_empty() && actual != expected {
        return Err(CertRejectReason::ThumbprintMismatch);
    }
    if !probe.has_private_key {
        return Err(CertRejectReason::NoPrivateKey);
    }
    let now = parse_time(now_rfc3339).ok_or(CertRejectReason::InvalidDates)?;
    let not_before = parse_time(&probe.not_before).ok_or(CertRejectReason::InvalidDates)?;
    let not_after = parse_time(&probe.not_after).ok_or(CertRejectReason::InvalidDates)?;
    if not_before > not_after {
        return Err(CertRejectReason::InvalidDates);
    }
    if now < not_before {
        return Err(CertRejectReason::NotYetValid {
            not_before: probe.not_before.clone(),
        });
    }
    if now >= not_after {
        return Err(CertRejectReason::Expired {
            not_after: probe.not_after.clone(),
        });
    }
    let eku = probe.eku.trim();
    if !eku.is_empty() {
        let has_server_auth = eku
            .split([';', ','])
            .map(str::trim)
            .any(|oid| oid == "1.3.6.1.5.5.7.3.1" || contains_ci(oid, "server authentication"));
        if !has_server_auth {
            return Err(CertRejectReason::EkuMismatch);
        }
    }
    if !cert_matches_host(probe, host) {
        return Err(CertRejectReason::HostMismatch {
            host: host.to_string(),
        });
    }
    Ok(())
}

pub fn classify_certs(probes: &[CertProbe], host: &str, now_rfc3339: &str) -> Vec<CertCandidate> {
    probes
        .iter()
        .map(|probe| {
            let reject_reason =
                check_cert_probe(probe, host, &probe.thumbprint, now_rfc3339).err();
            CertCandidate {
                probe: probe.clone(),
                reject_reason,
            }
        })
        .collect()
}

pub fn auto_select_thumbprint(
    probes: &[CertProbe],
    host: &str,
    now_rfc3339: &str,
    current: &str,
) -> String {
    let candidates = classify_certs(probes, host, now_rfc3339);
    let eligible: Vec<&CertProbe> = candidates
        .iter()
        .filter(|candidate| candidate.eligible())
        .map(|candidate| &candidate.probe)
        .collect();
    let current_valid = !normalize_thumbprint(current).is_empty()
        && eligible
            .iter()
            .any(|probe| thumbprint_matches(&probe.thumbprint, current));
    if current_valid {
        return current.to_string();
    }
    if eligible.len() == 1 {
        let chosen = normalize_thumbprint(&eligible[0].thumbprint);
        if !chosen.is_empty() {
            return chosen;
        }
    }
    current.to_string()
}

pub fn validate_cert_probe(
    probe: &CertProbe,
    host: &str,
    expected_thumbprint: &str,
    now_rfc3339: &str,
) -> Result<(), String> {
    let expected = expected_thumbprint.trim().to_ascii_uppercase();
    match check_cert_probe(probe, host, expected_thumbprint, now_rfc3339) {
        Ok(()) => Ok(()),
        Err(CertRejectReason::NotFound) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_not_found",
            &[("thumbprint", &expected)],
        )),
        Err(CertRejectReason::ThumbprintMismatch) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_thumbprint_mismatch",
            &[("thumbprint", &expected)],
        )),
        Err(CertRejectReason::NoPrivateKey) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_no_private_key",
            &[("thumbprint", &expected)],
        )),
        Err(CertRejectReason::InvalidDates) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_invalid_dates",
            &[("thumbprint", &expected)],
        )),
        Err(CertRejectReason::NotYetValid { not_before }) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_not_yet_valid",
            &[("thumbprint", &expected), ("not_before", &not_before)],
        )),
        Err(CertRejectReason::Expired { not_after }) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_expired",
            &[("thumbprint", &expected), ("not_after", &not_after)],
        )),
        Err(CertRejectReason::EkuMismatch) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_eku_mismatch",
            &[("thumbprint", &expected)],
        )),
        Err(CertRejectReason::HostMismatch { host }) => Err(i18n::t_fmt(
            "platform_setup.iis.cert_hostname_mismatch",
            &[("thumbprint", &expected), ("host", &host)],
        )),
    }
}

pub fn parse_netsh_sslcert_hash(output: &str) -> Option<String> {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("hash") {
            continue;
        }
        let Some((_, value)) = line.split_once(':') else {
            continue;
        };
        let compact: String = value
            .trim()
            .trim_matches('"')
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        let len = compact.len();
        let line_hex_len = value
            .trim()
            .trim_matches('"')
            .chars()
            .filter(|c| !c.is_whitespace() && *c != ':')
            .count();
        if (len == 40 || len == 64) && len == line_hex_len {
            return Some(compact.to_ascii_uppercase());
        }
    }
    None
}

fn xml_attr(output: &str, name: &str) -> Option<String> {
    let lower = output.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(pos) = lower[start..].find(&needle) {
        let idx = start + pos;
        let prev_ok = idx == 0
            || !matches!(bytes[idx - 1], b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
        if !prev_ok {
            start = idx + needle.len();
            continue;
        }
        let mut i = idx + needle.len();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            start = idx + needle.len();
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            return Some(output[value_start..i].to_string());
        }
        let value_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
            i += 1;
        }
        return Some(output[value_start..i].to_string());
    }
    None
}

fn parse_bool_attr(output: &str, name: &str, default: bool) -> bool {
    match xml_attr(output, name) {
        Some(v) => matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
        None => default,
    }
}

pub fn parse_arr_proxy_config(output: &str) -> ArrProxyState {
    let defaults = ArrProxyState::default();
    ArrProxyState {
        enabled: parse_bool_attr(output, "enabled", defaults.enabled),
        preserve_host_header: parse_bool_attr(
            output,
            "preserveHostHeader",
            defaults.preserve_host_header,
        ),
        reverse_rewrite_host_header: parse_bool_attr(
            output,
            "reverseRewriteHostInResponseHeaders",
            defaults.reverse_rewrite_host_header,
        ),
        response_buffer_limit: xml_attr(output, "responseBufferLimit")
            .unwrap_or(defaults.response_buffer_limit),
    }
}

fn parse_appcmd_entry_exists(output: &str, name: &str) -> bool {
    !output.trim().is_empty()
        && !output.to_ascii_lowercase().contains("error")
        && contains_ci(output, name)
}

fn parse_vdir_physical_path(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if contains_ci(trimmed, "physicalpath:") {
            let idx = trimmed.to_ascii_lowercase().find("physicalpath:").unwrap();
            let rest = trimmed[idx + "physicalpath:".len()..]
                .trim()
                .trim_end_matches(')')
                .trim();
            if !rest.is_empty() {
                return Some(rest.trim_matches('"').to_string());
            }
        }
        if !trimmed.to_ascii_lowercase().starts_with("error") {
            return Some(trimmed.trim_matches('"').to_string());
        }
    }
    None
}

fn norm_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

// ---- preflight ----

pub fn preflight_iis(
    cfg: &InstallConfig,
    runner: &mut dyn CommandRunner,
    marker_exists: bool,
    now_rfc3339: &str,
) -> Result<IisPreflight, String> {
    // 1. appcmd exists/works and IIS configuration is readable.
    match runner.run(&appcmd_list_sites_cmd()) {
        Ok(out) if out.success() => {}
        _ => return Err(i18n::t("platform_setup.iis.appcmd_missing").to_string()),
    }

    // 2. W3SVC service exists.
    let w3svc_state = match runner.run(&sc_query_w3svc_cmd()) {
        Ok(out) if out.success() => {
            let text = format!("{}\n{}", out.stdout, out.stderr);
            crate::plan::parse_sc_state(&text)
                .ok_or_else(|| i18n::t("platform_setup.iis.w3svc_missing").to_string())?
        }
        _ => return Err(i18n::t("platform_setup.iis.w3svc_missing").to_string()),
    };
    let w3svc_stopped = w3svc_state == crate::plan::SERVICE_STATE_STOPPED;

    // 3. URL Rewrite and ARR.
    let modules_text = match runner.run(&appcmd_list_module_cmd()) {
        Ok(out) if out.success() => out.stdout,
        _ => String::new(),
    };
    let rewrite_available = contains_ci(&modules_text, "RewriteModule")
        || matches!(
            runner.run(&appcmd_list_rewrite_section_cmd()),
            Ok(out) if out.success()
        );
    if !rewrite_available {
        return Err(i18n::t("platform_setup.iis.rewrite_missing").to_string());
    }
    let proxy_output = match runner.run(&appcmd_list_proxy_section_cmd()) {
        Ok(out) if out.success() => Some(out.stdout),
        _ => None,
    };
    let arr_available =
        contains_ci(&modules_text, "ApplicationRequestRouting") || proxy_output.is_some();
    if !arr_available {
        return Err(i18n::t("platform_setup.iis.arr_missing").to_string());
    }
    let arr_previous = proxy_output
        .as_deref()
        .map(parse_arr_proxy_config)
        .unwrap_or_default();

    // 4. Existing site/pool ownership.
    let site_name = cfg.iis_site_name.trim().to_string();
    let app_pool = cfg.iis_app_pool();
    let physical_path = cfg.iis_physical_path();
    let site_exists = match runner.run(&appcmd_list_site_cmd(&site_name)) {
        Ok(out) if out.success() && parse_appcmd_entry_exists(&out.stdout, &site_name) => true,
        _ => false,
    };
    if site_exists {
        let vdir = match runner.run(&appcmd_list_vdir_cmd(&site_name)) {
            Ok(out) if out.success() => parse_vdir_physical_path(&out.stdout),
            _ => None,
        };
        let path_matches = vdir
            .as_deref()
            .is_some_and(|p| norm_path(Path::new(p)) == norm_path(&physical_path));
        if !(marker_exists && path_matches) {
            return Err(i18n::t_fmt(
                "platform_setup.iis.site_not_owned",
                &[("site", &site_name)],
            ));
        }
    }
    let pool_exists = match runner.run(&appcmd_list_pool_cmd(&app_pool)) {
        Ok(out) if out.success() && parse_appcmd_entry_exists(&out.stdout, &app_pool) => true,
        _ => false,
    };
    if pool_exists && !site_exists && !marker_exists {
        return Err(i18n::t_fmt(
            "platform_setup.iis.pool_not_owned",
            &[("pool", &app_pool)],
        ));
    }

    // 5. Certificate / existing IIS HTTPS binding, managed by IIS/Windows store.
    let (host, port) = cfg.iis_public_endpoint()?;
    let existing_binding_thumbprint = match runner.run(&netsh_show_sslcert_cmd(&host, port)) {
        Ok(out) if out.success() => parse_netsh_sslcert_hash(&out.stdout),
        _ => None,
    };
    let requested = plan::validate_thumbprint(&cfg.iis_cert_thumbprint)?;
    let (cert_thumbprint, binding_reused) =
        match (requested, existing_binding_thumbprint.clone()) {
            (Some(req), Some(existing)) => {
                if existing != req {
                    return Err(i18n::t_fmt(
                        "platform_setup.iis.binding_conflict",
                        &[
                            ("host", &host),
                            ("port", &port.to_string()),
                            ("existing", &existing),
                            ("requested", &req),
                        ],
                    ));
                }
                (req, true)
            }
            (Some(req), None) => (req, false),
            (None, Some(existing)) => (existing, true),
            (None, None) => {
                return Err(i18n::t_fmt(
                    "platform_setup.iis.cert_required",
                    &[("host", &host), ("port", &port.to_string())],
                ));
            }
        };

    let probe_out = match runner.run(&cert_probe_cmd(&cert_thumbprint)) {
        Ok(out) if out.success() => out,
        Ok(out) => {
            return Err(i18n::t_fmt(
                "platform_setup.iis.cert_probe_failed",
                &[
                    ("thumbprint", &cert_thumbprint),
                    ("error", &output_text(&out)),
                ],
            ));
        }
        Err(_) => {
            return Err(i18n::t("platform_setup.iis.powershell_missing").to_string());
        }
    };
    let probe = parse_cert_probe(&probe_out.stdout);
    validate_cert_probe(&probe, &host, &cert_thumbprint, now_rfc3339)?;

    Ok(IisPreflight {
        host,
        port,
        site_name,
        app_pool,
        physical_path,
        cert_thumbprint,
        cert_subject: probe.subject,
        binding_reused,
        site_exists,
        pool_exists,
        w3svc_stopped,
        arr_previous,
        existing_binding_thumbprint,
    })
}

// ---- provisioning planning / rollback / state ----

pub fn plan_provision(cfg: &InstallConfig, pre: &IisPreflight) -> ProvisionPlan {
    let mut steps = Vec::new();
    if pre.w3svc_stopped {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::StartW3svc,
            command: sc_start_w3svc_cmd(),
        });
    }
    let desired = desired_arr_proxy();
    let arr_previous = if pre.arr_previous != desired {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::ArrProxy,
            command: arr_proxy_set_cmd(&desired),
        });
        Some(pre.arr_previous.clone())
    } else {
        None
    };
    if pre.pool_exists {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::UpdatePool,
            command: appcmd_set_apppool_cmd(cfg),
        });
    } else {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::CreatePool,
            command: appcmd_add_apppool_cmd(cfg),
        });
    }
    if pre.site_exists {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::UpdateSite,
            command: appcmd_set_vdir_cmd(cfg),
        });
        steps.push(ProvisionStep {
            effect: ProvisionEffect::UpdateSite,
            command: appcmd_set_site_bindings_cmd(cfg, &pre.host, pre.port),
        });
    } else {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::CreateSite,
            command: appcmd_add_site_cmd(cfg, &pre.host, pre.port),
        });
    }
    steps.push(ProvisionStep {
        effect: ProvisionEffect::SetAppPool,
        command: appcmd_set_app_pool_cmd(cfg),
    });
    if !pre.binding_reused {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::AddSslCert,
            command: netsh_add_sslcert_cmd(&pre.host, pre.port, &pre.cert_thumbprint),
        });
    }
    steps.push(ProvisionStep {
        effect: ProvisionEffect::SetBindingFlags,
        command: appcmd_set_ssl_flags_cmd(cfg, &pre.host, pre.port),
    });
    steps.push(ProvisionStep {
        effect: ProvisionEffect::EnableAnonymous,
        command: appcmd_anonymous_auth_cmd(cfg),
    });
    steps.push(ProvisionStep {
        effect: ProvisionEffect::DisableWindowsAuth,
        command: appcmd_windows_auth_cmd(cfg),
    });
    steps.push(ProvisionStep {
        effect: ProvisionEffect::GrantAcl,
        command: icacls_iis_site_cmd(&pre.physical_path),
    });
    ProvisionPlan {
        physical_path: pre.physical_path.clone(),
        web_config: web_config_xml(cfg),
        marker_contents: marker_contents(cfg),
        steps,
        arr_previous,
    }
}

pub fn rollback_commands(
    cfg: &InstallConfig,
    pre: &IisPreflight,
    tracker: &ProvisionTracker,
) -> Vec<IisCommand> {
    let mut cmds = Vec::new();
    if tracker.site_created {
        cmds.push(appcmd_delete_site_cmd(&pre.site_name));
    }
    if tracker.pool_created {
        cmds.push(appcmd_delete_pool_cmd(&pre.app_pool));
    }
    if tracker.sslcert_created {
        cmds.push(netsh_delete_sslcert_cmd(&pre.host, pre.port));
    }
    if let Some(prev) = &tracker.arr_previous {
        cmds.push(arr_proxy_set_cmd(prev));
    }
    let _ = cfg;
    cmds
}

pub fn install_state_path_in(install_dir: &Path) -> PathBuf {
    install_dir.join(plan::INSTALL_STATE_FILE)
}

fn bool_flag(v: bool) -> &'static str {
    if v { "1" } else { "0" }
}

pub fn render_install_state(state: &InstallState) -> String {
    let mut out = format!(
        "version=1\nportal_mode={}\n",
        state.portal_mode.as_str()
    );
    if let Some(iis) = &state.iis {
        out.push_str(&format!("site_name={}\n", iis.site_name));
        out.push_str(&format!("app_pool={}\n", iis.app_pool));
        out.push_str(&format!(
            "physical_path={}\n",
            iis.physical_path.display()
        ));
        out.push_str(&format!("host={}\n", iis.host));
        out.push_str(&format!("port={}\n", iis.port));
        out.push_str(&format!("cert_thumbprint={}\n", iis.cert_thumbprint));
        out.push_str(&format!("site_owned={}\n", bool_flag(iis.site_owned)));
        out.push_str(&format!("pool_owned={}\n", bool_flag(iis.pool_owned)));
        out.push_str(&format!("dir_owned={}\n", bool_flag(iis.dir_owned)));
        out.push_str(&format!("sslcert_owned={}\n", bool_flag(iis.sslcert_owned)));
        if let Some(arr) = &iis.arr_previous {
            out.push_str(&format!("arr_prev_enabled={}\n", bool_flag(arr.enabled)));
            out.push_str(&format!(
                "arr_prev_preserve_host_header={}\n",
                bool_flag(arr.preserve_host_header)
            ));
            out.push_str(&format!(
                "arr_prev_reverse_rewrite_host_header={}\n",
                bool_flag(arr.reverse_rewrite_host_header)
            ));
            out.push_str(&format!(
                "arr_prev_response_buffer_limit={}\n",
                arr.response_buffer_limit
            ));
        }
    }
    out
}

pub fn parse_install_state(text: &str) -> Option<InstallState> {
    let mut portal_mode = None;
    let mut map = std::collections::BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let key = key.trim().to_string();
        let value = value.trim().to_string();
        if key == "portal_mode" {
            portal_mode = PortalMode::parse(&value);
        } else if key != "version" {
            map.insert(key, value);
        }
    }
    let portal_mode = portal_mode?;
    let iis = match map.get("site_name") {
        Some(site_name) => Some(IisOwnershipState {
            site_name: site_name.clone(),
            app_pool: map.get("app_pool").cloned().unwrap_or_default(),
            physical_path: PathBuf::from(map.get("physical_path").cloned().unwrap_or_default()),
            host: map.get("host").cloned().unwrap_or_default(),
            port: map.get("port")?.parse().ok()?,
            cert_thumbprint: map.get("cert_thumbprint").cloned().unwrap_or_default(),
            site_owned: map.get("site_owned").is_some_and(|v| v == "1"),
            pool_owned: map.get("pool_owned").is_some_and(|v| v == "1"),
            dir_owned: map.get("dir_owned").is_some_and(|v| v == "1"),
            sslcert_owned: map.get("sslcert_owned").is_some_and(|v| v == "1"),
            arr_previous: map.get("arr_prev_enabled").map(|_| ArrProxyState {
                enabled: map.get("arr_prev_enabled").is_some_and(|v| v == "1"),
                preserve_host_header: map
                    .get("arr_prev_preserve_host_header")
                    .is_some_and(|v| v == "1"),
                reverse_rewrite_host_header: map
                    .get("arr_prev_reverse_rewrite_host_header")
                    .is_some_and(|v| v == "1"),
                response_buffer_limit: map
                    .get("arr_prev_response_buffer_limit")
                    .cloned()
                    .unwrap_or_default(),
            }),
        }),
        None => None,
    };
    Some(InstallState { portal_mode, iis })
}

pub fn read_install_state(install_dir: &Path) -> Option<InstallState> {
    std::fs::read_to_string(install_state_path_in(install_dir))
        .ok()
        .and_then(|text| parse_install_state(&text))
}

pub fn build_install_state(
    portal_mode: PortalMode,
    cfg: &InstallConfig,
    iis: Option<IisOwnershipState>,
) -> InstallState {
    let _ = cfg;
    InstallState { portal_mode, iis }
}

pub fn write_install_state(
    install_dir: &Path,
    state: &InstallState,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let path = install_state_path_in(install_dir);
    std::fs::write(&path, render_install_state(state)).map_err(|e| {
        i18n::t_fmt(
            "platform_setup.iis.state_write_failed",
            &[
                ("path", &path.display().to_string()),
                ("error", &e.to_string()),
            ],
        )
    })?;
    on_line(i18n::t_fmt(
        "platform_setup.iis.state_written",
        &[("path", &path.display().to_string())],
    ));
    Ok(())
}

pub fn uninstall_plan(state: &InstallState) -> IisUninstallPlan {
    let Some(iis) = &state.iis else {
        return IisUninstallPlan {
            steps: Vec::new(),
            remove_dir: None,
            firewall_rule: None,
        };
    };
    let mut steps = Vec::new();
    if iis.site_owned {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::UpdateSite,
            command: appcmd_delete_site_cmd(&iis.site_name),
        });
    }
    if iis.pool_owned {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::UpdatePool,
            command: appcmd_delete_pool_cmd(&iis.app_pool),
        });
    }
    if iis.sslcert_owned {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::AddSslCert,
            command: netsh_delete_sslcert_cmd(&iis.host, iis.port),
        });
    }
    if let Some(prev) = &iis.arr_previous {
        steps.push(ProvisionStep {
            effect: ProvisionEffect::ArrProxy,
            command: arr_proxy_set_cmd(prev),
        });
    }
    let remove_dir = iis.dir_owned.then(|| iis.physical_path.clone());
    let firewall_rule = (iis.site_owned || iis.sslcert_owned).then(|| plan::FirewallRule {
        name: plan::firewall_rule_name(iis.port, true),
        port: iis.port,
    });
    IisUninstallPlan {
        steps,
        remove_dir,
        firewall_rule,
    }
}

fn step_label(effect: ProvisionEffect) -> &'static str {
    let key = match effect {
        ProvisionEffect::StartW3svc => "platform_setup.iis.step_w3svc",
        ProvisionEffect::ArrProxy => "platform_setup.iis.step_arr",
        ProvisionEffect::CreatePool | ProvisionEffect::UpdatePool => "platform_setup.iis.step_pool",
        ProvisionEffect::CreateSite
        | ProvisionEffect::UpdateSite
        | ProvisionEffect::SetAppPool
        | ProvisionEffect::SetBindingFlags => "platform_setup.iis.step_site",
        ProvisionEffect::AddSslCert => "platform_setup.iis.step_sslcert",
        ProvisionEffect::EnableAnonymous | ProvisionEffect::DisableWindowsAuth => {
            "platform_setup.iis.step_auth"
        }
        ProvisionEffect::GrantAcl => "platform_setup.iis.step_acl",
    };
    i18n::t(key)
}

fn fail_file_step(step_key: &str, error: String) -> String {
    i18n::t_fmt(
        "platform_setup.iis.provision_step_failed",
        &[("step", i18n::t(step_key)), ("error", &error)],
    )
}

/// Executes IIS provisioning with the supplied runner. On any failure after preflight,
/// only objects created in this attempt are rolled back and ARR is restored.
pub fn provision_iis_with_runner(
    cfg: &InstallConfig,
    pre: &IisPreflight,
    prior: Option<&IisOwnershipState>,
    runner: &mut dyn CommandRunner,
    on_line: &mut dyn FnMut(String),
) -> Result<IisOwnershipState, String> {
    let plan = plan_provision(cfg, pre);
    let physical = plan.physical_path.clone();
    let dir_existed = physical.exists();
    let marker_path = physical.join(IIS_OWNER_MARKER);
    let web_config_path = physical.join("web.config");
    let previous_web_config = std::fs::read(&web_config_path).ok();
    let mut tracker = ProvisionTracker::default();
    let mut marker_written = false;
    let mut web_config_written = false;

    let outcome = (|| -> Result<IisOwnershipState, String> {
        if !dir_existed {
            std::fs::create_dir_all(&physical).map_err(|e| {
                fail_file_step(
                    "platform_setup.iis.step_dir",
                    format!("{}: {e}", physical.display()),
                )
            })?;
            tracker.dir_created = true;
        }
        std::fs::write(&marker_path, &plan.marker_contents).map_err(|e| {
            fail_file_step(
                "platform_setup.iis.step_marker",
                format!("{}: {e}", marker_path.display()),
            )
        })?;
        marker_written = true;
        on_line(i18n::t_fmt(
            "platform_setup.iis.marker_written",
            &[("path", &marker_path.display().to_string())],
        ));
        std::fs::write(&web_config_path, &plan.web_config).map_err(|e| {
            fail_file_step(
                "platform_setup.iis.step_web_config",
                format!("{}: {e}", web_config_path.display()),
            )
        })?;
        web_config_written = true;
        on_line(i18n::t_fmt(
            "platform_setup.iis.web_config_written",
            &[("path", &web_config_path.display().to_string())],
        ));

        for step in &plan.steps {
            match runner.run(&step.command) {
                Ok(out) if out.success() => {}
                Ok(out) => {
                    let detail = format!("exit code {}: {}", out.code, output_text(&out));
                    return Err(i18n::t_fmt(
                        "platform_setup.iis.provision_step_failed",
                        &[
                            ("step", step_label(step.effect)),
                            ("error", &detail),
                        ],
                    ));
                }
                Err(e) => {
                    return Err(i18n::t_fmt(
                        "platform_setup.iis.provision_step_failed",
                        &[
                            ("step", step_label(step.effect)),
                            ("error", &e),
                        ],
                    ));
                }
            }
            match step.effect {
                ProvisionEffect::CreatePool => tracker.pool_created = true,
                ProvisionEffect::CreateSite => tracker.site_created = true,
                ProvisionEffect::AddSslCert => tracker.sslcert_created = true,
                ProvisionEffect::ArrProxy => {
                    if tracker.arr_previous.is_none() {
                        tracker.arr_previous = plan.arr_previous.clone();
                    }
                }
                _ => {}
            }
        }
        // Verify the HTTP.sys SSL binding now points at the selected certificate.
        let verified = match runner.run(&netsh_show_sslcert_cmd(&pre.host, pre.port)) {
            Ok(out) if out.success() => {
                parse_netsh_sslcert_hash(&out.stdout).as_deref() == Some(pre.cert_thumbprint.as_str())
            }
            _ => false,
        };
        if !verified {
            return Err(i18n::t_fmt(
                "platform_setup.iis.provision_step_failed",
                &[
                    ("step", step_label(ProvisionEffect::AddSslCert)),
                    ("error", "HTTPS binding verification failed"),
                ],
            ));
        }
        let sslcert_owned = prior.is_some_and(|p| p.sslcert_owned) || !pre.binding_reused;
        let arr_previous = prior
            .and_then(|p| p.arr_previous.clone())
            .or_else(|| plan.arr_previous.clone());
        Ok(IisOwnershipState {
            site_name: pre.site_name.clone(),
            app_pool: pre.app_pool.clone(),
            physical_path: pre.physical_path.clone(),
            host: pre.host.clone(),
            port: pre.port,
            cert_thumbprint: pre.cert_thumbprint.clone(),
            site_owned: true,
            pool_owned: true,
            dir_owned: true,
            sslcert_owned,
            arr_previous,
        })
    })();

    match outcome {
        Ok(state) => {
            on_line(i18n::t_fmt(
                "platform_setup.iis.provision_done",
                &[
                    ("site", &state.site_name),
                    ("pool", &state.app_pool),
                    ("host", &state.host),
                    ("port", &state.port.to_string()),
                    ("thumbprint", &state.cert_thumbprint),
                ],
            ));
            Ok(state)
        }
        Err(err) => {
            for cmd in rollback_commands(cfg, pre, &tracker) {
                if let Err(e) = runner.run(&cmd) {
                    on_line(i18n::t_fmt(
                        "platform_setup.iis.rollback_warning",
                        &[("step", &cmd.program), ("error", &e)],
                    ));
                }
            }
            if dir_existed {
                if web_config_written {
                    match &previous_web_config {
                        Some(bytes) => {
                            let _ = std::fs::write(&web_config_path, bytes);
                        }
                        None => {
                            let _ = std::fs::remove_file(&web_config_path);
                        }
                    }
                }
                if marker_written {
                    let _ = std::fs::remove_file(&marker_path);
                }
            } else if tracker.dir_created {
                let _ = std::fs::remove_dir_all(&physical);
            }
            Err(err)
        }
    }
}

pub struct RealCommandRunner;

impl CommandRunner for RealCommandRunner {
    fn run(&mut self, cmd: &IisCommand) -> Result<CmdOutput, String> {
        let mut command = Command::new(&cmd.program);
        command
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().map_err(|e| e.to_string())?;
        Ok(CmdOutput {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

pub fn marker_exists(cfg: &InstallConfig) -> bool {
    marker_path(cfg).is_file()
}

pub fn preflight_for_install(
    cfg: &InstallConfig,
    on_line: &mut dyn FnMut(String),
) -> Result<IisPreflight, String> {
    let mut runner = RealCommandRunner;
    let marker = marker_exists(cfg);
    let now = chrono::Utc::now().to_rfc3339();
    let pre = preflight_iis(cfg, &mut runner, marker, &now)?;
    on_line(i18n::t_fmt(
        "platform_setup.iis.preflight_ok",
        &[
            ("site", &pre.site_name),
            ("host", &pre.host),
            ("port", &pre.port.to_string()),
            ("thumbprint", &pre.cert_thumbprint),
        ],
    ));
    Ok(pre)
}

pub fn provision_iis(
    cfg: &InstallConfig,
    pre: &IisPreflight,
    prior: Option<&IisOwnershipState>,
    on_line: &mut dyn FnMut(String),
) -> Result<IisOwnershipState, String> {
    let mut runner = RealCommandRunner;
    provision_iis_with_runner(cfg, pre, prior, &mut runner, on_line)
}

pub fn uninstall_iis(
    state: &InstallState,
    on_line: &mut dyn FnMut(String),
) -> Result<(), String> {
    let plan = uninstall_plan(state);
    if state.iis.is_none() {
        return Ok(());
    }
    let mut runner = RealCommandRunner;
    for step in &plan.steps {
        if let Err(e) = runner.run(&step.command) {
            on_line(i18n::t_fmt(
                "platform_setup.iis.uninstall_command_failed",
                &[("step", step_label(step.effect)), ("error", &e)],
            ));
        }
        if step.effect == ProvisionEffect::ArrProxy {
            on_line(i18n::t("platform_setup.iis.arr_restored").to_string());
        }
    }
    if let Some(rule) = &plan.firewall_rule {
        let _ = crate::sys::close_firewall_port(rule);
        on_line(i18n::t_fmt(
            "platform_setup.iis.firewall_removed",
            &[("port", &rule.port.to_string())],
        ));
    }
    if let Some(dir) = plan.remove_dir {
        if dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(plan::IIS_SITE_DIR_NAME))
        {
            if dir.exists() {
                std::fs::remove_dir_all(&dir).map_err(|e| {
                    i18n::t_fmt(
                        "platform_setup.core.cannot_remove",
                        &[
                            ("path", &dir.display().to_string()),
                            ("error", &e.to_string()),
                        ],
                    )
                })?;
            }
            on_line(i18n::t_fmt(
                "platform_setup.iis.dir_removed",
                &[("path", &dir.display().to_string())],
            ));
        }
    }
    on_line(i18n::t("platform_setup.iis.uninstall_done").to_string());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRunner {
        handler: Box<dyn FnMut(&IisCommand) -> Result<CmdOutput, String>>,
        calls: Vec<IisCommand>,
    }

    impl FakeRunner {
        fn new(handler: impl FnMut(&IisCommand) -> Result<CmdOutput, String> + 'static) -> Self {
            Self {
                handler: Box::new(handler),
                calls: Vec::new(),
            }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&mut self, cmd: &IisCommand) -> Result<CmdOutput, String> {
            self.calls.push(cmd.clone());
            (self.handler)(cmd)
        }
    }

    fn ok(stdout: &str) -> Result<CmdOutput, String> {
        Ok(CmdOutput {
            code: 0,
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn fail() -> Result<CmdOutput, String> {
        Ok(CmdOutput {
            code: 1,
            stdout: String::new(),
            stderr: "not found".to_string(),
        })
    }

    fn iis_cfg(thumbprint: &str) -> InstallConfig {
        InstallConfig {
            portal_mode: PortalMode::Iis,
            portal_mode_explicit: true,
            public_url: "https://portal.example".into(),
            iis_cert_thumbprint: thumbprint.into(),
            data_dir: PathBuf::from(r"C:\ProgramData\SQL Audit Platform\platform"),
            ..InstallConfig::default()
        }
    }

    const THUMB: &str = "ABCDEF0123456789ABCDEF0123456789ABCDEF01";
    const OTHER_THUMB: &str = "1111111111111111111111111111111111111111";
    const NOW: &str = "2026-06-01T00:00:00Z";

    fn probe_output(thumb: &str) -> String {
        format!(
            "FOUND=1\nSUBJECT=CN=portal.example\nTHUMBPRINT={thumb}\nHAS_PRIVATE_KEY=True\nNOT_BEFORE=2026-01-01T00:00:00Z\nNOT_AFTER=2027-01-01T00:00:00Z\nEKU=1.3.6.1.5.5.7.3.1\nSAN=DNS Name=portal.example\nCN=portal.example\n"
        )
    }

    fn cert_block(
        thumb: &str,
        subject: &str,
        cn: &str,
        private: bool,
        not_before: &str,
        not_after: &str,
        eku: &str,
        san: &str,
    ) -> String {
        format!(
            "BEGIN_CERT\nFOUND=1\nSUBJECT={subject}\nTHUMBPRINT={thumb}\nHAS_PRIVATE_KEY={private}\nNOT_BEFORE={not_before}\nNOT_AFTER={not_after}\nEKU={eku}\nSAN={san}\nCN={cn}\nEND_CERT\n"
        )
    }

    fn cert_probe(
        thumb: &str,
        cn: &str,
        private: bool,
        not_before: &str,
        not_after: &str,
        eku: &str,
        san: &str,
    ) -> CertProbe {
        parse_cert_probe(&format!(
            "FOUND=1\nSUBJECT=CN={cn}\nTHUMBPRINT={thumb}\nHAS_PRIVATE_KEY={private}\nNOT_BEFORE={not_before}\nNOT_AFTER={not_after}\nEKU={eku}\nSAN={san}\nCN={cn}\n"
        ))
    }

    fn netsh_show(thumb: &str) -> String {
        format!("SSL Certificate bindings:\n    Certificate Hash : {thumb}\n    Application ID : {IIS_SSL_APP_ID}\n")
    }

    fn default_runner(
        modules: &'static str,
        proxy: Result<CmdOutput, String>,
        site_exists: bool,
        marker_exists: bool,
        existing_binding: Option<&'static str>,
        probe: &'static str,
    ) -> FakeRunner {
        let physical = r"C:\ProgramData\SQL Audit Platform\platform\iis-site".to_string();
        FakeRunner::new(move |cmd| {
            if cmd.program.ends_with("sc.exe") {
                return ok("STATE : 4 RUNNING\n");
            }
            if cmd.program.ends_with("netsh.exe") {
                return if cmd.args.iter().any(|a| a == "show")
                    && existing_binding.is_some()
                {
                    ok(&netsh_show(existing_binding.unwrap()))
                } else {
                    fail()
                };
            }
            if cmd.program.ends_with("powershell.exe") {
                return ok(probe);
            }
            let joined = cmd.args.join(" ");
            if joined == "list module" {
                return ok(modules);
            }
            if joined.contains("-section:system.webServer/proxy") {
                return proxy.clone();
            }
            if joined.contains("-section:system.webServer/rewrite") {
                if modules.contains("RewriteModule") {
                    ok("<rewrite />")
                } else {
                    fail()
                }
            } else if joined.contains("list vdir") {
                if site_exists {
                    ok(&format!("{physical}\n"))
                } else {
                    fail()
                }
            } else if joined.contains("list apppool") {
                fail()
            } else if joined.contains("/name:") && joined.contains("list site") {
                if site_exists {
                    ok("SITE \"SQL Audit Platform\" (id:1,bindings:https/*:443:portal.example,state:Started)\n")
                } else {
                    fail()
                }
            } else if joined == "list site" {
                ok("SITE \"Default Web Site\" (id:1,state:Started)\n")
            } else {
                let _ = marker_exists;
                fail()
            }
        })
    }

    fn preflight_success() -> (InstallConfig, IisPreflight, FakeRunner) {
        let cfg = iis_cfg(THUMB);
        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<system.webServer><proxy enabled=\"false\" preserveHostHeader=\"false\" reverseRewriteHostInResponseHeaders=\"true\" responseBufferLimit=\"0\" /></system.webServer>"),
            false,
            false,
            None,
            Box::leak(probe_output(THUMB).into_boxed_str()),
        );
        let pre = preflight_iis(&cfg, &mut runner, false, NOW).unwrap();
        (cfg, pre, runner)
    }

    #[test]
    fn preflight_success_is_read_only_and_reports_cert() {
        let (_cfg, pre, runner) = preflight_success();
        assert_eq!(pre.host, "portal.example");
        assert_eq!(pre.port, 443);
        assert_eq!(pre.site_name, "SQL Audit Platform");
        assert_eq!(pre.app_pool, "SQL Audit Platform Pool");
        assert_eq!(pre.cert_thumbprint, THUMB);
        assert!(!pre.binding_reused);
        assert!(!pre.site_exists);
        assert!(!pre.pool_exists);
        assert!(!pre.arr_previous.enabled);
        for call in &runner.calls {
            assert!(!call.args.iter().any(|a| matches!(a.as_str(), "add" | "set" | "delete" | "create")), "{call:?}");
        }
    }

    #[test]
    fn preflight_errors_name_missing_component_and_make_no_changes() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let cfg = iis_cfg(THUMB);

        let mut runner = FakeRunner::new(|cmd| {
            if cmd.program.ends_with("appcmd.exe") {
                Err("spawn failed".into())
            } else {
                fail()
            }
        });
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("appcmd.exe") && err.contains("No changes were made."), "{err}");

        let mut runner = FakeRunner::new(|cmd| {
            if cmd.program.ends_with("sc.exe") {
                fail()
            } else if cmd.program.ends_with("appcmd.exe") {
                ok("SITE \"x\"")
            } else {
                fail()
            }
        });
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("W3SVC") && err.contains("No changes were made."), "{err}");

        let mut runner = default_runner(
            "MODULE \"NotRewrite\"\n",
            fail(),
            false,
            false,
            None,
            "",
        );
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("URL Rewrite") && err.contains("No changes were made."), "{err}");

        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\n",
            fail(),
            false,
            false,
            None,
            "",
        );
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("Application Request Routing") && err.contains("No changes were made."), "{err}");
    }

    #[test]
    fn cert_probe_script_quotes_thumbprint_and_never_outputs_private_key() {
        let script = cert_probe_script("AB'CD");
        assert!(script.contains("AB''CD"));
        assert!(script.contains("Cert:\\LocalMachine\\My"));
        assert!(!script.contains("PRIVATE KEY"));
        assert!(!script.contains("Export"));
        assert!(script.contains("HAS_PRIVATE_KEY="));
        assert!(script.contains("SUBJECT="));
        assert!(script.contains("EKU="));
        assert!(script.contains("SAN="));
        let cmd = cert_probe_cmd(THUMB);
        assert_eq!(cmd.program, POWERSHELL_EXE);
        assert!(cmd.args.iter().any(|a| a == "-NoProfile"));
        assert!(cmd.args.iter().any(|a| a == "-Command"));
        assert!(!cmd.args.join(" ").contains(&format!("certhash={THUMB}")));
    }

    #[test]
    fn preflight_accepts_section_listing_without_module_names() {
        let cfg = iis_cfg(THUMB);
        let probe: &'static str = Box::leak(probe_output(THUMB).into_boxed_str());
        let mut runner = FakeRunner::new(move |cmd| {
            if cmd.program.ends_with("sc.exe") {
                return ok("STATE : 4 RUNNING");
            }
            if cmd.program.ends_with("powershell.exe") {
                return ok(probe);
            }
            let joined = cmd.args.join(" ");
            if joined == "list module" {
                return ok("MODULE \"Other\"");
            }
            if joined.contains("-section:system.webServer/rewrite")
                || joined.contains("-section:system.webServer/proxy")
            {
                return ok("<system.webServer><proxy enabled=\"true\" preserveHostHeader=\"true\" reverseRewriteHostInResponseHeaders=\"false\" responseBufferLimit=\"0\" /></system.webServer>");
            }
            if joined == "list site" {
                return ok("SITE \"Default Web Site\"");
            }
            fail()
        });
        let pre = preflight_iis(&cfg, &mut runner, false, NOW).unwrap();
        assert!(pre.arr_previous.enabled);
        let _ = runner;
    }

    #[test]
    fn cert_probe_validation_rejects_missing_key_expired_not_yet_valid_host_and_eku() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let good = parse_cert_probe(&probe_output(THUMB));
        assert!(good.found && good.has_private_key && good.cn == "portal.example");
        assert_eq!(validate_cert_probe(&good, "portal.example", THUMB, NOW), Ok(()));
        assert_eq!(validate_cert_probe(&good, "not-a-match.example", THUMB, NOW).is_err(), true);
        assert_eq!(
            validate_cert_probe(&good, "api.portal.example", THUMB, NOW).is_err(),
            true
        );

        let mut p = good.clone();
        p.has_private_key = false;
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("private key") && err.contains("No changes were made."), "{err}");

        let mut p = good.clone();
        p.not_after = "2026-05-01T00:00:00Z".into();
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("expired"), "{err}");

        let mut p = good.clone();
        p.not_before = "2026-07-01T00:00:00Z".into();
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("not valid yet"), "{err}");

        let mut p = good.clone();
        p.eku = "1.3.6.1.5.5.7.3.2".into();
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("server"), "{err}");

        let mut p = good.clone();
        p.san = "DNS Name=other.example".into();
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("portal.example") && err.contains("SAN/CN"), "{err}");

        let mut p = good.clone();
        p.found = false;
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains(THUMB) && err.contains("does not exist"), "{err}");

        let mut p = good.clone();
        p.thumbprint = OTHER_THUMB.into();
        let err = validate_cert_probe(&p, "portal.example", THUMB, NOW).unwrap_err();
        assert!(err.contains("does not match"), "{err}");

        let mut p = good.clone();
        p.san = String::new();
        p.cn = "portal.example".into();
        assert_eq!(validate_cert_probe(&p, "portal.example", THUMB, NOW), Ok(()));
        p.san = "DNS Name=*.example".into();
        assert_eq!(validate_cert_probe(&p, "portal.example", THUMB, NOW), Ok(()));
        assert_eq!(validate_cert_probe(&p, "a.b.example", THUMB, NOW).is_err(), true);
    }

    #[test]
    fn cert_list_script_and_command_enumerate_store_without_private_key_material() {
        let script = cert_list_script();
        assert!(script.contains("Get-ChildItem Cert:\\LocalMachine\\My"));
        assert!(script.contains("BEGIN_CERT") && script.contains("END_CERT"));
        for field in [
            "SUBJECT=",
            "THUMBPRINT=",
            "HAS_PRIVATE_KEY=",
            "NOT_BEFORE=",
            "NOT_AFTER=",
            "EKU=",
            "SAN=",
            "CN=",
        ] {
            assert!(script.contains(field), "missing {field}");
        }
        assert!(!script.contains("PRIVATE KEY"));
        assert!(!script.contains("Export"));
        assert!(!script.contains("RawData"));
        let cmd = cert_list_cmd();
        assert_eq!(cmd.program, POWERSHELL_EXE);
        assert_eq!(
            cmd.args[..4],
            ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"]
        );
        assert_eq!(cmd.args[4], "-Command");
        assert_eq!(cmd.args.last().map(String::as_str), Some(script));
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
    }

    #[test]
    fn cert_list_parser_reads_each_block_and_skips_noise() {
        let output = format!(
            "noise\n{}{}\n",
            cert_block(
                THUMB,
                "CN=portal.example",
                "portal.example",
                true,
                "2026-01-01T00:00:00Z",
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
                "DNS Name=portal.example",
            ),
            cert_block(
                OTHER_THUMB,
                "CN=wild",
                "wild",
                true,
                "2026-01-01T00:00:00Z",
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
                "DNS Name=*.example",
            ),
        );
        let probes = parse_cert_list(&output);
        assert_eq!(probes.len(), 2);
        assert_eq!(probes[0].thumbprint, THUMB);
        assert_eq!(probes[1].thumbprint, OTHER_THUMB);
        assert!(probes[0].found && probes[0].has_private_key);
        assert_eq!(probes[1].san, "DNS Name=*.example");
    }

    #[test]
    fn cert_classification_marks_eligible_and_short_reasons() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::Es);
        let valid = cert_probe(
            THUMB,
            "portal.example",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=portal.example",
        );
        let wildcard = cert_probe(
            OTHER_THUMB,
            "wild",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=*.example",
        );
        let client_only = cert_probe(
            "2222222222222222222222222222222222222222",
            "portal.example",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.2",
            "DNS Name=portal.example",
        );
        let expired = cert_probe(
            "3333333333333333333333333333333333333333",
            "portal.example",
            true,
            "2026-01-01T00:00:00Z",
            "2026-05-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=portal.example",
        );
        let no_key = cert_probe(
            "4444444444444444444444444444444444444444",
            "portal.example",
            false,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=portal.example",
        );
        let mismatch = cert_probe(
            "5555555555555555555555555555555555555555",
            "other.example",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=other.example",
        );
        let probes = vec![
            valid.clone(),
            wildcard.clone(),
            client_only,
            expired,
            no_key,
            mismatch,
        ];
        let candidates = classify_certs(&probes, "portal.example", NOW);
        assert_eq!(candidates.len(), 6);
        assert!(candidates[0].eligible() && candidates[1].eligible());
        assert_eq!(
            candidates[2]
                .reject_reason
                .as_ref()
                .map(CertRejectReason::short_reason),
            Some("Sin autenticación de servidor (EKU)".to_string())
        );
        assert_eq!(
            candidates[3]
                .reject_reason
                .as_ref()
                .map(CertRejectReason::short_reason),
            Some("Certificado vencido".to_string())
        );
        assert_eq!(
            candidates[4]
                .reject_reason
                .as_ref()
                .map(CertRejectReason::short_reason),
            Some("Sin clave privada".to_string())
        );
        assert_eq!(
            candidates[5]
                .reject_reason
                .as_ref()
                .map(CertRejectReason::short_reason),
            Some("No coincide con el host".to_string())
        );
        for candidate in &candidates {
            if let Some(reason) = &candidate.reject_reason {
                let label = reason.short_reason();
                assert!(!label.contains("No se realizaron cambios"), "{label}");
                assert!(label.len() < 80, "short reason: {label}");
            }
        }
        assert!(validate_cert_probe(&valid, "portal.example", THUMB, NOW).is_ok());
        assert!(validate_cert_probe(&wildcard, "portal.example", OTHER_THUMB, NOW).is_ok());
    }

    #[test]
    fn discover_certs_runs_list_command_parses_and_reports_failures() {
        let output = format!(
            "{}{}",
            cert_block(
                THUMB,
                "CN=portal.example",
                "portal.example",
                true,
                "2026-01-01T00:00:00Z",
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
                "DNS Name=portal.example",
            ),
            cert_block(
                OTHER_THUMB,
                "CN=other",
                "other",
                false,
                "2026-01-01T00:00:00Z",
                "2027-01-01T00:00:00Z",
                "",
                "DNS Name=other.example",
            ),
        );
        let mut runner = FakeRunner::new(move |cmd| {
            assert_eq!(cmd.program, POWERSHELL_EXE);
            assert_eq!(cmd.args.last().map(String::as_str), Some(cert_list_script()));
            ok(&output)
        });
        let probes = discover_certs_with_runner(&mut runner).unwrap();
        assert_eq!(probes.len(), 2);
        assert_eq!(runner.calls.len(), 1);

        let mut runner = FakeRunner::new(|_| fail());
        let err = discover_certs_with_runner(&mut runner).unwrap_err();
        assert!(err.contains("not found"), "{err}");

        let mut runner = FakeRunner::new(|_| Err("spawn failed".into()));
        let err = discover_certs_with_runner(&mut runner).unwrap_err();
        assert!(err.contains("spawn failed"), "{err}");
    }

    #[test]
    fn auto_selection_only_fills_when_single_eligible_and_current_not_valid() {
        let valid = cert_probe(
            THUMB,
            "portal.example",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=portal.example",
        );
        let second = cert_probe(
            "6666666666666666666666666666666666666666",
            "portal.example",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=portal.example",
        );
        let other = cert_probe(
            OTHER_THUMB,
            "other.test",
            true,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "1.3.6.1.5.5.7.3.1",
            "DNS Name=other.test",
        );
        assert_eq!(
            auto_select_thumbprint(&[valid.clone(), second.clone()], "portal.example", NOW, ""),
            ""
        );
        assert_eq!(
            auto_select_thumbprint(
                &[valid.clone(), second.clone()],
                "portal.example",
                NOW,
                OTHER_THUMB
            ),
            OTHER_THUMB,
            "multiple eligible must not auto-pick over an invalid current value"
        );
        assert_eq!(
            auto_select_thumbprint(
                &[valid.clone(), second.clone()],
                "portal.example",
                NOW,
                &second.thumbprint
            ),
            second.thumbprint
        );
        assert_eq!(
            auto_select_thumbprint(&[valid.clone(), other.clone()], "portal.example", NOW, ""),
            THUMB
        );
        assert_eq!(
            auto_select_thumbprint(
                &[valid.clone(), other.clone()],
                "portal.example",
                NOW,
                OTHER_THUMB
            ),
            THUMB
        );
        assert_eq!(
            auto_select_thumbprint(&[valid.clone(), other.clone()], "other.test", NOW, THUMB),
            other.thumbprint
        );
        assert_eq!(
            auto_select_thumbprint(&[valid], "none.test", NOW, OTHER_THUMB),
            OTHER_THUMB
        );
    }

    #[test]
    fn preflight_reuses_existing_binding_rejects_conflicts_and_requires_cert() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let probe: &'static str = Box::leak(probe_output(THUMB).into_boxed_str());
        let cfg = iis_cfg("");
        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<proxy enabled=\"false\" />"),
            false,
            false,
            Some(THUMB),
            probe,
        );
        let pre = preflight_iis(&cfg, &mut runner, false, NOW).unwrap();
        assert!(pre.binding_reused);
        assert_eq!(pre.cert_thumbprint, THUMB);
        assert_eq!(pre.existing_binding_thumbprint.as_deref(), Some(THUMB));

        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<proxy enabled=\"false\" />"),
            false,
            false,
            None,
            probe,
        );
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("PUBLIC_URL") || err.contains("IIS_CERT_THUMBPRINT"), "{err}");
        assert!(err.contains("No changes were made."), "{err}");

        let cfg_other = iis_cfg(OTHER_THUMB);
        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<proxy enabled=\"false\" />"),
            false,
            false,
            Some(THUMB),
            probe,
        );
        let err = preflight_iis(&cfg_other, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("different from"), "{err}");
    }

    #[test]
    fn preflight_refuses_unowned_site_and_pool_but_allows_owned_site() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let probe: &'static str = Box::leak(probe_output(THUMB).into_boxed_str());
        let cfg = iis_cfg(THUMB);

        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<proxy enabled=\"false\" />"),
            true,
            false,
            None,
            probe,
        );
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("SQL Audit Platform") && err.contains("not owned"), "{err}");

        let mut runner = default_runner(
            "MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"\n",
            ok("<proxy enabled=\"false\" />"),
            true,
            true,
            None,
            probe,
        );
        let pre = preflight_iis(&cfg, &mut runner, true, NOW).unwrap();
        assert!(pre.site_exists);

        let mut runner = FakeRunner::new(move |cmd| {
            if cmd.program.ends_with("sc.exe") {
                return ok("STATE : 4 RUNNING");
            }
            if cmd.program.ends_with("powershell.exe") {
                return ok(probe);
            }
            let joined = cmd.args.join(" ");
            if joined == "list module" {
                return ok("MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"");
            }
            if joined.contains("-section:system.webServer/proxy") {
                return ok("<proxy enabled=\"false\" />");
            }
            if joined.contains("list apppool") && joined.contains("/name:") {
                return ok("APPPOOL \"SQL Audit Platform Pool\" (state:Started)");
            }
            if joined.contains("list site") && joined.contains("/name:") {
                return fail();
            }
            if joined == "list site" {
                return ok("SITE \"Default Web Site\"");
            }
            fail()
        });
        let err = preflight_iis(&cfg, &mut runner, false, NOW).unwrap_err();
        assert!(err.contains("SQL Audit Platform Pool") && err.contains("not owned"), "{err}");
    }

    #[test]
    fn preflight_stopped_w3svc_and_arr_parse() {
        let cfg = iis_cfg(THUMB);
        let probe: &'static str = Box::leak(probe_output(THUMB).into_boxed_str());
        let mut runner = FakeRunner::new(move |cmd| {
            if cmd.program.ends_with("sc.exe") {
                return ok("STATE : 1 STOPPED");
            }
            if cmd.program.ends_with("powershell.exe") {
                return ok(probe);
            }
            let joined = cmd.args.join(" ");
            if joined == "list module" {
                return ok("MODULE \"RewriteModule\"\nMODULE \"ApplicationRequestRouting\"");
            }
            if joined.contains("-section:system.webServer/proxy") {
                return ok("<system.webServer><proxy enabled=\"false\" preserveHostHeader=\"false\" reverseRewriteHostInResponseHeaders=\"true\" responseBufferLimit=\"262144\" /></system.webServer>");
            }
            if joined == "list site" {
                return ok("SITE \"Default Web Site\"");
            }
            fail()
        });
        let pre = preflight_iis(&cfg, &mut runner, false, NOW).unwrap();
        assert!(pre.w3svc_stopped);
        assert!(!pre.arr_previous.preserve_host_header);
        assert!(pre.arr_previous.reverse_rewrite_host_header);
        assert_eq!(pre.arr_previous.response_buffer_limit, "262144");
        let plan = plan_provision(&cfg, &pre);
        assert_eq!(plan.steps[0].effect, ProvisionEffect::StartW3svc);
    }

    #[test]
    fn appcmd_set_ssl_flags_uses_bindings_attribute_path_without_path_segment() {
        let cfg = iis_cfg(THUMB);
        let cmd = appcmd_set_ssl_flags_cmd(&cfg, "portal.example", 443);
        assert_eq!(cmd.program, APPCMD_EXE);
        assert_eq!(
            cmd.args,
            vec![
                "set".to_string(),
                "site".to_string(),
                "/site.name:SQL Audit Platform".to_string(),
                "/bindings.[protocol='https',bindingInformation='*:443:portal.example'].sslFlags:1"
                    .to_string(),
            ]
        );
        assert!(!cmd.args.iter().any(|a| a.contains("[path='/']")));
    }

    #[test]
    fn appcmd_auth_commands_commit_to_apphost_with_exact_args() {
        let cfg = iis_cfg(THUMB);
        let anon = appcmd_anonymous_auth_cmd(&cfg);
        assert_eq!(anon.program, APPCMD_EXE);
        assert_eq!(
            anon.args,
            vec![
                "set".to_string(),
                "config".to_string(),
                "SQL Audit Platform".to_string(),
                "-section:system.webServer/security/authentication/anonymousAuthentication"
                    .to_string(),
                "/enabled:true".to_string(),
                "/commit:apphost".to_string(),
            ]
        );
        let win = appcmd_windows_auth_cmd(&cfg);
        assert_eq!(win.program, APPCMD_EXE);
        assert_eq!(
            win.args,
            vec![
                "set".to_string(),
                "config".to_string(),
                "SQL Audit Platform".to_string(),
                "-section:system.webServer/security/authentication/windowsAuthentication"
                    .to_string(),
                "/enabled:false".to_string(),
                "/commit:apphost".to_string(),
            ]
        );
        // Step 33: site-level authentication sections inherit a locked
        // applicationHost section, so every site `set config` must commit there.
        let (_, pre, _) = preflight_success();
        let plan = plan_provision(&cfg, &pre);
        let site_configs: Vec<&ProvisionStep> = plan
            .steps
            .iter()
            .filter(|step| {
                step.command.program == APPCMD_EXE
                    && step.command.args.first().map(String::as_str) == Some("set")
                    && step.command.args.get(1).map(String::as_str) == Some("config")
                    && step.command.args.get(2).map(String::as_str) == Some("SQL Audit Platform")
            })
            .collect();
        assert_eq!(site_configs.len(), 2, "{site_configs:?}");
        for step in site_configs {
            assert_eq!(
                step.command.args.last().map(String::as_str),
                Some("/commit:apphost"),
                "{step:?}"
            );
        }
    }

    #[test]
    fn provision_plan_generates_safe_commands_and_web_config() {
        let cfg = iis_cfg(THUMB);
        let (_c, mut pre, _r) = preflight_success();
        pre.w3svc_stopped = true;
        let plan = plan_provision(&cfg, &pre);
        assert!(plan.web_config.contains(r#"<match url="(.*)" />"#), "{}", plan.web_config);
        assert!(plan.web_config.contains("http://127.0.0.1:8080/{R:1}"), "{}", plan.web_config);
        assert!(plan.web_config.contains("appendQueryString=\"true\""), "{}", plan.web_config);
        assert!(!plan.web_config.contains("PRIVATE KEY"));

        let joined: Vec<String> = plan
            .steps
            .iter()
            .map(|s| format!("{} {}", s.command.program, s.command.args.join(" ")))
            .collect();
        let all = joined.join("\n");
        assert!(all.contains("sc.exe start W3SVC"), "{all}");
        assert!(
            all.contains("set config -section:system.webServer/proxy /enabled:true /preserveHostHeader:true /reverseRewriteHostInResponseHeaders:false /responseBufferLimit:0"),
            "{all}"
        );
        assert!(all.contains("add apppool /name:SQL Audit Platform Pool /managedRuntimeVersion: /managedPipelineMode:Integrated"), "{all}");
        assert!(all.contains("add site /name:SQL Audit Platform /bindings:https/*:443:portal.example"), "{all}");
        assert!(all.contains("add site") && all.contains(r"C:\ProgramData\SQL Audit Platform\platform\iis-site"), "{all}");
        assert!(all.contains("set app /app.name:SQL Audit Platform/ /applicationPool:SQL Audit Platform Pool"), "{all}");
        assert!(all.contains(&format!("http add sslcert hostnameport=portal.example:443 certhash={THUMB} certstorename=MY appid={IIS_SSL_APP_ID}")), "{all}");
        assert!(all.contains("/bindings.[protocol='https',bindingInformation='*:443:portal.example'].sslFlags:1"), "{all}");
        assert!(!all.contains("[path='/']"), "{all}");
        assert!(
            all.contains("anonymousAuthentication /enabled:true /commit:apphost"),
            "{all}"
        );
        assert!(
            all.contains("windowsAuthentication /enabled:false /commit:apphost"),
            "{all}"
        );
        assert!(all.contains("icacls.exe") && all.contains("IIS_IUSRS:(OI)(CI)RX"), "{all}");
        assert_eq!(plan.arr_previous, Some(pre.arr_previous.clone()));
        assert!(plan.marker_contents.contains("SQL Audit Platform"));
        assert!(!all.contains(&format!("certhash={OTHER_THUMB}")));
    }

    #[test]
    fn provision_plan_updates_owned_site_and_skips_reused_binding_and_desired_arr() {
        let cfg = iis_cfg(THUMB);
        let mut pre = preflight_success().1;
        pre.site_exists = true;
        pre.pool_exists = true;
        pre.binding_reused = true;
        pre.arr_previous = ArrProxyState {
            enabled: true,
            preserve_host_header: true,
            reverse_rewrite_host_header: false,
            response_buffer_limit: "0".into(),
        };
        let plan = plan_provision(&cfg, &pre);
        let all = plan
            .steps
            .iter()
            .map(|s| format!("{} {}", s.command.program, s.command.args.join(" ")))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!all.contains("add site"), "{all}");
        assert!(!all.contains("add apppool"), "{all}");
        assert!(!all.contains("http add sslcert"), "{all}");
        assert!(!all.contains("-section:system.webServer/proxy"), "{all}");
        assert!(all.contains("set vdir"), "{all}");
        assert!(all.contains("set apppool"), "{all}");
        assert!(all.contains("set site"), "{all}");
        assert_eq!(plan.arr_previous, None);
    }

    #[test]
    fn rollback_removes_only_created_objects_and_restores_arr() {
        let cfg = iis_cfg(THUMB);
        let (_, pre, _) = preflight_success();
        let prev = ArrProxyState {
            enabled: false,
            preserve_host_header: true,
            reverse_rewrite_host_header: true,
            response_buffer_limit: "262144".into(),
        };
        let tracker = ProvisionTracker {
            site_created: true,
            pool_created: true,
            dir_created: true,
            sslcert_created: true,
            arr_previous: Some(prev.clone()),
        };
        let cmds = rollback_commands(&cfg, &pre, &tracker);
        let all = cmds
            .iter()
            .map(|c| format!("{} {}", c.program, c.args.join(" ")))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains("delete site /site.name:SQL Audit Platform"), "{all}");
        assert!(all.contains("delete apppool /app.name:SQL Audit Platform Pool"), "{all}");
        assert!(all.contains("http delete sslcert hostnameport=portal.example:443"), "{all}");
        assert!(all.contains("/enabled:false /preserveHostHeader:true /reverseRewriteHostInResponseHeaders:true /responseBufferLimit:262144"), "{all}");
        assert!(cmds.len() >= 4);

        let empty = rollback_commands(
            &cfg,
            &pre,
            &ProvisionTracker {
                site_created: false,
                pool_created: false,
                dir_created: false,
                sslcert_created: false,
                arr_previous: None,
            },
        );
        assert!(empty.is_empty(), "{empty:?}");
    }

    #[test]
    fn provision_rolls_back_created_objects_on_runtime_failure() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let root = std::env::temp_dir().join(format!(
            "sqlaudit-iis-rollback-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cfg = InstallConfig {
            data_dir: root.clone(),
            ..iis_cfg(THUMB)
        };
        let (_, mut pre, _) = preflight_success();
        pre.physical_path = cfg.iis_physical_path();
        pre.w3svc_stopped = false;
        let mut runner = FakeRunner::new(|cmd| {
            if cmd.program.ends_with("netsh.exe") && cmd.args.contains(&"add".to_string()) {
                return fail();
            }
            ok("")
        });
        let mut lines = Vec::new();
        let err = provision_iis_with_runner(
            &cfg,
            &pre,
            None,
            &mut runner,
            &mut |l| lines.push(l),
        )
        .unwrap_err();
        assert!(err.contains("IIS") || err.contains("certificate"), "{err}");
        let all = runner
            .calls
            .iter()
            .map(|c| format!("{} {}", c.program, c.args.join(" ")))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains("delete site"), "{all}");
        assert!(all.contains("delete apppool"), "{all}");
        assert!(!all.contains("http delete sslcert"), "{all}");
        assert!(!root.join(plan::IIS_SITE_DIR_NAME).exists());
        assert!(!lines.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn provision_success_verifies_binding_and_writes_managed_files() {
        let root = std::env::temp_dir().join(format!(
            "sqlaudit-iis-provision-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cfg = InstallConfig {
            data_dir: root.clone(),
            ..iis_cfg(THUMB)
        };
        let (_, mut pre, _) = preflight_success();
        pre.physical_path = cfg.iis_physical_path();
        pre.w3svc_stopped = false;
        let show = netsh_show(THUMB);
        let mut runner = FakeRunner::new(move |cmd| {
            if cmd.program.ends_with("netsh.exe") && cmd.args.contains(&"show".to_string()) {
                return ok(&show);
            }
            ok("")
        });
        let mut lines = Vec::new();
        let state = provision_iis_with_runner(
            &cfg,
            &pre,
            None,
            &mut runner,
            &mut |l| lines.push(l),
        )
        .unwrap();
        assert!(state.site_owned && state.pool_owned && state.dir_owned && state.sslcert_owned);
        assert_eq!(state.arr_previous, Some(pre.arr_previous.clone()));
        let site_dir = cfg.iis_physical_path();
        assert!(site_dir.join(IIS_OWNER_MARKER).is_file());
        assert!(std::fs::read_to_string(site_dir.join("web.config"))
            .unwrap()
            .contains("http://127.0.0.1:8080/{R:1}"));
        let all = runner
            .calls
            .iter()
            .map(|c| c.args.join(" "))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains("http show sslcert hostnameport=portal.example:443"), "{all}");
        assert!(lines.iter().any(|l| l.contains("web.config")), "{lines:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_state_round_trips_and_uninstall_restores_only_owned_objects() {
        let prev = ArrProxyState {
            enabled: false,
            preserve_host_header: true,
            reverse_rewrite_host_header: true,
            response_buffer_limit: "262144".into(),
        };
        let state = InstallState {
            portal_mode: PortalMode::Iis,
            iis: Some(IisOwnershipState {
                site_name: "SQL Audit Platform".into(),
                app_pool: "SQL Audit Platform Pool".into(),
                physical_path: PathBuf::from(r"C:\ProgramData\SQL Audit Platform\platform\iis-site"),
                host: "portal.example".into(),
                port: 443,
                cert_thumbprint: THUMB.into(),
                site_owned: true,
                pool_owned: true,
                dir_owned: true,
                sslcert_owned: true,
                arr_previous: Some(prev.clone()),
            }),
        };
        let text = render_install_state(&state);
        assert!(text.contains("portal_mode=iis"));
        assert!(text.contains("site_owned=1"));
        assert!(!text.contains("PRIVATE KEY"));
        assert_eq!(parse_install_state(&text), Some(state.clone()));
        assert_eq!(parse_install_state("bogus"), None);

        let plan = uninstall_plan(&state);
        let all = plan
            .steps
            .iter()
            .map(|s| format!("{} {}", s.command.program, s.command.args.join(" ")))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(all.contains("delete site /site.name:SQL Audit Platform"), "{all}");
        assert!(all.contains("delete apppool /app.name:SQL Audit Platform Pool"), "{all}");
        assert!(all.contains("http delete sslcert hostnameport=portal.example:443"), "{all}");
        assert!(all.contains("/enabled:false /preserveHostHeader:true /reverseRewriteHostInResponseHeaders:true /responseBufferLimit:262144"), "{all}");
        assert_eq!(plan.remove_dir, Some(PathBuf::from(r"C:\ProgramData\SQL Audit Platform\platform\iis-site")));
        assert_eq!(plan.firewall_rule.as_ref().map(|r| r.port), Some(443));

        let mut not_owned = state.clone();
        let iis = not_owned.iis.as_mut().unwrap();
        iis.site_owned = false;
        iis.pool_owned = false;
        iis.sslcert_owned = false;
        iis.dir_owned = false;
        iis.arr_previous = None;
        let plan = uninstall_plan(&not_owned);
        assert!(plan.steps.is_empty(), "{:?}", plan.steps);
        assert_eq!(plan.remove_dir, None);

        let local = InstallState {
            portal_mode: PortalMode::Local,
            iis: None,
        };
        assert_eq!(parse_install_state(&render_install_state(&local)), Some(local.clone()));
        assert!(uninstall_plan(&local).steps.is_empty());
        assert_eq!(plan::portal_firewall_rule(&iis_cfg(THUMB)).unwrap().port, 443);
    }

    #[test]
    fn self_signed_script_quotes_host_and_uses_required_options() {
        let script = create_self_signed_script("portal.example");
        assert!(script.contains("New-SelfSignedCertificate"), "{script}");
        assert!(script.contains("$dnsName = 'portal.example'"), "{script}");
        assert!(
            script.contains("$friendly = 'SQL Audit Platform portal.example'"),
            "{script}"
        );
        assert!(script.contains("'Cert:\\LocalMachine\\My'"), "{script}");
        assert!(script.contains("-Type SSLServerAuthentication"), "{script}");
        assert!(script.contains("-KeyExportPolicy Exportable"), "{script}");
        assert!(script.contains("-FriendlyName $friendly"), "{script}");
        assert!(script.contains("-NotAfter (Get-Date).AddYears(1)"), "{script}");
        assert!(script.contains("THUMBPRINT="), "{script}");
        assert!(!script.contains("PRIVATE KEY"), "{script}");
        let escaped = create_self_signed_script("bad'host");
        assert!(escaped.contains("$dnsName = 'bad''host'"), "{escaped}");
        assert!(
            escaped.contains("$friendly = 'SQL Audit Platform bad''host'"),
            "{escaped}"
        );
        assert!(!escaped.contains("$dnsName = 'bad'host'"), "{escaped}");
    }

    #[test]
    fn self_signed_command_is_hidden_and_parses_thumbprint_and_export_failure_is_warning() {
        let cmd = create_self_signed_cmd("portal.example");
        assert_eq!(cmd.program, POWERSHELL_EXE);
        assert_eq!(
            cmd.args[..4],
            ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"]
        );
        assert_eq!(cmd.args[4], "-WindowStyle");
        assert_eq!(cmd.args[5], "Hidden");
        assert_eq!(cmd.args[6], "-Command");
        assert_eq!(cmd.args.last(), Some(&create_self_signed_script("portal.example")));
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
        assert_eq!(
            parse_self_signed_thumbprint(&format!("noise\nTHUMBPRINT={THUMB}\n")),
            Some(THUMB.to_string())
        );
        assert_eq!(parse_self_signed_thumbprint("noise"), None);
        assert_eq!(parse_self_signed_thumbprint("THUMBPRINT=not-a-thumbprint"), None);

        let pem_path = PathBuf::from(r"C:\Data\portal-selfsigned.pem");
        let mut runner = FakeRunner::new(|cmd| {
            let script = cmd.args.last().map(String::as_str).unwrap_or("");
            if script.contains("New-SelfSignedCertificate") {
                ok(&format!("THUMBPRINT={THUMB}\n"))
            } else {
                fail()
            }
        });
        let created =
            create_self_signed_cert_with_runner("portal.example", &pem_path, &mut runner).unwrap();
        assert_eq!(created.thumbprint, THUMB);
        assert_eq!(created.pem_path, pem_path);
        let warning = created.export_warning.expect("export failure warning");
        assert!(warning.contains(r"C:\Data\portal-selfsigned.pem"), "{warning}");
        assert!(warning.contains("not found"), "{warning}");
        assert_eq!(runner.calls.len(), 2);
        let export_script = runner.calls[1].args.last().map(String::as_str).unwrap();
        assert!(export_script.contains("X509ContentType]::Cert"), "{export_script}");
        assert!(!export_script.contains("Pkcs12"), "{export_script}");
        assert!(!export_script.contains("PRIVATE KEY"), "{export_script}");
    }

    #[test]
    fn self_signed_export_script_quotes_thumbprint_and_path_and_never_exports_private_key() {
        let script = export_public_cert_script("AB'CD", Path::new(r"C:\tmp\o'brien\portal.pem"));
        assert!(script.contains("$thumb = 'AB''CD'"), "{script}");
        assert!(script.contains(r"$out = 'C:\tmp\o''brien\portal.pem'"), "{script}");
        assert!(script.contains("X509ContentType]::Cert"), "{script}");
        assert!(script.contains("-----BEGIN CERTIFICATE-----"), "{script}");
        assert!(!script.contains("Pkcs12"), "{script}");
        assert!(!script.contains("PRIVATE KEY"), "{script}");
        let cmd = export_public_cert_cmd(THUMB, Path::new(r"C:\Data\portal-selfsigned.pem"));
        assert_eq!(cmd.program, POWERSHELL_EXE);
        assert!(cmd.args.windows(2).any(|w| w == ["-WindowStyle", "Hidden"]), "{cmd:?}");
        assert!(cmd.args.last().unwrap().contains("X509ContentType]::Cert"));
        assert!(cmd.args.last().unwrap().contains(&format!("$thumb = '{THUMB}'")));
    }

    #[test]
    fn self_signed_runner_succeeds_rejects_invalid_host_and_reports_creation_failure() {
        let _locale = crate::test_locale(sql_audit_desktop::i18n::Lang::En);
        let pem_path = PathBuf::from(r"C:\Data\portal-selfsigned.pem");
        let mut runner = FakeRunner::new(|cmd| {
            let script = cmd.args.last().map(String::as_str).unwrap_or("");
            if script.contains("New-SelfSignedCertificate") {
                ok(&format!("THUMBPRINT={THUMB}\n"))
            } else {
                ok("EXPORTED=C:\\Data\\portal-selfsigned.pem\n")
            }
        });
        let created =
            create_self_signed_cert_with_runner("portal.example", &pem_path, &mut runner).unwrap();
        assert_eq!(created.thumbprint, THUMB);
        assert!(created.export_warning.is_none());
        assert_eq!(runner.calls.len(), 2);

        let mut runner = FakeRunner::new(|_| ok(&format!("THUMBPRINT={THUMB}\n")));
        let err = create_self_signed_cert_with_runner("bad host", &pem_path, &mut runner).unwrap_err();
        assert!(err.contains("PUBLIC_URL"), "{err}");
        assert!(runner.calls.is_empty());

        let mut runner = FakeRunner::new(|_| {
            Ok(CmdOutput {
                code: 5,
                stdout: String::new(),
                stderr: "Access denied".into(),
            })
        });
        let err = create_self_signed_cert_with_runner("portal.example", &pem_path, &mut runner).unwrap_err();
        assert!(err.contains("Access denied") && err.contains("administrator"), "{err}");
        assert_eq!(runner.calls.len(), 1);

        let mut runner = FakeRunner::new(|_| ok("no thumbprint here"));
        let err = create_self_signed_cert_with_runner("portal.example", &pem_path, &mut runner).unwrap_err();
        assert!(err.contains("thumbprint"), "{err}");
    }
}
