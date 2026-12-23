//! Wizard window (GPUI, Deck dark palette).

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, Div, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, Render, ScrollHandle, Window, WindowBounds, WindowDecorations,
    WindowOptions,
};
use gpui_platform::application;

use crate::conf::Conf;
use crate::core::{self, Session};
use crate::discovery::{self, Discovery};
use crate::log;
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

const CATEGORIES: [&str; 5] = ["login", "permission", "ddl", "dml", "admin"];
const VISIBLE_LINES: usize = 16;

pub fn run(prepared: Result<Session, String>, install_dir: PathBuf) {
    let (session, fatal) = match prepared {
        Ok(s) => (Some(s), None),
        Err(e) => (None, Some(e)),
    };
    let dir = session.as_ref().map(|s| s.dir.clone());
    log::info("mode: wizard");
    application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(900.0), px(700.0)), cx);
        let mut session = session;
        let mut fatal = fatal;
        let install_dir = install_dir.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: titlebar::titlebar_options("SQL Audit Platform Agent Setup"),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(640.0), px(480.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                let session = session.take();
                let fatal = fatal.take();
                cx.new(|cx| Wizard::new(window, cx, session, fatal, install_dir))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    // The extracted payload holds the client key: never leave it behind.
    if let Some(dir) = dir {
        log::info(format!("removing temp payload dir {}", dir.display()));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Config,
    Check,
    Install,
    Done,
    Fatal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Host,
    Port,
    Auth,
    User,
    Password,
    Trust,
    Discover,
    AutoDetect,
    SelectAll,
    SelectNone,
    AuditRow(usize),
    Audit,
    Cat(usize),
    Start,
    Poll,
}

struct Form {
    host: String,
    port: String,
    sql_auth: bool,
    user: String,
    password: String,
    trust: bool,
    audit: String,
    cats: [bool; 5],
    from_beginning: bool,
    poll: String,
}

impl Form {
    fn from_conf(conf: &Conf) -> Form {
        let get = |k: &str| conf.get(k).unwrap_or_default();
        let cats_value = get("CATEGORIES").to_ascii_lowercase();
        let chosen: Vec<&str> = cats_value.split(',').map(str::trim).collect();
        let mut cats = [false; 5];
        for (i, name) in CATEGORIES.iter().enumerate() {
            cats[i] = chosen.contains(name);
        }
        Form {
            host: get("SQL_HOST"),
            port: get("SQL_PORT"),
            sql_auth: get("SQL_AUTH").eq_ignore_ascii_case("sql"),
            user: get("SQL_USER"),
            password: get("SQL_PASSWORD"),
            trust: matches!(
                get("SQL_TRUST_CERT").to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            ),
            audit: get("AUDIT_PATH"),
            cats,
            from_beginning: get("START_FROM").eq_ignore_ascii_case("beginning"),
            poll: get("POLL_SECONDS"),
        }
    }

    fn validate_with_audit(&self, audit: String) -> Result<(), String> {
        self.validate_connection()?;
        if audit.trim().is_empty() {
            return Err("Audit path is required".into());
        }
        if !self.cats.iter().any(|c| *c) {
            return Err("Select at least one category".into());
        }
        if !self.poll.trim().is_empty() && self.poll.trim().parse::<u32>().is_err() {
            return Err("Poll seconds must be a number".into());
        }
        Ok(())
    }

    /// The SQL connection fields only: discovery needs a connection but no audit path.
    fn validate_connection(&self) -> Result<(), String> {
        if self.host.trim().is_empty() {
            return Err("SQL host is required".into());
        }
        if self.port.trim().parse::<u16>().is_err() {
            return Err("SQL port must be a number between 0 and 65535".into());
        }
        if self.sql_auth && self.user.trim().is_empty() {
            return Err("SQL login requires a user".into());
        }
        Ok(())
    }

    fn apply_connection(&self, conf: &mut Conf) {
        conf.set("SQL_HOST", self.host.trim());
        conf.set("SQL_PORT", self.port.trim());
        conf.set("SQL_AUTH", if self.sql_auth { "sql" } else { "windows" });
        if self.sql_auth {
            conf.set("SQL_USER", self.user.trim());
            conf.set("SQL_PASSWORD", &self.password);
        }
        conf.set("SQL_TRUST_CERT", if self.trust { "true" } else { "false" });
    }

    fn apply(&self, conf: &mut Conf) {
        self.apply_connection(conf);
        conf.set("AUDIT_PATH", self.audit.trim());
        let cats: Vec<&str> = CATEGORIES
            .iter()
            .zip(self.cats)
            .filter_map(|(n, on)| on.then_some(*n))
            .collect();
        conf.set("CATEGORIES", &cats.join(","));
        conf.set(
            "START_FROM",
            if self.from_beginning {
                "beginning"
            } else {
                "now"
            },
        );
        if !self.poll.trim().is_empty() {
            conf.set("POLL_SECONDS", self.poll.trim());
        }
    }

    fn text_mut(&mut self, item: Item) -> Option<&mut String> {
        match item {
            Item::Host => Some(&mut self.host),
            Item::Port => Some(&mut self.port),
            Item::User => Some(&mut self.user),
            Item::Password => Some(&mut self.password),
            Item::Audit => Some(&mut self.audit),
            Item::Poll => Some(&mut self.poll),
            _ => None,
        }
    }

    fn items(&self, discovery: Option<&Discovery>) -> Vec<Item> {
        let mut v = vec![Item::Host, Item::Port, Item::Auth];
        if self.sql_auth {
            v.push(Item::User);
            v.push(Item::Password);
        }
        v.push(Item::Trust);
        v.push(Item::Discover);
        if let Some(discovery) = discovery {
            v.push(Item::AutoDetect);
            v.push(Item::SelectAll);
            v.push(Item::SelectNone);
            v.extend(
                discovery
                    .audits()
                    .iter()
                    .enumerate()
                    .filter(|(_, audit)| audit.file_audit)
                    .map(|(index, _)| Item::AuditRow(index)),
            );
        }
        v.push(Item::Audit);
        v.extend((0..CATEGORIES.len()).map(Item::Cat));
        v.push(Item::Start);
        v.push(Item::Poll);
        v
    }
}

enum Msg {
    Line(String),
    Done(bool),
}

struct Wizard {
    step: Step,
    focus_handle: FocusHandle,
    session: Option<Session>,
    install_dir: PathBuf,
    conf: Conf,
    form: Form,
    focus: Item,
    error: Option<String>,
    lines: Vec<String>,
    running: bool,
    success: bool,
    /// Set when the window was asked to close during an install; shows the confirm bar.
    confirm_close: bool,
    discovery: Option<Discovery>,
    discovering: bool,
    discovery_error: Option<String>,
    discovery_scroll: ScrollHandle,
}

impl Wizard {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        session: Option<Session>,
        fatal: Option<String>,
        install_dir: PathBuf,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        // Covers the title bar close button, Alt+F4 and the taskbar: confirm during an install.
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
        let (conf, step, error) = match (&session, fatal) {
            (Some(s), _) => match s.load_conf() {
                Ok(c) => (c, Step::Welcome, None),
                Err(e) => {
                    log::fail(&e);
                    (Conf::parse(""), Step::Fatal, Some(e))
                }
            },
            (None, e) => (Conf::parse(""), Step::Fatal, e),
        };
        Wizard {
            step,
            focus_handle,
            session,
            install_dir,
            form: Form::from_conf(&conf),
            conf,
            focus: Item::Host,
            error,
            lines: Vec::new(),
            running: false,
            success: false,
            confirm_close: false,
            discovery: None,
            discovering: false,
            discovery_error: None,
            discovery_scroll: ScrollHandle::new(),
        }
    }

    fn can_next(&self) -> bool {
        match self.step {
            Step::Welcome | Step::Config | Step::Done | Step::Fatal => true,
            Step::Check | Step::Install => !self.running && self.success,
        }
    }

    fn can_back(&self) -> bool {
        matches!(self.step, Step::Config | Step::Check)
            || (self.step == Step::Install && !self.running && !self.success)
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
                let mut conf = self.conf.clone();
                self.form.apply(&mut conf);
                if let Some(discovery) = &self.discovery {
                    discovery.apply(&mut conf);
                }
                let audit = conf.get("AUDIT_PATH").unwrap_or_default();
                if let Err(e) = self.form.validate_with_audit(audit.clone()) {
                    log::warn(format!("configuration invalid: {e}"));
                    self.error = Some(e);
                } else {
                    self.error = None;
                    self.conf = conf;
                    self.form.audit = audit;
                    let saved = self.session.as_ref().map(|s| s.save_conf(&self.conf));
                    match saved {
                        Some(Ok(())) => {
                            log::info("saved agent.conf");
                            core::log_config(&self.conf);
                            self.step = Step::Check;
                            self.start_job(true, cx);
                        }
                        Some(Err(e)) => {
                            log::fail(&e);
                            self.error = Some(e);
                        }
                        None => {}
                    }
                }
            }
            Step::Check => {
                self.step = Step::Install;
                self.start_job(false, cx);
            }
            Step::Install => self.step = Step::Done,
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
            Step::Check => Step::Config,
            _ => Step::Check,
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

    /// Runs the agent check or install on a thread and streams its lines to the UI.
    fn start_job(&mut self, check: bool, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let agent = session.agent_path();
        let args = if check {
            core::check_args(session)
        } else {
            core::install_args(session, Some(&self.install_dir))
        };
        let install_dir = self.install_dir.clone();
        self.lines.clear();
        self.running = true;
        self.success = false;
        let (tx, rx): (_, Receiver<Msg>) = mpsc::channel();
        std::thread::spawn(move || {
            let line_tx = tx.clone();
            let ok = core::run_agent(&agent, &args, |l| {
                log::append_raw(&l);
                let _ = line_tx.send(Msg::Line(l));
            });
            let summary = if check {
                if ok {
                    "[OK] pre-install check passed".to_string()
                } else {
                    "[FAIL] pre-install check failed".to_string()
                }
            } else if ok {
                "[OK] result: success".to_string()
            } else {
                "[FAIL] result: failed".to_string()
            };
            log::append_raw(&summary);
            let _ = line_tx.send(Msg::Line(summary));
            if !check {
                core::persist_agent_log(&install_dir);
            }
            let _ = tx.send(Msg::Done(ok));
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let mut finished = false;
            let mut batch = Vec::new();
            let mut done = None;
            loop {
                match rx.try_recv() {
                    Ok(Msg::Line(l)) => batch.push(l),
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

    fn focus_item(&mut self, item: Item) {
        self.focus = item;
        if let Item::AuditRow(index) = item {
            self.discovery_scroll.scroll_to_item(index);
        }
    }

    /// Saves the connection fields, then runs the bundled agent's read-only
    /// discovery on a thread; the UI keeps working and the step stays optional.
    fn start_discovery(&mut self, cx: &mut Context<Self>) {
        if self.discovering {
            return;
        }
        if let Err(e) = self.form.validate_connection() {
            self.error = Some(e);
            cx.notify();
            return;
        }
        self.form.apply_connection(&mut self.conf);
        let Some(session) = &self.session else {
            return;
        };
        if let Err(e) = session.save_conf(&self.conf) {
            log::fail(&e);
            self.error = Some(e);
            cx.notify();
            return;
        }
        let agent = session.agent_path();
        let conf = session.conf_path();
        let (tx, rx) = mpsc::channel();
        self.discovering = true;
        self.discovery_error = None;
        self.error = None;
        std::thread::spawn(move || {
            let result = discovery::run_with(core::run_agent_capture, &agent, &conf);
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            match rx.try_recv() {
                Ok(result) => {
                    let _ = this.update(cx, |this, cx| {
                        this.discovering = false;
                        match result {
                            Ok(audits) => {
                                log::ok(format!("audit discovery: {} audit(s)", audits.len()));
                                this.discovery = Some(Discovery::new(audits));
                                this.discovery_error = None;
                                if let Some(value) =
                                    this.discovery.as_ref().and_then(Discovery::audit_value)
                                {
                                    this.form.audit = value;
                                }
                            }
                            Err(e) => {
                                log::fail(&e);
                                this.discovery_error = Some(e);
                            }
                        }
                        cx.notify();
                    });
                    break;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let _ = this.update(cx, |this, cx| {
                        this.discovering = false;
                        this.discovery_error =
                            Some("El descubrimiento se interrumpió.".to_string());
                        cx.notify();
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn toggle(&mut self, item: Item) {
        match item {
            Item::Trust => self.form.trust = !self.form.trust,
            Item::Cat(i) => self.form.cats[i] = !self.form.cats[i],
            Item::Auth => self.form.sql_auth = !self.form.sql_auth,
            Item::Start => self.form.from_beginning = !self.form.from_beginning,
            Item::AuditRow(i) => {
                if let Some(discovery) = self.discovery.as_mut() {
                    discovery.toggle(i);
                }
            }
            Item::AutoDetect => {
                if let Some(discovery) = self.discovery.as_mut() {
                    discovery.toggle_auto();
                }
            }
            Item::SelectAll => {
                if let Some(discovery) = self.discovery.as_mut() {
                    discovery.select_all();
                }
            }
            Item::SelectNone => {
                if let Some(discovery) = self.discovery.as_mut() {
                    discovery.select_none();
                }
            }
            _ => {}
        }
        if let Some(value) = self.discovery.as_ref().and_then(Discovery::audit_value) {
            self.form.audit = value;
        }
        let items = self.form.items(self.discovery.as_ref());
        if !items.contains(&self.focus) {
            self.focus_item(Item::Auth);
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
            "enter" if !event.is_held => {
                if self.step == Step::Config && self.focus == Item::Discover {
                    return self.start_discovery(cx);
                }
                return self.next(cx);
            }
            _ => {}
        }
        if self.step != Step::Config {
            return;
        }
        let items = self.form.items(self.discovery.as_ref());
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
            "tab" if mods.shift => self.focus_item(items[(pos + items.len() - 1) % items.len()]),
            "tab" | "down" => self.focus_item(items[(pos + 1) % items.len()]),
            "up" => self.focus_item(items[(pos + items.len() - 1) % items.len()]),
            "backspace" => {
                if let Some(f) = self.form.text_mut(self.focus) {
                    f.pop();
                }
            }
            "left" | "right" if matches!(self.focus, Item::Auth | Item::Start) => {
                let focus = self.focus;
                let want_second = key == "right";
                let current_second = match focus {
                    Item::Auth => self.form.sql_auth,
                    _ => self.form.from_beginning,
                };
                if want_second != current_second {
                    self.toggle(focus);
                }
            }
            "space" if self.form.text_mut(self.focus).is_none() => {
                if self.focus == Item::Discover {
                    self.start_discovery(cx);
                } else {
                    self.toggle(self.focus);
                }
            }
            _ => match event.keystroke.key_char.as_deref() {
                Some(t) if !t.chars().any(char::is_control) => {
                    if let Some(f) = self.form.text_mut(self.focus) {
                        f.push_str(t);
                    } else if t == " " {
                        self.toggle(self.focus);
                    }
                }
                _ => return,
            },
        }
        self.error = None;
        cx.notify();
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
        let value = match item {
            Item::Host => self.form.host.clone(),
            Item::Port => self.form.port.clone(),
            Item::User => self.form.user.clone(),
            Item::Password => "•".repeat(self.form.password.chars().count()),
            Item::Audit => self.form.audit.clone(),
            _ => self.form.poll.clone(),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(120.0)).text_color(rgb(MUTED)).child(label))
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
                            this.focus_item(item);
                            cx.notify();
                        }),
                    ),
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

    /// A checkbox or radio option; `set` applies the click.
    fn option(
        &self,
        item: Item,
        label: &str,
        on: bool,
        radio: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Wizard) + 'static,
    ) -> Div {
        let mark = match (radio, on) {
            (true, true) => "(●)",
            (true, false) => "( )",
            (false, true) => "[x]",
            (false, false) => "[ ]",
        };
        self.choice(format!("{mark} {label}"), on, self.focus == item)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.focus_item(item);
                    set(this);
                    cx.notify();
                }),
            )
    }

    /// A clickable text chip (select all/none helpers).
    fn chip(&self, item: Item, label: &'static str, cx: &mut Context<Self>) -> Div {
        self.choice(label.to_string(), false, self.focus == item)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.focus_item(item);
                    this.toggle(item);
                    cx.notify();
                }),
            )
    }

    fn row(&self, label: &'static str, content: Div) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(120.0)).text_color(rgb(MUTED)).child(label))
            .child(content.flex().flex_row().gap(px(6.0)))
    }

    fn render_welcome(&self) -> Div {
        let get = |k: &str| self.conf.get(k).unwrap_or_else(|| "—".into());
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading("Welcome"))
            .child(div().text_color(rgb(MUTED)).child(format!(
                "This wizard installs the SQL Audit Platform Agent of this instance as its own Windows service ({}) in {}. Other instances on this host keep their own service and directory.",
                core::service_label(core::instance_id_of(&self.conf).as_deref()),
                self.install_dir.display(),
            )))
            .child(kv("Instance id", get("INSTANCE_ID")))
            .child(kv("Control plane", get("CONTROLD_ADDR")))
            .child(
                div()
                    .text_color(rgb(FAINT))
                    .child("Press Next to review the SQL Server connection settings."),
            )
    }

    fn render_config(&self, cx: &mut Context<Self>) -> Div {
        let f = &self.form;
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(heading("Configuration"))
            .child(self.text_field("SQL host", Item::Host, cx))
            .child(self.text_field("SQL port", Item::Port, cx))
            .child(
                self.row(
                    "Authentication",
                    div()
                        .child(
                            self.option(Item::Auth, "Windows", !f.sql_auth, true, cx, |w| {
                                w.form.sql_auth = false
                            }),
                        )
                        .child(
                            self.option(Item::Auth, "SQL login", f.sql_auth, true, cx, |w| {
                                w.form.sql_auth = true
                            }),
                        ),
                ),
            );
        if f.sql_auth {
            col = col
                .child(self.text_field("User", Item::User, cx))
                .child(self.text_field("Password", Item::Password, cx));
        } else {
            col = col.child(
                div()
                    .text_color(rgb(WARN))
                    .child("The service runs as LocalSystem — grant NT AUTHORITY\\SYSTEM access in SQL Server or use a SQL login."),
            );
        }
        col = col
            .child(self.row(
                "Certificate",
                div().child(self.option(
                    Item::Trust,
                    "Trust server certificate",
                    f.trust,
                    false,
                    cx,
                    |w| w.form.trust = !w.form.trust,
                )),
            ))
            .child(self.render_discovery(cx))
            .child(self.text_field("Audit path", Item::Audit, cx));
        let mut cats = div();
        for (i, name) in CATEGORIES.iter().enumerate() {
            cats = cats.child(self.option(
                Item::Cat(i),
                name,
                f.cats[i],
                false,
                cx,
                match i {
                    0 => |w: &mut Wizard| w.form.cats[0] = !w.form.cats[0],
                    1 => |w: &mut Wizard| w.form.cats[1] = !w.form.cats[1],
                    2 => |w: &mut Wizard| w.form.cats[2] = !w.form.cats[2],
                    3 => |w: &mut Wizard| w.form.cats[3] = !w.form.cats[3],
                    _ => |w: &mut Wizard| w.form.cats[4] = !w.form.cats[4],
                },
            ));
        }
        col.child(self.row("Categories", cats))
            .child(
                self.row(
                    "Start from",
                    div()
                        .child(
                            self.option(Item::Start, "now", !f.from_beginning, true, cx, |w| {
                                w.form.from_beginning = false
                            }),
                        )
                        .child(self.option(
                            Item::Start,
                            "beginning",
                            f.from_beginning,
                            true,
                            cx,
                            |w| w.form.from_beginning = true,
                        )),
                ),
            )
            .child(self.text_field("Poll seconds", Item::Poll, cx))
    }

    fn render_discovery(&self, cx: &mut Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(BG2))
            .child(
                div()
                    .text_color(rgb(ACCENT))
                    .child("Descubrir rutas de auditoría"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.button(
                        if self.discovering {
                            "Descubriendo…"
                        } else {
                            "Descubrir rutas"
                        },
                        !self.discovering,
                        false,
                        cx,
                        discover_action,
                    ))
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child("Solo lectura: no se modifica SQL Server."),
                    ),
            );
        if let Some(error) = &self.discovery_error {
            section = section.child(div().text_color(rgb(FAIL)).child(error.clone()));
        }
        if let Some(discovery) = &self.discovery {
            section = section
                .child(div().text_color(rgb(MUTED)).child(format!(
                    "{} auditorías encontradas.",
                    discovery.audits().len()
                )))
                .child(self.option(
                    Item::AutoDetect,
                    "Detectar nuevas rutas automáticamente",
                    discovery.auto_detect(),
                    false,
                    cx,
                    |w| w.toggle(Item::AutoDetect),
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(self.chip(Item::SelectAll, "Todas", cx))
                        .child(self.chip(Item::SelectNone, "Ninguna", cx)),
                );
            let mut rows = div()
                .id("audit-rows")
                .flex()
                .flex_col()
                .gap(px(2.0))
                .max_h(px(260.0))
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.discovery_scroll);
            for (index, audit) in discovery.audits().iter().enumerate() {
                if audit.file_audit {
                    let label = format!(
                        "{} · {} · {}",
                        audit.audit_name,
                        audit.path,
                        if audit.enabled {
                            "habilitada"
                        } else {
                            "deshabilitada"
                        }
                    );
                    // Long paths truncate with an ellipsis instead of widening the row.
                    rows = rows.child(
                        self.option(
                            Item::AuditRow(index),
                            &label,
                            discovery.selected(index),
                            false,
                            cx,
                            move |w| w.toggle(Item::AuditRow(index)),
                        )
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis(),
                    );
                } else {
                    rows = rows.child(div().px(px(8.0)).py(px(3.0)).text_color(rgb(FAINT)).child(
                        format!(
                            "[-] {} · log de aplicación/seguridad: no soportado",
                            audit.audit_name
                        ),
                    ));
                }
            }
            section = section.child(rows).child(div().text_color(rgb(FAINT)).child(
                if discovery.auto_detect() {
                    "Se guardará AUDIT_PATH=AUTO; las auditorías no seleccionadas se añadirán a AUDIT_EXCLUDE."
                } else {
                    "Se guardará AUDIT_PATH con las rutas seleccionadas separadas por ;."
                },
            ));
        }
        section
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
            .h(px(300.0))
            .overflow_hidden();
        for line in &self.lines[start..] {
            let color = if line.contains("[OK]") {
                OK
            } else if line.contains("[FAIL]") {
                FAIL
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

    fn render_done(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(heading("Done"))
            .child(div().text_color(rgb(OK)).child("The SQL Audit agent is installed and running."))
            .child(kv(
                "Service name",
                core::service_label(core::instance_id_of(&self.conf).as_deref()),
            ))
            .child(kv("Installed to", self.install_dir.display().to_string()))
            .child(self.log_row(cx))
            .child(div().text_color(rgb(MUTED)).child(format!(
                "To uninstall, open Settings → Apps → Installed apps (Add/Remove Programs) and remove \"SQL Audit Platform Agent ({})\" from {}.",
                core::instance_id_of(&self.conf).unwrap_or_default(),
                self.install_dir.display()
            )))
    }
}

fn open_log_action(_w: &mut Wizard, _cx: &mut Context<Wizard>) {
    let _ = log::open_log();
}

fn discover_action(w: &mut Wizard, cx: &mut Context<Wizard>) {
    w.focus_item(Item::Discover);
    w.start_discovery(cx);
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
        .child(div().w(px(120.0)).text_color(rgb(FAINT)).child(key))
        .child(div().text_color(rgb(TEXT)).child(value))
}

impl Render for Wizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = titlebar::titlebar("SQL Audit · agent setup", false, window, |window, _| {
            window.remove_window()
        });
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
                .child(
                    div()
                        .flex_1()
                        .text_color(rgb(WARN))
                        .child("Installation is running. Close anyway?"),
                )
                .child(self.button("Keep installing", true, true, cx, |w, cx| {
                    w.confirm_close = false;
                    cx.notify();
                }))
                .child(self.button("Close anyway", true, false, cx, |_, cx| cx.quit()))
        });
        let body = match self.step {
            Step::Welcome => self.render_welcome(),
            Step::Config => self.render_config(cx),
            Step::Check => self.render_job(
                "Check",
                "All checks passed. Press Next to install.",
                "Some checks failed. Press Back to fix the configuration.",
                cx,
            ),
            Step::Install => self.render_job(
                "Install",
                "Installation finished. Press Next.",
                "Installation failed. See the output above.",
                cx,
            ),
            Step::Done => self.render_done(cx),
            Step::Fatal => div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(heading("SQL Audit Platform Agent Setup"))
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
        footer = footer.child(self.button(
            if last { "Close" } else { "Next" },
            self.can_next(),
            true,
            cx,
            |w, cx| w.next(cx),
        ));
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
            .key_context("sql-audit-setup")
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
    use crate::discovery::DiscoveredAudit;

    #[test]
    fn discovery_items_follow_the_supported_rows() {
        let form = Form::from_conf(&Conf::parse(""));
        let manual = form.items(None);
        assert!(manual.contains(&Item::Discover));
        assert!(!manual.contains(&Item::AutoDetect));
        assert!(manual.contains(&Item::Audit));

        let discovery = Discovery::new(vec![
            DiscoveredAudit {
                audit_name: "FileAudit".into(),
                path: r"F:\A\*.sqlaudit".into(),
                enabled: true,
                file_audit: true,
            },
            DiscoveredAudit {
                audit_name: "AppLog".into(),
                path: String::new(),
                enabled: true,
                file_audit: false,
            },
        ]);
        let items = form.items(Some(&discovery));
        assert!(items.contains(&Item::AutoDetect));
        assert!(items.contains(&Item::SelectAll));
        assert!(items.contains(&Item::SelectNone));
        assert!(items.contains(&Item::AuditRow(0)));
        assert!(!items.contains(&Item::AuditRow(1)));
    }

    #[test]
    fn auto_audit_path_is_valid_but_an_empty_one_is_not() {
        let mut form = Form::from_conf(&Conf::parse(
            "SQL_HOST=db1\nSQL_PORT=1433\nAUDIT_PATH=AUTO\n",
        ));
        form.cats[0] = true;
        assert!(form.validate_with_audit(form.audit.clone()).is_ok());
        form.audit.clear();
        assert_eq!(
            form.validate_with_audit(form.audit.clone()),
            Err("Audit path is required".to_string())
        );
    }

    #[test]
    fn default_install_root_matches_service_layout() {
        #[cfg(windows)]
        assert_eq!(
            crate::core::DEFAULT_INSTALL_ROOT,
            r"C:\Program Files\SQL Audit Platform\agent"
        );
        #[cfg(not(windows))]
        assert_eq!(
            crate::core::DEFAULT_INSTALL_ROOT,
            "/opt/sql-audit-platform/agent"
        );
    }
}
