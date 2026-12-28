//! Bounded, redacted file logging for the desktop console.
//!
//! The log lives under `%LOCALAPPDATA%\SQL Audit Platform\logs`, falling back
//! to the platform data directory and then to the system temp directory. At
//! most [`MAX_LOG_FILES`] files of about [`MAX_LOG_BYTES`] are kept.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use chrono::Utc;

use crate::i18n;

pub const LOG_FILE_NAME: &str = "desktop.log";
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_LOG_FILES: usize = 3;
pub const LOG_VIEW_MAX_BYTES: usize = 256 * 1024;
pub const LOG_VIEW_MAX_LINES: usize = 1000;
pub const LOG_TAIL_EPSILON: f32 = 4.0;

const APP_FOLDER: &str = "SQL Audit Platform";
const REDACTED: &str = "[redacted]";

/// One bounded log destination shared by every module of the process.
struct Logger {
    dir: PathBuf,
    file: Mutex<Option<File>>,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Creates the log directory and file, and remembers the chosen path.
/// Idempotent: later calls return the first chosen directory.
pub fn init() -> PathBuf {
    if let Some(logger) = LOGGER.get() {
        return logger.dir.clone();
    }
    let dir = choose_log_dir();
    let _ = fs::create_dir_all(&dir);
    let file = open_log(&dir);
    let logger = Logger {
        dir: dir.clone(),
        file: Mutex::new(file),
    };
    let _ = LOGGER.set(logger);
    info(i18n::t_fmt(
        "logging.log_file",
        &[("path", &log_path().display().to_string())],
    ));
    dir
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Candidate log directories in preference order: local app data, the
/// platform data directory, then the system temp directory.
pub fn log_dir_candidates(env: impl Fn(&str) -> Option<String>, temp: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for variable in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(base) = env(variable)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
        {
            let path = Path::new(&base).join(APP_FOLDER).join("logs");
            if !candidates.contains(&path) {
                candidates.push(path);
            }
        }
    }
    let temp_path = temp.join(APP_FOLDER).join("logs");
    if !candidates.contains(&temp_path) {
        candidates.push(temp_path);
    }
    candidates
}

fn choose_log_dir() -> PathBuf {
    let candidates = log_dir_candidates(env_value, &std::env::temp_dir());
    for candidate in &candidates {
        if fs::create_dir_all(candidate).is_ok() {
            return candidate.clone();
        }
    }
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| std::env::temp_dir().join(APP_FOLDER).join("logs"))
}

/// Directory of the active log file.
pub fn log_dir() -> PathBuf {
    LOGGER
        .get()
        .map(|logger| logger.dir.clone())
        .unwrap_or_else(|| {
            log_dir_candidates(env_value, &std::env::temp_dir())
                .into_iter()
                .next()
                .unwrap_or_else(|| std::env::temp_dir().join(APP_FOLDER).join("logs"))
        })
}

/// Full path of the current log file (also shown in Ajustes).
pub fn log_path() -> PathBuf {
    log_dir().join(LOG_FILE_NAME)
}

/// Application data directory used for user files and configuration.
pub fn data_dir() -> PathBuf {
    env_value("APPDATA")
        .map(|base| Path::new(&base).join(APP_FOLDER))
        .unwrap_or_else(|| std::env::temp_dir().join(APP_FOLDER))
}

/// Current OS user, for the startup line.
pub fn current_user() -> String {
    env_value("USERNAME")
        .or_else(|| env_value("USER"))
        .unwrap_or_else(|| i18n::t("logging.unknown_user").to_string())
}

pub fn info(message: impl AsRef<str>) {
    write_line("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    write_line("WARN", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write_line("ERROR", message.as_ref());
}

fn write_line(level: &str, message: &str) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let line = format!(
        "{} {level:<5} {}\n",
        Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
        redact(message)
    );
    let mut guard = logger
        .file
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = guard
        .as_ref()
        .and_then(|file| file.metadata().ok())
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if rotation_for(current, line.len(), MAX_LOG_BYTES) == Rotation::Rotate {
        rotate(&logger.dir);
        *guard = open_log(&logger.dir);
    }
    if let Some(file) = guard.as_mut() {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

fn open_log(dir: &Path) -> Option<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_FILE_NAME))
        .ok()
}

/// Whether a write fits in the current file or must rotate first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    Keep,
    Rotate,
}

/// Size-based rotation decision. An empty file always accepts the write so a
/// single oversized line cannot loop forever.
pub fn rotation_for(current_bytes: u64, incoming_bytes: usize, limit: u64) -> Rotation {
    if current_bytes == 0 || current_bytes.saturating_add(incoming_bytes as u64) <= limit {
        Rotation::Keep
    } else {
        Rotation::Rotate
    }
}

/// Shifts `desktop.log` to `.1`, `.1` to `.2`, and drops the oldest file.
fn rotate(dir: &Path) {
    let oldest = dir.join(format!("{LOG_FILE_NAME}.{}", MAX_LOG_FILES - 1));
    let _ = fs::remove_file(&oldest);
    for index in (1..MAX_LOG_FILES - 1).rev() {
        let from = dir.join(format!("{LOG_FILE_NAME}.{index}"));
        let to = dir.join(format!("{LOG_FILE_NAME}.{}", index + 1));
        if from.exists() {
            let _ = fs::rename(from, to);
        }
    }
    let _ = fs::rename(
        dir.join(LOG_FILE_NAME),
        dir.join(format!("{LOG_FILE_NAME}.1")),
    );
}

/// Replaces credentials, tokens, cookies, passwords and key material.
pub fn redact(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        match next_secret(rest) {
            Some((start, end, replacement)) => {
                output.push_str(&rest[..start]);
                output.push_str(&replacement);
                rest = &rest[end..];
            }
            None => {
                output.push_str(rest);
                break;
            }
        }
    }
    output
}

/// Redacts a request path while keeping non-sensitive query parameters.
pub fn redact_path(path: &str) -> String {
    let (base, query) = match path.split_once('?') {
        Some((base, query)) => (base, query),
        None => (path, ""),
    };
    let base = redact(base);
    if query.is_empty() {
        return base;
    }
    let query = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, _)) if is_sensitive_key(key) => {
                format!("{key}={REDACTED}")
            }
            Some((key, value)) => format!("{key}={}", redact(value)),
            None => redact(pair),
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{query}")
}

/// Single-line, bounded error text for a log line.
pub fn short_error(text: &str, limit: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= limit {
        return one_line;
    }
    let mut short: String = one_line.chars().take(limit.saturating_sub(1)).collect();
    short.push('…');
    short
}

const SENSITIVE_KEYS: [&str; 23] = [
    "authorization",
    "proxy_authorization",
    "cookie",
    "set_cookie",
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "password",
    "passwd",
    "pwd",
    "secret",
    "client_secret",
    "secret_key",
    "api_key",
    "apikey",
    "private_key",
    "master_key",
    "ca_key",
    "signing_key",
    "certificate",
    "credential",
    "credentials",
];

const HEADER_KEYS: [&str; 4] = [
    "authorization",
    "proxy_authorization",
    "cookie",
    "set_cookie",
];

fn normalized_key(key: &str) -> String {
    key.trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_ascii_lowercase()
        .replace('-', "_")
}

fn is_sensitive_key(key: &str) -> bool {
    let key = normalized_key(key);
    SENSITIVE_KEYS.iter().any(|sensitive| {
        key == *sensitive
            || key.ends_with(&format!("_{sensitive}"))
            || key.starts_with(&format!("{sensitive}_"))
    })
}

fn is_header_key(key: &str) -> bool {
    let key = normalized_key(key);
    HEADER_KEYS.iter().any(|header| key == *header)
}

fn next_secret(text: &str) -> Option<(usize, usize, String)> {
    let lower = text.to_ascii_lowercase();
    let mut candidates: Vec<(usize, usize, String)> = Vec::new();
    if let Some(block) = pem_block(text, &lower) {
        candidates.push((block.0, block.1, "[redacted key material]".to_string()));
    }
    if let Some((start, end)) = bearer_token(&lower) {
        candidates.push((start, end, "Bearer [redacted]".to_string()));
    }
    if let Some((start, end)) = url_password(text) {
        candidates.push((start, end, REDACTED.to_string()));
    }
    for key in SENSITIVE_KEYS {
        let mut from = 0;
        while let Some(position) = lower[from..].find(key) {
            let start = from + position;
            let end = start + key.len();
            if key_boundary(&lower, start, end) {
                if let Some((value_start, value_end, header)) = assignment(text, &lower, end) {
                    let value_end = if header {
                        text[value_start..]
                            .find(['\r', '\n'])
                            .map(|offset| value_start + offset)
                            .unwrap_or(text.len())
                    } else {
                        value_end
                    };
                    if value_end > value_start {
                        candidates.push((value_start, value_end, REDACTED.to_string()));
                    }
                }
            }
            from = end;
        }
    }
    candidates
        .into_iter()
        .min_by(|left, right| left.0.cmp(&right.0).then(right.1.cmp(&left.1)))
}

fn pem_block(text: &str, lower: &str) -> Option<(usize, usize)> {
    let begin = lower.find("-----begin ")?;
    let line_start = text[..begin]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let end_marker = lower[begin..].find("-----end ")? + begin;
    let line_end = text[end_marker..]
        .find('\n')
        .map(|index| end_marker + index + 1)
        .unwrap_or(text.len());
    Some((line_start, line_end))
}

fn url_password(text: &str) -> Option<(usize, usize)> {
    let scheme = text.find("://")? + 3;
    let authority_end = text[scheme..]
        .find(['/', '?', '#', ' '])
        .map(|offset| scheme + offset)
        .unwrap_or(text.len());
    let authority = &text[scheme..authority_end];
    let at = authority.rfind('@')?;
    let colon = authority[..at].find(':')?;
    Some((scheme + colon + 1, scheme + at))
}

fn bearer_token(lower: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(position) = lower[from..].find("bearer") {
        let start = from + position;
        let end = start + "bearer".len();
        if key_boundary(lower, start, end) {
            let bytes = lower.as_bytes();
            let mut token_start = end;
            while token_start < bytes.len() && bytes[token_start].is_ascii_whitespace() {
                token_start += 1;
            }
            let mut token_end = token_start;
            while token_end < bytes.len() && !is_value_delimiter(bytes[token_end]) {
                token_end += 1;
            }
            if token_end > token_start {
                return Some((start, token_end));
            }
        }
        from = end;
    }
    None
}

fn assignment(text: &str, lower: &str, key_end: usize) -> Option<(usize, usize, bool)> {
    let bytes = text.as_bytes();
    let mut index = key_end;
    while index < bytes.len() && matches!(bytes[index], b'"' | b'\'' | b' ') {
        index += 1;
    }
    if !matches!(bytes.get(index), Some(&b':') | Some(&b'=')) {
        return None;
    }
    index += 1;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index >= bytes.len() {
        return None;
    }
    let header = is_header_key(&lower[..key_end]);
    if matches!(bytes[index], b'"' | b'\'') {
        let quote = bytes[index];
        let start = index + 1;
        let mut end = start;
        while end < bytes.len() {
            if bytes[end] == b'\\' {
                end += 2;
                continue;
            }
            if bytes[end] == quote {
                return Some((start, end, header));
            }
            end += 1;
        }
        return Some((start, text.len(), header));
    }
    let start = index;
    while index < bytes.len() && !is_value_delimiter(bytes[index]) {
        index += 1;
    }
    (index > start).then_some((start, index, header))
}

fn is_value_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace()
        || matches!(
            byte,
            b'&' | b',' | b';' | b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b'}'
        )
}

fn key_boundary(lower: &str, start: usize, end: usize) -> bool {
    let before = lower[..start].chars().next_back();
    let after = lower[end..].chars().next();
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// What the Ajustes actions open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogAction {
    OpenFolder,
    OpenFile,
}

impl LogAction {
    pub fn label(self) -> &'static str {
        match self {
            LogAction::OpenFolder => i18n::t("logging.open_folder"),
            LogAction::OpenFile => i18n::t("logging.open_file"),
        }
    }
}

/// Program and arguments that open the log folder or file on `os`.
pub fn open_command(action: LogAction, dir: &Path, file: &Path, os: &str) -> (String, Vec<String>) {
    let target = match action {
        LogAction::OpenFolder => dir,
        LogAction::OpenFile => file,
    };
    let target = target.display().to_string();
    match os {
        "windows" => ("explorer.exe".to_string(), vec![target]),
        "macos" => ("open".to_string(), vec![target]),
        _ => ("xdg-open".to_string(), vec![target]),
    }
}

/// Opens the log folder or file with the desktop shell.
pub fn open(action: LogAction) -> Result<(), String> {
    let dir = log_dir();
    fs::create_dir_all(&dir).map_err(|err| {
        i18n::t_fmt(
            "logging.create_dir_failed",
            &[("path", &dir.display().to_string()), ("err", &err.to_string())],
        )
    })?;
    let file = dir.join(LOG_FILE_NAME);
    let action = match action {
        LogAction::OpenFile if !file.exists() => LogAction::OpenFolder,
        action => action,
    };
    let (program, args) = open_command(action, &dir, &file, std::env::consts::OS);
    std::process::Command::new(&program)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("{program}: {err}"))
}

/// Snapshot of the bounded desktop log tail shown in `Ajustes › Registros`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogTail {
    pub content: String,
    pub truncated: bool,
    pub line_count: usize,
    pub total_bytes: u64,
    pub bytes_read: usize,
    pub modified: Option<SystemTime>,
    pub missing: bool,
    pub error: Option<String>,
}

/// Decoded, bounded text of a log tail before adding file metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailContent {
    pub content: String,
    pub truncated: bool,
    pub line_count: usize,
    pub bytes_read: usize,
}

/// Where the log pane should scroll after new content arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogScrollIntent {
    Preserve,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LogFingerprint {
    Missing,
    Present { len: u64, modified: Option<SystemTime> },
    Error(String),
}

/// Pure viewer state: bounded tail, follow-tail, pause, copy feedback and
/// change detection by file length/mtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogViewerState {
    pub tail: LogTail,
    pub follow_tail: bool,
    pub paused: bool,
    pub focused: bool,
    pub copied: bool,
    pub revision: u64,
    fingerprint: Option<LogFingerprint>,
    scroll_intent: Option<LogScrollIntent>,
    copy_seq: u64,
}

impl Default for LogViewerState {
    fn default() -> Self {
        Self::new()
    }
}

impl LogViewerState {
    pub fn new() -> Self {
        Self {
            tail: LogTail::default(),
            follow_tail: true,
            paused: false,
            focused: false,
            copied: false,
            revision: 0,
            fingerprint: None,
            scroll_intent: None,
            copy_seq: 0,
        }
    }

    /// Reads the log file tail unless its fingerprint is unchanged (or
    /// `force` asks for a fresh read). Returns whether anything changed.
    pub fn refresh(&mut self, path: &Path, force: bool) -> bool {
        let fingerprint = file_fingerprint(path);
        if !force
            && self.tail.error.is_none()
            && self.fingerprint.as_ref() == Some(&fingerprint)
        {
            return false;
        }
        let tail = read_log_tail(path);
        let changed = self.apply_tail(tail);
        self.fingerprint = Some(fingerprint);
        changed
    }

    /// Auto-refresh entry point: does nothing while paused.
    pub fn auto_refresh(&mut self, path: &Path) -> bool {
        if self.paused {
            false
        } else {
            self.refresh(path, false)
        }
    }

    pub fn apply_tail(&mut self, tail: LogTail) -> bool {
        let content_changed =
            tail.content != self.tail.content || tail.line_count != self.tail.line_count;
        let changed = content_changed || tail != self.tail;
        if content_changed {
            self.revision = self.revision.wrapping_add(1);
            self.scroll_intent = Some(if self.follow_tail {
                LogScrollIntent::Bottom
            } else {
                LogScrollIntent::Preserve
            });
        }
        if changed {
            self.tail = tail;
        }
        changed
    }

    /// Records the user's scroll position: at the tail keeps follow-tail on,
    /// scrolling above disables it until they return to the bottom.
    pub fn observe_scroll(&mut self, offset_y: f32, max_offset_y: f32) {
        self.follow_tail = at_tail(offset_y, max_offset_y);
    }

    /// Explicit Follow action: return to the bottom and resume follow-tail.
    pub fn follow_bottom(&mut self) {
        self.follow_tail = true;
        self.scroll_intent = Some(LogScrollIntent::Bottom);
    }

    pub fn take_scroll_intent(&mut self) -> Option<LogScrollIntent> {
        self.scroll_intent.take()
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    pub fn focus(&mut self) {
        self.focused = true;
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    pub fn copy_text(&self) -> &str {
        &self.tail.content
    }

    pub fn mark_copied(&mut self) -> u64 {
        self.copied = true;
        self.copy_seq = self.copy_seq.wrapping_add(1);
        self.copy_seq
    }

    pub fn clear_copied(&mut self, seq: u64) -> bool {
        if self.copy_seq == seq && self.copied {
            self.copied = false;
            true
        } else {
            false
        }
    }

    /// Scroll offset to apply after a refresh: bottom when following the
    /// tail, otherwise the user's previous offset clamped to the new range.
    pub fn scroll_offset_after_refresh(
        offset_y: f32,
        max_offset_y: f32,
        follow_tail: bool,
    ) -> f32 {
        let max = max_offset_y.max(0.0);
        if follow_tail {
            -max
        } else {
            offset_y.clamp(-max, 0.0)
        }
    }
}

/// Whether a scroll offset is at the bottom (within a small pixel epsilon).
pub fn at_tail(offset_y: f32, max_offset_y: f32) -> bool {
    max_offset_y <= 0.0 || offset_y <= -max_offset_y + LOG_TAIL_EPSILON
}

fn file_fingerprint(path: &Path) -> LogFingerprint {
    match fs::metadata(path) {
        Ok(metadata) => LogFingerprint::Present {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        },
        Err(err) if err.kind() == ErrorKind::NotFound => LogFingerprint::Missing,
        Err(err) => LogFingerprint::Error(err.to_string()),
    }
}

/// Bounded tail of an in-memory byte slice, used by tests and the file reader.
/// When bytes are cut mid-line, the partial first line is dropped unless the
/// rest is one huge line that would otherwise become empty.
pub fn tail_from_bytes(bytes: &[u8], max_bytes: usize, max_lines: usize) -> TailContent {
    let limit = max_bytes.max(1);
    if bytes.len() > limit {
        let start = bytes.len() - limit;
        let aligned = bytes.get(start.saturating_sub(1)) == Some(&b'\n');
        decode_tail(&bytes[start..], true, aligned, max_lines)
    } else {
        decode_tail(bytes, false, true, max_lines)
    }
}

fn decode_tail(
    chunk: &[u8],
    byte_truncated: bool,
    aligned_start: bool,
    max_lines: usize,
) -> TailContent {
    let decoded = String::from_utf8_lossy(chunk);
    let mut text = decoded.as_ref();
    let mut truncated = byte_truncated;
    if byte_truncated && !aligned_start {
        if let Some(position) = text.find('\n') {
            if position + 1 < text.len() {
                text = &text[position + 1..];
            }
        }
    }
    let mut segments: Vec<&str> = text.split_inclusive('\n').collect();
    if max_lines > 0 && segments.len() > max_lines {
        let drop = segments.len() - max_lines;
        segments.drain(..drop);
        truncated = true;
    }
    TailContent {
        content: segments.concat(),
        line_count: segments.len(),
        truncated,
        bytes_read: chunk.len(),
    }
}

/// Reads at most [`LOG_VIEW_MAX_BYTES`] and [`LOG_VIEW_MAX_LINES`] from the
/// end of `path`; never panics on missing, unreadable or invalid UTF-8 input.
pub fn read_log_tail(path: &Path) -> LogTail {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return LogTail {
                missing: true,
                ..Default::default()
            }
        }
        Err(err) => {
            return LogTail {
                error: Some(err.to_string()),
                ..Default::default()
            }
        }
    };
    let total_bytes = metadata.len();
    let modified = metadata.modified().ok();
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return LogTail {
                missing: true,
                ..Default::default()
            }
        }
        Err(err) => {
            return LogTail {
                total_bytes,
                modified,
                error: Some(err.to_string()),
                ..Default::default()
            }
        }
    };
    match read_tail_content(&mut file, total_bytes) {
        Ok(tail) => LogTail {
            content: tail.content,
            truncated: tail.truncated,
            line_count: tail.line_count,
            total_bytes,
            bytes_read: tail.bytes_read,
            modified,
            missing: false,
            error: None,
        },
        Err(err) => LogTail {
            total_bytes,
            modified,
            error: Some(err.to_string()),
            ..Default::default()
        },
    }
}

fn read_tail_content(file: &mut File, total_bytes: u64) -> std::io::Result<TailContent> {
    let limit = LOG_VIEW_MAX_BYTES as u64;
    let (start, byte_truncated) = if total_bytes > limit {
        (total_bytes - limit, true)
    } else {
        (0, false)
    };
    let aligned = if byte_truncated && start > 0 {
        file.seek(SeekFrom::Start(start - 1))?;
        let mut probe = [0u8; 1];
        file.read_exact(&mut probe)?;
        probe[0] == b'\n'
    } else {
        true
    };
    file.seek(SeekFrom::Start(start))?;
    let mut chunk = Vec::with_capacity((total_bytes - start).min(limit) as usize);
    let mut limited = (&mut *file).take(limit);
    limited.read_to_end(&mut chunk)?;
    Ok(decode_tail(
        &chunk,
        byte_truncated,
        aligned,
        LOG_VIEW_MAX_LINES,
    ))
}

/// Panic hook: writes the message and location through the logger, then runs
/// the previous hook (which prints and aborts or unwinds as usual).
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = if let Some(message) = info.payload().downcast_ref::<&str>() {
            (*message).to_string()
        } else if let Some(message) = info.payload().downcast_ref::<String>() {
            message.clone()
        } else {
            i18n::t("logging.panic_no_message").to_string()
        };
        let location = info
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| i18n::t("logging.panic_unknown_location").to_string());
        error(i18n::t_fmt(
            "logging.panic_line",
            &[("message", &message), ("location", &location)],
        ));
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn log_dir_prefers_local_app_data_then_app_data_then_temp() {
        let temp = Path::new("C:\\temp");
        assert_eq!(
            log_dir_candidates(
                env(&[
                    ("LOCALAPPDATA", "C:\\Users\\u\\AppData\\Local"),
                    ("APPDATA", "C:\\Users\\u\\AppData\\Roaming"),
                ]),
                temp
            ),
            vec![
                PathBuf::from("C:\\Users\\u\\AppData\\Local\\SQL Audit Platform\\logs"),
                PathBuf::from("C:\\Users\\u\\AppData\\Roaming\\SQL Audit Platform\\logs"),
                PathBuf::from("C:\\temp\\SQL Audit Platform\\logs"),
            ]
        );
        assert_eq!(
            log_dir_candidates(env(&[("APPDATA", "C:\\Users\\u\\AppData\\Roaming")]), temp),
            vec![
                PathBuf::from("C:\\Users\\u\\AppData\\Roaming\\SQL Audit Platform\\logs"),
                PathBuf::from("C:\\temp\\SQL Audit Platform\\logs"),
            ]
        );
        assert_eq!(
            log_dir_candidates(env(&[("LOCALAPPDATA", "  ")]), temp),
            vec![PathBuf::from("C:\\temp\\SQL Audit Platform\\logs")]
        );
    }

    #[test]
    fn log_path_is_desktop_log_inside_the_log_dir() {
        assert_eq!(log_path().file_name().unwrap(), LOG_FILE_NAME);
        assert_eq!(log_path().parent().unwrap(), log_dir());
    }

    #[test]
    fn rotation_keeps_at_the_limit_and_rotates_past_it() {
        assert_eq!(rotation_for(0, 4096, 100), Rotation::Keep);
        assert_eq!(rotation_for(60, 40, 100), Rotation::Keep);
        assert_eq!(rotation_for(60, 41, 100), Rotation::Rotate);
        assert_eq!(rotation_for(100, 0, 100), Rotation::Keep);
        assert_eq!(MAX_LOG_FILES, 3);
    }

    #[test]
    fn redaction_never_lets_a_token_through() {
        let cases = [
            "Authorization: Bearer abc123SECRET",
            "authorization=Bearer abc123SECRET",
            "GET /api/x?token=abc123SECRET&object=dbo.Clientes",
            r#"{"password":"abc123SECRET","user":"lf"}"#,
            "Cookie: session=abc123SECRET; theme=dark",
            "api_key=abc123SECRET",
            "client_secret: 'abc123SECRET'",
            "-----BEGIN PRIVATE KEY-----\nabc123SECRET\n-----END PRIVATE KEY-----",
            "https://user:abc123SECRET@example.test/path",
        ];
        for case in cases {
            let redacted = redact(case);
            assert!(
                !redacted.contains("abc123SECRET"),
                "{case:?} leaked as {redacted:?}"
            );
            assert!(
                redacted.to_ascii_lowercase().contains("redacted"),
                "{case:?} -> {redacted:?}"
            );
        }
    }

    #[test]
    fn redaction_keeps_ordinary_text() {
        let text = "API GET /api/update -> HTTP 500: no update descriptor";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn redact_path_hides_only_query_secrets() {
        assert_eq!(
            redact_path("/api/events?token=abc123SECRET&object=dbo.Clientes"),
            "/api/events?token=[redacted]&object=dbo.Clientes"
        );
        assert_eq!(
            redact_path("/api/events?object=dbo.Clientes"),
            "/api/events?object=dbo.Clientes"
        );
        assert_eq!(
            redact_path("/api/agents/agent-1?access_token=abc123SECRET"),
            "/api/agents/agent-1?access_token=[redacted]"
        );
        assert_eq!(redact_path("/api/update"), "/api/update");
    }

    #[test]
    fn open_command_maps_each_platform_and_action() {
        let dir = Path::new("C:\\logs");
        let file = Path::new("C:\\logs\\desktop.log");
        assert_eq!(
            open_command(LogAction::OpenFolder, dir, file, "windows"),
            ("explorer.exe".to_string(), vec!["C:\\logs".to_string()])
        );
        assert_eq!(
            open_command(LogAction::OpenFile, dir, file, "windows"),
            (
                "explorer.exe".to_string(),
                vec!["C:\\logs\\desktop.log".to_string()]
            )
        );
        assert_eq!(
            open_command(LogAction::OpenFolder, dir, file, "macos"),
            ("open".to_string(), vec!["C:\\logs".to_string()])
        );
        assert_eq!(
            open_command(LogAction::OpenFile, dir, file, "linux"),
            (
                "xdg-open".to_string(),
                vec!["C:\\logs\\desktop.log".to_string()]
            )
        );
    }

    #[test]
    fn short_error_is_single_line_and_bounded() {
        assert_eq!(short_error("a\n b\t c", 20), "a b c");
        assert_eq!(short_error("abcdef", 4), "abc…");
        assert_eq!(short_error("abc", 4), "abc");
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sql-audit-log-test-{tag}-{}-{stamp}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn tail_from_bytes_handles_small_exact_and_line_boundaries() {
        let small = tail_from_bytes(b"one\ntwo\n", 100, 10);
        assert_eq!(small.content, "one\ntwo\n");
        assert_eq!(small.line_count, 2);
        assert!(!small.truncated);
        assert_eq!(small.bytes_read, 8);

        let exact = tail_from_bytes(b"aaa\nbbb\n", 8, 10);
        assert_eq!(exact.content, "aaa\nbbb\n");
        assert_eq!(exact.line_count, 2);
        assert!(!exact.truncated);

        let mid_line = tail_from_bytes(b"aaa\nbbb\n", 7, 10);
        assert_eq!(mid_line.content, "bbb\n");
        assert_eq!(mid_line.line_count, 1);
        assert!(mid_line.truncated);
        assert_eq!(mid_line.bytes_read, 7);

        let aligned = tail_from_bytes(b"aaa\nbbb\n", 4, 10);
        assert_eq!(aligned.content, "bbb\n");
        assert_eq!(aligned.line_count, 1);
        assert!(aligned.truncated);
    }

    #[test]
    fn tail_from_bytes_caps_lines_and_keeps_long_lines() {
        let lines = tail_from_bytes(b"a\nb\nc\nd\ne\n", 100, 3);
        assert_eq!(lines.content, "c\nd\ne\n");
        assert_eq!(lines.line_count, 3);
        assert!(lines.truncated);

        let long = tail_from_bytes(b"0123456789", 4, 10);
        assert_eq!(long.content, "6789");
        assert_eq!(long.line_count, 1);
        assert!(long.truncated);
        assert_eq!(long.bytes_read, 4);
    }

    #[test]
    fn read_log_tail_reads_small_missing_invalid_and_large_files() {
        let dir = TempDir::new("read");
        let small_path = dir.path().join("small.log");
        fs::write(&small_path, "line one\nline two\n").unwrap();
        let small = read_log_tail(&small_path);
        assert!(!small.missing && small.error.is_none());
        assert_eq!(small.content, "line one\nline two\n");
        assert_eq!(small.line_count, 2);
        assert!(!small.truncated);
        assert_eq!(small.total_bytes, 18);
        assert_eq!(small.bytes_read, 18);
        assert!(small.modified.is_some());

        let missing = read_log_tail(&dir.path().join("missing.log"));
        assert!(missing.missing);
        assert!(missing.error.is_none());
        assert_eq!(missing.content, "");
        assert_eq!(missing.line_count, 0);

        let invalid_path = dir.path().join("invalid.log");
        fs::write(&invalid_path, b"ok\n\xff\xfe\nend\n").unwrap();
        let invalid = read_log_tail(&invalid_path);
        assert!(!invalid.missing && invalid.error.is_none());
        assert_eq!(invalid.line_count, 3);
        assert!(invalid.content.contains('\u{fffd}'));

        let large_path = dir.path().join("large.log");
        let mut large = String::new();
        for index in 0..4000 {
            large.push_str(&format!(
                "line {index:04} payload abcdefghijklmnopqrstuvwxyz0123456789\n"
            ));
        }
        fs::write(&large_path, &large).unwrap();
        let tail = read_log_tail(&large_path);
        assert!(!tail.missing && tail.error.is_none());
        assert!(tail.truncated);
        assert_eq!(tail.line_count, LOG_VIEW_MAX_LINES);
        assert!(tail.bytes_read <= LOG_VIEW_MAX_BYTES);
        assert_eq!(tail.total_bytes, large.len() as u64);
        assert!(tail.content.contains("line 3999 payload"));
        assert!(!tail.content.contains("line 0000 payload"));

        let unreadable = read_log_tail(dir.path());
        assert!(!unreadable.missing);
        assert!(unreadable.error.is_some());
    }

    #[test]
    fn log_viewer_refresh_skips_unchanged_and_updates_on_append() {
        let dir = TempDir::new("refresh");
        let path = dir.path().join("desktop.log");
        fs::write(&path, "one\n").unwrap();
        let mut state = LogViewerState::new();
        assert!(state.follow_tail && !state.paused);
        assert!(state.refresh(&path, false));
        assert_eq!(state.copy_text(), "one\n");
        assert_eq!(state.revision, 1);
        let revision = state.revision;
        assert!(!state.refresh(&path, false));
        assert_eq!(state.revision, revision);

        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"two\n").unwrap();
        assert!(state.refresh(&path, false));
        assert_eq!(state.copy_text(), "one\ntwo\n");
        assert_eq!(state.revision, 2);
    }

    #[test]
    fn log_viewer_follow_tail_keeps_scroll_when_reading_above() {
        let dir = TempDir::new("follow");
        let path = dir.path().join("desktop.log");
        fs::write(&path, "one\n").unwrap();
        let mut state = LogViewerState::new();
        assert!(state.refresh(&path, false));
        assert_eq!(state.take_scroll_intent(), Some(LogScrollIntent::Bottom));

        state.observe_scroll(-50.0, 200.0);
        assert!(!state.follow_tail);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"two\n").unwrap();
        assert!(state.refresh(&path, false));
        assert!(!state.follow_tail);
        assert_eq!(state.take_scroll_intent(), Some(LogScrollIntent::Preserve));
        assert_eq!(
            LogViewerState::scroll_offset_after_refresh(-50.0, 300.0, state.follow_tail),
            -50.0
        );

        state.observe_scroll(-300.0, 300.0);
        assert!(state.follow_tail);
        file.write_all(b"three\n").unwrap();
        assert!(state.refresh(&path, false));
        assert_eq!(state.take_scroll_intent(), Some(LogScrollIntent::Bottom));
        assert_eq!(
            LogViewerState::scroll_offset_after_refresh(-50.0, 400.0, true),
            -400.0
        );

        state.observe_scroll(-20.0, 300.0);
        assert!(!state.follow_tail);
        state.follow_bottom();
        assert!(state.follow_tail);
        assert_eq!(state.take_scroll_intent(), Some(LogScrollIntent::Bottom));
    }

    #[test]
    fn log_viewer_pause_blocks_auto_but_not_manual_refresh() {
        let dir = TempDir::new("pause");
        let path = dir.path().join("desktop.log");
        fs::write(&path, "one\n").unwrap();
        let mut state = LogViewerState::new();
        assert!(state.auto_refresh(&path));
        state.toggle_pause();
        assert!(state.paused);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"two\n").unwrap();
        assert!(!state.auto_refresh(&path));
        assert_eq!(state.copy_text(), "one\n");
        assert!(state.refresh(&path, true));
        assert_eq!(state.copy_text(), "one\ntwo\n");
        state.toggle_pause();
        assert!(!state.paused);
        file.write_all(b"three\n").unwrap();
        assert!(state.auto_refresh(&path));
        assert_eq!(state.copy_text(), "one\ntwo\nthree\n");
    }

    #[test]
    fn log_viewer_copy_text_is_exact_and_tracks_copy_feedback() {
        let mut state = LogViewerState::new();
        let content = "first\nsecond \"quoted\" line\nthird\n";
        state.apply_tail(LogTail {
            content: content.to_string(),
            line_count: 3,
            total_bytes: content.len() as u64,
            bytes_read: content.len(),
            ..Default::default()
        });
        assert_eq!(state.copy_text(), content);
        assert!(!state.copied);
        let seq = state.mark_copied();
        assert!(state.copied);
        let second = state.mark_copied();
        assert_ne!(seq, second);
        assert!(!state.clear_copied(seq));
        assert!(state.copied);
        assert!(state.clear_copied(second));
        assert!(!state.copied);
    }
}
