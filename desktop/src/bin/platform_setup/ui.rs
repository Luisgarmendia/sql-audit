//! Wizard window (GPUI, Deck dark palette).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, Render, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_platform::application;

use crate::args::Args;
use crate::core::{self, InstallOutcome, Session};
use crate::log;
use crate::plan::{self, InstallConfig, UninstallConfig};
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
        install_dir: PathBuf,
        data_dir: PathBuf,
    },
}

pub fn run_install(args: Args, prepared: Result<Session, String>) {
    let config = InstallConfig::from_args(&args);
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
                titlebar: titlebar::titlebar_options("SQL Audit Platform Setup"),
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
    Http,
    Grpc,
    InstallDir,
    DataDir,
    Advertise,
    Launch,
    DeleteData,
}

struct Form {
    http_addr: String,
    grpc_addr: String,
    install_dir: String,
    data_dir: String,
    advertise_addr: String,
    launch: bool,
}

impl Form {
    fn from_config(cfg: &InstallConfig) -> Form {
        Form {
            http_addr: cfg.http_addr.clone(),
            grpc_addr: cfg.grpc_addr.clone(),
            install_dir: cfg.install_dir.display().to_string(),
            data_dir: cfg.data_dir.display().to_string(),
            advertise_addr: cfg.advertise_addr.clone(),
            launch: cfg.launch,
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.http_addr.trim().is_empty() {
            return Err("HTTP address is required".into());
        }
        if self.grpc_addr.trim().is_empty() {
            return Err("gRPC address is required".into());
        }
        if self.install_dir.trim().is_empty() {
            return Err("Install directory is required".into());
        }
        if self.data_dir.trim().is_empty() {
            return Err("Data directory is required".into());
        }
        Ok(())
    }

    fn apply(&self) -> InstallConfig {
        InstallConfig {
            http_addr: self.http_addr.trim().to_string(),
            grpc_addr: self.grpc_addr.trim().to_string(),
            install_dir: PathBuf::from(self.install_dir.trim()),
            data_dir: PathBuf::from(self.data_dir.trim()),
            advertise_addr: self.advertise_addr.trim().to_string(),
            launch: self.launch,
        }
    }

    fn text_mut(&mut self, item: Item) -> Option<&mut String> {
        match item {
            Item::Http => Some(&mut self.http_addr),
            Item::Grpc => Some(&mut self.grpc_addr),
            Item::InstallDir => Some(&mut self.install_dir),
            Item::DataDir => Some(&mut self.data_dir),
            Item::Advertise => Some(&mut self.advertise_addr),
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
            _ => String::new(),
        }
    }

    fn items(&self) -> Vec<Item> {
        vec![
            Item::Http,
            Item::Grpc,
            Item::InstallDir,
            Item::DataDir,
            Item::Advertise,
            Item::Launch,
        ]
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
                    log::warn(format!("configuration invalid: {e}"));
                    self.error = Some(e);
                } else {
                    let cfg = self.form.apply();
                    if let Err(e) = cfg.validate() {
                        log::warn(format!("configuration invalid: {e}"));
                        self.error = Some(e);
                    } else {
                        self.error = None;
                        self.applied_config = cfg;
                        self.step = Step::Install;
                        self.start_install(cx);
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
                log::fail(format!("cannot launch console: {e}"));
                self.error = Some(e);
            }
        }
        cx.notify();
    }

    fn start_install(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            let msg = "the installer payload is not available".to_string();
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
            log::info("mode: wizard install");
            core::log_install_config(&cfg);
            let line_tx = tx.clone();
            let mut sink = |line: String| {
                log::append_raw(&line);
                let _ = line_tx.send(Msg::Line(line));
            };
            let result = core::install(&session, &cfg, &mut sink);
            match result {
                Ok(info) => {
                    let lines = [
                        format!("[OK] console URL: {}", info.console_url),
                        format!("[OK] admin token: {}", info.token_path.display()),
                        "[OK] result: success".to_string(),
                    ];
                    for line in lines {
                        log::append_raw(&line);
                        let _ = line_tx.send(Msg::Line(line));
                    }
                    core::persist_platform_log(&cfg.data_dir);
                    let _ = tx.send(Msg::Outcome(info));
                    let _ = tx.send(Msg::Done(true));
                }
                Err(e) => {
                    let lines = [format!("[FAIL] {e}"), "[FAIL] result: failed".to_string()];
                    for line in lines {
                        log::append_raw(&line);
                        let _ = line_tx.send(Msg::Line(line));
                    }
                    core::persist_platform_log(&cfg.data_dir);
                    let _ = tx.send(Msg::Done(false));
                }
            }
        });
        self.pump(rx, cx);
    }

    fn start_uninstall(&mut self, cx: &mut Context<Self>) {
        let cfg = UninstallConfig {
            install_dir: self.uninstall_install_dir.clone(),
            data_dir: self.uninstall_data_dir.clone(),
            keep_data: !self.delete_data,
        };
        self.lines.clear();
        self.running = true;
        self.success = false;
        self.error = None;
        let (tx, rx): (_, Receiver<Msg>) = mpsc::channel();
        std::thread::spawn(move || {
            log::info("mode: wizard uninstall");
            core::log_uninstall_config(&cfg);
            let line_tx = tx.clone();
            let mut sink = |line: String| {
                log::append_raw(&line);
                let _ = line_tx.send(Msg::Line(line));
            };
            let result = core::uninstall(&cfg, &mut sink);
            match result {
                Ok(()) => {
                    let line = "[OK] result: success".to_string();
                    log::append_raw(&line);
                    let _ = line_tx.send(Msg::Line(line));
                    let _ = tx.send(Msg::Done(true));
                }
                Err(e) => {
                    let lines = [format!("[FAIL] {e}"), "[FAIL] result: failed".to_string()];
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
                        if self.focus == Item::Launch {
                            self.form.launch = !self.form.launch;
                        }
                    }
                    _ => match event.keystroke.key_char.as_deref() {
                        Some(t) if !t.chars().any(char::is_control) => {
                            if let Some(f) = self.form.text_mut(self.focus) {
                                f.push_str(t);
                            } else if t == " " && self.focus == Item::Launch {
                                self.form.launch = !self.form.launch;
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
            .child(heading("Welcome"))
            .child(div().text_color(rgb(MUTED)).child(
                "Install the SQL Audit Platform host on this server: control plane service, desktop console and agent factory",
            ))
            .child(kv("Service", plan::SERVICE_NAME.to_string()))
            .child(kv("HTTP address", plan::DEFAULT_HTTP_ADDR.to_string()))
            .child(kv("gRPC address", plan::DEFAULT_GRPC_ADDR.to_string()))
            .child(
                div()
                    .text_color(rgb(FAINT))
                    .child("Press Next to review the host configuration."),
            )
    }

    fn render_config(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.form;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(heading("Configuration"))
            .child(self.text_field("HTTP address", Item::Http, cx))
            .child(self.text_field("gRPC address", Item::Grpc, cx))
            .child(self.text_field("Install dir", Item::InstallDir, cx))
            .child(self.text_field("Data dir", Item::DataDir, cx))
            .child(self.text_field("Advertise URL", Item::Advertise, cx))
            .child(
                div()
                    .text_color(rgb(FAINT))
                    .child("Advertise URL is optional — derived from the gRPC address when empty."),
            )
            .child(self.row(
                "Console",
                div().child(self.option(
                    Item::Launch,
                    "Open the console when finished",
                    f.launch,
                    cx,
                    |w| w.form.launch = !w.form.launch,
                )),
            ))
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
            "Log file",
            div()
                .child(
                    div()
                        .text_color(rgb(TEXT))
                        .child(log::display_log_path().display().to_string()),
                )
                .child(self.button("Open log", true, false, cx, open_log_action)),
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
            ("Running…", MUTED)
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
        let (console_url, token_path) = match &self.outcome {
            Some(info) => (
                info.console_url.clone(),
                info.token_path.display().to_string(),
            ),
            None => (
                plan::console_url(&self.applied_config.http_addr),
                r"%APPDATA%\SQL Audit Platform\admin.token".to_string(),
            ),
        };
        let upgraded = self.outcome.as_ref().is_some_and(|info| info.upgraded);
        let done_text = if upgraded {
            "An existing SQL Audit Platform installation was upgraded; the control plane service is running."
        } else {
            "The SQL Audit Platform host is installed and the control plane service is running."
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading("Done"))
            .child(div().text_color(rgb(OK)).child(done_text));
        if upgraded {
            col = col.child(kv("Upgrade", "existing installation upgraded".to_string()));
        }
        col.child(kv("Service", plan::SERVICE_NAME.to_string()))
            .child(kv(
                "Installed to",
                self.applied_config.install_dir.display().to_string(),
            ))
            .child(kv("Console URL", console_url))
            .child(kv("Admin token", token_path))
            .child(self.log_row(cx))
            .child(
                self.button("Launch console", true, false, cx, |w, cx| {
                    w.open_console(cx)
                }),
            )
            .child(
                div().text_color(rgb(MUTED)).child(
                    "To uninstall, open Settings → Apps → Installed apps and remove \"SQL Audit Platform\".",
                ),
            )
    }

    fn render_confirm_uninstall(&self, cx: &mut Context<Self>) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading("Uninstall SQL Audit Platform"))
            .child(div().text_color(rgb(MUTED)).child(
                "This removes the control plane service, desktop console, Start Menu shortcut, admin token and Add/Remove Programs entry from this host.",
            ))
            .child(kv(
                "Install dir",
                self.uninstall_install_dir.display().to_string(),
            ))
            .child(kv(
                "Data dir",
                self.uninstall_data_dir.display().to_string(),
            ))
            .child(self.option(
                Item::DeleteData,
                "Also delete data (database, CA, keys)?",
                self.delete_data,
                cx,
                |w| w.delete_data = !w.delete_data,
            ));
        if self.delete_data {
            col = col.child(div().text_color(rgb(WARN)).child(
                "The database, CA and keys in the data directory will be permanently deleted.",
            ));
        }
        col
    }

    fn render_done_uninstall(&self, cx: &mut Context<Self>) -> Div {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading("Done"))
            .child(
                div()
                    .text_color(rgb(OK))
                    .child("The SQL Audit Platform host has been uninstalled."),
            )
            .child(kv(
                "Install dir",
                self.uninstall_install_dir.display().to_string(),
            ));
        col = col.child(kv(
            "Data dir",
            if self.delete_data {
                format!("{} (removed)", self.uninstall_data_dir.display())
            } else {
                format!("{} (kept)", self.uninstall_data_dir.display())
            },
        ));
        col.child(self.log_row(cx))
    }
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
        let bar = titlebar::titlebar("SQL Audit · platform setup", false, window, |window, _| {
            window.remove_window()
        });
        let confirm_text = match self.mode {
            Mode::Install => "Installation is running. Close anyway?",
            Mode::Uninstall => "Uninstall is running. Close anyway?",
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
                .child(self.button("Keep running", true, true, cx, |w, cx| {
                    w.confirm_close = false;
                    cx.notify();
                }))
                .child(self.button("Close anyway", true, false, cx, |_, cx| cx.quit()))
        });
        let body = match self.step {
            Step::Welcome => self.render_welcome(),
            Step::Config => self.render_config(cx),
            Step::Install => self.render_job(
                "Install",
                "Installation finished. Press Next.",
                "Installation failed. See the output above.",
                cx,
            ),
            Step::ConfirmUninstall => self.render_confirm_uninstall(cx),
            Step::Uninstalling => self.render_job(
                "Uninstall",
                "Uninstall finished. Press Next.",
                "Uninstall failed. See the output above.",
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
                .child(heading("SQL Audit Platform Setup"))
                .child(
                    div()
                        .text_color(rgb(FAIL))
                        .child(self.error.clone().unwrap_or_else(|| "setup failed".into())),
                )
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
                .child(self.button("Cancel", !self.running, false, cx, |w, cx| w.cancel(cx)))
                .child(self.button(
                    "Back",
                    self.can_back() && !self.running,
                    false,
                    cx,
                    |w, cx| w.back(cx),
                ));
        }
        let primary_label: &'static str = if last {
            "Close"
        } else if self.step == Step::ConfirmUninstall {
            "Uninstall"
        } else {
            "Next"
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
