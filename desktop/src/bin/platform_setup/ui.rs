//! Wizard window (GPUI, Deck dark palette).

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    anchored, deferred, div, fill, point, prelude::*, px, relative, rgb, rgba, size,
    AnchoredPositionMode, AnyView, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle,
    DispatchPhase, Div, Element, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId,
    IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, Render, ScrollHandle, ShapedLine, SharedString, Style,
    TextAlign, TextRun, UTF16Selection, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use gpui_platform::application;

use sql_audit_desktop::i18n;
use sql_audit_desktop::text_edit::{
    self, command_for_key, Cmd, EditOpts, EditState, Editor, Outcome,
};

use crate::args::Args;
use crate::core::{self, InstallOutcome, Session};
use crate::filepicker;
use crate::iis;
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

const LOG_TAIL_EPSILON: f32 = 4.0;
const LOG_PAGE_FRACTION: f32 = 0.85;
const LOG_LINE_STEP: f32 = 54.0;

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
enum LogKey {
    PageUp,
    PageDown,
    Home,
    End,
    LineUp,
    LineDown,
    Copy,
}

fn log_screen_visible(step: Step) -> bool {
    matches!(step, Step::Install | Step::Uninstalling)
}

fn log_screen_key(
    step: Step,
    key: &str,
    primary: bool,
    shift: bool,
    alt: bool,
) -> Option<LogKey> {
    if !log_screen_visible(step) || alt {
        return None;
    }
    if primary {
        return (key.eq_ignore_ascii_case("c") && !shift).then_some(LogKey::Copy);
    }
    match key {
        "pageup" => Some(LogKey::PageUp),
        "pagedown" => Some(LogKey::PageDown),
        "home" => Some(LogKey::Home),
        "end" => Some(LogKey::End),
        "up" => Some(LogKey::LineUp),
        "down" => Some(LogKey::LineDown),
        _ => None,
    }
}

fn log_copy_text(lines: &[String]) -> String {
    lines.join("\n")
}

fn log_scroll_target(
    action: LogKey,
    current_y: f32,
    max_y: f32,
    page: f32,
    line_step: f32,
) -> Option<f32> {
    let max_y = max_y.max(0.0);
    let min_y = -max_y;
    let current = current_y.clamp(min_y, 0.0);
    match action {
        LogKey::PageUp => Some((current + page.max(1.0)).min(0.0)),
        LogKey::PageDown => Some((current - page.max(1.0)).max(min_y)),
        LogKey::Home => Some(0.0),
        LogKey::End => Some(min_y),
        LogKey::LineUp => Some((current + line_step.max(1.0)).min(0.0)),
        LogKey::LineDown => Some((current - line_step.max(1.0)).max(min_y)),
        LogKey::Copy => None,
    }
}

fn log_scrollbar_thumb(offset_y: f32, max_y: f32, viewport_h: f32) -> Option<(f32, f32)> {
    if max_y <= 0.5 || viewport_h <= 0.0 {
        return None;
    }
    let content_h = viewport_h + max_y;
    let thumb_h = (viewport_h * viewport_h / content_h).clamp(24.0_f32.min(viewport_h), viewport_h);
    let travel = (viewport_h - thumb_h).max(0.0);
    let progress = (-offset_y / max_y).clamp(0.0, 1.0);
    Some((progress * travel, thumb_h))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LogScrollState {
    follow_tail: bool,
}

impl LogScrollState {
    fn new() -> Self {
        Self { follow_tail: true }
    }

    fn reset(&mut self) {
        self.follow_tail = true;
    }

    fn is_at_tail(offset_y: f32, max_offset_y: f32) -> bool {
        max_offset_y <= 0.0 || offset_y <= -max_offset_y + LOG_TAIL_EPSILON
    }

    fn observe(&mut self, offset_y: f32, max_offset_y: f32) {
        self.follow_tail = Self::is_at_tail(offset_y, max_offset_y);
    }

    fn should_follow_new_output(&mut self, offset_y: f32, max_offset_y: f32) -> bool {
        self.observe(offset_y, max_offset_y);
        self.follow_tail
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LogPaneModel {
    focused: bool,
    copied: bool,
    copy_seq: u64,
}

impl LogPaneModel {
    fn new() -> Self {
        Self {
            focused: false,
            copied: false,
            copy_seq: 0,
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn copied(&self) -> bool {
        self.copied
    }

    fn mark_copied(&mut self) -> u64 {
        self.copied = true;
        self.copy_seq = self.copy_seq.wrapping_add(1);
        self.copy_seq
    }

    fn clear_copied(&mut self, seq: u64) -> bool {
        if self.copy_seq == seq && self.copied {
            self.copied = false;
            true
        } else {
            false
        }
    }

    fn copy_label_key(&self) -> &'static str {
        if self.copied {
            "platform_setup.ui.log_copied"
        } else {
            "platform_setup.ui.log_copy"
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    IisCertList,
    IisCertRefresh,
    IisCertCreate,
    TlsCert,
    TlsKey,
    TlsHosts,
    ClientCaCert,
    Timezone,
    Launch,
    DeleteData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelfSignedCertFeedback {
    name: String,
    thumbprint: String,
    pem_path: String,
    export_warning: Option<String>,
}

struct Form {
    role: InstallRole,
    role_explicit: bool,
    portal_mode: plan::PortalMode,
    portal_mode_explicit: bool,
    iis_site_name: String,
    iis_cert_thumbprint: String,
    iis_certs: Vec<iis::CertProbe>,
    iis_cert_scan_error: Option<String>,
    iis_cert_highlight: usize,
    iis_cert_feedback: Option<SelfSignedCertFeedback>,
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
    edits: HashMap<Item, EditState>,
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
            iis_certs: Vec::new(),
            iis_cert_scan_error: None,
            iis_cert_highlight: 0,
            iis_cert_feedback: None,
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
            edits: HashMap::new(),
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

    fn is_text_item(&self, item: Item) -> bool {
        matches!(
            item,
            Item::Http
                | Item::Grpc
                | Item::InstallDir
                | Item::DataDir
                | Item::Advertise
                | Item::ServerUrl
                | Item::CaCert
                | Item::PublicUrl
                | Item::IisSiteName
                | Item::IisCertThumbprint
                | Item::TlsCert
                | Item::TlsKey
                | Item::TlsHosts
                | Item::ClientCaCert
        )
    }

    fn field_edit_mut(&mut self, item: Item) -> Option<(&mut String, &mut EditState)> {
        let Form {
            iis_site_name,
            iis_cert_thumbprint,
            http_addr,
            grpc_addr,
            install_dir,
            data_dir,
            advertise_addr,
            server_url,
            ca_cert,
            public_url,
            http_tls_cert,
            http_tls_key,
            http_tls_hosts,
            client_ca_cert,
            edits,
            ..
        } = self;
        let text = match item {
            Item::IisSiteName => iis_site_name,
            Item::IisCertThumbprint => iis_cert_thumbprint,
            Item::Http => http_addr,
            Item::Grpc => grpc_addr,
            Item::InstallDir => install_dir,
            Item::DataDir => data_dir,
            Item::Advertise => advertise_addr,
            Item::ServerUrl => server_url,
            Item::CaCert => ca_cert,
            Item::PublicUrl => public_url,
            Item::TlsCert => http_tls_cert,
            Item::TlsKey => http_tls_key,
            Item::TlsHosts => http_tls_hosts,
            Item::ClientCaCert => client_ca_cert,
            _ => return None,
        };
        Some((text, edits.entry(item).or_default()))
    }

    fn edit_state(&self, item: Item) -> EditState {
        self.edits.get(&item).cloned().unwrap_or_default()
    }

    fn run_edit(
        &mut self,
        item: Item,
        cmd: Cmd,
        paste: impl FnOnce() -> Option<String>,
    ) -> Option<Outcome> {
        let (text, state) = self.field_edit_mut(item)?;
        Some(Editor::new(text, state, EditOpts::default()).run(cmd, paste))
    }

    #[cfg(test)]
    fn insert_edit(&mut self, item: Item, input: &str) -> Option<bool> {
        let (text, state) = self.field_edit_mut(item)?;
        Some(Editor::new(text, state, EditOpts::default()).insert(input))
    }

    fn replace_edit(
        &mut self,
        item: Item,
        range: Option<Range<usize>>,
        input: &str,
    ) -> Option<bool> {
        let (text, state) = self.field_edit_mut(item)?;
        Some(Editor::new(text, state, EditOpts::default()).replace(range, input))
    }

    fn replace_and_mark_edit(
        &mut self,
        item: Item,
        range: Option<Range<usize>>,
        input: &str,
        selected: Option<Range<usize>>,
    ) -> Option<bool> {
        let (text, state) = self.field_edit_mut(item)?;
        Some(Editor::new(text, state, EditOpts::default()).replace_and_mark(
            range, input, selected,
        ))
    }

    fn click_edit(
        &mut self,
        item: Item,
        offset: usize,
        clicks: usize,
        extend: bool,
    ) -> Option<()> {
        let (text, state) = self.field_edit_mut(item)?;
        Editor::new(text, state, EditOpts::default()).click(offset, clicks, extend);
        Some(())
    }

    fn drag_edit(&mut self, item: Item, offset: usize) -> Option<()> {
        let (text, state) = self.field_edit_mut(item)?;
        Editor::new(text, state, EditOpts::default()).drag_to(offset);
        Some(())
    }

    /// Clamps the field caret/selection to the current text (external edits,
    /// focus changes) without dropping its undo history.
    fn focus_field(&mut self, item: Item) {
        if let Some((text, state)) = self.field_edit_mut(item) {
            let anchor = state.anchor(text);
            let cursor = state.cursor(text);
            state.set(text, anchor, cursor);
        }
    }

    /// Resets the field to a caret at the end (Browse replaced the value).
    fn reset_edit(&mut self, item: Item) {
        if let Some((text, state)) = self.field_edit_mut(item) {
            let len = text.len();
            state.reset();
            state.set(text, len, len);
        }
    }

    fn apply_browse_pick(
        &mut self,
        item: Item,
        result: Result<Option<String>, String>,
    ) -> Result<(), String> {
        let current = self.text(item);
        let path = filepicker::apply_pick(&current, result)?;
        if let Some(field) = self.text_mut(item) {
            *field = path;
        }
        self.reset_edit(item);
        self.sync_https_bind();
        Ok(())
    }

    fn iis_cert_candidates_at(
        &self,
        host: &str,
        now_rfc3339: &str,
    ) -> Vec<iis::CertCandidate> {
        iis::classify_certs(&self.iis_certs, host, now_rfc3339)
    }

    fn eligible_iis_certs_at(&self, now_rfc3339: &str) -> Vec<iis::CertProbe> {
        let Some(host) = plan::iis_public_host(&self.public_url) else {
            return Vec::new();
        };
        self.iis_cert_candidates_at(&host, now_rfc3339)
            .into_iter()
            .filter(|candidate| candidate.eligible())
            .map(|candidate| candidate.probe)
            .collect()
    }

    fn apply_iis_cert_probes_at(
        &mut self,
        probes: Vec<iis::CertProbe>,
        now_rfc3339: &str,
    ) {
        self.iis_certs = probes;
        self.iis_cert_scan_error = None;
        self.iis_cert_highlight = 0;
        self.sync_iis_cert_selection_at(now_rfc3339);
    }

    fn apply_iis_cert_probes(&mut self, probes: Vec<iis::CertProbe>) {
        let now = chrono::Utc::now().to_rfc3339();
        self.apply_iis_cert_probes_at(probes, &now);
    }

    fn apply_iis_cert_scan_error(&mut self, error: String) {
        self.iis_cert_scan_error = Some(error);
    }

    fn sync_iis_cert_selection_at(&mut self, now_rfc3339: &str) {
        let Some(host) = plan::iis_public_host(&self.public_url) else {
            return;
        };
        let next = iis::auto_select_thumbprint(
            &self.iis_certs,
            &host,
            now_rfc3339,
            &self.iis_cert_thumbprint,
        );
        if next != self.iis_cert_thumbprint {
            self.iis_cert_thumbprint = next;
            self.reset_edit(Item::IisCertThumbprint);
        }
        let eligible = self.eligible_iis_certs_at(now_rfc3339);
        if eligible.is_empty() {
            self.iis_cert_highlight = 0;
        } else if let Some(index) = eligible.iter().position(|probe| {
            iis::thumbprint_matches(&probe.thumbprint, &self.iis_cert_thumbprint)
        }) {
            self.iis_cert_highlight = index;
        } else if self.iis_cert_highlight >= eligible.len() {
            self.iis_cert_highlight = eligible.len() - 1;
        }
    }

    fn sync_iis_cert_selection(&mut self) {
        let now = chrono::Utc::now().to_rfc3339();
        self.sync_iis_cert_selection_at(&now);
    }

    fn select_iis_cert_thumbprint(&mut self, thumbprint: &str) -> bool {
        let thumb = thumbprint.trim().to_ascii_uppercase();
        if thumb.is_empty() {
            return false;
        }
        self.iis_cert_thumbprint = thumb;
        self.reset_edit(Item::IisCertThumbprint);
        true
    }

    fn move_iis_cert_highlight(&mut self, delta: isize, now_rfc3339: &str) {
        let len = self.eligible_iis_certs_at(now_rfc3339).len();
        if len == 0 {
            self.iis_cert_highlight = 0;
            return;
        }
        let len = len as isize;
        let current = self.iis_cert_highlight.min(len as usize - 1) as isize;
        self.iis_cert_highlight = (((current + delta) % len + len) % len) as usize;
    }

    fn activate_iis_cert_highlight_at(&mut self, now_rfc3339: &str) -> bool {
        let eligible = self.eligible_iis_certs_at(now_rfc3339);
        let Some(probe) = eligible.get(self.iis_cert_highlight) else {
            return false;
        };
        let thumb = probe.thumbprint.clone();
        self.select_iis_cert_thumbprint(&thumb)
    }

    fn create_iis_self_signed_cert_with_runner(
        &mut self,
        runner: &mut dyn iis::CommandRunner,
        now_rfc3339: &str,
    ) -> Result<SelfSignedCertFeedback, String> {
        let Some(host) = plan::iis_public_host(&self.public_url) else {
            return Err(i18n::t("platform_setup.ui.iis_cert_host_required").to_string());
        };
        let pem_path = plan::portal_selfsigned_cert_path_in(Path::new(self.data_dir.trim()));
        let created = iis::create_self_signed_cert_with_runner(&host, &pem_path, runner)?;
        match iis::discover_certs_with_runner(runner) {
            Ok(probes) => {
                self.iis_certs = probes;
                self.iis_cert_scan_error = None;
                self.iis_cert_highlight = 0;
            }
            Err(error) => {
                self.iis_cert_scan_error = Some(error);
            }
        }
        self.select_iis_cert_thumbprint(&created.thumbprint);
        self.sync_iis_cert_selection_at(now_rfc3339);
        let feedback = SelfSignedCertFeedback {
            name: iis::self_signed_friendly_name(&host),
            thumbprint: created.thumbprint,
            pem_path: created.pem_path.display().to_string(),
            export_warning: created.export_warning,
        };
        self.iis_cert_feedback = Some(feedback.clone());
        Ok(feedback)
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
                        items.extend([
                            Item::IisSiteName,
                            Item::IisCertList,
                            Item::IisCertRefresh,
                            Item::IisCertCreate,
                            Item::IisCertThumbprint,
                        ]);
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
    dragging_field: Option<Item>,
    field_layout: Option<(Item, Rc<EditFieldLayout>)>,
    timezone_selector: TimezoneSelector,
    timezone_scroll: ScrollHandle,
    log_scroll: ScrollHandle,
    log_scroll_state: LogScrollState,
    log_pane: LogPaneModel,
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
        let mut wizard = match initial {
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
                    dragging_field: None,
                    field_layout: None,
                    timezone_selector: TimezoneSelector::new(),
                    timezone_scroll: ScrollHandle::new(),
                    log_scroll: ScrollHandle::new(),
                    log_scroll_state: LogScrollState::new(),
                    log_pane: LogPaneModel::new(),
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
                    dragging_field: None,
                    field_layout: None,
                    timezone_selector: TimezoneSelector::new(),
                    timezone_scroll: ScrollHandle::new(),
                    log_scroll: ScrollHandle::new(),
                    log_scroll_state: LogScrollState::new(),
                    log_pane: LogPaneModel::new(),
                    error: None,
                    lines: Vec::new(),
                    running: false,
                    success: false,
                    outcome: None,
                    confirm_close: false,
                    launched: false,
                }
            }
        };
        if wizard.mode == Mode::Install
            && wizard.form.role != InstallRole::Client
            && wizard.form.effective_mode() == plan::PortalMode::Iis
        {
            wizard.refresh_iis_certs();
        }
        wizard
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
        self.reset_log_pane();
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
        self.reset_log_pane();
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
        self.reset_log_pane();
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
                let follow = !batch.is_empty()
                    && this.log_scroll_state.should_follow_new_output(
                        f32::from(this.log_scroll.offset().y),
                        f32::from(this.log_scroll.max_offset().y),
                    );
                this.lines.extend(batch);
                if follow {
                    this.log_scroll.scroll_to_bottom();
                }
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
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_timezone();
                    this.set_focus(item);
                    set(this);
                    cx.notify();
                }),
            )
    }

    fn set_focus(&mut self, item: Item) {
        self.focus = item;
        self.form.focus_field(item);
    }

    fn close_timezone(&mut self) {
        if self.timezone_selector.is_open() {
            self.timezone_selector.close();
        }
    }

    fn edit_field_view(&self, item: Item) -> EditFieldView {
        let shown = self.form.text(item);
        let state = self.form.edit_state(item);
        EditFieldView {
            cursor: state.cursor(&shown),
            anchor: state.anchor(&shown),
            scroll_x: state.scroll_x,
            shown,
        }
    }

    fn store_field_layout(&mut self, item: Item, layout: Rc<EditFieldLayout>, scroll_x: i32) {
        if let Some((_, state)) = self.form.field_edit_mut(item) {
            state.scroll_x = scroll_x;
        }
        self.field_layout = Some((item, layout));
    }

    fn click_field(
        &mut self,
        item: Item,
        offset: usize,
        clicks: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_timezone();
        self.set_focus(item);
        self.form.click_edit(item, offset, clicks, extend);
        self.dragging_field = Some(item);
        self.error = None;
        cx.notify();
    }

    fn drag_field(&mut self, item: Item, offset: usize, cx: &mut Context<Self>) {
        if self.dragging_field == Some(item) && self.form.drag_edit(item, offset).is_some() {
            self.error = None;
            cx.notify();
        }
    }

    fn sync_https_after_edit(&mut self) {
        if matches!(self.focus, Item::PublicUrl | Item::TlsCert | Item::TlsKey) {
            self.form.sync_https_bind();
        }
        if self.focus == Item::PublicUrl
            && self.form.role != InstallRole::Client
            && self.form.effective_mode() == plan::PortalMode::Iis
        {
            self.form.sync_iis_cert_selection();
        }
    }

    fn refresh_iis_certs(&mut self) {
        match iis::discover_local_machine_certs() {
            Ok(probes) => self.form.apply_iis_cert_probes(probes),
            Err(error) => self.form.apply_iis_cert_scan_error(error),
        }
    }

    fn create_iis_self_signed_cert(&mut self) {
        let now = chrono::Utc::now().to_rfc3339();
        let mut runner = iis::RealCommandRunner;
        match self
            .form
            .create_iis_self_signed_cert_with_runner(&mut runner, &now)
        {
            Ok(_) => self.error = None,
            Err(error) => {
                log::warn(&error);
                self.error = Some(error);
            }
        }
    }

    fn move_iis_cert_highlight(&mut self, delta: isize) {
        let now = chrono::Utc::now().to_rfc3339();
        self.form.move_iis_cert_highlight(delta, &now);
    }

    fn activate_iis_cert_highlight(&mut self) -> bool {
        let now = chrono::Utc::now().to_rfc3339();
        self.form.activate_iis_cert_highlight_at(&now)
    }

    fn browse_file(&mut self, item: Item, cx: &mut Context<Self>) {
        let title = i18n::t("platform_setup.ui.browse_dialog_title").to_string();
        match self
            .form
            .apply_browse_pick(item, filepicker::pick_file(&title))
        {
            Ok(()) => self.error = None,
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
                let next = if mods.shift {
                    items[(pos + items.len() - 1) % items.len()]
                } else {
                    items[(pos + 1) % items.len()]
                };
                self.set_focus(next);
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
            Item::PortalModeIis => {
                self.form.select_portal_mode(plan::PortalMode::Iis);
                self.refresh_iis_certs();
            }
            Item::IisCertList => {
                self.activate_iis_cert_highlight();
            }
            Item::IisCertRefresh => self.refresh_iis_certs(),
            Item::IisCertCreate => self.create_iis_self_signed_cert(),
            Item::Launch => self.form.launch = !self.form.launch,
            _ => {}
        }
    }

    fn reset_log_pane(&mut self) {
        self.log_scroll = ScrollHandle::new();
        self.log_scroll_state.reset();
        self.log_pane.reset();
    }

    fn observe_log_scroll(&mut self) {
        self.log_scroll_state.observe(
            f32::from(self.log_scroll.offset().y),
            f32::from(self.log_scroll.max_offset().y),
        );
    }

    fn copy_log(&mut self, cx: &mut Context<Self>) {
        let text = log_copy_text(&self.lines);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.log_pane.focus();
        let seq = self.log_pane.mark_copied();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.log_pane.clear_copied(seq) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_log_key(&mut self, action: LogKey, cx: &mut Context<Self>) {
        if action == LogKey::Copy {
            self.copy_log(cx);
            return;
        }
        self.log_pane.focus();
        let offset = self.log_scroll.offset();
        let max_offset = self.log_scroll.max_offset();
        let viewport = f32::from(self.log_scroll.bounds().size.height);
        let page = if viewport > 0.0 {
            viewport * LOG_PAGE_FRACTION
        } else {
            LOG_LINE_STEP * 10.0
        };
        if let Some(target) = log_scroll_target(
            action,
            f32::from(offset.y),
            f32::from(max_offset.y),
            page,
            LOG_LINE_STEP,
        ) {
            self.log_scroll.set_offset(point(offset.x, px(target)));
            self.observe_log_scroll();
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = mods.control || mods.platform;
        let shift = mods.shift;
        let alt = mods.alt;
        if self.step == Step::Config
            && self.timezone_selector.is_open()
            && self.timezone_key(event, cx)
        {
            return;
        }
        if self.step == Step::Config && key == "enter" && !event.is_held {
            if self.focus == Item::IisCertList {
                self.activate_iis_cert_highlight();
                self.error = None;
                cx.notify();
                return;
            }
            if self.focus == Item::IisCertRefresh {
                self.refresh_iis_certs();
                self.error = None;
                cx.notify();
                return;
            }
            if self.focus == Item::IisCertCreate {
                self.create_iis_self_signed_cert();
                cx.notify();
                return;
            }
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
        if let Some(action) = log_screen_key(self.step, key, primary, shift, alt) {
            self.handle_log_key(action, cx);
            return;
        }
        match self.step {
            Step::Config => {
                let items = self.form.items();
                let pos = items.iter().position(|i| *i == self.focus).unwrap_or(0);
                if self.form.is_text_item(self.focus) {
                    if !alt {
                        if let Some(cmd) = command_for_key(key, shift, primary, false) {
                            let Some(outcome) = self.form.run_edit(self.focus, cmd, || {
                                cx.read_from_clipboard().and_then(|item| item.text())
                            }) else {
                                return;
                            };
                            if let Some(text) = outcome.clipboard {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                            if outcome.changed {
                                self.sync_https_after_edit();
                            }
                            self.error = None;
                            cx.notify();
                            return;
                        }
                        if primary {
                            return;
                        }
                    }
                    if alt {
                        return;
                    }
                    let next = match key {
                        "tab" if shift => items[(pos + items.len() - 1) % items.len()],
                        "tab" | "down" => items[(pos + 1) % items.len()],
                        "up" => items[(pos + items.len() - 1) % items.len()],
                        _ => return,
                    };
                    self.set_focus(next);
                    self.error = None;
                    cx.notify();
                    return;
                }
                if primary || alt {
                    return;
                }
                if self.focus == Item::IisCertList {
                    match key {
                        "down" => {
                            self.move_iis_cert_highlight(1);
                            self.error = None;
                            cx.notify();
                            return;
                        }
                        "up" => {
                            self.move_iis_cert_highlight(-1);
                            self.error = None;
                            cx.notify();
                            return;
                        }
                        _ => {}
                    }
                }
                match key {
                    "tab" if shift => {
                        let next = items[(pos + items.len() - 1) % items.len()];
                        self.set_focus(next);
                    }
                    "tab" | "down" => {
                        let next = items[(pos + 1) % items.len()];
                        self.set_focus(next);
                    }
                    "up" => {
                        let next = items[(pos + items.len() - 1) % items.len()];
                        self.set_focus(next);
                    }
                    "space" if self.focus == Item::Timezone => {
                        self.open_timezone(cx);
                    }
                    "space" if self.focus != Item::Timezone => {
                        self.activate_toggle();
                    }
                    _ => return,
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
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    action(this, cx);
                }),
            );
        }
        b
    }

    fn text_field(&self, label: &'static str, item: Item, cx: &mut Context<Self>) -> Div {
        let focused = self.focus == item;
        let field = EditField::new(
            item,
            cx.entity(),
            self.focus_handle.clone(),
            focused,
        );
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(self.field_label(label, item))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(3.0))
                    .border_1()
                    .border_color(rgb(if focused { ACCENT } else { LINE2 }))
                    .bg(rgb(if focused { SEL_BG } else { BG }))
                    .text_color(rgb(TEXT))
                    .child(field)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.close_timezone();
                            this.set_focus(item);
                            this.error = None;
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
                    this.set_focus(item);
                    this.browse_file(item, cx);
                    window.activate_window();
                    window.focus(&this.focus_handle, cx);
                    this.set_focus(item);
                    cx.notify();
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
                    this.set_focus(Item::Timezone);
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
                    this.set_focus(Item::Timezone);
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

    fn render_iis_cert_picker(&self, cx: &mut Context<Self>) -> Div {
        let focused_refresh = self.focus == Item::IisCertRefresh;
        let focused_create = self.focus == Item::IisCertCreate;
        let create = div()
            .id("iis-cert-create")
            .flex_none()
            .px(px(10.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(if focused_create { ACCENT } else { LINE2 }))
            .text_color(rgb(if focused_create { ACCENT } else { TEXT }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(BG3)))
            .child(i18n::t("platform_setup.ui.iis_cert_create"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_timezone();
                    this.set_focus(Item::IisCertCreate);
                    this.create_iis_self_signed_cert();
                    cx.notify();
                }),
            );
        let refresh = div()
            .id("iis-cert-refresh")
            .flex_none()
            .px(px(10.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(if focused_refresh { ACCENT } else { LINE2 }))
            .text_color(rgb(if focused_refresh { ACCENT } else { TEXT }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(BG3)))
            .child(i18n::t("platform_setup.ui.iis_cert_refresh"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_timezone();
                    this.set_focus(Item::IisCertRefresh);
                    this.refresh_iis_certs();
                    this.error = None;
                    cx.notify();
                }),
            );
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(8.0))
            .border_1()
            .border_color(rgb(LINE2))
            .bg(rgb(BG2))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child(i18n::t("platform_setup.ui.iis_cert_picker_title")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(create)
                            .child(refresh),
                    ),
            );
        if let Some(error) = &self.form.iis_cert_scan_error {
            panel = panel.child(div().text_color(rgb(FAIL)).child(error.clone()));
        }
        if let Some(feedback) = &self.form.iis_cert_feedback {
            let mut note = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(div().text_color(rgb(OK)).child(i18n::t_fmt(
                    "platform_setup.ui.iis_cert_create_success",
                    &[
                        ("name", &feedback.name),
                        ("thumbprint", &feedback.thumbprint),
                        ("path", &feedback.pem_path),
                    ],
                )));
            if let Some(warning) = &feedback.export_warning {
                note = note.child(div().text_color(rgb(WARN)).child(warning.clone()));
            }
            panel = panel.child(note);
        }
        let Some(host) = plan::iis_public_host(&self.form.public_url) else {
            return panel.child(
                div()
                    .text_color(rgb(MUTED))
                    .child(i18n::t("platform_setup.ui.iis_cert_host_required")),
            );
        };
        let now = chrono::Utc::now().to_rfc3339();
        let candidates = self.form.iis_cert_candidates_at(&host, &now);
        let eligible: Vec<&iis::CertCandidate> = candidates
            .iter()
            .filter(|candidate| candidate.eligible())
            .collect();
        let rejected: Vec<&iis::CertCandidate> = candidates
            .iter()
            .filter(|candidate| !candidate.eligible())
            .collect();
        if eligible.is_empty() {
            panel = panel.child(
                div()
                    .text_color(rgb(WARN))
                    .child(i18n::t_fmt(
                        "platform_setup.ui.iis_cert_none_eligible",
                        &[("host", &host)],
                    )),
            );
        }
        for (index, candidate) in eligible.iter().enumerate() {
            let probe = &candidate.probe;
            let thumb = probe.thumbprint.trim().to_ascii_uppercase();
            let name = cert_display_name(probe);
            let expiry = cert_expiry_date(&probe.not_after);
            let selected =
                iis::thumbprint_matches(&probe.thumbprint, &self.form.iis_cert_thumbprint);
            let focused =
                self.focus == Item::IisCertList && self.form.iis_cert_highlight == index;
            let thumb_for_click = thumb.clone();
            let mut row = div()
                .id(SharedString::from(format!("iis-cert-{index}")))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(8.0))
                .py(px(5.0))
                .border_1()
                .border_color(rgb(if selected || focused { ACCENT } else { LINE }))
                .bg(rgb(if selected {
                    SEL_BG
                } else if focused {
                    BG3
                } else {
                    BG
                }))
                .text_color(rgb(TEXT))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(BG3)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .children(selected.then(|| {
                            div().flex_none().text_color(rgb(ACCENT)).child("✓")
                        })),
                )
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(i18n::t_fmt(
                            "platform_setup.ui.iis_cert_thumbprint_line",
                            &[("thumbprint", &thumb)],
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(FAINT))
                        .child(i18n::t_fmt(
                            "platform_setup.ui.iis_cert_expiry_line",
                            &[("date", &expiry)],
                        )),
                );
            row = row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_timezone();
                    this.set_focus(Item::IisCertList);
                    this.form.select_iis_cert_thumbprint(&thumb_for_click);
                    this.form.iis_cert_highlight = index;
                    this.error = None;
                    cx.notify();
                }),
            );
            panel = panel.child(row);
        }
        let current = self.form.iis_cert_thumbprint.trim();
        if !current.is_empty()
            && !eligible
                .iter()
                .any(|candidate| iis::thumbprint_matches(&candidate.probe.thumbprint, current))
        {
            panel = panel.child(
                div()
                    .text_color(rgb(WARN))
                    .child(i18n::t_fmt(
                        "platform_setup.ui.iis_cert_current_invalid",
                        &[("host", &host)],
                    )),
            );
        }
        if !rejected.is_empty() {
            panel = panel.child(
                div()
                    .mt(px(2.0))
                    .text_color(rgb(FAINT))
                    .child(i18n::t("platform_setup.ui.iis_cert_invalid_heading")),
            );
            for (index, candidate) in rejected.iter().enumerate() {
                let probe = &candidate.probe;
                let thumb = probe.thumbprint.trim().to_ascii_uppercase();
                let name = cert_display_name(probe);
                let expiry = cert_expiry_date(&probe.not_after);
                let reason = candidate
                    .reject_reason
                    .as_ref()
                    .map(iis::CertRejectReason::short_reason)
                    .unwrap_or_default();
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("iis-cert-rejected-{index}")))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .border_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(BG))
                        .text_color(rgb(FAINT))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(div().flex_1().min_w_0().truncate().child(name))
                                .child(div().flex_none().text_color(rgb(WARN)).child(reason)),
                        )
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t_fmt(
                                    "platform_setup.ui.iis_cert_thumbprint_line",
                                    &[("thumbprint", &thumb)],
                                )),
                        )
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t_fmt(
                                    "platform_setup.ui.iis_cert_expiry_line",
                                    &[("date", &expiry)],
                                )),
                        ),
                );
            }
        }
        panel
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
                        .child(self.render_iis_cert_picker(cx))
                        .child(self.text_field(
                            i18n::t("platform_setup.ui.iis_cert_thumbprint"),
                            Item::IisCertThumbprint,
                            cx,
                        ))
                        .child(
                            div()
                                .text_color(rgb(FAINT))
                                .child(i18n::t("platform_setup.ui.iis_cert_advanced_hint")),
                        )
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

    fn render_output(&mut self, cx: &mut Context<Self>) -> Div {
        self.observe_log_scroll();
        let focused = self.log_pane.focused();
        let copy_button = div()
            .id("platform-setup-log-copy")
            .flex_none()
            .px(px(10.0))
            .py(px(3.0))
            .border_1()
            .border_color(rgb(if self.log_pane.copied() { OK } else { LINE2 }))
            .text_color(rgb(if self.log_pane.copied() { OK } else { TEXT }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(BG3)))
            .child(i18n::t(self.log_pane.copy_label_key()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.copy_log(cx);
                }),
            );
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(if focused { MUTED } else { FAINT }))
                    .child(i18n::t("platform_setup.ui.log_scroll_hint").to_string()),
            )
            .child(copy_button);
        let mut log_pane = div()
            .id("platform-setup-log")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .pr(px(10.0))
            .overflow_y_scroll()
            .track_scroll(&self.log_scroll)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.log_pane.focus();
                    cx.notify();
                }),
            );
        for line in &self.lines {
            let color = if line.contains("[OK]") {
                OK
            } else if line.contains("[FAIL]") {
                FAIL
            } else if line.contains("[WARN]") {
                WARN
            } else {
                MUTED
            };
            log_pane = log_pane.child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(rgb(color))
                    .child(line.clone()),
            );
        }
        let scrollbar = log_scrollbar_thumb(
            f32::from(self.log_scroll.offset().y),
            f32::from(self.log_scroll.max_offset().y),
            f32::from(self.log_scroll.bounds().size.height),
        )
        .map(|(top, height)| {
            div()
                .absolute()
                .top(px(top))
                .right(px(1.0))
                .w(px(4.0))
                .h(px(height))
                .rounded_sm()
                .bg(rgb(if focused { ACCENT } else { LINE2 }))
        });
        let pane_wrap = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(log_pane)
            .children(scrollbar);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { LINE }))
            .bg(rgb(BG2))
            .h(px(360.0))
            .overflow_hidden()
            .child(toolbar)
            .child(pane_wrap)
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
        &mut self,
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
            .child(self.render_output(cx))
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

fn cert_display_name(probe: &iis::CertProbe) -> String {
    let cn = probe.cn.trim().trim_matches('"');
    if !cn.is_empty() {
        return cn.to_string();
    }
    let subject = probe.subject.trim();
    if !subject.is_empty() {
        return subject.to_string();
    }
    probe.thumbprint.trim().to_ascii_uppercase()
}

fn cert_expiry_date(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .split('T')
        .next()
        .unwrap_or(trimmed)
        .to_string()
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
    w.refresh_iis_certs();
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

struct EditFieldView {
    shown: String,
    cursor: usize,
    anchor: usize,
    scroll_x: i32,
}

#[derive(Clone)]
struct EditFieldLayout {
    shaped: ShapedLine,
    bounds: Bounds<Pixels>,
    scroll_x: Pixels,
    line_height: Pixels,
}

impl EditFieldLayout {
    fn offset_for_point(&self, position: Point<Pixels>) -> usize {
        let x = position.x - self.bounds.left() + self.scroll_x;
        self.shaped.closest_index_for_x(x).min(self.shaped.len())
    }

    fn bounds_for_range(&self, range: Range<usize>) -> Bounds<Pixels> {
        let x = |offset: usize| {
            self.bounds.left() - self.scroll_x
                + self.shaped.x_for_index(offset.min(self.shaped.len()))
        };
        Bounds::from_corners(
            point(x(range.start), self.bounds.top()),
            point(x(range.end.max(range.start)), self.bounds.bottom()),
        )
    }
}

struct EditFieldPrepaint {
    layout: Rc<EditFieldLayout>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    hitbox: Hitbox,
    scroll_x: i32,
}

struct EditField {
    item: Item,
    host: Entity<Wizard>,
    focus_handle: FocusHandle,
    active: bool,
}

impl EditField {
    fn new(item: Item, host: Entity<Wizard>, focus_handle: FocusHandle, active: bool) -> Self {
        Self {
            item,
            host,
            focus_handle,
            active,
        }
    }
}

impl Element for EditField {
    type RequestLayoutState = ();
    type PrepaintState = EditFieldPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let view = self.host.read(cx).edit_field_view(self.item);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let base = TextRun {
            len: view.shown.len(),
            font: style.font(),
            color: rgb(TEXT).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if view.shown.is_empty() {
            Vec::new()
        } else {
            vec![base]
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(view.shown),
            font_size,
            &runs,
            None,
        );
        let cursor = view.cursor.min(shaped.len());
        let anchor = view.anchor.min(shaped.len());
        let caret_x = shaped.x_for_index(cursor);
        let (scroll_x, scroll) = if self.active {
            let line_width = f32::from(shaped.width()) as i32;
            let x = text_edit::reveal(
                view.scroll_x,
                f32::from(caret_x) as i32,
                f32::from(bounds.size.width) as i32,
                line_width,
                2,
            );
            (x, px(x as f32))
        } else {
            (0, px(0.0))
        };
        let mut selection = Vec::new();
        let mut caret = None;
        if self.active {
            let (low, high) = (cursor.min(anchor), cursor.max(anchor));
            if low < high {
                let left = bounds.left() - scroll + shaped.x_for_index(low);
                let right = bounds.left() - scroll + shaped.x_for_index(high);
                let top = bounds.top();
                selection.push(fill(
                    Bounds::from_corners(point(left, top), point(right, top + line_height)),
                    rgba((ACCENT << 8) | 0x66),
                ));
            }
            let caret_left = bounds.left() - scroll + caret_x;
            caret = Some(fill(
                Bounds::new(point(caret_left, bounds.top()), size(px(1.5), line_height)),
                rgb(TEXT),
            ));
        }
        let layout = Rc::new(EditFieldLayout {
            shaped,
            bounds,
            scroll_x: scroll,
            line_height,
        });
        EditFieldPrepaint {
            layout,
            selection,
            caret,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = prepaint.layout.clone();
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
        if self.active {
            window.handle_input(
                &self.focus_handle,
                ElementInputHandler::new(bounds, self.host.clone()),
                cx,
            );
            let (item, scroll_x) = (self.item, prepaint.scroll_x);
            let layout_for_store = layout.clone();
            self.host.update(cx, |wizard, _| {
                wizard.store_field_layout(item, layout_for_store, scroll_x);
            });
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            let origin = point(bounds.left() - layout.scroll_x, bounds.top());
            layout
                .shaped
                .paint(
                    origin,
                    layout.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });
        let host = self.host.clone();
        let hitbox = prepaint.hitbox.clone();
        let item = self.item;
        let focus_handle = self.focus_handle.clone();
        window.on_mouse_event({
            let host = host.clone();
            let layout = layout.clone();
            let focus_handle = focus_handle.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered_at(event.position, window)
                {
                    return;
                }
                let offset = layout.offset_for_point(event.position);
                window.focus(&focus_handle, cx);
                host.update(cx, |wizard, cx| {
                    wizard.click_field(
                        item,
                        offset,
                        event.click_count,
                        event.modifiers.shift,
                        cx,
                    );
                });
            }
        });
        window.on_mouse_event({
            let host = host.clone();
            let layout = layout.clone();
            move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.pressed_button != Some(MouseButton::Left)
                {
                    return;
                }
                if host.read(cx).dragging_field == Some(item) {
                    let offset = layout.offset_for_point(event.position);
                    host.update(cx, |wizard, cx| wizard.drag_field(item, offset, cx));
                }
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Bubble && host.read(cx).dragging_field.is_some() {
                host.update(cx, |wizard, _| wizard.dragging_field = None);
            }
        });
    }
}

impl EntityInputHandler for Wizard {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return None;
        }
        let text = self.form.text(item);
        let range = text_edit::range_from_utf16(&text, &range_utf16);
        actual_range.replace(text_edit::range_to_utf16(&text, &range));
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return None;
        }
        let text = self.form.text(item);
        let state = self.form.edit_state(item);
        Some(UTF16Selection {
            range: text_edit::range_to_utf16(&text, &state.range(&text)),
            reversed: state.cursor(&text) < state.anchor(&text),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return None;
        }
        let text = self.form.text(item);
        let state = self.form.edit_state(item);
        state
            .marked
            .as_ref()
            .map(|mark| text_edit::range_to_utf16(&text, mark))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.focus;
        if let Some((_, state)) = self.form.field_edit_mut(item) {
            state.marked = None;
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return;
        }
        let range = range_utf16.map(|range| {
            let text = self.form.text(item);
            text_edit::range_from_utf16(&text, &range)
        });
        let changed = self.form.replace_edit(item, range, new_text).unwrap_or(false);
        if changed {
            self.sync_https_after_edit();
            self.error = None;
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return;
        }
        let range = range_utf16.map(|range| {
            let text = self.form.text(item);
            text_edit::range_from_utf16(&text, &range)
        });
        let selected = new_selected_range_utf16
            .map(|selected| text_edit::range_from_utf16(new_text, &selected));
        let changed = self
            .form
            .replace_and_mark_edit(item, range, new_text, selected)
            .unwrap_or(false);
        if changed {
            self.sync_https_after_edit();
            self.error = None;
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let item = self.focus;
        let (layout_item, layout) = self.field_layout.clone()?;
        if layout_item != item {
            return None;
        }
        let text = self.form.text(item);
        let range = text_edit::range_from_utf16(&text, &range_utf16);
        Some(layout.bounds_for_range(range))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let item = self.focus;
        let (layout_item, layout) = self.field_layout.clone()?;
        if layout_item != item {
            return None;
        }
        let text = self.form.text(item);
        let offset = layout.offset_for_point(point);
        Some(text_edit::utf16_from_utf8(&text, offset))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let item = self.focus;
        if !self.form.is_text_item(item) {
            return;
        }
        let text = self.form.text(item);
        let range = text_edit::range_from_utf16(&text, &range_utf16);
        if let Some((_, state)) = self.form.field_edit_mut(item) {
            state.set(&text, range.start, range.end);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if !self.form.is_text_item(self.focus) {
            return None;
        }
        Some(self.form.text(self.focus).encode_utf16().count())
    }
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
            iis_certs: Vec::new(),
            iis_cert_scan_error: None,
            iis_cert_highlight: 0,
            iis_cert_feedback: None,
            edits: HashMap::new(),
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
        assert!(items.contains(&Item::IisCertList));
        assert!(items.contains(&Item::IisCertRefresh));
        assert!(items.contains(&Item::IisCertCreate));
        assert!(items.contains(&Item::IisCertThumbprint));
        let pos = |item: Item| items.iter().position(|i| *i == item).unwrap();
        assert!(pos(Item::IisSiteName) < pos(Item::IisCertList));
        assert!(pos(Item::IisCertList) < pos(Item::IisCertRefresh));
        assert!(pos(Item::IisCertRefresh) < pos(Item::IisCertCreate));
        assert!(pos(Item::IisCertCreate) < pos(Item::IisCertThumbprint));
        assert!(pos(Item::IisCertThumbprint) < pos(Item::Timezone));
        assert!(!form.is_text_item(Item::IisCertList));
        assert!(!form.is_text_item(Item::IisCertRefresh));
        assert!(!form.is_text_item(Item::IisCertCreate));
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
        assert!(!direct_items.contains(&Item::IisCertList));
        assert!(!direct_items.contains(&Item::IisCertRefresh));
        assert!(!direct_items.contains(&Item::IisCertCreate));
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

    const UI_NOW: &str = "2026-06-01T00:00:00Z";
    const UI_THUMB_A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const UI_THUMB_WILD: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    const UI_THUMB_OTHER: &str = "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC";

    fn ui_cert(
        thumb: &str,
        cn: &str,
        san: &str,
        private: bool,
        not_after: &str,
        eku: &str,
    ) -> iis::CertProbe {
        iis::CertProbe {
            found: true,
            subject: format!("CN={cn}"),
            thumbprint: thumb.to_string(),
            has_private_key: private,
            not_before: "2026-01-01T00:00:00Z".into(),
            not_after: not_after.into(),
            eku: eku.into(),
            san: san.into(),
            cn: cn.into(),
        }
    }

    fn iis_form(public_url: &str) -> Form {
        let mut form = Form::from_config(&InstallConfig::default());
        form.select_portal_mode(plan::PortalMode::Iis);
        form.public_url = public_url.to_string();
        form
    }

    #[test]
    fn iis_cert_picker_filters_host_auto_selects_and_handles_selection_and_keyboard() {
        let probes = vec![
            ui_cert(
                UI_THUMB_A,
                "portal.example",
                "DNS Name=portal.example",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
            ui_cert(
                UI_THUMB_WILD,
                "wild",
                "DNS Name=*.example",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
            ui_cert(
                UI_THUMB_OTHER,
                "other.test",
                "DNS Name=other.test",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
        ];
        let mut form = iis_form("https://portal.example");
        form.apply_iis_cert_probes_at(probes.clone(), UI_NOW);
        assert_eq!(
            form.iis_cert_thumbprint, "",
            "multiple eligible certificates must not auto-pick"
        );
        assert_eq!(form.eligible_iis_certs_at(UI_NOW).len(), 2);

        assert!(form.select_iis_cert_thumbprint(UI_THUMB_A));
        assert_eq!(form.apply().iis_cert_thumbprint, UI_THUMB_A);

        form.public_url = "https://other.test".into();
        form.sync_iis_cert_selection_at(UI_NOW);
        assert_eq!(form.iis_cert_thumbprint, UI_THUMB_OTHER);
        let eligible = form.eligible_iis_certs_at(UI_NOW);
        assert_eq!(eligible.len(), 1);
        assert_eq!(eligible[0].thumbprint, UI_THUMB_OTHER);

        form.public_url = "https://none.test".into();
        form.sync_iis_cert_selection_at(UI_NOW);
        assert!(form.eligible_iis_certs_at(UI_NOW).is_empty());
        assert_eq!(form.iis_cert_thumbprint, UI_THUMB_OTHER);

        form.public_url = "https://portal.example".into();
        form.iis_cert_highlight = 0;
        form.move_iis_cert_highlight(1, UI_NOW);
        assert_eq!(form.iis_cert_highlight, 1);
        let expected = form.eligible_iis_certs_at(UI_NOW)[1].thumbprint.clone();
        assert!(form.activate_iis_cert_highlight_at(UI_NOW));
        assert_eq!(form.iis_cert_thumbprint, expected);

        form.apply_iis_cert_scan_error("No se pudieron leer los certificados".into());
        assert_eq!(
            form.iis_cert_scan_error.as_deref(),
            Some("No se pudieron leer los certificados")
        );
        assert_eq!(form.iis_certs.len(), 3, "failed refresh keeps cached probes");
        form.apply_iis_cert_probes_at(probes, UI_NOW);
        assert!(form.iis_cert_scan_error.is_none(), "successful refresh clears the error");
    }

    #[test]
    fn iis_cert_picker_auto_selects_single_eligible_and_reason_copy_is_bilingual() {
        let _locale = crate::test_locale(Lang::Es);
        let probes = vec![
            ui_cert(
                UI_THUMB_A,
                "portal.example",
                "DNS Name=portal.example",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
            ui_cert(
                UI_THUMB_WILD,
                "client",
                "DNS Name=portal.example",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.2",
            ),
            ui_cert(
                UI_THUMB_OTHER,
                "expired",
                "DNS Name=portal.example",
                true,
                "2026-05-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
            ui_cert(
                "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD",
                "nokey",
                "DNS Name=portal.example",
                false,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
            ui_cert(
                "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE",
                "other.example",
                "DNS Name=other.example",
                true,
                "2027-01-01T00:00:00Z",
                "1.3.6.1.5.5.7.3.1",
            ),
        ];
        let mut form = iis_form("https://portal.example");
        form.apply_iis_cert_probes_at(probes, UI_NOW);
        assert_eq!(form.iis_cert_thumbprint, UI_THUMB_A);
        let candidates = form.iis_cert_candidates_at("portal.example", UI_NOW);
        assert_eq!(candidates.iter().filter(|c| c.eligible()).count(), 1);
        assert_eq!(candidates.len(), 5);

        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_eku"),
            "Sin autenticación de servidor (EKU)"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_expired"),
            "Certificado vencido"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_no_private_key"),
            "Sin clave privada"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_host_mismatch"),
            "No coincide con el host"
        );
        assert!(!i18n::t("platform_setup.iis.cert_scan_failed").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_none_eligible").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_refresh").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_picker_title").is_empty());

        crate::apply_language(Lang::En);
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_eku"),
            "Missing server authentication (EKU)"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_expired"),
            "Certificate expired"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_no_private_key"),
            "No private key"
        );
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_reason_host_mismatch"),
            "Does not match the host"
        );
        assert!(!i18n::t("platform_setup.iis.cert_scan_failed").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_none_eligible").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_refresh").is_empty());
        assert!(!i18n::t("platform_setup.ui.iis_cert_picker_title").is_empty());
    }

    #[test]
    fn iis_self_signed_creation_requires_valid_host_and_reports_errors() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = iis_form("http://portal.example");
        form.data_dir = r"C:\Data".into();
        let mut runner = ui_iis_runner(
            ok_cmd(&format!("THUMBPRINT={UI_THUMB_NEW}\n")),
            ok_cmd("EXPORTED=C:\\Data\\portal-selfsigned.pem\n"),
            ok_cmd(""),
        );
        let err = form
            .create_iis_self_signed_cert_with_runner(&mut runner, UI_NOW)
            .unwrap_err();
        assert!(err.contains("PUBLIC_URL"), "{err}");
        assert!(runner.calls.is_empty());
        assert_eq!(form.iis_cert_thumbprint, "");
        assert!(form.iis_cert_feedback.is_none());

        let mut form = iis_form("https://portal.example");
        form.data_dir = r"C:\Data".into();
        let mut runner = ui_iis_runner(
            Ok(iis::CmdOutput {
                code: 5,
                stdout: String::new(),
                stderr: "Access denied".into(),
            }),
            ok_cmd(""),
            ok_cmd(""),
        );
        let err = form
            .create_iis_self_signed_cert_with_runner(&mut runner, UI_NOW)
            .unwrap_err();
        assert!(err.contains("Access denied") && err.contains("administrator"), "{err}");
        assert_eq!(form.iis_cert_thumbprint, "");
        assert!(form.iis_cert_feedback.is_none());
        assert_eq!(runner.calls.len(), 1);
    }

    #[test]
    fn iis_self_signed_creation_refreshes_auto_selects_new_cert_and_exports_pem() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = iis_form("https://portal.example");
        form.data_dir = r"C:\Data".into();
        let list = ui_cert_list_output(&[
            (UI_THUMB_A, "portal.example"),
            (UI_THUMB_NEW, "portal.example"),
        ]);
        let mut runner = ui_iis_runner(
            ok_cmd(&format!("THUMBPRINT={UI_THUMB_NEW}\n")),
            ok_cmd("EXPORTED=C:\\Data\\portal-selfsigned.pem\n"),
            ok_cmd(&list),
        );
        let feedback = form
            .create_iis_self_signed_cert_with_runner(&mut runner, UI_NOW)
            .unwrap();
        assert_eq!(feedback.name, "SQL Audit Platform portal.example");
        assert_eq!(feedback.thumbprint, UI_THUMB_NEW);
        assert_eq!(feedback.pem_path, r"C:\Data\portal-selfsigned.pem");
        assert!(feedback.export_warning.is_none());
        assert_eq!(form.iis_cert_thumbprint, UI_THUMB_NEW);
        assert_eq!(form.apply().iis_cert_thumbprint, UI_THUMB_NEW);
        assert_eq!(form.iis_certs.len(), 2);
        assert_eq!(runner.calls.len(), 3);
        assert!(runner.calls[0]
            .args
            .windows(2)
            .any(|w| w == ["-WindowStyle", "Hidden"]));
        let export_script = runner.calls[1].args.last().map(String::as_str).unwrap();
        assert!(export_script.contains("X509ContentType]::Cert"), "{export_script}");
        assert!(!export_script.contains("Pkcs12"), "{export_script}");
        assert!(form.iis_cert_feedback.is_some());
    }

    #[test]
    fn iis_self_signed_export_failure_keeps_cert_and_reports_warning() {
        let _locale = crate::test_locale(Lang::En);
        let mut form = iis_form("https://portal.example");
        form.data_dir = r"C:\Data".into();
        let list = ui_cert_list_output(&[(UI_THUMB_NEW, "portal.example")]);
        let mut runner = ui_iis_runner(
            ok_cmd(&format!("THUMBPRINT={UI_THUMB_NEW}\n")),
            Ok(iis::CmdOutput {
                code: 1,
                stdout: String::new(),
                stderr: "disk full".into(),
            }),
            ok_cmd(&list),
        );
        let feedback = form
            .create_iis_self_signed_cert_with_runner(&mut runner, UI_NOW)
            .unwrap();
        assert_eq!(feedback.thumbprint, UI_THUMB_NEW);
        assert_eq!(form.iis_cert_thumbprint, UI_THUMB_NEW);
        let warning = feedback.export_warning.expect("export warning");
        assert!(
            warning.contains(r"C:\Data\portal-selfsigned.pem") && warning.contains("disk full"),
            "{warning}"
        );
        assert_eq!(runner.calls.len(), 3);
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_create"),
            "Create self-signed certificate"
        );
        crate::apply_language(Lang::Es);
        assert_eq!(
            i18n::t("platform_setup.ui.iis_cert_create"),
            "Crear certificado autofirmado"
        );
    }

    const UI_THUMB_NEW: &str = "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD";

    struct UiIisRunner {
        create: Result<iis::CmdOutput, String>,
        export: Result<iis::CmdOutput, String>,
        list: Result<iis::CmdOutput, String>,
        calls: Vec<iis::IisCommand>,
    }

    impl iis::CommandRunner for UiIisRunner {
        fn run(&mut self, cmd: &iis::IisCommand) -> Result<iis::CmdOutput, String> {
            self.calls.push(cmd.clone());
            let script = cmd.args.last().map(String::as_str).unwrap_or("");
            if script.contains("New-SelfSignedCertificate") {
                self.create.clone()
            } else if script.contains("X509ContentType") {
                self.export.clone()
            } else {
                self.list.clone()
            }
        }
    }

    fn ok_cmd(stdout: &str) -> Result<iis::CmdOutput, String> {
        Ok(iis::CmdOutput {
            code: 0,
            stdout: stdout.to_string(),
            stderr: String::new(),
        })
    }

    fn ui_iis_runner(
        create: Result<iis::CmdOutput, String>,
        export: Result<iis::CmdOutput, String>,
        list: Result<iis::CmdOutput, String>,
    ) -> UiIisRunner {
        UiIisRunner {
            create,
            export,
            list,
            calls: Vec::new(),
        }
    }

    fn ui_cert_list_output(entries: &[(&str, &str)]) -> String {
        entries
            .iter()
            .map(|(thumb, host)| {
                format!(
                    "BEGIN_CERT\nFOUND=1\nSUBJECT=CN={host}\nTHUMBPRINT={thumb}\nHAS_PRIVATE_KEY=True\nNOT_BEFORE=2026-01-01T00:00:00Z\nNOT_AFTER=2027-01-01T00:00:00Z\nEKU=1.3.6.1.5.5.7.3.1\nSAN=DNS Name={host}\nCN={host}\nEND_CERT\n"
                )
            })
            .collect()
    }

    #[test]
    fn text_field_editing_moves_selects_deletes_and_replaces_selection() {
        use sql_audit_desktop::text_edit::{Cmd, Motion};

        let mut form = Form::from_config(&InstallConfig::default());
        form.http_addr = "127.0.0.1:8080".into();
        form.focus_field(Item::Http);
        assert_eq!(form.edit_state(Item::Http).cursor(&form.http_addr), 14);

        form.run_edit(
            Item::Http,
            Cmd::Move {
                motion: Motion::Home,
                extend: false,
            },
            || None,
        );
        assert_eq!(form.edit_state(Item::Http).cursor(&form.http_addr), 0);
        form.run_edit(
            Item::Http,
            Cmd::Move {
                motion: Motion::WordRight,
                extend: true,
            },
            || None,
        );
        assert_eq!(form.edit_state(Item::Http).range(&form.http_addr), 0..3);
        form.insert_edit(Item::Http, "X");
        assert_eq!(form.http_addr, "X.0.0.1:8080");
        assert_eq!(form.edit_state(Item::Http).cursor(&form.http_addr), 1);

        form.run_edit(Item::Http, Cmd::SelectAll, || None);
        assert_eq!(
            form.edit_state(Item::Http).range(&form.http_addr),
            0..form.http_addr.len()
        );
        form.insert_edit(Item::Http, "abc");
        assert_eq!(form.http_addr, "abc");
        form.run_edit(
            Item::Http,
            Cmd::Move {
                motion: Motion::Left,
                extend: false,
            },
            || None,
        );
        form.run_edit(Item::Http, Cmd::Delete, || None);
        assert_eq!(form.http_addr, "ab");
        form.run_edit(Item::Http, Cmd::Undo, || None);
        assert_eq!(form.http_addr, "abc");
        form.run_edit(Item::Http, Cmd::Redo, || None);
        assert_eq!(form.http_addr, "ab");
    }

    #[test]
    fn text_field_editing_copies_cuts_pastes_and_replaces_selection() {
        use sql_audit_desktop::text_edit::Cmd;

        let mut form = Form::from_config(&InstallConfig::default());
        form.server_url = "https://ctl.example:9443".into();
        form.focus_field(Item::ServerUrl);
        form.run_edit(Item::ServerUrl, Cmd::SelectAll, || None);
        let copied = form
            .run_edit(Item::ServerUrl, Cmd::Copy, || None)
            .expect("copy outcome");
        assert_eq!(copied.clipboard.as_deref(), Some("https://ctl.example:9443"));
        let cut = form
            .run_edit(Item::ServerUrl, Cmd::Cut, || None)
            .expect("cut outcome");
        assert_eq!(cut.clipboard.as_deref(), Some("https://ctl.example:9443"));
        assert_eq!(form.server_url, "");
        form.run_edit(Item::ServerUrl, Cmd::Paste, || {
            Some("https://new.example:9443".into())
        });
        assert_eq!(form.server_url, "https://new.example:9443");
        form.insert_edit(Item::ServerUrl, "!");
        assert_eq!(form.server_url, "https://new.example:9443!");
        form.run_edit(Item::ServerUrl, Cmd::SelectAll, || None);
        form.insert_edit(Item::ServerUrl, "replaced");
        assert_eq!(form.server_url, "replaced");
    }

    #[test]
    fn browse_pick_replaces_path_and_clamps_selection_to_end() {
        use sql_audit_desktop::text_edit::{Cmd, Motion};

        let mut form = Form::from_config(&InstallConfig::default());
        form.ca_cert = "C:\\certs\\old-ca.pem".into();
        form.focus_field(Item::CaCert);
        form.run_edit(
            Item::CaCert,
            Cmd::Move {
                motion: Motion::Home,
                extend: false,
            },
            || None,
        );
        form.run_edit(
            Item::CaCert,
            Cmd::Move {
                motion: Motion::Right,
                extend: true,
            },
            || None,
        );
        form.apply_browse_pick(Item::CaCert, Ok(Some("C:\\certs\\new-ca.pem".into())))
            .unwrap();
        assert_eq!(form.ca_cert, "C:\\certs\\new-ca.pem");
        let state = form.edit_state(Item::CaCert);
        assert_eq!(state.range(&form.ca_cert), form.ca_cert.len()..form.ca_cert.len());
        assert_eq!(form.apply_browse_pick(Item::CaCert, Err("failed".into())), Err("failed".into()));
        assert_eq!(form.ca_cert, "C:\\certs\\new-ca.pem");
        form.ca_cert = "keep.pem".into();
        form.focus_field(Item::CaCert);
        form.run_edit(
            Item::CaCert,
            Cmd::Move {
                motion: Motion::Home,
                extend: false,
            },
            || None,
        );
        form.run_edit(
            Item::CaCert,
            Cmd::Move {
                motion: Motion::Right,
                extend: true,
            },
            || None,
        );
        form.apply_browse_pick(Item::CaCert, Ok(None)).unwrap();
        assert_eq!(form.ca_cert, "keep.pem");
        let state = form.edit_state(Item::CaCert);
        assert_eq!(
            state.range(&form.ca_cert),
            form.ca_cert.len()..form.ca_cert.len()
        );
        form.ca_cert = "x".into();
        form.focus_field(Item::CaCert);
        let state = form.edit_state(Item::CaCert);
        assert_eq!(state.range(&form.ca_cert), 1..1);
    }

    #[test]
    fn switching_fields_keeps_per_field_state_and_clamps_external_changes() {
        use sql_audit_desktop::text_edit::{Cmd, Motion};

        let mut form = Form::from_config(&InstallConfig::default());
        form.http_addr = "abcdef".into();
        form.focus_field(Item::Http);
        form.run_edit(
            Item::Http,
            Cmd::Move {
                motion: Motion::Home,
                extend: false,
            },
            || None,
        );
        form.run_edit(
            Item::Http,
            Cmd::Move {
                motion: Motion::Right,
                extend: true,
            },
            || None,
        );
        form.focus_field(Item::Grpc);
        form.insert_edit(Item::Grpc, "Z");
        assert_eq!(form.edit_state(Item::Http).range(&form.http_addr), 0..1);
        assert_eq!(form.edit_state(Item::Grpc).cursor(&form.grpc_addr), form.grpc_addr.len());
        let text = form.http_addr.clone();
        form.field_edit_mut(Item::Http)
            .unwrap()
            .1
            .set(&text, 4, 6);
        assert_eq!(form.edit_state(Item::Http).range(&form.http_addr), 4..6);
        form.http_addr = "x".into();
        form.focus_field(Item::Http);
        assert_eq!(form.edit_state(Item::Http).range(&form.http_addr), 1..1);
    }

    #[test]
    fn log_copy_text_returns_complete_untruncated_log() {
        let lines: Vec<String> = (1..=40)
            .map(|i| format!("line {i} with a long diagnostic message"))
            .collect();
        let text = log_copy_text(&lines);
        assert_eq!(text, lines.join("\n"));
        assert!(text.contains("line 1 ") && text.contains("line 40 "));
        assert_eq!(log_copy_text(&[]), "");
        assert_eq!(log_copy_text(&["one".into(), "two".into()]), "one\ntwo");
        assert_eq!(
            log_copy_text(&["one".into(), "".into(), "three".into()]),
            "one\n\nthree"
        );
    }

    #[test]
    fn log_scroll_state_follows_tail_and_releases_while_reading_above() {
        let mut state = LogScrollState::new();
        assert!(state.follow_tail);
        assert!(state.should_follow_new_output(0.0, 0.0));
        assert!(state.should_follow_new_output(-200.0, 200.0));
        assert!(state.should_follow_new_output(-198.0, 200.0));
        assert!(!state.should_follow_new_output(-80.0, 200.0));
        assert!(!state.should_follow_new_output(-80.0, 200.0));
        state.observe(-200.0, 200.0);
        assert!(state.follow_tail);
        state.observe(-50.0, 200.0);
        assert!(!state.follow_tail);
        state.reset();
        assert!(state.follow_tail);
    }

    #[test]
    fn log_keyboard_navigation_pages_home_end_arrows_and_clamps() {
        assert_eq!(
            log_scroll_target(LogKey::PageUp, -100.0, 200.0, 90.0, 18.0),
            Some(-10.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::PageDown, -100.0, 200.0, 90.0, 18.0),
            Some(-190.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::PageUp, -20.0, 200.0, 90.0, 18.0),
            Some(0.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::PageDown, -180.0, 200.0, 90.0, 18.0),
            Some(-200.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::Home, -150.0, 200.0, 90.0, 18.0),
            Some(0.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::End, -150.0, 200.0, 90.0, 18.0),
            Some(-200.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::LineUp, -100.0, 200.0, 90.0, 18.0),
            Some(-82.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::LineDown, -100.0, 200.0, 90.0, 18.0),
            Some(-118.0)
        );
        assert_eq!(
            log_scroll_target(LogKey::Copy, -100.0, 200.0, 90.0, 18.0),
            None
        );
        assert_eq!(
            log_scroll_target(LogKey::PageDown, 0.0, 0.0, 90.0, 18.0),
            Some(0.0)
        );
    }

    #[test]
    fn log_keys_route_only_on_visible_log_screens() {
        assert!(!log_screen_visible(Step::Welcome));
        assert!(!log_screen_visible(Step::Config));
        assert!(!log_screen_visible(Step::Done));
        assert!(log_screen_visible(Step::Install));
        assert!(log_screen_visible(Step::Uninstalling));
        for step in [Step::Install, Step::Uninstalling] {
            assert_eq!(
                log_screen_key(step, "pageup", false, false, false),
                Some(LogKey::PageUp)
            );
            assert_eq!(
                log_screen_key(step, "pagedown", false, false, false),
                Some(LogKey::PageDown)
            );
            assert_eq!(
                log_screen_key(step, "home", false, false, false),
                Some(LogKey::Home)
            );
            assert_eq!(
                log_screen_key(step, "end", false, false, false),
                Some(LogKey::End)
            );
            assert_eq!(
                log_screen_key(step, "up", false, false, false),
                Some(LogKey::LineUp)
            );
            assert_eq!(
                log_screen_key(step, "down", false, false, false),
                Some(LogKey::LineDown)
            );
            assert_eq!(
                log_screen_key(step, "c", true, false, false),
                Some(LogKey::Copy)
            );
            assert_eq!(log_screen_key(step, "c", false, false, false), None);
            assert_eq!(log_screen_key(step, "pageup", false, false, true), None);
        }
        assert_eq!(log_screen_key(Step::Config, "pageup", false, false, false), None);
        assert_eq!(log_screen_key(Step::Config, "c", true, false, false), None);
        assert_eq!(log_screen_key(Step::Done, "c", true, false, false), None);
    }

    #[test]
    fn log_pane_model_tracks_focus_and_copy_feedback() {
        let mut pane = LogPaneModel::new();
        assert!(!pane.focused());
        assert!(!pane.copied());
        assert_eq!(pane.copy_label_key(), "platform_setup.ui.log_copy");
        pane.focus();
        assert!(pane.focused());
        let seq = pane.mark_copied();
        assert!(pane.copied());
        assert_eq!(pane.copy_label_key(), "platform_setup.ui.log_copied");
        let seq2 = pane.mark_copied();
        assert_ne!(seq, seq2);
        assert!(!pane.clear_copied(seq));
        assert!(pane.copied());
        assert!(pane.clear_copied(seq2));
        assert!(!pane.copied());
        pane.reset();
        assert!(!pane.focused());
        assert!(!pane.copied());
    }

    #[test]
    fn log_copy_strings_are_bilingual() {
        let _locale = crate::test_locale(Lang::Es);
        assert_eq!(i18n::t("platform_setup.ui.log_copy"), "Copiar registro");
        assert_eq!(i18n::t("platform_setup.ui.log_copied"), "Registro copiado");
        assert!(!i18n::t("platform_setup.ui.log_scroll_hint").trim().is_empty());

        crate::apply_language(Lang::En);
        assert_eq!(i18n::t("platform_setup.ui.log_copy"), "Copy log");
        assert_eq!(i18n::t("platform_setup.ui.log_copied"), "Log copied");
        assert!(!i18n::t("platform_setup.ui.log_scroll_hint").trim().is_empty());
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
