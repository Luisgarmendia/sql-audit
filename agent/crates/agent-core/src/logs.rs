//! Agent self-logs: a bounded in-memory ring, redaction of secrets and a
//! bounded on-disk spool for lines written while controld is unreachable.
//!
//! The ring never grows past [`MAX_LOG_ENTRIES`] entries or [`MAX_LOG_BYTES`]
//! bytes: the oldest entry is dropped first. The spool is append-only JSON
//! lines with the same drop-oldest policy, written by a background thread so
//! capturing a log line never blocks the audit pipeline. A successful report
//! acknowledges the shipped entries and clears the spool.

use crate::pb::AgentLogEntry as PbLogEntry;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Entries kept in the in-memory ring.
pub const MAX_LOG_ENTRIES: usize = 5_000;
/// Bytes kept in the in-memory ring.
pub const MAX_LOG_BYTES: usize = 2 * 1024 * 1024;
/// Bytes kept in the on-disk spool while disconnected.
pub const MAX_SPOOL_BYTES: u64 = 2 * 1024 * 1024;
/// Longest message stored or shipped (UTF-8 bytes, before the truncation marker).
pub const MAX_LOG_MESSAGE_BYTES: usize = 4_096;
/// Entries per `ReportLogsBatch`.
pub const LOG_BATCH_ENTRIES: usize = 200;
/// Entries sent by one `ReportLogs` stream.
pub const LOG_FLUSH_ENTRIES: usize = 1_000;

/// One captured log line, already bounded and redacted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Log time in UTC Unix milliseconds.
    pub timestamp_unix_ms: i64,
    /// Lowercase level: trace, debug, info, warn or error.
    pub level: String,
    /// Module that emitted the line.
    pub target: String,
    /// Redacted, bounded message.
    pub message: String,
}

impl LogEntry {
    /// Builds an entry, redacting and truncating the message.
    pub fn new(
        timestamp_unix_ms: i64,
        level: impl Into<String>,
        target: impl Into<String>,
        message: &str,
    ) -> Self {
        Self {
            timestamp_unix_ms,
            level: level.into().to_ascii_lowercase(),
            target: target.into(),
            message: truncate_utf8(&redact(message), MAX_LOG_MESSAGE_BYTES),
        }
    }

    /// The wire representation.
    pub fn to_pb(&self) -> PbLogEntry {
        PbLogEntry {
            timestamp_unix_ms: self.timestamp_unix_ms,
            level: self.level.clone(),
            target: self.target.clone(),
            message: self.message.clone(),
        }
    }

    fn bytes(&self) -> usize {
        self.level.len() + self.target.len() + self.message.len() + 16
    }
}

/// Current UTC Unix milliseconds.
pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// Cuts `text` to at most `max_bytes` UTF-8 bytes on a character boundary and
/// appends ` [truncated]` when it was cut.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_string();
    out.push_str(" [truncated]");
    out
}

/// Keys whose values are secrets. Matched on the whole normalized key or as a
/// `_`-separated part (`sql_password`, `admin_token`, `tls_key`, ...).
const SECRET_KEYS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "key",
    "apikey",
    "api_key",
    "private_key",
    "authorization",
    "credential",
    "credentials",
    "sql_password",
    "admin_token",
    "connection_string",
    "csr",
];

fn normalized_key(key: &str) -> String {
    key.trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.')
        .to_ascii_lowercase()
        .replace(['-', '.'], "_")
}

fn is_secret_key(key: &str) -> bool {
    let key = normalized_key(key);
    if key.is_empty() {
        return false;
    }
    SECRET_KEYS.iter().any(|secret| {
        key == *secret
            || key.starts_with(&format!("{secret}_"))
            || key.ends_with(&format!("_{secret}"))
    })
}

/// Removes PEM blocks (certificates, CSRs, keys) from a message.
fn redact_pem(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_pem = false;
    for line in input.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("-----BEGIN ") {
            if !in_pem {
                out.push_str("<redacted-pem>\n");
            }
            in_pem = true;
        } else if in_pem {
            if trimmed.starts_with("-----END ") {
                in_pem = false;
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Replaces the value of `key=value` / `key: value` pairs whose key is secret.
fn redact_key_values(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '=' || c == ':' {
            let mut end = i;
            while end > 0 && chars[end - 1].is_whitespace() {
                end -= 1;
            }
            let mut start = end;
            while start > 0
                && !chars[start - 1].is_whitespace()
                && !matches!(chars[start - 1], ';' | ',' | '(' | '[' | '{' | '"' | '\'')
            {
                start -= 1;
            }
            let key: String = chars[start..end].iter().collect();
            if is_secret_key(&key) {
                out.push(c);
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    out.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                    let quote = chars[i];
                    i += 1;
                    while i < chars.len() && chars[i] != quote {
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                    out.push(quote);
                    out.push_str("***");
                    out.push(quote);
                } else {
                    while i < chars.len()
                        && !chars[i].is_whitespace()
                        && !matches!(chars[i], ';' | ',' | '}' | ')' | ']')
                    {
                        i += 1;
                    }
                    out.push_str("***");
                }
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Replaces the credential after `Bearer `.
fn redact_bearer(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut rest = 0;
    while let Some(pos) = lower[rest..].find("bearer ") {
        let abs = rest + pos;
        out.push_str(&input[rest..abs]);
        out.push_str("Bearer ***");
        let mut end = abs + "bearer ".len();
        while let Some(c) = input[end..].chars().next() {
            if c.is_whitespace() {
                break;
            }
            end += c.len_utf8();
        }
        rest = end;
    }
    out.push_str(&input[rest..]);
    out
}

/// Removes secrets from one log message: PEM blocks, secret key/value pairs
/// and bearer credentials.
pub fn redact(message: &str) -> String {
    redact_key_values(&redact_bearer(&redact_pem(message)))
}

/// Bounded FIFO of log entries, oldest dropped first.
#[derive(Debug)]
struct Ring {
    entries: VecDeque<LogEntry>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl Ring {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    fn push(&mut self, entry: LogEntry) {
        self.bytes += entry.bytes();
        self.entries.push_back(entry);
        while self.entries.len() > self.max_entries || self.bytes > self.max_bytes {
            let Some(dropped) = self.entries.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(dropped.bytes());
        }
    }

    fn peek(&self, max: usize) -> Vec<LogEntry> {
        self.entries.iter().take(max).cloned().collect()
    }

    fn ack(&mut self, n: usize) -> usize {
        let n = n.min(self.entries.len());
        for _ in 0..n {
            if let Some(entry) = self.entries.pop_front() {
                self.bytes = self.bytes.saturating_sub(entry.bytes());
            }
        }
        n
    }
}

enum SpoolMsg {
    Append(LogEntry),
    Clear,
}

/// Background writer of the on-disk spool.
#[derive(Debug)]
struct Spool {
    tx: Option<SyncSender<SpoolMsg>>,
    writer: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Spool {
    fn start(path: &Path, max_bytes: u64) -> io::Result<Self> {
        let (tx, rx) = sync_channel(1_024);
        let path = path.to_path_buf();
        let writer = std::thread::Builder::new()
            .name("agent-log-spool".into())
            .spawn(move || run_spool_writer(&path, max_bytes, &rx))?;
        Ok(Self {
            tx: Some(tx),
            writer: Mutex::new(Some(writer)),
        })
    }

    fn append(&self, entry: LogEntry) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(SpoolMsg::Append(entry));
        }
    }

    fn clear(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(SpoolMsg::Clear);
        }
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(writer) = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = writer.join();
        }
    }
}

fn run_spool_writer(path: &Path, max_bytes: u64, rx: &Receiver<SpoolMsg>) {
    // Read+write (not append-only) so the spool can be truncated on every OS.
    let open = || {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
    };
    let Ok(mut file) = open() else {
        return;
    };
    let mut bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    while let Ok(msg) = rx.recv() {
        match msg {
            SpoolMsg::Append(entry) => {
                let Ok(mut line) = serde_json::to_string(&entry) else {
                    continue;
                };
                line.push('\n');
                let line_len = line.len() as u64;
                if bytes + line_len > max_bytes {
                    // Keep the newest lines and leave room for this one.
                    let target = max_bytes.saturating_sub(line_len).max(max_bytes / 2);
                    bytes = compact_spool(path, target).unwrap_or(0);
                    let Ok(reopened) = open() else {
                        return;
                    };
                    file = reopened;
                }
                let written = file
                    .seek(SeekFrom::End(0))
                    .and_then(|_| file.write_all(line.as_bytes()))
                    .and_then(|()| file.flush());
                if written.is_ok() {
                    bytes += line_len;
                }
            }
            SpoolMsg::Clear => {
                if file.set_len(0).is_ok() {
                    let _ = file.seek(SeekFrom::Start(0));
                    bytes = 0;
                }
            }
        }
    }
}

/// Rewrites the spool keeping the newest lines that fit in `max_bytes`.
fn compact_spool(path: &Path, max_bytes: u64) -> io::Result<u64> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0u64;
    for line in text.lines().rev() {
        let len = line.len() as u64 + 1;
        if used + len > max_bytes {
            break;
        }
        used += len;
        kept.push(line);
    }
    kept.reverse();
    let mut body = kept.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    crate::safefs::write_atomic(path, body.as_bytes())?;
    Ok(used)
}

/// Reads the spooled entries, oldest first.
fn read_spool(path: &Path) -> Vec<LogEntry> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<LogEntry>(line).ok())
        .collect()
}

#[derive(Debug)]
struct Inner {
    ring: Mutex<Ring>,
    spool: Option<Spool>,
    connected: AtomicBool,
}

/// Cloneable handle shared by the tracing capture layer and the reporter.
#[derive(Debug, Clone)]
pub struct LogBuffer {
    inner: Arc<Inner>,
}

impl LogBuffer {
    /// In-memory only buffer with the default bounds.
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                ring: Mutex::new(Ring::new(max_entries, max_bytes)),
                spool: None,
                connected: AtomicBool::new(false),
            }),
        }
    }

    /// Opens a buffer spooled at `path`, seeding the ring with the entries left
    /// by a previous run.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with(path, MAX_LOG_ENTRIES, MAX_LOG_BYTES, MAX_SPOOL_BYTES)
    }

    /// [`LogBuffer::open`] with explicit bounds (tests, callers tuning sizes).
    pub fn open_with(
        path: impl AsRef<Path>,
        max_entries: usize,
        max_bytes: usize,
        max_spool_bytes: u64,
    ) -> io::Result<Self> {
        let path: PathBuf = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let ring = Mutex::new(Ring::new(max_entries, max_bytes));
        {
            let mut guard = ring.lock().unwrap_or_else(PoisonError::into_inner);
            for entry in read_spool(&path) {
                guard.push(entry);
            }
        }
        let spool = Spool::start(&path, max_spool_bytes)?;
        Ok(Self {
            inner: Arc::new(Inner {
                ring,
                spool: Some(spool),
                connected: AtomicBool::new(false),
            }),
        })
    }

    /// Records one entry (redacted and bounded) and spools it while disconnected.
    pub fn push(&self, entry: LogEntry) {
        let entry = LogEntry {
            message: truncate_utf8(&redact(&entry.message), MAX_LOG_MESSAGE_BYTES),
            ..entry
        };
        {
            let mut ring = self
                .inner
                .ring
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            ring.push(entry.clone());
        }
        if !self.inner.connected.load(Ordering::Relaxed) {
            if let Some(spool) = &self.inner.spool {
                spool.append(entry);
            }
        }
    }

    /// Marks the reporter connected: the spool is cleared once every buffered
    /// entry has been acknowledged.
    pub fn set_connected(&self, connected: bool) {
        self.inner.connected.store(connected, Ordering::Relaxed);
    }

    /// Up to `max` oldest entries, without removing them.
    pub fn peek(&self, max: usize) -> Vec<LogEntry> {
        self.inner
            .ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .peek(max)
    }

    /// Removes the `n` oldest entries (reported) and clears the spool once
    /// connected and every buffered entry has been acknowledged; returns how
    /// many were removed.
    pub fn ack(&self, n: usize) -> usize {
        let (removed, remaining) = {
            let mut ring = self
                .inner
                .ring
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let removed = ring.ack(n);
            (removed, ring.entries.len())
        };
        if removed > 0 && remaining == 0 && self.inner.connected.load(Ordering::Relaxed) {
            if let Some(spool) = &self.inner.spool {
                spool.clear();
            }
        }
        removed
    }

    /// Number of buffered entries.
    pub fn len(&self) -> usize {
        self.inner
            .ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entries
            .len()
    }

    /// True when nothing is buffered.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn entry(ts: i64, message: &str) -> LogEntry {
        LogEntry::new(ts, "info", "agent_core::test", message)
    }

    fn wait_for_spool(path: &Path, want: usize) -> Vec<LogEntry> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let entries = read_spool(path);
            if entries.len() >= want || std::time::Instant::now() >= deadline {
                return entries;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn ring_drops_the_oldest_entry_when_count_is_exceeded() {
        let buffer = LogBuffer::new(3, MAX_LOG_BYTES);
        for i in 0..5 {
            buffer.push(entry(i, &format!("line {i}")));
        }
        let got: Vec<i64> = buffer
            .peek(10)
            .iter()
            .map(|e| e.timestamp_unix_ms)
            .collect();
        assert_eq!(got, vec![2, 3, 4]);
        assert_eq!(buffer.len(), 3);
    }

    #[test]
    fn ring_drops_the_oldest_entry_when_byte_budget_is_exceeded() {
        let buffer = LogBuffer::new(100, 60);
        for i in 0..10 {
            buffer.push(entry(i, "0123456789"));
        }
        let kept = buffer.peek(100);
        assert!(!kept.is_empty());
        assert!(kept.iter().map(LogEntry::bytes).sum::<usize>() <= 60);
        assert_eq!(kept.last().map(|e| e.timestamp_unix_ms), Some(9));
    }

    #[test]
    fn ack_removes_only_the_oldest_and_never_more_than_buffered() {
        let buffer = LogBuffer::new(10, MAX_LOG_BYTES);
        for i in 0..4 {
            buffer.push(entry(i, "x"));
        }
        assert_eq!(buffer.ack(2), 2);
        assert_eq!(buffer.peek(10)[0].timestamp_unix_ms, 2);
        assert_eq!(buffer.ack(100), 2);
        assert!(buffer.is_empty());
        assert_eq!(buffer.ack(1), 0);
    }

    #[test]
    fn redacts_secret_key_values_in_every_shape() {
        for (input, secret) in [
            ("login failed password=hunter2 for sa", "hunter2"),
            ("SQL_PASSWORD='hunter2' rejected", "hunter2"),
            (
                "conn Server=h;User Id=sa;Password=hunter2;TrustServerCertificate=true",
                "hunter2",
            ),
            ("admin.token: abc123", "abc123"),
            ("api-key=abc123", "abc123"),
            ("Authorization: Bearer abc.def", "abc.def"),
            ("tls_key=C:\\keys\\client.key", "client.key"),
            ("secret: \"two words\"", "two words"),
            ("SQL_PASSWORD = \"hunter2\" rejected", "hunter2"),
            ("SQL_PASSWORD = hunter2 rejected", "hunter2"),
            ("password: hunter2", "hunter2"),
            ("password : hunter2", "hunter2"),
        ] {
            let out = redact(input);
            assert!(!out.contains(secret), "secret leaked in {out:?}");
            assert!(out.contains("***"), "no marker in {out:?}");
        }
    }

    #[test]
    fn redacts_pem_blocks_and_keeps_surrounding_text() {
        let input = "before\n-----BEGIN PRIVATE KEY-----\nMIIEow\n-----END PRIVATE KEY-----\nafter";
        let out = redact(input);
        assert!(out.contains("before"));
        assert!(out.contains("after"));
        assert!(!out.contains("MIIEow"));
        assert!(out.contains("<redacted-pem>"));
    }

    #[test]
    fn keeps_ordinary_text_untouched() {
        let input = "reported 3 events (accepted 3, rejected 0) instance_id=inst-1";
        assert_eq!(redact(input), input);
    }

    #[test]
    fn truncates_on_a_character_boundary_with_a_marker() {
        let text = "á".repeat(10); // 20 bytes
        let out = truncate_utf8(&text, 7);
        assert!(out.ends_with(" [truncated]"));
        assert!(out.starts_with(&"á".repeat(3)));
        assert_eq!(truncate_utf8("short", 7), "short");
    }

    #[test]
    fn spool_survives_a_reopen_and_is_cleared_after_ack() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("agent-logs.dat");
        {
            let buffer = LogBuffer::open_with(&path, 10, 1 << 20, 1 << 20).unwrap();
            assert!(!buffer.inner.connected.load(Ordering::Relaxed));
            for i in 0..3 {
                buffer.push(entry(i, &format!("line {i}")));
            }
            wait_for_spool(&path, 3);
        }
        let buffer = LogBuffer::open_with(&path, 10, 1 << 20, 1 << 20).unwrap();
        let recovered: Vec<i64> = buffer
            .peek(10)
            .iter()
            .map(|e| e.timestamp_unix_ms)
            .collect();
        assert_eq!(recovered, vec![0, 1, 2]);
        buffer.set_connected(true);
        // A partial ack keeps the spool: unshipped lines survive a crash.
        buffer.ack(1);
        assert_eq!(read_spool(&path).len(), 3);
        buffer.ack(2);
        drop(buffer);
        let left = read_spool(&path);
        assert!(left.is_empty(), "spool not cleared: {left:?}");
    }

    #[test]
    fn spool_is_bounded_and_keeps_the_newest_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-logs.dat");
        {
            let buffer = LogBuffer::open_with(&path, 100, 1 << 20, 400).unwrap();
            for i in 0..50 {
                buffer.push(entry(i, &format!("line {i:02} {}", "x".repeat(20))));
            }
            wait_for_spool(&path, 1);
        }
        let entries = read_spool(&path);
        assert!(!entries.is_empty());
        assert!(entries.len() < 50);
        assert_eq!(entries.last().map(|e| e.timestamp_unix_ms), Some(49));
        let bytes: u64 = entries
            .iter()
            .map(|e| serde_json::to_string(e).unwrap().len() as u64 + 1)
            .sum();
        assert!(bytes <= 400, "spool kept {bytes} bytes");
    }
}
