//! Wizard window (GPUI, Deck dark palette).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, Render, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_platform::application;

use sql_audit_desktop::i18n;

use crate::args::Args;
use crate::core::{self, InstallOutcome, Session};
use crate::log;
use crate::plan::{self, InstallConfig, InstallRole, UninstallConfig};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    RoleFull,
    RoleServer,
    RoleClient,
    Http,
    Grpc,
    InstallDir,
    DataDir,
    Advertise,
    ServerUrl,
    CaCert,
    PublicUrl,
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
        Form {
            role: cfg.role,
            role_explicit: cfg.role_explicit,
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
        }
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
            Item::TlsCert => Some(&mut self.http_tls_cert),
            Item::TlsKey => Some(&mut self.http_tls_key),
            Item::TlsHosts => Some(&mut self.http_tls_hosts),
            Item::ClientCaCert => Some(&mut self.client_ca_cert),
            Item::Timezone => Some(&mut self.platform_timezone),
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
                ]);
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
                    this.focus = item;
                    set(this);
                    cx.notify();
                }),
            )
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
            Item::Launch => self.form.launch = !self.form.launch,
            _ => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        match key {
            "escape" if self.confirm_close => {
                self.confirm_close = false;
                return cx.notify();
            }
            "escape" => return self.cancel(cx),
            "enter" if !event.is_held => return self.next(cx),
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
                    }
                    "space" if self.form.text_mut(self.focus).is_none() => {
                        self.activate_toggle();
                    }
                    _ => match event.keystroke.key_char.as_deref() {
                        Some(t) if !t.chars().any(char::is_control) => {
                            if let Some(f) = self.form.text_mut(self.focus) {
                                f.push_str(t);
                            } else if t == " " {
                                self.activate_toggle();
                            }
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
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(130.0)).text_color(rgb(MUTED)).child(label))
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
                            this.focus = item;
                            cx.notify();
                        }),
                    ),
            )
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
                    )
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
                    ))
                    .child(self.text_field(
                        i18n::t("platform_setup.ui.platform_timezone"),
                        Item::Timezone,
                        cx,
                    ));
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
