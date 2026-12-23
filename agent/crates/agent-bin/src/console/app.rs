//! Console state and its transitions: `update(event) -> effects`, no I/O and no rendering.
//! Keys and the results of background work (`Msg`) go in; the side effects the runner must
//! perform (`Effect`) come out, so every screen can be tested by feeding events.

use crate::config;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::BTreeMap;

/// Shown when a write action is attempted without admin/root.
pub const NEEDS_PRIVILEGES: &str = "Se requieren privilegios de administrador/root para esta acción: abra la consola como administrador (Windows) o con sudo (Linux). Las pantallas de solo lectura funcionan sin ellos.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Estado,
    Configuracion,
    Conexion,
    Rutas,
    Servicio,
    Logs,
}

impl Screen {
    pub const ALL: [Screen; 6] = [
        Screen::Estado,
        Screen::Configuracion,
        Screen::Conexion,
        Screen::Rutas,
        Screen::Servicio,
        Screen::Logs,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Screen::Estado => "Estado",
            Screen::Configuracion => "Configuración",
            Screen::Conexion => "Conexión",
            Screen::Rutas => "Rutas de auditoría",
            Screen::Servicio => "Instalar/Desinstalar",
            Screen::Logs => "Logs",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn shifted(self, by: isize) -> Screen {
        let n = Self::ALL.len() as isize;
        Self::ALL[(self.index() as isize + by).rem_euclid(n) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthLine {
    pub level: Level,
    pub text: String,
}

/// What the Estado screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusInfo {
    pub service: String,
    pub installed: bool,
    pub running: bool,
    pub state: String,
    pub heartbeat: Option<String>,
    pub version: String,
    pub health: Vec<HealthLine>,
}

/// One audit found by discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathEntry {
    pub audit_name: String,
    pub path: String,
    pub enabled: bool,
    pub file_audit: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Uninstall { keep_data: bool },
}

impl Action {
    pub const ALL: [Action; 4] = [
        Action::Install,
        Action::Update,
        Action::Uninstall { keep_data: false },
        Action::Uninstall { keep_data: true },
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::Install => "Instalar el servicio",
            Action::Update => "Actualizar el servicio (con este ejecutable)",
            Action::Uninstall { keep_data: false } => "Desinstalar (borra los datos)",
            Action::Uninstall { keep_data: true } => {
                "Desinstalar conservando el buffer y el cursor"
            }
        }
    }

    /// Question of the confirmation dialog.
    pub fn question(self, installed: bool) -> &'static str {
        match (self, installed) {
            (Action::Install, true) => {
                "Ya hay un servicio instalado: se detendrá y se reemplazará. ¿Continuar?"
            }
            (Action::Install, false) => "Se instalará y arrancará el servicio. ¿Continuar?",
            (Action::Update, _) => {
                "Se detendrá el servicio y se reemplazará su ejecutable. ¿Continuar?"
            }
            (Action::Uninstall { keep_data: false }, _) => {
                "Se desinstalará el servicio y se borrarán sus datos. ¿Continuar?"
            }
            (Action::Uninstall { keep_data: true }, _) => {
                "Se desinstalará el servicio conservando el buffer y el cursor. ¿Continuar?"
            }
        }
    }
}

/// Side effects the runner performs; their results come back as [`Msg`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    LoadStatus,
    LoadConfig,
    SaveConfig {
        edits: Vec<(String, String)>,
        password: Option<String>,
    },
    RunCheck,
    Discover,
    RunAction(Action),
    LoadLogs,
}

/// Results of background work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    Status(Result<StatusInfo, String>),
    ConfigText(Result<String, String>),
    /// Save result; `Ok(Some(w))` carries a warning about the saved file.
    Saved(Result<Option<String>, String>),
    CheckLine(String),
    CheckDone(bool),
    Discovered(Result<Vec<PathEntry>, String>),
    ActionLine(String),
    ActionDone(bool),
    Logs(Result<String, String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Key(KeyEvent),
    Msg(Msg),
}

// ---------------------------------------------------------------- configuration

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Choice(&'static [&'static str]),
    Secret,
    ReadOnly,
}

#[cfg(windows)]
const AUTH_CHOICES: &[&str] = &["windows", "sql"];
#[cfg(not(windows))]
const AUTH_CHOICES: &[&str] = &["sql"];

const FIELD_DEFS: &[(&str, &str, Kind)] = &[
    ("CONTROLD_ADDR", "Servidor controld", Kind::Text),
    ("INSTANCE_ID", "ID de instancia", Kind::ReadOnly),
    ("SOURCE", "Origen", Kind::Choice(&["mock", "sqlserver"])),
    ("SQL_HOST", "SQL Server (host)", Kind::Text),
    ("SQL_PORT", "SQL Server (puerto)", Kind::Text),
    ("SQL_AUTH", "Autenticación", Kind::Choice(AUTH_CHOICES)),
    ("SQL_USER", "Usuario SQL", Kind::Text),
    ("SQL_PASSWORD", "Contraseña SQL", Kind::Secret),
    (
        "SQL_TRUST_CERT",
        "Confiar en certificado",
        Kind::Choice(&["true", "false"]),
    ),
    ("AUDIT_PATH", "Ruta de auditoría", Kind::Text),
    ("AUDIT_EXCLUDE", "Excluir auditorías", Kind::Text),
    ("POLL_SECONDS", "Intervalo (segundos)", Kind::Text),
    (
        "START_FROM",
        "Empezar desde",
        Kind::Choice(&["now", "beginning"]),
    ),
    ("CATEGORIES", "Categorías", Kind::Text),
    ("TLS_CERT", "Certificado cliente", Kind::Text),
    ("TLS_KEY", "Clave del cliente", Kind::Text),
    ("TLS_CA", "Certificado CA", Kind::Text),
    ("TLS_DOMAIN", "Dominio TLS", Kind::Text),
    ("BUFFER_PATH", "Ruta del buffer", Kind::Text),
    ("BUFFER_MAX_MB", "Buffer máximo (MB)", Kind::Text),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub value: String,
    pub original: String,
}

impl Field {
    /// The value as displayed: a password is never shown.
    pub fn shown(&self, cfg: &ConfigState) -> String {
        match self.kind {
            Kind::Secret if cfg.pending_password.is_some() => "******** (nueva)".to_string(),
            Kind::Secret if cfg.has_password => "******** (cifrada)".to_string(),
            Kind::Secret => "(sin definir)".to_string(),
            _ => self.value.clone(),
        }
    }
}

/// Text being typed into a field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditBuf {
    pub buffer: String,
}

impl EditBuf {
    /// The buffer, or one `*` per character for the password.
    pub fn shown(&self, secret: bool) -> String {
        if secret {
            "*".repeat(self.buffer.chars().count())
        } else {
            self.buffer.clone()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigState {
    pub fields: Vec<Field>,
    pub selected: usize,
    pub edit: Option<EditBuf>,
    pub error: Option<String>,
    pub load_error: Option<String>,
    pub has_password: bool,
    pub pending_password: Option<String>,
}

impl ConfigState {
    fn load(&mut self, text: &str) {
        let values: BTreeMap<String, String> = match config::parse_conf(text) {
            Ok((values, _)) => values,
            Err(e) => {
                *self = Self {
                    load_error: Some(format!("{e:#}")),
                    ..Self::default()
                };
                return;
            }
        };
        let get = |k: &str| values.get(k).filter(|v| !v.is_empty());
        let selected = self.selected;
        *self = Self {
            has_password: get("SQL_PASSWORD_ENC").or(get("SQL_PASSWORD")).is_some(),
            fields: FIELD_DEFS
                .iter()
                .map(|(key, label, kind)| {
                    let value = if *kind == Kind::Secret {
                        String::new()
                    } else {
                        values.get(*key).cloned().unwrap_or_default()
                    };
                    Field {
                        key,
                        label,
                        kind: *kind,
                        original: value.clone(),
                        value,
                    }
                })
                .collect(),
            selected: selected.min(FIELD_DEFS.len() - 1),
            ..Self::default()
        };
    }

    pub fn dirty(&self) -> bool {
        self.pending_password.is_some() || self.fields.iter().any(|f| f.value != f.original)
    }

    fn changes(&self) -> Vec<(String, String)> {
        self.fields
            .iter()
            .filter(|f| matches!(f.kind, Kind::Text | Kind::Choice(_)) && f.value != f.original)
            .map(|f| (f.key.to_string(), f.value.clone()))
            .collect()
    }
}

// ------------------------------------------------------------------ other screens

/// Output of a background command (connection check, install/uninstall).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskLog {
    pub lines: Vec<String>,
    pub running: bool,
    pub result: Option<bool>,
    /// Lines hidden at the bottom (scrolled up).
    pub scroll: usize,
}

impl TaskLog {
    fn start(&mut self) {
        *self = Self {
            running: true,
            ..Self::default()
        };
    }

    fn scroll_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.scroll = (self.scroll + 1).min(self.lines.len().saturating_sub(1)),
            KeyCode::Down => self.scroll = self.scroll.saturating_sub(1),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PathsState {
    pub entries: Vec<PathEntry>,
    pub chosen: Vec<bool>,
    pub cursor: usize,
    pub running: bool,
    pub error: Option<String>,
}

impl PathsState {
    pub fn selectable(entry: &PathEntry) -> bool {
        entry.file_audit && !entry.path.is_empty()
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .zip(&self.chosen)
            .filter(|(_, on)| **on)
            .map(|(e, _)| e.path.clone())
            .collect()
    }

    fn toggle(&mut self) {
        if let (Some(entry), Some(on)) = (
            self.entries.get(self.cursor),
            self.chosen.get_mut(self.cursor),
        ) {
            if Self::selectable(entry) {
                *on = !*on;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    pub action: Action,
    /// Highlighted answer: false = No (the default).
    pub yes: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceState {
    pub selected: usize,
    pub confirm: Option<Confirm>,
    pub lines: Vec<String>,
    pub running: bool,
    pub result: Option<bool>,
    pub scroll: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogsState {
    pub lines: Vec<String>,
    pub filter: String,
    pub filtering: bool,
    pub error: Option<String>,
    /// Lines hidden at the bottom (scrolled up).
    pub scroll: usize,
}

impl LogsState {
    /// The lines containing the filter (case-insensitive); all of them when it is empty.
    pub fn visible(&self) -> Vec<&str> {
        let needle = self.filter.to_lowercase();
        self.lines
            .iter()
            .map(String::as_str)
            .filter(|l| needle.is_empty() || l.to_lowercase().contains(&needle))
            .collect()
    }
}

// ------------------------------------------------------------------------- app

pub struct App {
    pub screen: Screen,
    pub privileged: bool,
    pub quit: bool,
    /// One-line message for the user (errors, why an action was refused).
    pub notice: Option<String>,
    pub status: Option<Result<StatusInfo, String>>,
    pub cfg: ConfigState,
    pub check: TaskLog,
    pub paths: PathsState,
    pub service: ServiceState,
    pub logs: LogsState,
}

impl App {
    pub fn new(privileged: bool) -> Self {
        Self {
            screen: Screen::Estado,
            privileged,
            quit: false,
            notice: None,
            status: None,
            cfg: ConfigState::default(),
            check: TaskLog::default(),
            paths: PathsState::default(),
            service: ServiceState::default(),
            logs: LogsState::default(),
        }
    }

    /// Effects to run at startup.
    pub fn init(&mut self) -> Vec<Effect> {
        vec![Effect::LoadStatus, Effect::LoadConfig]
    }

    fn installed(&self) -> bool {
        matches!(&self.status, Some(Ok(s)) if s.installed)
    }

    fn go(&mut self, screen: Screen) -> Vec<Effect> {
        self.screen = screen;
        match screen {
            Screen::Estado => vec![Effect::LoadStatus],
            Screen::Logs => vec![Effect::LoadLogs],
            _ => Vec::new(),
        }
    }

    pub fn update(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Key(_) => Vec::new(),
            Event::Msg(msg) => self.msg(msg),
        }
    }

    fn msg(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Status(r) => self.status = Some(r),
            Msg::ConfigText(Ok(text)) => self.cfg.load(&text),
            Msg::ConfigText(Err(e)) => {
                self.cfg = ConfigState {
                    load_error: Some(e),
                    ..ConfigState::default()
                }
            }
            Msg::Saved(Ok(warning)) => {
                self.notice = Some(match warning {
                    Some(w) => format!("Configuración guardada. Aviso: {w}"),
                    None => "Configuración guardada.".to_string(),
                });
                return vec![Effect::LoadConfig];
            }
            Msg::Saved(Err(e)) => self.notice = Some(format!("No se pudo guardar: {e}")),
            Msg::CheckLine(l) => self.check.lines.push(l),
            Msg::CheckDone(ok) => {
                self.check.running = false;
                self.check.result = Some(ok);
            }
            Msg::Discovered(Ok(entries)) => {
                self.paths = PathsState {
                    chosen: entries
                        .iter()
                        .map(|e| e.enabled && PathsState::selectable(e))
                        .collect(),
                    entries,
                    ..PathsState::default()
                };
            }
            Msg::Discovered(Err(e)) => {
                self.paths = PathsState {
                    error: Some(e),
                    ..PathsState::default()
                };
            }
            Msg::ActionLine(l) => self.service.lines.push(l),
            Msg::ActionDone(ok) => {
                self.service.running = false;
                self.service.result = Some(ok);
                return vec![Effect::LoadStatus];
            }
            Msg::Logs(Ok(text)) => {
                self.logs.lines = text.lines().map(str::to_string).collect();
                self.logs.error = None;
            }
            Msg::Logs(Err(e)) => self.logs.error = Some(e),
        }
        Vec::new()
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return Vec::new();
        }
        self.notice = None;
        if self.service.confirm.is_some() {
            return self.confirm_key(key.code);
        }
        if self.cfg.edit.is_some() {
            self.edit_key(key.code);
            return Vec::new();
        }
        if self.logs.filtering {
            self.filter_key(key.code);
            return Vec::new();
        }
        match key.code {
            KeyCode::Char('q') => {
                self.quit = true;
                Vec::new()
            }
            KeyCode::Tab | KeyCode::Right => self.go(self.screen.shifted(1)),
            KeyCode::BackTab | KeyCode::Left => self.go(self.screen.shifted(-1)),
            KeyCode::Char(c @ '1'..='6') => self.go(Screen::ALL[c as usize - '1' as usize]),
            code => match self.screen {
                Screen::Estado => {
                    if code == KeyCode::Char('r') {
                        vec![Effect::LoadStatus]
                    } else {
                        Vec::new()
                    }
                }
                Screen::Configuracion => self.config_key(code),
                Screen::Conexion => self.check_key(code),
                Screen::Rutas => self.paths_key(code),
                Screen::Servicio => self.service_key(code),
                Screen::Logs => self.logs_key(code),
            },
        }
    }

    fn deny_without_privileges(&mut self) -> bool {
        if self.privileged {
            return false;
        }
        self.notice = Some(NEEDS_PRIVILEGES.to_string());
        true
    }

    // ---- Configuración

    fn config_key(&mut self, code: KeyCode) -> Vec<Effect> {
        let cfg = &mut self.cfg;
        match code {
            KeyCode::Up => cfg.selected = cfg.selected.saturating_sub(1),
            KeyCode::Down => {
                cfg.selected = (cfg.selected + 1).min(cfg.fields.len().saturating_sub(1));
            }
            KeyCode::Char('r') => return vec![Effect::LoadConfig],
            KeyCode::Enter => {
                let Some(field) = cfg.fields.get_mut(cfg.selected) else {
                    return Vec::new();
                };
                match field.kind {
                    Kind::ReadOnly => {
                        self.notice = Some(
                            "El ID de instancia no se puede cambiar: nombra el servicio y cifra la contraseña.".to_string(),
                        );
                    }
                    Kind::Choice(options) => {
                        let next = options
                            .iter()
                            .position(|o| *o == field.value)
                            .map_or(0, |i| (i + 1) % options.len());
                        field.value = options[next].to_string();
                    }
                    Kind::Secret => {
                        cfg.error = None;
                        cfg.edit = Some(EditBuf::default());
                    }
                    Kind::Text => {
                        cfg.error = None;
                        cfg.edit = Some(EditBuf {
                            buffer: field.value.clone(),
                        });
                    }
                }
            }
            KeyCode::Char('s') => return self.save_config(),
            _ => {}
        }
        Vec::new()
    }

    fn save_config(&mut self) -> Vec<Effect> {
        if !self.cfg.dirty() {
            self.notice = Some("No hay cambios que guardar.".to_string());
            return Vec::new();
        }
        if self.deny_without_privileges() {
            return Vec::new();
        }
        vec![Effect::SaveConfig {
            edits: self.cfg.changes(),
            password: self.cfg.pending_password.clone(),
        }]
    }

    fn edit_key(&mut self, code: KeyCode) {
        let cfg = &mut self.cfg;
        let Some(edit) = cfg.edit.as_mut() else {
            return;
        };
        match code {
            KeyCode::Char(c) => edit.buffer.push(c),
            KeyCode::Backspace => {
                edit.buffer.pop();
            }
            KeyCode::Esc => {
                cfg.edit = None;
                cfg.error = None;
            }
            KeyCode::Enter => {
                let buffer = edit.buffer.trim().to_string();
                let Some(field) = cfg.fields.get_mut(cfg.selected) else {
                    return;
                };
                if field.kind == Kind::Secret {
                    if !buffer.is_empty() {
                        cfg.pending_password = Some(edit.buffer.clone());
                    }
                } else if let Err(e) = config::validate_field(field.key, &buffer) {
                    cfg.error = Some(format!("Valor no válido: {e:#}"));
                    return;
                } else {
                    field.value = buffer;
                }
                cfg.edit = None;
                cfg.error = None;
            }
            _ => {}
        }
    }

    // ---- Conexión

    fn check_key(&mut self, code: KeyCode) -> Vec<Effect> {
        match code {
            KeyCode::Enter | KeyCode::Char('c') if !self.check.running => {
                self.check.start();
                vec![Effect::RunCheck]
            }
            code => {
                self.check.scroll_keys(code);
                Vec::new()
            }
        }
    }

    // ---- Rutas de auditoría

    fn paths_key(&mut self, code: KeyCode) -> Vec<Effect> {
        let paths = &mut self.paths;
        match code {
            KeyCode::Char('d') => return self.discover(),
            KeyCode::Enter if paths.entries.is_empty() => return self.discover(),
            KeyCode::Up => paths.cursor = paths.cursor.saturating_sub(1),
            KeyCode::Down => {
                paths.cursor = (paths.cursor + 1).min(paths.entries.len().saturating_sub(1));
            }
            KeyCode::Char(' ') | KeyCode::Enter => paths.toggle(),
            KeyCode::Char('g') => {
                let chosen = paths.selected_paths();
                if chosen.is_empty() {
                    self.notice = Some(
                        "Seleccione al menos una ruta (Espacio) antes de guardar.".to_string(),
                    );
                    return Vec::new();
                }
                if self.deny_without_privileges() {
                    return Vec::new();
                }
                return vec![Effect::SaveConfig {
                    edits: vec![("AUDIT_PATH".to_string(), chosen.join(";"))],
                    password: None,
                }];
            }
            _ => {}
        }
        Vec::new()
    }

    fn discover(&mut self) -> Vec<Effect> {
        if self.paths.running {
            return Vec::new();
        }
        self.paths.running = true;
        self.paths.error = None;
        vec![Effect::Discover]
    }

    // ---- Instalar / Actualizar / Desinstalar

    fn service_key(&mut self, code: KeyCode) -> Vec<Effect> {
        match code {
            KeyCode::Up => self.service.selected = self.service.selected.saturating_sub(1),
            KeyCode::Down => {
                self.service.selected = (self.service.selected + 1).min(Action::ALL.len() - 1);
            }
            KeyCode::PageUp => self.service.scroll += 1,
            KeyCode::PageDown => self.service.scroll = self.service.scroll.saturating_sub(1),
            KeyCode::Enter if !self.service.running => {
                let action = Action::ALL[self.service.selected];
                if self.deny_without_privileges() {
                    return Vec::new();
                }
                if action == Action::Update && !self.installed() {
                    self.notice =
                        Some("El servicio no está instalado: use primero «Instalar».".to_string());
                    return Vec::new();
                }
                self.service.confirm = Some(Confirm { action, yes: false });
            }
            _ => {}
        }
        Vec::new()
    }

    fn confirm_key(&mut self, code: KeyCode) -> Vec<Effect> {
        let Some(confirm) = self.service.confirm.as_mut() else {
            return Vec::new();
        };
        let accepted = match code {
            KeyCode::Left | KeyCode::Char('h') => {
                confirm.yes = true;
                return Vec::new();
            }
            KeyCode::Right | KeyCode::Char('l') => {
                confirm.yes = false;
                return Vec::new();
            }
            KeyCode::Char('s' | 'S') => true,
            KeyCode::Enter => confirm.yes,
            KeyCode::Esc | KeyCode::Char('n' | 'N') => false,
            _ => return Vec::new(),
        };
        let action = confirm.action;
        self.service.confirm = None;
        if !accepted {
            return Vec::new();
        }
        self.service.lines.clear();
        self.service.scroll = 0;
        self.service.result = None;
        self.service.running = true;
        vec![Effect::RunAction(action)]
    }

    // ---- Logs

    fn logs_key(&mut self, code: KeyCode) -> Vec<Effect> {
        let logs = &mut self.logs;
        match code {
            KeyCode::Char('/') => logs.filtering = true,
            KeyCode::Char('r') => return vec![Effect::LoadLogs],
            KeyCode::Up => logs.scroll = (logs.scroll + 1).min(logs.lines.len()),
            KeyCode::PageUp => logs.scroll = (logs.scroll + 10).min(logs.lines.len()),
            KeyCode::Down => logs.scroll = logs.scroll.saturating_sub(1),
            KeyCode::PageDown => logs.scroll = logs.scroll.saturating_sub(10),
            KeyCode::End => logs.scroll = 0,
            KeyCode::Esc => logs.filter.clear(),
            _ => {}
        }
        Vec::new()
    }

    fn filter_key(&mut self, code: KeyCode) {
        let logs = &mut self.logs;
        match code {
            KeyCode::Char(c) => logs.filter.push(c),
            KeyCode::Backspace => {
                logs.filter.pop();
            }
            KeyCode::Enter => logs.filtering = false,
            KeyCode::Esc => {
                logs.filter.clear();
                logs.filtering = false;
            }
            _ => {}
        }
        logs.scroll = 0;
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
