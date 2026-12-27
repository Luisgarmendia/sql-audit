//! Wizard window (GPUI, Deck dark palette).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    anchored, deferred, div, point, prelude::*, px, rgb, size, AnchoredPositionMode, AnyView, App,
    Bounds, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent, MouseButton, Render,
    ScrollHandle, SharedString, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_platform::application;

use sql_audit_desktop::i18n;

use crate::args::Args;
use crate::core::{self, InstallOutcome, Session};
use crate::filepicker;
use crate::log;
use crate::plan::{self, InstallConfig, InstallRole, UninstallConfig};
use crate::timezones::{self, TimezoneChoice, TimezoneSelector};
use crate::titlebar;

const BG: u32 = 0x050708;
const BG2: u32 = 0x080b0e;
const BG3: u32 = 0x0c1116;
const LINE: u32 = 0x1a222a;
const LINE2: u32 = 0x2a3540;
const TEXT: u32 = 0xdde3ea;
const MUTED: u32 = 0x9aa5b1;
const FAINT: u32 = 0x7d8895;
const ACCENT: u32 = 0x8cc4ff;
const SEL_BG: u32 = 0x0d1a25;
const OK: u32 = 0x7fcf9b;
const FAIL: u32 = 0xff7b72;
const WARN: u32 = 0xe8b866;

#[cfg(target_os = "windows")]
const MONO: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO: &str = "DejaVu Sans Mono";

const VISIBLE_LINES: usize = 15;

enum Initial {
    Install {
        config: InstallConfig,
        session: Option<Session>,
        fatal: Option<String>,
    },
    Uninstall {
        role: InstallRole,
        install_dir: PathBuf,
        data_dir: PathBuf,
    },
}

pub fn run_install(args: Args, prepared: Result<Session, String>) {
    let mut config = InstallConfig::from_args(&args);
    if !config.role_explicit {
        if let Some(role) = plan::read_recorded_role(&config.install_dir) {
            config.role = role;
        }
    }
    let (session, fatal) = match prepared {
        Ok(s) => (Some(s), None),
        Err(e) => (None, Some(e)),
    };
    run_wizard(Initial::Install {
        config,
        session,
        fatal,
    });
}

pub fn run_uninstall(args: Args) {
    let cfg = UninstallConfig::from_args(&args);
    run_wizard(Initial::Uninstall {
        role: cfg.role,
        install_dir: cfg.install_dir,
        data_dir: cfg.data_dir,
    });
}

fn run_wizard(initial: Initial) {
    let cleanup_dir = match &initial {
        Initial::Install { session, .. } => session.as_ref().map(|s| s.dir.clone()),
        Initial::Uninstall { .. } => None,
    };
    let mut initial = Some(initial);
    application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(860.0), px(700.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: titlebar::titlebar_options(i18n::t("platform_setup.ui.window_title")),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(640.0), px(480.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                let initial = initial.take().expect("window is created once");
                cx.new(|cx| Wizard::new(window, cx, initial))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    if let Some(dir) = cleanup_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Install,
    Uninstall,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Config,
    Install,
    ConfirmUninstall,
    Uninstalling,
    Done,
    Fatal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    RoleFull,
    RoleServer,
    RoleClient,
    PortalModeLocal,
    PortalModeDirect,
    PortalModeIis,
    Http,
    Grpc,
    InstallDir,
    DataDir,
    Advertise,
    ServerUrl,
    CaCert,
    PublicUrl,
    IisSiteName,
    IisCertThumbprint,
    TlsCert,
    TlsKey,
    TlsHosts,
    ClientCaCert,
    Timezone,
    Launch,
    DeleteData,
}

struct Form {
    role: InstallRole,
    role_explicit: bool,
    portal_mode: plan::PortalMode,
    portal_mode_explicit: bool,
    iis_site_name: String,
    iis_cert_thumbprint: String,
    http_addr: String,
    grpc_addr: String,
    install_dir: String,
    data_dir: String,
    advertise_addr: String,
    launch: bool,
    server_url: String,
    ca_cert: String,
    public_url: String,
    http_tls_cert: String,
    http_tls_key: String,
    http_tls_hosts: String,
    client_ca_cert: String,
    platform_timezone: String,
}

impl Form {
    fn from_config(cfg: &InstallConfig) -> Form {
        let mut form = Form {
            role: cfg.role,
            role_explicit: cfg.role_explicit,
            portal_mode: cfg.effective_portal_mode(),
            portal_mode_explicit: cfg.portal_mode_explicit,
            iis_site_name: cfg.iis_site_name.clone(),
            iis_cert_thumbprint: cfg.iis_cert_thumbprint.clone(),
            http_addr: cfg.http_addr.clone(),
            grpc_addr: cfg.grpc_addr.clone(),
            install_dir: cfg.install_dir.display().to_string(),
            data_dir: cfg.data_dir.display().to_string(),
            advertise_addr: cfg.advertise_addr.clone(),
            launch: cfg.launch,
            server_url: cfg.server_url.clone(),
            ca_cert: cfg.ca_cert.display().to_string(),
            public_url: cfg.public_url.clone(),
            http_tls_cert: cfg.http_tls_cert.display().to_string(),
            http_tls_key: cfg.http_tls_key.display().to_string(),
            http_tls_hosts: cfg.http_tls_hosts.clone(),
            client_ca_cert: cfg.client_ca_cert.display().to_string(),
            platform_timezone: cfg.platform_timezone.clone(),
        };
        form.sync_https_bind();
        form
    }

    /// Effective portal mode for the wizard fields.
    fn effective_mode(&self) -> plan::PortalMode {
        if self.role == InstallRole::Client {
            return plan::PortalMode::Local;
        }
        match self.portal_mode {
            plan::PortalMode::Local if !self.portal_mode_explicit => {
                let tls = !self.http_tls_cert.trim().is_empty()
                    && !self.http_tls_key.trim().is_empty();
                plan::derive_portal_mode(tls, &self.public_url)
            }
            other => other,
        }
    }

    fn select_portal_mode(&mut self, mode: plan::PortalMode) {
        self.portal_mode = mode;
        self.portal_mode_explicit = true;
        match mode {
            plan::PortalMode::Iis => {
                self.http_tls_cert.clear();
                self.http_tls_key.clear();
                self.client_ca_cert.clear();
                if matches!(
                    self.http_addr.trim(),
                    plan::DEFAULT_HTTP_ADDR | plan::DEFAULT_HTTPS_ADDR
                ) {
                    self.http_addr = plan::DEFAULT_HTTP_ADDR.to_string();
                }
            }
            plan::PortalMode::Direct => {
                if matches!(
                    self.http_addr.trim(),
                    plan::DEFAULT_HTTP_ADDR | plan::DEFAULT_HTTPS_ADDR
                ) {
                    self.http_addr = plan::DEFAULT_HTTPS_ADDR.to_string();
                }
            }
            plan::PortalMode::Local => {
                if self.http_addr.trim() == plan::DEFAULT_HTTPS_ADDR {
                    self.http_addr = plan::DEFAULT_HTTP_ADDR.to_string();
                }
            }
        }
    }

    /// Moves the untouched default HTTP bind to the default HTTPS bind when
    /// an HTTPS public URL or a TLS path is set; custom binds are kept.
    fn sync_https_bind(&mut self) {
        if self.effective_mode() == plan::PortalMode::Iis {
            return;
        }
        let requested = plan::https_requested(
            &self.public_url,
            &self.http_tls_cert,
            &self.http_tls_key,
        );
        self.http_addr = plan::auto_https_bind(&self.http_addr, requested);
    }

    fn validate(&self) -> Result<(), String> {
        match self.role {
            InstallRole::Client => {
                if self.server_url.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.server_url_required").to_string());
                }
                if self.install_dir.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.install_dir_required").to_string());
                }
            }
            InstallRole::Full | InstallRole::Server => {
                if self.http_addr.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.http_required").to_string());
                }
                if self.grpc_addr.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.grpc_required").to_string());
                }
                if self.install_dir.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.install_dir_required").to_string());
                }
                if self.data_dir.trim().is_empty() {
                    return Err(i18n::t("platform_setup.ui.data_dir_required").to_string());
                }
                let cert_set = !self.http_tls_cert.trim().is_empty();
                let key_set = !self.http_tls_key.trim().is_empty();
                if cert_set != key_set {
                    return Err(i18n::t("platform_setup.ui.tls_pair_required").to_string());
                }
            }
        }
        self.apply().validate()
    }

    fn apply(&self) -> InstallConfig {
        InstallConfig {
            role: self.role,
            role_explicit: self.role_explicit,
            portal_mode: self.portal_mode,
            portal_mode_explicit: self.portal_mode_explicit,
            iis_site_name: self.iis_site_name.trim().to_string(),
            iis_cert_thumbprint: self.iis_cert_thumbprint.trim().to_string(),
            http_addr: self.http_addr.trim().to_string(),
            grpc_addr: self.grpc_addr.trim().to_string(),
            install_dir: PathBuf::from(self.install_dir.trim()),
            data_dir: PathBuf::from(self.data_dir.trim()),
            advertise_addr: self.advertise_addr.trim().to_string(),
            launch: if self.role == InstallRole::Server {
                false
            } else {
                self.launch
            },
            server_url: self.server_url.trim().to_string(),
            ca_cert: PathBuf::from(self.ca_cert.trim()),
            public_url: self.public_url.trim().to_string(),
            http_tls_cert: PathBuf::from(self.http_tls_cert.trim()),
            http_tls_key: PathBuf::from(self.http_tls_key.trim()),
            http_tls_hosts: self.http_tls_hosts.trim().to_string(),
            client_ca_cert: PathBuf::from(self.client_ca_cert.trim()),
            platform_timezone: self.platform_timezone.trim().to_string(),
        }
    }

    fn text_mut(&mut self, item: Item) -> Option<&mut String> {
        match item {
            Item::Http => Some(&mut self.http_addr),
            Item::Grpc => Some(&mut self.grpc_addr),
            Item::InstallDir => Some(&mut self.install_dir),
            Item::DataDir => Some(&mut self.data_dir),
            Item::Advertise => Some(&mut self.advertise_addr),
            Item::ServerUrl => Some(&mut self.server_url),
            Item::CaCert => Some(&mut self.ca_cert),
            Item::PublicUrl => Some(&mut self.public_url),
            Item::IisSiteName => Some(&mut self.iis_site_name),
            Item::IisCertThumbprint => Some(&mut self.iis_cert_thumbprint),
            Item::TlsCert => Some(&mut self.http_tls_cert),
            Item::TlsKey => Some(&mut self.http_tls_key),
            Item::TlsHosts => Some(&mut self.http_tls_hosts),
            Item::ClientCaCert => Some(&mut self.client_ca_cert),
            _ => None,
        }
    }

    fn text(&self, item: Item) -> String {
        match item {
            Item::Http => self.http_addr.clone(),
            Item::Grpc => self.grpc_addr.clone(),
            Item::InstallDir => self.install_dir.clone(),
            Item::DataDir => self.data_dir.clone(),
            Item::Advertise => self.advertise_addr.clone(),
            Item::ServerUrl => self.server_url.clone(),
            Item::CaCert => self.ca_cert.clone(),
            Item::PublicUrl => self.public_url.clone(),
            Item::IisSiteName => self.iis_site_name.clone(),
            Item::IisCertThumbprint => self.iis_cert_thumbprint.clone(),
            Item::TlsCert => self.http_tls_cert.clone(),
            Item::TlsKey => self.http_tls_key.clone(),
            Item::TlsHosts => self.http_tls_hosts.clone(),
            Item::ClientCaCert => self.client_ca_cert.clone(),
            Item::Timezone => self.platform_timezone.clone(),
            _ => String::new(),
        }
    }

    fn items(&self) -> Vec<Item> {
        let mut items = vec![Item::RoleFull, Item::RoleServer, Item::RoleClient];
        match self.role {
            InstallRole::Client => {
                items.extend([Item::ServerUrl, Item::CaCert, Item::InstallDir, Item::Launch]);
            }
            InstallRole::Full | InstallRole::Server => {
                items.extend([
                    Item::PortalModeLocal,
                    Item::PortalModeDirect,
                    Item::PortalModeIis,
                    Item::Http,
                    Item::Grpc,
                    Item::InstallDir,
                    Item::DataDir,
                    Item::Advertise,
                    Item::PublicUrl,
                ]);
                match self.effective_mode() {
                    plan::PortalMode::Iis => {
                        items.extend([Item::IisSiteName, Item::IisCertThumbprint]);
                    }
                    plan::PortalMode::Local | plan::PortalMode::Direct => {
                        items.extend([
                            Item::TlsCert,
                            Item::TlsKey,
                            Item::TlsHosts,
                            Item::ClientCaCert,
                        ]);
                    }
                }
                items.push(Item::Timezone);
                if self.role == InstallRole::Full {
                    items.push(Item::Launch);
                }
            }
        }
        items
    }
}

enum Msg {
    Line(String),
    Outcome(InstallOutcome),
    Done(bool),
}

struct Wizard {
    mode: Mode,
    step: Step,
    focus_handle: FocusHandle,
    session: Option<Session>,
    form: Form,
    applied_config: InstallConfig,
    uninstall_role: InstallRole,
    uninstall_install_dir: PathBuf,
    uninstall_data_dir: PathBuf,
    delete_data: bool,
    focus: Item,
    timezone_selector: TimezoneSelector,
    timezone_scroll: ScrollHandle,
    error: Option<String>,
    lines: Vec<String>,
    running: bool,
    success: bool,
    outcome: Option<InstallOutcome>,
    confirm_close: bool,
    launched: bool,
}

impl Wizard {
    fn new(window: &mut Window, cx: &mut Context<Self>, initial: Initial) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        // Covers the title bar close button, Alt+F4 and the taskbar: confirm during a job.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |w, cx| {
                if w.running {
                    w.confirm_close = true;
                    cx.notify();
                    false
                } else {
                    true
                }
            })
            .unwrap_or(true)
        });
        match initial {
            Initial::Install {
                config,
                session,
                fatal,
            } => {
                let (step, error) = match fatal {
                    Some(e) => (Step::Fatal, Some(e)),
                    None => (Step::Welcome, None),
                };
                let form = Form::from_config(&config);
                Wizard {
                    mode: Mode::Install,
                    step,
                    focus_handle,
                    session,
                    form,
                    applied_config: config,
                    uninstall_role: InstallRole::Full,
                    uninstall_install_dir: PathBuf::new(),
                    uninstall_data_dir: PathBuf::new(),
                    delete_data: false,
                    focus: Item::Http,
                    timezone_selector: TimezoneSelector::new(),
                    timezone_scroll: ScrollHandle::new(),
                    error,
                    lines: Vec::new(),
                    running: false,
                    success: false,
                    outcome: None,
                    confirm_close: false,
                    launched: false,
                }
            }
            Initial::Uninstall {
                role,
                install_dir,
                data_dir,
            } => {
                let config = InstallConfig::default();
                let form = Form::from_config(&config);
                Wizard {
                    mode: Mode::Uninstall,
                    step: Step::ConfirmUninstall,
                    focus_handle,
                    session: None,
                    form,
                    applied_config: config,
                    uninstall_role: role,
                    uninstall_install_dir: install_dir,
                    uninstall_data_dir: data_dir,
                    delete_data: false,
                    focus: Item::DeleteData,
                    timezone_selector: TimezoneSelector::new(),
                    timezone_scroll: ScrollHandle::new(),
                    error: None,
                    lines: Vec::new(),
                    running: false,
                    success: false,
                    outcome: None,
                    confirm_close: false,
                    launched: false,
                }
            }
        }
    }

    fn can_next(&self) -> bool {
        match self.step {
            Step::Welcome | Step::Config | Step::ConfirmUninstall | Step::Done | Step::Fatal => {
                true
            }
            Step::Install | Step::Uninstalling => !self.running && self.success,
        }
    }

    fn can_back(&self) -> bool {
        match self.step {
            Step::Config => true,
            Step::Install | Step::Uninstalling => !self.running && !self.success,
            _ => false,
        }
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if !self.can_next() {
            return;
        }
        if self.step == Step::Config {
            self.timezone_selector.close();
        }
        match self.step {
            Step::Welcome => {
                self.step = Step::Config;
                self.error = None;
            }
            Step::Config => {
                if let Err(e) = self.form.validate() {
                    log::warn(i18n::t_fmt(
                        "platform_setup.ui.config_invalid",
                        &[("error", &e)],
                    ));
                    self.error = Some(e);
                } else {
                    let cfg = self.form.apply();
                    match core::resolve_install_config(&cfg) {
                        Ok(resolved) => {
                            self.error = None;
                            self.applied_config = resolved;
                            self.step = Step::Install;
                            self.start_install(cx);
                        }
                        Err(e) => {
                            log::warn(i18n::t_fmt(
                                "platform_setup.ui.config_invalid",
                                &[("error", &e)],
                            ));
                            self.error = Some(e);
                        }
                    }
                }
            }
            Step::ConfirmUninstall => {
                self.step = Step::Uninstalling;
                self.start_uninstall(cx);
            }
            Step::Install => {
                self.step = Step::Done;
                if self.applied_config.launch && !self.launched {
                    self.launched = true;
                    self.open_console(cx);
                }
            }
            Step::Uninstalling => self.step = Step::Done,
            Step::Done | Step::Fatal => cx.quit(),
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if !self.can_back() || self.running {
            return;
        }
        self.timezone_selector.close();
        self.step = match self.step {
            Step::Config => Step::Welcome,
            Step::Install => Step::Config,
            Step::Uninstalling => Step::ConfirmUninstall,
            _ => self.step,
        };
        self.lines.clear();
        self.success = false;
        self.error = None;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            cx.quit();
        }
    }

    fn open_console(&mut self, cx: &mut Context<Self>) {
        match core::launch_console(&self.applied_config.install_dir) {
            Ok(()) => {
                if self.error.as_deref().is_some_and(|e| {
                    e.starts_with("cannot launch") || e.contains("desktop console")
                }) {
                    self.error = None;
                }
            }
            Err(e) => {
                log::fail(i18n::t_fmt(
                    "platform_setup.ui.cannot_launch_console",
                    &[("error", &e)],
                ));
                self.error = Some(e);
            }
        }
        cx.notify();
    }

    fn start_install(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            let msg = i18n::t("platform_setup.ui.payload_unavailable").to_string();
            log::fail(&msg);
            self.error = Some(msg);
            return;
        };
        let cfg = self.applied_config.clone();
        self.lines.clear();
        self.running = true;
        self.success = false;
        self.outcome = None;
        self.error = None;
        let (tx, rx): (_, Receiver<Msg>) = mpsc::channel();
        std::thread::spawn(move || {
            log::info(i18n::t("platform_setup.ui.mode_wizard_install"));
            core::log_install_config(&cfg);
            let line_tx = tx.clone();
            let mut sink = |line: String| {
                log::append_raw(&line);
                let _ = line_tx.send(Msg::Line(line));
            };
            let result = core::install(&session, &cfg, &mut sink);
            match result {
                Ok(info) => {
                    let mut lines = Vec::new();
                    lines.push(i18n::t_fmt(
                        "platform_setup.ui.role_line",
                        &[("role", info.role.as_str())],
                    ));
                    match info.role {
                        InstallRole::Client => {
                            lines.push(i18n::t_fmt(
                                "platform_setup.ui.server_url_line",
                                &[("url", &info.console_url)],
                            ));
                            if let Some(path) = &info.client_config_path {
                                lines.push(i18n::t_fmt(
                                    "platform_setup.ui.client_config_line",
                                    &[("path", &path.display().to_string())],
                                ));
                            }
                        }
                        InstallRole::Full | InstallRole::Server => {
                            lines.push(i18n::t_fmt(
                                "platform_setup.ui.console_url_line",
                                &[("url", &info.console_url)],
                            ));
                            if let Some(token) = &info.token_path {
                                lines.push(i18n::t_fmt(
                                    "platform_setup.ui.admin_token_line",
                                    &[("path", &token.display().to_string())],
                                ));
                            }
                        }
                    }
                    lines.push(i18n::t("platform_setup.ui.result_success_line").to_string());
                    for line in lines {
                        log::append_raw(&line);
                        let _ = line_tx.send(Msg::Line(line));
                    }
                    if info.role != InstallRole::Client {
                        core::persist_platform_log(&cfg.data_dir);
                    }
                    let _ = tx.send(Msg::Outcome(info));
                    let _ = tx.send(Msg::Done(true));
                }
                Err(e) => {
                    let lines = [
                        i18n::t_fmt("platform_setup.ui.fail_line", &[("message", &e)]),
                        i18n::t("platform_setup.ui.result_failed_line").to_string(),
                    ];
                    for line in lines {
                        log::append_raw(&line);
                        let _ = line_tx.send(Msg::Line(line));
                    }
                    if cfg.role != InstallRole::Client {
                        core::persist_platform_log(&cfg.data_dir);
                    }
                    let _ = tx.send(Msg::Done(false));
                }
            }
        });
        self.pump(rx, cx);
    }

    fn start_uninstall(&mut self, cx: &mut Context<Self>) {
        let cfg = UninstallConfig {
            role: self.uninstall_role,
            install_dir: self.uninstall_install_dir.clone(),
            data_dir: self.uninstall_data_dir.clone(),
            keep_data: self.uninstall_role == InstallRole::Client || !self.delete_data,
        };
        self.lines.clear();
        self.running = true;
        self.success = false;
        self.error = None;
        let (tx, rx): (_, Receiver<Msg>) = mpsc::channel();
        std::thread::spawn(move || {
            log::info(i18n::t("platform_setup.ui.mode_wizard_uninstall"));
            core::log_uninstall_config(&cfg);
            let line_tx = tx.clone();
            let mut sink = |line: String| {
                log::append_raw(&line);
                let _ = line_tx.send(Msg::Line(line));
            };
            let result = core::uninstall(&cfg, &mut sink);
            match result {
                Ok(()) => {
                    let line = i18n::t("platform_setup.ui.result_success_line").to_string();
                    log::append_raw(&line);
                    let _ = line_tx.send(Msg::Line(line));
                    let _ = tx.send(Msg::Done(true));
                }
                Err(e) => {
                    let lines = [
                        i18n::t_fmt("platform_setup.ui.fail_line", &[("message", &e)]),
                        i18n::t("platform_setup.ui.result_failed_line").to_string(),
                    ];
                    for line in lines {
                        log::append_raw(&line);
                        let _ = line_tx.send(Msg::Line(line));
                    }
                    let _ = tx.send(Msg::Done(false));
                }
            }
        });
        self.pump(rx, cx);
    }

    fn pump(&mut self, rx: Receiver<Msg>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let mut finished = false;
            let mut batch = Vec::new();
            let mut outcome = None;
            let mut done = None;
            loop {
                match rx.try_recv() {
                    Ok(Msg::Line(l)) => batch.push(l),
                    Ok(Msg::Outcome(o)) => outcome = Some(o),
                    Ok(Msg::Done(ok)) => {
                        done = Some(ok);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        done = Some(false);
                        break;
                    }
                }
            }
            let alive = this.update(cx, |this, cx| {
                this.lines.extend(batch);
                if let Some(info) = outcome {
                    this.outcome = Some(info);
                }
                if let Some(ok) = done {
                    this.running = false;
                    this.success = ok;
                    finished = true;
                }
                cx.notify();
            });
            if alive.is_err() || finished {
                break;
            }
        })
        .detach();
    }

    fn option(
        &self,
        item: Item,
        label: &str,
        on: bool,
        cx: &mut Context<Self>,
        set: fn(&mut Wizard),
    ) -> Div {
        let mark = if on { "[x]" } else { "[ ]" };
        self.choice(format!("{mark} {label}"), on, self.focus == item)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_timezone();
                    this.focus = item;
                    set(this);
                    cx.notify();
                }),
            )
    }

    fn close_timezone(&mut self) {
        if self.timezone_selector.is_open() {
            self.timezone_selector.close();
        }
    }

    fn sync_https_after_edit(&mut self) {
        if matches!(self.focus, Item::PublicUrl | Item::TlsCert | Item::TlsKey) {
            self.form.sync_https_bind();
        }
    }

    fn browse_file(&mut self, item: Item, cx: &mut Context<Self>) {
        let title = i18n::t("platform_setup.ui.browse_dialog_title").to_string();
        let current = self.form.text(item);
        match filepicker::apply_pick(&current, filepicker::pick_file(&title)) {
            Ok(path) => {
                if let Some(field) = self.form.text_mut(item) {
                    *field = path;
                }
                self.form.sync_https_bind();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn choice(&self, label: String, on: bool, focused: bool) -> Div {
        div()
            .px(px(8.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { LINE }))
            .bg(rgb(if on { SEL_BG } else { BG }))
            .text_color(rgb(if on { TEXT } else { MUTED }))
            .child(label)
    }

    fn open_timezone(&mut self, cx: &mut Context<Self>) {
        if !self.timezone_selector.is_open() {
            self.timezone_selector.open(&self.form.platform_timezone);
            let highlight = self.timezone_selector.highlight();
            self.timezone_scroll.scroll_to_item(highlight);
        }
        cx.notify();
    }

    fn toggle_timezone(&mut self, cx: &mut Context<Self>) {
        if self.timezone_selector.is_open() {
            self.timezone_selector.close();
        } else {
            self.timezone_selector.open(&self.form.platform_timezone);
            let highlight = self.timezone_selector.highlight();
            self.timezone_scroll.scroll_to_item(highlight);
        }
        cx.notify();
    }

    fn select_timezone_choice(&mut self, choice: TimezoneChoice, cx: &mut Context<Self>) {
        timezones::apply_choice(&mut self.form.platform_timezone, choice);
        self.timezone_selector.close();
        self.error = None;
        cx.notify();
    }

    fn select_timezone_highlight(&mut self, cx: &mut Context<Self>) {
        if let Some(choice) = self.timezone_selector.select_highlight() {
            timezones::apply_choice(&mut self.form.platform_timezone, choice);
            self.error = None;
        }
        cx.notify();
    }

    fn timezone_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = mods.control || mods.platform;
        if primary || mods.alt {
            return true;
        }
        let reveal = |w: &mut Wizard| {
            let highlight = w.timezone_selector.highlight();
            w.timezone_scroll.scroll_to_item(highlight);
        };
        match key {
            "escape" => {
                self.timezone_selector.close();
                cx.notify();
            }
            "enter" => {
                if !event.is_held {
                    self.select_timezone_highlight(cx);
                }
            }
            "tab" => {
                self.timezone_selector.close();
                let items = self.form.items();
                let pos = items.iter().position(|i| *i == self.focus).unwrap_or(0);
                self.focus = if mods.shift {
                    items[(pos + items.len() - 1) % items.len()]
                } else {
                    items[(pos + 1) % items.len()]
                };
                self.error = None;
                cx.notify();
            }
            "down" | "up" => {
                let delta = if key == "down" { 1 } else { -1 };
                self.timezone_selector.move_highlight(delta);
                reveal(self);
                cx.notify();
            }
            "backspace" => {
                self.timezone_selector.backspace();
                reveal(self);
                cx.notify();
            }
            "space" => {
                self.timezone_selector.push_char(' ');
                reveal(self);
                cx.notify();
            }
            _ => match event.keystroke.key_char.as_deref() {
                Some(text) if !text.chars().any(char::is_control) => {
                    self.timezone_selector.push_str(text);
                    reveal(self);
                    cx.notify();
                }
                _ => return false,
            },
        }
        true
    }

    fn activate_toggle(&mut self) {
        match self.focus {
            Item::RoleFull => {
                self.form.role = InstallRole::Full;
                self.form.role_explicit = true;
            }
            Item::RoleServer => {
                self.form.role = InstallRole::Server;
                self.form.role_explicit = true;
            }
            Item::RoleClient => {
                self.form.role = InstallRole::Client;
                self.form.role_explicit = true;
            }
            Item::PortalModeLocal => self.form.select_portal_mode(plan::PortalMode::Local),
            Item::PortalModeDirect => self.form.select_portal_mode(plan::PortalMode::Direct),
            Item::PortalModeIis => self.form.select_portal_mode(plan::PortalMode::Iis),
            Item::Launch => self.form.launch = !self.form.launch,
            _ => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if self.step == Step::Config
            && self.timezone_selector.is_open()
            && self.timezone_key(event, cx)
        {
            return;
        }
        match key {
            "escape" if self.confirm_close => {
                self.confirm_close = false;
                return cx.notify();
            }
            "escape" => return self.cancel(cx),
            "enter" if !event.is_held => {
                if self.step == Step::Config && self.focus == Item::Timezone {
                    self.open_timezone(cx);
                    return;
                }
                return self.next(cx);
            }
            _ => {}
        }
        match self.step {
            Step::Config => {
                let items = self.form.items();
                let pos = items.iter().position(|i| *i == self.focus).unwrap_or(0);
                let primary = mods.control || mods.platform;
                if primary && key.eq_ignore_ascii_case("v") {
                    if let Some(text) = cx.read_from_clipboard().and_then(|t| t.text()) {
                        let line = text.lines().next().unwrap_or("").trim_end().to_string();
                        if let Some(field) = self.form.text_mut(self.focus) {
                            field.push_str(&line);
                        }
                        self.sync_https_after_edit();
                    }
                    cx.notify();
                    return;
                }
                if primary || mods.alt {
                    return;
                }
                match key {
                    "tab" if mods.shift => {
                        self.focus = items[(pos + items.len() - 1) % items.len()]
                    }
                    "tab" | "down" => self.focus = items[(pos + 1) % items.len()],
                    "up" => self.focus = items[(pos + items.len() - 1) % items.len()],
                    "backspace" => {
                        if let Some(f) = self.form.text_mut(self.focus) {
                            f.pop();
                        }
                        self.sync_https_after_edit();
                    }
                    "space" if self.focus == Item::Timezone => {
                        self.open_timezone(cx);
                    }
                    "space" if self.form.text_mut(self.focus).is_none() => {
                        self.activate_toggle();
                    }
                    _ => match event.keystroke.key_char.as_deref() {
                        Some(t) if !t.chars().any(char::is_control) => {
                            if let Some(f) = self.form.text_mut(self.focus) {
                                f.push_str(t);
                            } else if t == " " {
                                if self.focus == Item::Timezone {
                                    self.open_timezone(cx);
                                } else {
                                    self.activate_toggle();
                                }
                            }
                            self.sync_https_after_edit();
                        }
                        _ => return,
                    },
                }
                self.error = None;
                cx.notify();
            }
            Step::ConfirmUninstall if key == "space" || key == "tab" => {
                self.delete_data = !self.delete_data;
                cx.notify();
            }
            _ => {}
        }
    }

    // ---- rendering ----

    fn button(
        &self,
        label: &'static str,
        enabled: bool,
        primary: bool,
        cx: &mut Context<Self>,
        action: fn(&mut Wizard, &mut Context<Wizard>),
    ) -> Div {
        let mut b = div()
            .px(px(16.0))
            .py(px(6.0))
            .border_1()
            .border_color(rgb(if primary && enabled { ACCENT } else { LINE2 }))
            .text_color(rgb(if !enabled {
                FAINT
            } else if primary {
                ACCENT
            } else {
                TEXT
            }))
            .child(label);
        if enabled {
            b = b.hover(|s| s.bg(rgb(BG3))).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| action(this, cx)),
            );
        }
        b
    }

    fn text_field(&self, label: &'static str, item: Item, cx: &mut Context<Self>) -> Div {
        let focused = self.focus == item;
        let value = self.form.text(item);
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(self.field_label(label, item))
            .child(
                div()
                    .flex_1()
                    .px(px(8.0))
                    .py(px(3.0))
                    .border_1()
                    .border_color(rgb(if focused { ACCENT } else { LINE2 }))
                    .bg(rgb(if focused { SEL_BG } else { BG }))
                    .text_color(rgb(TEXT))
                    .child(format!("{value}{}", if focused { "▏" } else { "" }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_timezone();
                            this.focus = item;
                            cx.notify();
                        }),
                    ),
            );
        if is_file_item(item) {
            row = row.child(self.browse_button(item, cx));
        }
        row
    }

    fn field_label(&self, label: &'static str, item: Item) -> Div {
        let mut cell = div()
            .w(px(130.0))
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_color(rgb(MUTED))
            .child(div().flex_1().min_w_0().child(label));
        if let Some(key) = info_key(item) {
            cell = cell.child(
                div()
                    .id(SharedString::from(format!("info-{item:?}")))
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(rgb(LINE2))
                    .rounded_sm()
                    .text_size(px(9.0))
                    .text_color(rgb(FAINT))
                    .cursor_pointer()
                    .tooltip(info_tooltip(i18n::t(key).to_string()))
                    .child("i"),
            );
        }
        cell
    }

    fn browse_button(&self, item: Item, cx: &mut Context<Self>) -> Div {
        div()
            .flex_none()
            .px(px(10.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(LINE2))
            .text_color(rgb(TEXT))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(BG3)))
            .child(i18n::t("platform_setup.ui.browse"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_timezone();
                    this.focus = item;
                    this.browse_file(item, cx);
                }),
            )
    }

    fn timezone_field(&self, cx: &mut Context<Self>) -> Div {
        let focused = self.focus == Item::Timezone;
        let open = self.timezone_selector.is_open();
        let current = self.form.platform_timezone.trim().to_string();
        let display = if current.is_empty() {
            i18n::t("platform_setup.ui.timezone_keep_current").to_string()
        } else {
            current.clone()
        };
        let control = div()
            .id("platform-timezone-control")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .w_full()
            .px(px(8.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(if open || focused { ACCENT } else { LINE2 }))
            .bg(rgb(if open || focused { SEL_BG } else { BG }))
            .text_color(rgb(if current.is_empty() && !open { MUTED } else { TEXT }))
            .cursor_pointer()
            .child(div().flex_1().min_w_0().truncate().child(display))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(if open { ACCENT } else { FAINT }))
                    .child("▾"),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus = Item::Timezone;
                    this.toggle_timezone(cx);
                }),
            );
        let mut wrapper = div().relative().flex_1().min_w_0().child(control);
        if open {
            wrapper = wrapper.child(deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(0.0), px(26.0)))
                    .snap_to_window_with_margin(px(4.0))
                    .child(self.timezone_panel(cx)),
            ));
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(self.field_label(i18n::t("platform_setup.ui.platform_timezone"), Item::Timezone))
            .child(wrapper)
    }

    fn timezone_panel(&self, cx: &mut Context<Self>) -> Div {
        let query = self.timezone_selector.query().to_string();
        let search = if query.is_empty() {
            i18n::t("platform_setup.ui.timezone_filter_placeholder").to_string()
        } else {
            format!("{query}▏")
        };
        let current = self.form.platform_timezone.trim().to_string();
        let highlight = self.timezone_selector.highlight();
        let choices = self.timezone_selector.choices();
        let mut list = div()
            .id("timezone-options")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_h(px(220.0))
            .overflow_y_scroll()
            .track_scroll(&self.timezone_scroll);
        if choices.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_color(rgb(MUTED))
                    .child(i18n::t("platform_setup.ui.timezone_no_matches").to_string()),
            );
        }
        for (index, choice) in choices.into_iter().enumerate() {
            let selected = match &choice {
                TimezoneChoice::KeepCurrent => current.is_empty(),
                TimezoneChoice::Zone(zone) => current == *zone,
            };
            let label = match &choice {
                TimezoneChoice::KeepCurrent => {
                    i18n::t("platform_setup.ui.timezone_keep_current").to_string()
                }
                TimezoneChoice::Zone(zone) => (*zone).to_string(),
            };
            let choice_for_click = choice;
            let mut row = div()
                .id(SharedString::from(format!("timezone-option-{index}")))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(4.0))
                .cursor_pointer()
                .text_color(rgb(if selected { TEXT } else { MUTED }))
                .child(div().flex_1().min_w_0().truncate().child(label));
            if selected {
                row = row.child(
                    div()
                        .flex_none()
                        .text_color(rgb(ACCENT))
                        .child("✓"),
                );
            }
            row = if index == highlight {
                row.bg(rgb(SEL_BG))
                    .border_l_2()
                    .border_color(rgb(ACCENT))
            } else if selected {
                row.bg(rgb(BG3))
            } else {
                row.hover(|style| style.bg(rgb(BG3)))
            };
            list = list.child(row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.focus = Item::Timezone;
                    this.select_timezone_choice(choice_for_click.clone(), cx);
                }),
            ));
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .w(px(340.0))
            .max_h(px(260.0))
            .border_1()
            .border_color(rgb(LINE2))
            .bg(rgb(BG2))
            .occlude();
        panel = panel.child(
            div()
                .flex_none()
                .px(px(8.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(rgb(LINE))
                .bg(rgb(BG3))
                .text_color(rgb(if query.is_empty() { FAINT } else { TEXT }))
                .child(search),
        );
        panel.child(list)
    }

    fn row(&self, label: &'static str, content: Div) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(130.0)).text_color(rgb(MUTED)).child(label))
            .child(content.flex().flex_row().gap(px(6.0)))
    }

    fn render_welcome(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading(i18n::t("platform_setup.ui.welcome_heading")))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(i18n::t("platform_setup.ui.welcome_text")),
            )
            .child(kv(
                i18n::t("platform_setup.ui.service"),
                plan::SERVICE_NAME.to_string(),
            ))
            .child(kv(
                i18n::t("platform_setup.ui.http_address"),
                plan::DEFAULT_HTTP_ADDR.to_string(),
            ))
            .child(kv(
                i18n::t("platform_setup.ui.grpc_address"),
                plan::DEFAULT_GRPC_ADDR.to_string(),
            ))
            .child(
                div()
                    .text_color(rgb(FAINT))
                    .child(i18n::t("platform_setup.ui.press_next_host")),
            )
    }

    fn render_config(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.form;
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(heading(i18n::t("platform_setup.ui.config_heading")))
            .child(self.row(
                i18n::t("platform_setup.ui.role"),
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .child(self.option(
                        Item::RoleFull,
                        i18n::t("platform_setup.ui.role_full"),
                        f.role == InstallRole::Full,
                        cx,
                        set_role_full,
                    ))
                    .child(self.option(
                        Item::RoleServer,
                        i18n::t("platform_setup.ui.role_server"),
                        f.role == InstallRole::Server,
                        cx,
                        set_role_server,
                    ))
                    .child(self.option(
                        Item::RoleClient,
                        i18n::t("platform_setup.ui.role_client"),
                        f.role == InstallRole::Client,
                        cx,
                        set_role_client,
                    )),
            ));
        if f.role != InstallRole::Client {
            let mode = f.effective_mode();
            col = col.child(self.row(
                i18n::t("platform_setup.ui.portal_mode"),
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .child(self.option(
                        Item::PortalModeLocal,
                        i18n::t("platform_setup.ui.portal_mode_local"),
                        mode == plan::PortalMode::Local,
                        cx,
                        set_portal_mode_local,
                    ))
                    .child(self.option(
                        Item::PortalModeDirect,
                        i18n::t("platform_setup.ui.portal_mode_direct"),
                        mode == plan::PortalMode::Direct,
                        cx,
                        set_portal_mode_direct,
                    ))
                    .child(self.option(
                        Item::PortalModeIis,
                        i18n::t("platform_setup.ui.portal_mode_iis"),
                        mode == plan::PortalMode::Iis,
                        cx,
                        set_portal_mode_iis,
                    )),
            ));
        }
        match f.role {
            InstallRole::Client => {
                col = col
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.server_url"),
                        Item::ServerUrl,
                        cx,
                    ))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(i18n::t("platform_setup.ui.server_url_hint")),
                    )
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.ca_cert"),
                        Item::CaCert,
                        cx,
                    ))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(i18n::t("platform_setup.ui.ca_cert_hint")),
                    )
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.install_dir"),
                        Item::InstallDir,
                        cx,
                    ))
                    .child(self.row(
                        i18n::t("platform_setup.ui.console"),
                        div().child(self.option(
                            Item::Launch,
                            i18n::t("platform_setup.ui.open_console_when_finished"),
                            f.launch,
                            cx,
                            |w| w.form.launch = !w.form.launch,
                        )),
                    ));
            }
            InstallRole::Full | InstallRole::Server => {
                col = col
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.http_address"),
                        Item::Http,
                        cx,
                    ))
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.grpc_address"),
                        Item::Grpc,
                        cx,
                    ))
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.install_dir"),
                        Item::InstallDir,
                        cx,
                    ))
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.data_dir"),
                        Item::DataDir,
                        cx,
                    ))
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.advertise_url"),
                        Item::Advertise,
                        cx,
                    ))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(i18n::t("platform_setup.ui.advertise_hint")),
                    )
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.public_url"),
                        Item::PublicUrl,
                        cx,
                    ))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(i18n::t("platform_setup.ui.public_url_hint")),
                    );
                if f.effective_mode() == plan::PortalMode::Iis {
                    col = col
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.iis_site_name"),
                            Item::IisSiteName,
                            cx,
                        ))
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.iis_cert_thumbprint"),
                            Item::IisCertThumbprint,
                            cx,
                        ))
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t("platform_setup.ui.iis_cert_note")),
                        )
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t("platform_setup.ui.iis_preflight_note")),
                        );
                } else {
                    col = col
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.http_tls_cert"),
                            Item::TlsCert,
                            cx,
                        ))
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.http_tls_key"),
                            Item::TlsKey,
                            cx,
                        ))
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t("platform_setup.ui.tls_hint")),
                        )
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.http_hosts"),
                            Item::TlsHosts,
                            cx,
                        ))
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.client_ca_cert"),
                            Item::ClientCaCert,
                            cx,
                        ));
                }
                col = col
                    .child(self.timezone_field(cx))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(i18n::t("platform_setup.ui.platform_timezone_hint")),
                    );
                if f.role == InstallRole::Full {
                    col = col.child(self.row(
                        i18n::t("platform_setup.ui.console"),
                        div().child(self.option(
                            Item::Launch,
                            i18n::t("platform_setup.ui.open_console_when_finished"),
                            f.launch,
                            cx,
                            |w| w.form.launch = !w.form.launch,
                        )),
                    ));
                }
            }
        }
        col
    }

    fn render_output(&self) -> Div {
        let start = self.lines.len().saturating_sub(VISIBLE_LINES);
        let mut out = div()
            .flex()
            .flex_col()
            .p(px(10.0))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(BG2))
            .h(px(330.0))
            .overflow_hidden();
        for line in &self.lines[start..] {
            let color = if line.contains("[OK]") {
                OK
            } else if line.contains("[FAIL]") {
                FAIL
            } else if line.contains("[WARN]") {
                WARN
            } else {
                MUTED
            };
            out = out.child(div().text_color(rgb(color)).child(line.clone()));
        }
        out
    }

    fn log_row(&self, cx: &mut Context<Self>) -> Div {
        self.row(
            i18n::t("platform_setup.ui.log_file"),
            div()
                .child(
                    div()
                        .text_color(rgb(TEXT))
                        .child(log::display_log_path().display().to_string()),
                )
                .child(self.button(
                    i18n::t("platform_setup.ui.open_log"),
                    true,
                    false,
                    cx,
                    open_log_action,
                )),
        )
    }

    fn render_job(
        &self,
        title: &str,
        ok_text: &str,
        fail_text: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let (text, color) = if self.running {
            (i18n::t("platform_setup.ui.running"), MUTED)
        } else if self.success {
            (ok_text, OK)
        } else {
            (fail_text, FAIL)
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading(title))
            .child(self.render_output())
            .child(div().text_color(rgb(color)).child(text.to_string()));
        if !self.running && !self.success {
            col = col.child(self.log_row(cx));
        }
        col
    }

    fn render_done_install(&self, cx: &mut Context<Self>) -> Div {
        let role = self
            .outcome
            .as_ref()
            .map(|info| info.role)
            .unwrap_or(self.applied_config.role);
        let console_url = self
            .outcome
            .as_ref()
            .map(|info| info.console_url.clone())
            .unwrap_or_else(|| match role {
                InstallRole::Client => {
                    plan::normalize_server_url(&self.applied_config.server_url)
                }
                InstallRole::Full | InstallRole::Server => self.applied_config.portal_url(),
            });
        let token_path = self
            .outcome
            .as_ref()
            .and_then(|info| info.token_path.clone())
            .map(|p| p.display().to_string())
            .or_else(|| {
                (role == InstallRole::Server)
                    .then(|| self.applied_config.data_dir.join(plan::ADMIN_TOKEN_NAME).display().to_string())
            })
            .or_else(|| {
                (role == InstallRole::Full)
                    .then(|| r"%APPDATA%\SQL Audit Platform\admin.token".to_string())
            });
        let upgraded = self.outcome.as_ref().is_some_and(|info| info.upgraded);
        let done_text = match (upgraded, role) {
            (true, InstallRole::Client) => i18n::t("platform_setup.ui.done_upgraded_client_text"),
            (true, InstallRole::Server) => i18n::t("platform_setup.ui.done_upgraded_server_text"),
            (true, InstallRole::Full) => i18n::t("platform_setup.ui.done_upgraded_text"),
            (false, InstallRole::Client) => i18n::t("platform_setup.ui.done_installed_client_text"),
            (false, InstallRole::Server) => i18n::t("platform_setup.ui.done_installed_server_text"),
            (false, InstallRole::Full) => i18n::t("platform_setup.ui.done_installed_text"),
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading(i18n::t("platform_setup.ui.done_heading")))
            .child(div().text_color(rgb(OK)).child(done_text))
            .child(kv(
                i18n::t("platform_setup.ui.role"),
                role_label(role).to_string(),
            ));
        if upgraded {
            col = col.child(kv(
                i18n::t("platform_setup.ui.upgrade"),
                i18n::t("platform_setup.ui.existing_upgraded").to_string(),
            ));
        }
        if role != InstallRole::Client {
            col = col.child(kv(
                i18n::t("platform_setup.ui.service"),
                plan::SERVICE_NAME.to_string(),
            ));
        }
        col = col.child(kv(
            i18n::t("platform_setup.ui.installed_to"),
            self.applied_config.install_dir.display().to_string(),
        ));
        if role == InstallRole::Client {
            col = col.child(kv(
                i18n::t("platform_setup.ui.server_url"),
                console_url,
            ));
        } else {
            col = col.child(kv(i18n::t("platform_setup.ui.console_url"), console_url));
            if let Some(token) = token_path {
                col = col.child(kv(i18n::t("platform_setup.ui.admin_token"), token));
            }
        }
        col = col.child(self.log_row(cx));
        if role != InstallRole::Server {
            col = col.child(self.button(
                i18n::t("platform_setup.ui.launch_console"),
                true,
                false,
                cx,
                |w, cx| w.open_console(cx),
            ));
        }
        col.child(
            div()
                .text_color(rgb(MUTED))
                .child(i18n::t("platform_setup.ui.uninstall_hint")),
        )
    }

    fn render_confirm_uninstall(&self, cx: &mut Context<Self>) -> Div {
        let body_text = match self.uninstall_role {
            InstallRole::Full => i18n::t("platform_setup.ui.confirm_uninstall_text"),
            InstallRole::Server => i18n::t("platform_setup.ui.confirm_uninstall_text_server"),
            InstallRole::Client => i18n::t("platform_setup.ui.confirm_uninstall_text_client"),
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading(i18n::t(
                "platform_setup.ui.confirm_uninstall_heading",
            )))
            .child(div().text_color(rgb(MUTED)).child(body_text))
            .child(kv(
                i18n::t("platform_setup.ui.role"),
                role_label(self.uninstall_role).to_string(),
            ))
            .child(kv(
                i18n::t("platform_setup.ui.install_dir"),
                self.uninstall_install_dir.display().to_string(),
            ))
            .child(kv(
                i18n::t("platform_setup.ui.data_dir"),
                self.uninstall_data_dir.display().to_string(),
            ));
        if self.uninstall_role == InstallRole::Client {
            col = col.child(
                div()
                    .text_color(rgb(FAINT))
                    .child(i18n::t("platform_setup.ui.client_data_untouched")),
            );
        } else {
            col = col.child(self.option(
                Item::DeleteData,
                i18n::t("platform_setup.ui.delete_data_option"),
                self.delete_data,
                cx,
                |w| w.delete_data = !w.delete_data,
            ));
            if self.delete_data {
                col = col.child(
                    div()
                        .text_color(rgb(WARN))
                        .child(i18n::t("platform_setup.ui.delete_data_warning")),
                );
            }
        }
        col
    }

    fn render_done_uninstall(&self, cx: &mut Context<Self>) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading(i18n::t("platform_setup.ui.done_heading")))
            .child(
                div()
                    .text_color(rgb(OK))
                    .child(i18n::t("platform_setup.ui.uninstalled_text")),
            )
            .child(kv(
                i18n::t("platform_setup.ui.install_dir"),
                self.uninstall_install_dir.display().to_string(),
            ));
        let data_dir = self.uninstall_data_dir.display().to_string();
        let data_value = if self.delete_data {
            i18n::t_fmt("platform_setup.ui.removed_suffix", &[("path", &data_dir)])
        } else {
            i18n::t_fmt("platform_setup.ui.kept_suffix", &[("path", &data_dir)])
        };
        col = col.child(kv(i18n::t("platform_setup.ui.data_dir"), data_value));
        col.child(self.log_row(cx))
    }
}

struct InfoTip(SharedString);

impl Render for InfoTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(rgb(BG3))
            .border_1()
            .border_color(rgb(LINE2))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .text_size(px(11.0))
            .child(self.0.clone())
    }
}

fn info_tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| {
        let text = SharedString::from(text.clone());
        cx.new(|_| InfoTip(text)).into()
    }
}

fn is_file_item(item: Item) -> bool {
    matches!(
        item,
        Item::CaCert | Item::TlsCert | Item::TlsKey | Item::ClientCaCert
    )
}

fn info_key(item: Item) -> Option<&'static str> {
    match item {
        Item::ServerUrl => Some("platform_setup.ui.server_url_info"),
        Item::CaCert => Some("platform_setup.ui.ca_cert_info"),
        Item::Http => Some("platform_setup.ui.http_address_info"),
        Item::Grpc => Some("platform_setup.ui.grpc_address_info"),
        Item::InstallDir => Some("platform_setup.ui.install_dir_info"),
        Item::DataDir => Some("platform_setup.ui.data_dir_info"),
        Item::Advertise => Some("platform_setup.ui.advertise_info"),
        Item::PublicUrl => Some("platform_setup.ui.public_url_info"),
        Item::IisSiteName => Some("platform_setup.ui.iis_site_name_info"),
        Item::IisCertThumbprint => Some("platform_setup.ui.iis_cert_thumbprint_info"),
        Item::PortalModeLocal => Some("platform_setup.ui.portal_mode_local_info"),
        Item::PortalModeDirect => Some("platform_setup.ui.portal_mode_direct_info"),
        Item::PortalModeIis => Some("platform_setup.ui.portal_mode_iis_info"),
        Item::TlsCert => Some("platform_setup.ui.tls_cert_info"),
        Item::TlsKey => Some("platform_setup.ui.tls_key_info"),
        Item::TlsHosts => Some("platform_setup.ui.tls_hosts_info"),
        Item::ClientCaCert => Some("platform_setup.ui.client_ca_cert_info"),
        Item::Timezone => Some("platform_setup.ui.timezone_info"),
        _ => None,
    }
}

fn role_label(role: InstallRole) -> &'static str {
    match role {
        InstallRole::Full => i18n::t("platform_setup.ui.role_full"),
        InstallRole::Server => i18n::t("platform_setup.ui.role_server"),
        InstallRole::Client => i18n::t("platform_setup.ui.role_client"),
    }
}

fn set_role_full(w: &mut Wizard) {
    w.form.role = InstallRole::Full;
    w.form.role_explicit = true;
}

fn set_role_server(w: &mut Wizard) {
    w.form.role = InstallRole::Server;
    w.form.role_explicit = true;
}

fn set_role_client(w: &mut Wizard) {
    w.form.role = InstallRole::Client;
    w.form.role_explicit = true;
}

fn set_portal_mode_local(w: &mut Wizard) {
    w.form.select_portal_mode(plan::PortalMode::Local);
}

fn set_portal_mode_direct(w: &mut Wizard) {
    w.form.select_portal_mode(plan::PortalMode::Direct);
}

fn set_portal_mode_iis(w: &mut Wizard) {
    w.form.select_portal_mode(plan::PortalMode::Iis);
}

fn open_log_action(_w: &mut Wizard, _cx: &mut Context<Wizard>) {
    let _ = log::open_log();
}

fn heading(text: &str) -> Div {
    div()
        .text_size(px(16.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(ACCENT))
        .child(text.to_string())
}

fn kv(key: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .child(div().w(px(130.0)).text_color(rgb(FAINT)).child(key))
        .child(div().text_color(rgb(TEXT)).child(value))
}

impl Render for Wizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = titlebar::titlebar(
            i18n::t("platform_setup.ui.titlebar"),
            false,
            window,
            |window, _| window.remove_window(),
        );
        let confirm_text = match self.mode {
            Mode::Install => i18n::t("platform_setup.ui.confirm_close_install"),
            Mode::Uninstall => i18n::t("platform_setup.ui.confirm_close_uninstall"),
        };
        let confirm = self.confirm_close.then(|| {
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(24.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(rgb(LINE))
                .bg(rgb(BG3))
                .child(div().flex_1().text_color(rgb(WARN)).child(confirm_text))
                .child(self.button(
                    i18n::t("platform_setup.ui.keep_running"),
                    true,
                    true,
                    cx,
                    |w, cx| {
                        w.confirm_close = false;
                        cx.notify();
                    },
                ))
                .child(self.button(
                    i18n::t("platform_setup.ui.close_anyway"),
                    true,
                    false,
                    cx,
                    |_, cx| cx.quit(),
                ))
        });
        let body =
            match self.step {
                Step::Welcome => self.render_welcome(),
                Step::Config => self.render_config(cx),
                Step::Install => self.render_job(
                    i18n::t("platform_setup.ui.install_title"),
                    i18n::t("platform_setup.ui.install_ok"),
                    i18n::t("platform_setup.ui.install_fail"),
                    cx,
                ),
                Step::ConfirmUninstall => self.render_confirm_uninstall(cx),
                Step::Uninstalling => self.render_job(
                    i18n::t("platform_setup.ui.uninstall_title"),
                    i18n::t("platform_setup.ui.uninstall_ok"),
                    i18n::t("platform_setup.ui.uninstall_fail"),
                    cx,
                ),
                Step::Done => match self.mode {
                    Mode::Install => self.render_done_install(cx),
                    Mode::Uninstall => self.render_done_uninstall(cx),
                },
                Step::Fatal => div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(heading(i18n::t("platform_setup.ui.fatal_title")))
                    .child(div().text_color(rgb(FAIL)).child(
                        self.error.clone().unwrap_or_else(|| {
                            i18n::t("platform_setup.ui.setup_failed").to_string()
                        }),
                    ))
                    .child(self.log_row(cx)),
            };
        let fatal = self.step == Step::Fatal;
        let last = matches!(self.step, Step::Done | Step::Fatal);
        let mut footer = div()
            .flex()
            .flex_row()
            .justify_end()
            .gap(px(8.0))
            .p(px(12.0))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(BG2));
        if !fatal && self.step != Step::Done {
            footer = footer
                .child(self.button(
                    i18n::t("platform_setup.ui.cancel"),
                    !self.running,
                    false,
                    cx,
                    |w, cx| w.cancel(cx),
                ))
                .child(self.button(
                    i18n::t("platform_setup.ui.back"),
                    self.can_back() && !self.running,
                    false,
                    cx,
                    |w, cx| w.back(cx),
                ));
        }
        let primary_label: &'static str = if last {
            i18n::t("platform_setup.ui.close")
        } else if self.step == Step::ConfirmUninstall {
            i18n::t("platform_setup.ui.uninstall")
        } else {
            i18n::t("platform_setup.ui.next")
        };
        footer =
            footer.child(self.button(primary_label, self.can_next(), true, cx, |w, cx| w.next(cx)));
        // Fixed header (title bar) and footer; only this body scrolls.
        let scroll_body = div()
            .id("body-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(8.0))
            .p(px(24.0))
            .child(body);
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(scroll_body);
        // Validation errors stay visible above the footer, outside the scroll area.
        if let (Some(e), false) = (&self.error, fatal) {
            main = main.child(
                div()
                    .flex_none()
                    .px(px(24.0))
                    .pb(px(8.0))
                    .text_color(rgb(FAIL))
                    .child(e.clone()),
            );
        }
        let footer = footer.flex_none();
        let root = div()
            .id("root")
            .key_context("sql-audit-platform-setup")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(bar)
            .children(confirm)
            .child(main)
            .child(footer);
        titlebar::frame(window, root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sql_audit_desktop::i18n::Lang;

    fn empty_form() -> Form {
        Form {
            role: InstallRole::Full,
            role_explicit: false,
            portal_mode: plan::PortalMode::Local,
            portal_mode_explicit: false,
            iis_site_name: plan::DEFAULT_IIS_SITE_NAME.to_string(),
            iis_cert_thumbprint: String::new(),
            http_addr: String::new(),
            grpc_addr: String::new(),
            install_dir: String::new(),
            data_dir: String::new(),
            advertise_addr: String::new(),
            launch: false,
            server_url: String::new(),
            ca_cert: String::new(),
            public_url: String::new(),
            http_tls_cert: String::new(),
            http_tls_key: String::new(),
            http_tls_hosts: String::new(),
            client_ca_cert: String::new(),
            platform_timezone: String::new(),
        }
    }

    #[test]
    fn client_form_shows_only_client_fields_and_requires_server_url() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = Form::from_config(&InstallConfig::default());
        form.role = InstallRole::Client;
        form.role_explicit = true;
        assert_eq!(form.validate().unwrap_err(), "Server URL is required");
        form.server_url = "https://ctl.example:9443".into();
        assert_eq!(form.validate(), Ok(()));
        let items = form.items();
        assert!(items.contains(&Item::ServerUrl));
        assert!(items.contains(&Item::CaCert));
        assert!(items.contains(&Item::InstallDir));
        assert!(items.contains(&Item::Launch));
        assert!(!items.contains(&Item::Http));
        assert!(!items.contains(&Item::DataDir));
        assert!(!items.contains(&Item::PublicUrl));
        let cfg = form.apply();
        assert_eq!(cfg.role, InstallRole::Client);
        assert_eq!(cfg.server_url, "https://ctl.example:9443");
    }

    #[test]
    fn server_form_hides_launch_and_full_shows_portal_fields() {
        let mut form = Form::from_config(&InstallConfig::default());
        form.role = InstallRole::Server;
        let server_items = form.items();
        assert!(server_items.contains(&Item::PublicUrl));
        assert!(server_items.contains(&Item::TlsCert));
        assert!(server_items.contains(&Item::TlsKey));
        assert!(server_items.contains(&Item::TlsHosts));
        assert!(server_items.contains(&Item::ClientCaCert));
        assert!(server_items.contains(&Item::Timezone));
        assert!(!server_items.contains(&Item::Launch));
        form.launch = true;
        assert!(!form.apply().launch, "server never launches a desktop");
        form.role = InstallRole::Full;
        assert!(form.items().contains(&Item::Launch));
    }

    #[test]
    fn form_rejects_one_sided_tls_pair() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = Form::from_config(&InstallConfig::default());
        form.http_tls_cert = "http.crt".into();
        assert!(form.validate().is_err());
    }

    #[test]
    fn form_timezone_is_selected_not_typed_and_validates_empty_or_zone() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = Form::from_config(&InstallConfig::default());
        assert!(
            form.text_mut(Item::Timezone).is_none(),
            "timezone must not be free-text editable"
        );
        assert_eq!(form.text(Item::Timezone), "");
        assert_eq!(form.validate(), Ok(()));
        assert_eq!(form.apply().platform_timezone, "");
        form.platform_timezone = "America/Tegucigalpa".into();
        assert_eq!(form.validate(), Ok(()));
        assert_eq!(form.apply().platform_timezone, "America/Tegucigalpa");
        form.platform_timezone = "Not A Zone".into();
        assert!(form.validate().is_err());
    }

    #[test]
    fn form_auto_switches_default_http_bind_to_443_without_overwriting_custom() {
        let mut form = Form::from_config(&InstallConfig::default());
        assert_eq!(form.http_addr, "127.0.0.1:8080");
        form.public_url = "https://audit.example.com".into();
        form.sync_https_bind();
        assert_eq!(form.http_addr, "0.0.0.0:443");

        let mut custom = Form::from_config(&InstallConfig::default());
        custom.http_addr = "127.0.0.1:9090".into();
        custom.http_tls_cert = "cert.pem".into();
        custom.sync_https_bind();
        assert_eq!(custom.http_addr, "127.0.0.1:9090");

        let mut custom_port = Form::from_config(&InstallConfig::default());
        custom_port.http_addr = "0.0.0.0:8443".into();
        custom_port.http_tls_cert = "cert.pem".into();
        custom_port.sync_https_bind();
        assert_eq!(custom_port.http_addr, "0.0.0.0:8443");

        let cfg = InstallConfig {
            public_url: "https://audit.example.com".into(),
            ..Default::default()
        };
        assert_eq!(Form::from_config(&cfg).http_addr, "0.0.0.0:443");
        let cfg = InstallConfig {
            http_addr: "0.0.0.0:8443".into(),
            public_url: "https://audit.example.com".into(),
            ..Default::default()
        };
        assert_eq!(Form::from_config(&cfg).http_addr, "0.0.0.0:8443");
    }

    #[test]
    fn file_fields_offer_browse_and_editable_fields_have_info_help() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = Form::from_config(&InstallConfig::default());
        for item in [Item::CaCert, Item::TlsCert, Item::TlsKey, Item::ClientCaCert] {
            assert!(is_file_item(item), "{item:?} must offer Browse");
            assert!(form.text_mut(item).is_some(), "{item:?} stays typeable");
        }
        form.text_mut(Item::TlsCert)
            .unwrap()
            .push_str("C:\\certs\\http.crt");
        assert_eq!(form.http_tls_cert, "C:\\certs\\http.crt");
        for item in [
            Item::ServerUrl,
            Item::Http,
            Item::Grpc,
            Item::InstallDir,
            Item::DataDir,
            Item::Advertise,
            Item::PublicUrl,
            Item::TlsHosts,
            Item::Timezone,
            Item::RoleFull,
        ] {
            assert!(!is_file_item(item), "{item:?} is not a file field");
        }
        let info_items = [
            Item::ServerUrl,
            Item::CaCert,
            Item::Http,
            Item::Grpc,
            Item::InstallDir,
            Item::DataDir,
            Item::Advertise,
            Item::PublicUrl,
            Item::TlsCert,
            Item::TlsKey,
            Item::TlsHosts,
            Item::ClientCaCert,
            Item::Timezone,
        ];
        for item in info_items {
            let key = info_key(item).expect("editable field has info key");
            assert!(!i18n::t(key).trim().is_empty(), "{key} EN empty");
        }
        crate::apply_language(Lang::Es);
        for item in info_items {
            let key = info_key(item).expect("editable field has info key");
            assert!(!i18n::t(key).trim().is_empty(), "{key} ES empty");
        }
        assert!(info_key(Item::RoleFull).is_none());
    }

    #[test]
    fn wizard_iis_mode_shows_iis_fields_hides_direct_tls_and_validates() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = Form::from_config(&InstallConfig::default());
        assert!(form.items().contains(&Item::PortalModeIis));
        form.select_portal_mode(plan::PortalMode::Iis);
        form.public_url = "https://portal.example".into();
        form.http_tls_cert = "stale.crt".into();
        form.http_tls_key = "stale.key".into();
        form.client_ca_cert = "stale-ca.pem".into();
        form.select_portal_mode(plan::PortalMode::Iis);
        assert_eq!(form.http_tls_cert, "");
        assert_eq!(form.http_tls_key, "");
        assert_eq!(form.client_ca_cert, "");
        assert_eq!(form.http_addr, plan::DEFAULT_HTTP_ADDR);
        let items = form.items();
        assert!(items.contains(&Item::PortalModeLocal));
        assert!(items.contains(&Item::PortalModeDirect));
        assert!(items.contains(&Item::PortalModeIis));
        assert!(items.contains(&Item::PublicUrl));
        assert!(items.contains(&Item::IisSiteName));
        assert!(items.contains(&Item::IisCertThumbprint));
        assert!(!items.contains(&Item::TlsCert));
        assert!(!items.contains(&Item::TlsKey));
        assert!(!items.contains(&Item::TlsHosts));
        assert!(!items.contains(&Item::ClientCaCert));
        assert_eq!(form.validate(), Ok(()));

        form.http_addr = "0.0.0.0:8080".into();
        let err = form.validate().unwrap_err();
        assert!(err.contains("0.0.0.0:8080"), "{err}");
        form.select_portal_mode(plan::PortalMode::Iis);
        assert_eq!(form.http_addr, "0.0.0.0:8080");
        assert!(form.validate().is_err());
        form.http_addr = plan::DEFAULT_HTTP_ADDR.into();
        form.public_url = "http://portal.example".into();
        assert!(form.validate().is_err());
        form.public_url = "https://portal.example".into();
        form.iis_site_name = "bad/name".into();
        assert!(form.validate().is_err());

        let mut direct = Form::from_config(&InstallConfig::default());
        direct.select_portal_mode(plan::PortalMode::Direct);
        assert_eq!(direct.http_addr, plan::DEFAULT_HTTPS_ADDR);
        let direct_items = direct.items();
        assert!(direct_items.contains(&Item::TlsCert));
        assert!(direct_items.contains(&Item::TlsKey));
        assert!(!direct_items.contains(&Item::IisSiteName));
        assert!(!direct_items.contains(&Item::IisCertThumbprint));
        direct.public_url = "https://portal.example".into();
        let tmp = std::env::temp_dir().join(format!(
            "sqlaudit-ui-direct-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let cert = tmp.join("http.crt");
        let key = tmp.join("http.key");
        std::fs::write(&cert, b"-----BEGIN CERTIFICATE-----\n").unwrap();
        std::fs::write(&key, b"-----BEGIN PRIVATE KEY-----\n").unwrap();
        direct.http_tls_cert = cert.display().to_string();
        direct.http_tls_key = key.display().to_string();
        assert_eq!(direct.validate(), Ok(()));
        assert_eq!(direct.apply().effective_portal_mode(), plan::PortalMode::Direct);
        let _ = std::fs::remove_dir_all(&tmp);

        let mut client = Form::from_config(&InstallConfig::default());
        client.role = InstallRole::Client;
        client.portal_mode = plan::PortalMode::Iis;
        assert!(!client.items().contains(&Item::PortalModeIis));
        assert!(!client.items().contains(&Item::IisSiteName));

        for item in [
            Item::PortalModeLocal,
            Item::PortalModeDirect,
            Item::PortalModeIis,
            Item::IisSiteName,
            Item::IisCertThumbprint,
        ] {
            let key = info_key(item).expect("new field has info key");
            assert!(!i18n::t(key).trim().is_empty(), "{key}");
        }
        crate::apply_language(Lang::Es);
        for item in [
            Item::PortalModeLocal,
            Item::PortalModeDirect,
            Item::PortalModeIis,
            Item::IisSiteName,
            Item::IisCertThumbprint,
        ] {
            let key = info_key(item).expect("new field has info key");
            assert!(!i18n::t(key).trim().is_empty(), "{key}");
        }
    }

    #[test]
    fn validation_and_screen_copy_are_english_in_english_mode() {
        let _locale = crate::test_locale(Lang::Es);
        let form = empty_form();
        assert_eq!(form.validate().unwrap_err(), "HTTP address is required");
        assert_eq!(i18n::t("platform_setup.ui.welcome_heading"), "Welcome");
        assert_eq!(
            i18n::t("platform_setup.ui.confirm_uninstall_heading"),
            "Uninstall SQL Audit Platform"
        );

        crate::apply_language(Lang::En);
        assert_eq!(form.validate().unwrap_err(), "HTTP address is required");
        assert_eq!(i18n::t("platform_setup.ui.welcome_heading"), "Welcome");
        assert_eq!(
            i18n::t("platform_setup.ui.confirm_uninstall_heading"),
            "Uninstall SQL Audit Platform"
        );
        for key in [
            "platform_setup.ui.welcome_heading",
            "platform_setup.ui.welcome_text",
            "platform_setup.ui.press_next_host",
            "platform_setup.ui.config_heading",
            "platform_setup.ui.confirm_uninstall_heading",
            "platform_setup.ui.uninstall_hint",
        ] {
            let text = i18n::t(key);
            for word in ["Configuración", "Desinstalar", "Ajustes"] {
                assert!(!text.contains(word), "{key}: {text}");
            }
        }
    }
}
