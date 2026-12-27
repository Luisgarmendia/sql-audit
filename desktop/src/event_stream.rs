//! Streaming SSE client for the desktop console.
//!
//! Pure incremental parser, URL/header builders, backoff calculation and a
//! background thread that streams `GET /api/stream` with reconnect support.
//! The token is only ever placed in the `Authorization` header and is
//! redacted from debug output.

use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{self, TlsConfig};

pub const STREAM_PATH: &str = "/api/stream";
pub const ALL_TOPICS: [&str; 9] = [
    "audit", "alarms", "agents", "backups", "reports", "archive", "integrity", "settings",
    "security",
];
pub const MIN_BACKOFF_MS: u64 = 1_000;
pub const MAX_BACKOFF_MS: u64 = 30_000;
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(35);

/// One dispatchable server-sent event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SseFrame {
    pub event: Option<String>,
    pub data: String,
    pub id: Option<String>,
    pub retry_ms: Option<u64>,
}

impl SseFrame {
    pub fn event_type(&self) -> &str {
        self.event.as_deref().unwrap_or("message")
    }
}

/// Incremental SSE parser that tolerates arbitrary chunk boundaries.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    event: Option<String>,
    data: Vec<String>,
    id: Option<String>,
    retry_ms: Option<u64>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a chunk of bytes and returns every frame completed by it.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseFrame> {
        let mut frames = Vec::new();
        for &byte in chunk {
            if byte == b'\n' {
                let mut line = std::mem::take(&mut self.line);
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if let Some(frame) = self.process_line(&line) {
                    frames.push(frame);
                }
            } else {
                self.line.push(byte);
            }
        }
        frames
    }

    fn process_line(&mut self, line: &[u8]) -> Option<SseFrame> {
        if line.is_empty() {
            return self.dispatch();
        }
        let text = String::from_utf8_lossy(line);
        if text.starts_with(':') {
            return None;
        }
        let (field, value) = match text.find(':') {
            Some(at) => (&text[..at], &text[at + 1..]),
            None => (text.as_ref(), ""),
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.event = Some(value.to_string()),
            "data" => self.data.push(value.to_string()),
            "id" => {
                if !value.contains('\0') {
                    self.id = Some(value.to_string());
                }
            }
            "retry" => {
                if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(ms) = value.parse::<u64>() {
                        self.retry_ms = Some(ms);
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<SseFrame> {
        let event = self.event.take();
        let data = std::mem::take(&mut self.data);
        let id = self.id.take();
        let retry_ms = self.retry_ms.take();
        if data.is_empty() && event.is_none() && id.is_none() && retry_ms.is_none() {
            return None;
        }
        Some(SseFrame {
            event,
            data: data.join("\n"),
            id,
            retry_ms,
        })
    }

    pub fn feed_str(&mut self, chunk: &str) -> Vec<SseFrame> {
        self.feed(chunk.as_bytes())
    }
}

/// Exponential backoff with deterministic jitter, clamped to 1–30 seconds.
pub fn backoff_delay_ms(attempt: u32, jitter_seed: u64) -> u64 {
    let base = MIN_BACKOFF_MS
        .saturating_mul(1u64 << attempt.min(5))
        .min(MAX_BACKOFF_MS);
    let span = base / 4;
    let jitter = if span == 0 { 0 } else { jitter_seed % (span + 1) };
    if base >= MAX_BACKOFF_MS {
        base.saturating_sub(jitter).max(MIN_BACKOFF_MS)
    } else {
        base.saturating_add(jitter).min(MAX_BACKOFF_MS)
    }
}

/// Builds `{base}/api/stream?topics=a,b&last_event_id=N` when applicable.
pub fn stream_url(base: &str, topics: &[&str], last_event_id: Option<&str>) -> String {
    let base = base.trim().trim_end_matches('/');
    let mut query = Vec::new();
    let topics: Vec<String> = topics
        .iter()
        .map(|topic| topic.trim())
        .filter(|topic| !topic.is_empty())
        .map(api::encode_query_value)
        .collect();
    if !topics.is_empty() {
        query.push(format!("topics={}", topics.join(",")));
    }
    if let Some(id) = last_event_id.map(str::trim).filter(|id| !id.is_empty()) {
        query.push(format!("last_event_id={}", api::encode_query_value(id)));
    }
    if query.is_empty() {
        format!("{base}{STREAM_PATH}")
    } else {
        format!("{base}{STREAM_PATH}?{}", query.join("&"))
    }
}

/// Request headers for the stream. Never includes the token in anything but
/// `Authorization`.
pub fn stream_headers(token: &str, last_event_id: Option<&str>) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("Accept", "text/event-stream".to_string()),
        ("Cache-Control", "no-cache".to_string()),
    ];
    if !token.trim().is_empty() {
        headers.push(("Authorization", format!("Bearer {token}")));
    }
    if let Some(id) = last_event_id.map(str::trim).filter(|id| !id.is_empty()) {
        headers.push(("Last-Event-ID", id.to_string()));
    }
    headers
}

#[derive(Clone)]
pub struct StreamConfig {
    pub base: String,
    pub token: String,
    pub topics: Vec<String>,
    pub read_timeout: Duration,
}

impl StreamConfig {
    pub fn new(
        base: impl Into<String>,
        token: impl Into<String>,
        topics: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            base: base.into(),
            token: token.into(),
            topics: topics.into_iter().map(Into::into).collect(),
            read_timeout: DEFAULT_READ_TIMEOUT,
        }
    }

    pub fn with_read_timeout(mut self, read_timeout: Duration) -> Self {
        self.read_timeout = read_timeout;
        self
    }
}

impl fmt::Debug for StreamConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamConfig")
            .field("base", &self.base)
            .field("token", &"<redacted>")
            .field("topics", &self.topics)
            .field("read_timeout", &self.read_timeout)
            .finish()
    }
}

/// Events handed from the background stream thread to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Connected,
    Frame(SseFrame),
    Reconnecting { attempt: u32, delay_ms: u64 },
    Stopped,
}

/// Handle to the background stream thread. Dropping it requests the thread
/// to stop; call [`StreamHandle::stop`] explicitly on logout/session change.
pub struct StreamHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl StreamHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn join(mut self) {
        self.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn jitter_seed(counter: u64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    now ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

fn sleep_interruptible(stop: &AtomicBool, duration: Duration) -> bool {
    let step = Duration::from_millis(20);
    let mut remaining = duration;
    while !remaining.is_zero() {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        let sleep_for = remaining.min(step);
        thread::sleep(sleep_for);
        remaining = remaining.saturating_sub(sleep_for);
    }
    !stop.load(Ordering::SeqCst)
}

/// Spawns the background SSE thread. The thread exits when `stop` is set or
/// when the receiver is dropped.
pub fn spawn_stream(
    config: StreamConfig,
    tls: TlsConfig,
    sender: Sender<StreamEvent>,
) -> StreamHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let join = thread::Builder::new()
        .name("sql-audit-sse".to_string())
        .spawn(move || {
            let agent = tls.streaming_agent(config.read_timeout);
            let mut parser = SseParser::new();
            let mut last_event_id: Option<String> = None;
            let mut attempt: u32 = 0;
            let mut seed_counter: u64 = 0;
            loop {
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                let topics: Vec<&str> = config.topics.iter().map(String::as_str).collect();
                let url = stream_url(&config.base, &topics, last_event_id.as_deref());
                let mut request = agent.get(&url);
                for (name, value) in stream_headers(&config.token, last_event_id.as_deref()) {
                    request = request.set(name, &value);
                }
                match request.call() {
                    Ok(response) => {
                        attempt = 0;
                        if sender.send(StreamEvent::Connected).is_err() {
                            break;
                        }
                        let mut reader = response.into_reader();
                        let mut buffer = [0u8; 4096];
                        loop {
                            if thread_stop.load(Ordering::SeqCst) {
                                break;
                            }
                            match reader.read(&mut buffer) {
                                Ok(0) => break,
                                Ok(n) => {
                                    for frame in parser.feed(&buffer[..n]) {
                                        if let Some(id) = &frame.id {
                                            if !id.is_empty() {
                                                last_event_id = Some(id.clone());
                                            }
                                        }
                                        if sender.send(StreamEvent::Frame(frame)).is_err() {
                                            thread_stop.store(true, Ordering::SeqCst);
                                            break;
                                        }
                                    }
                                    if thread_stop.load(Ordering::SeqCst) {
                                        break;
                                    }
                                }
                                Err(error)
                                    if error.kind() == std::io::ErrorKind::Interrupted =>
                                {
                                    continue;
                                }
                                Err(_) => break,
                            }
                        }
                        if thread_stop.load(Ordering::SeqCst) {
                            break;
                        }
                    }
                    Err(_) => {}
                }
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                let delay = backoff_delay_ms(attempt, jitter_seed(seed_counter));
                seed_counter = seed_counter.wrapping_add(1);
                attempt = attempt.saturating_add(1);
                if sender
                    .send(StreamEvent::Reconnecting {
                        attempt,
                        delay_ms: delay,
                    })
                    .is_err()
                {
                    break;
                }
                if !sleep_interruptible(&thread_stop, Duration::from_millis(delay)) {
                    break;
                }
            }
            let _ = sender.send(StreamEvent::Stopped);
        })
        .expect("spawn SSE thread");
    StreamHandle {
        stop,
        join: Some(join),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;
    use std::sync::Mutex;
    use std::time::Instant;

    #[test]
    fn parser_handles_chunk_boundaries_comments_multiline_id_event_retry() {
        let mut parser = SseParser::new();
        let mut frames = Vec::new();
        for chunk in [
            ": ping\n\n",
            "id: 7\nevent: ready\ndata: {\"id\":7",
            ",\"type\":\"ready\"}\n\n",
            "event: audit.events\ndata: first\ndata: second\nretry: 3000\nid: 8\n\n",
            "data: crlf\r\n\r\n",
        ] {
            frames.extend(parser.feed_str(chunk));
        }
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].event_type(), "ready");
        assert_eq!(frames[0].id.as_deref(), Some("7"));
        assert_eq!(frames[0].data, "{\"id\":7,\"type\":\"ready\"}");
        assert_eq!(frames[1].event_type(), "audit.events");
        assert_eq!(frames[1].data, "first\nsecond");
        assert_eq!(frames[1].id.as_deref(), Some("8"));
        assert_eq!(frames[1].retry_ms, Some(3000));
        assert_eq!(frames[2].data, "crlf");
    }

    #[test]
    fn parser_ignores_heartbeats_and_incomplete_frames() {
        let mut parser = SseParser::new();
        assert!(parser.feed_str(": ping\n\n").is_empty());
        assert!(parser.feed_str("event: ready\n").is_empty());
        assert!(parser.feed_str("data: partial").is_empty());
        let frames = parser.feed_str("\n\n");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event_type(), "ready");
        assert_eq!(frames[0].data, "partial");
    }

    #[test]
    fn backoff_is_exponential_jittered_and_bounded() {
        let mut attempts = Vec::new();
        for attempt in 0..8 {
            let mut values = HashSet::new();
            for seed in 0..64 {
                let delay = backoff_delay_ms(attempt, seed);
                assert!(delay >= MIN_BACKOFF_MS, "attempt {attempt} delay {delay}");
                assert!(delay <= MAX_BACKOFF_MS, "attempt {attempt} delay {delay}");
                values.insert(delay);
            }
            assert!(values.len() > 1, "attempt {attempt} has jitter");
            attempts.push(backoff_delay_ms(attempt, 0));
        }
        assert_eq!(attempts[0], 1_000);
        assert!(attempts[1] > attempts[0]);
        assert!(attempts[5] <= MAX_BACKOFF_MS);
        assert_eq!(backoff_delay_ms(10, 0), MAX_BACKOFF_MS);
        assert_eq!(backoff_delay_ms(3, 7), backoff_delay_ms(3, 7));
    }

    #[test]
    fn url_and_headers_match_the_stream_contract_without_leaking_token_debug() {
        let url = stream_url(
            "https://api.example.test/",
            &["audit", "alarms"],
            Some("42"),
        );
        assert_eq!(
            url,
            "https://api.example.test/api/stream?topics=audit,alarms&last_event_id=42"
        );
        assert_eq!(
            stream_url("http://127.0.0.1:8080", &[], None),
            "http://127.0.0.1:8080/api/stream"
        );
        assert_eq!(
            stream_url("https://a.test", &["audit"], None),
            "https://a.test/api/stream?topics=audit"
        );

        let headers = stream_headers("secret-token", Some("42"));
        let find = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(find("Authorization"), Some("Bearer secret-token"));
        assert_eq!(find("Accept"), Some("text/event-stream"));
        assert_eq!(find("Cache-Control"), Some("no-cache"));
        assert_eq!(find("Last-Event-ID"), Some("42"));

        let config = StreamConfig::new("https://a.test", "secret-token", ["audit"]);
        let debug = format!("{config:?}");
        assert!(!debug.contains("secret-token"));
        assert!(debug.contains("<redacted>"));
    }

    fn read_request(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 512];
        loop {
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    fn write_stream_headers(stream: &mut TcpStream) {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        );
        let _ = stream.flush();
    }

    fn write_chunk(stream: &mut TcpStream, data: &str) {
        let _ = write!(stream, "{:x}\r\n{}\r\n", data.len(), data);
        let _ = stream.flush();
    }

    fn end_chunks(stream: &mut TcpStream) {
        let _ = write!(stream, "0\r\n\r\n");
        let _ = stream.flush();
    }

    #[test]
    fn mock_stream_streams_chunks_reconnects_with_last_event_id_and_stops() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            captured
                .lock()
                .unwrap()
                .push(read_request(&mut stream));
            write_stream_headers(&mut stream);
            write_chunk(&mut stream, ": ping\n\n");
            write_chunk(
                &mut stream,
                "id: 7\nevent: ready\ndata: {\"id\":7,\"type\":\"ready\"",
            );
            thread::sleep(Duration::from_millis(30));
            write_chunk(
                &mut stream,
                ",\"ts\":\"2026-01-01T00:00:00Z\",\"data\":{\"id\":7}}\n\n",
            );
            end_chunks(&mut stream);
            drop(stream);

            let (mut stream, _) = listener.accept().unwrap();
            captured
                .lock()
                .unwrap()
                .push(read_request(&mut stream));
            write_stream_headers(&mut stream);
            write_chunk(
                &mut stream,
                "id: 8\nevent: incident.opened\ndata: {\"id\":8,\"type\":\"incident.opened\",\"ts\":\"2026-01-01T00:00:01Z\",\"data\":{\"incident_id\":\"i1\",\"rule_id\":\"r1\",\"rule_name\":\"Rule\",\"status\":\"open\",\"event_count\":2}}\n\n",
            );
            end_chunks(&mut stream);
        });

        let config = StreamConfig::new(format!("http://{addr}"), "secret-token", ["audit", "alarms"])
            .with_read_timeout(Duration::from_secs(2));
        let (sender, receiver) = mpsc::channel();
        let handle = spawn_stream(config, TlsConfig::default(), sender);

        let mut ready = None;
        let mut incident = None;
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline && (ready.is_none() || incident.is_none()) {
            match receiver.recv_timeout(Duration::from_millis(150)) {
                Ok(StreamEvent::Frame(frame)) if frame.event_type() == "ready" => {
                    ready = Some(frame);
                }
                Ok(StreamEvent::Frame(frame)) if frame.event_type() == "incident.opened" => {
                    incident = Some(frame);
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        let ready = ready.expect("ready frame");
        assert_eq!(ready.id.as_deref(), Some("7"));
        assert_eq!(ready.data, "{\"id\":7,\"type\":\"ready\",\"ts\":\"2026-01-01T00:00:00Z\",\"data\":{\"id\":7}}");
        let incident = incident.expect("incident frame");
        assert_eq!(incident.id.as_deref(), Some("8"));
        assert!(incident.data.contains("incident.opened"));

        handle.stop();
        let mut stopped = false;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(StreamEvent::Stopped) => {
                    stopped = true;
                    break;
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        assert!(stopped, "stream thread reports Stopped");
        handle.join();
        server.join().unwrap();

        let requests = requests.lock().unwrap();
        assert!(requests.len() >= 2);
        let first = &requests[0];
        assert!(first.contains("GET /api/stream?topics=audit,alarms HTTP/1.1"));
        assert!(first.contains("Authorization: Bearer secret-token"));
        assert!(first.contains("Accept: text/event-stream"));
        let second = &requests[1];
        assert!(second.contains("Last-Event-ID: 7"));
        assert!(second.contains("last_event_id=7"));
        assert!(second.contains("Authorization: Bearer secret-token"));
    }
}
