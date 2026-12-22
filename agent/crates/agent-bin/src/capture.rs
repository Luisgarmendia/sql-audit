//! Tracing layer that keeps the agent's own log lines in a [`LogBuffer`] so
//! they can be shipped to controld. Redaction and bounding happen in the
//! buffer, so nothing here can make the pipeline grow without limit.

use agent_core::{now_unix_ms, LogBuffer, LogEntry};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

/// Captures every event that reaches it into the shared buffer.
pub struct LogCapture {
    buffer: LogBuffer,
}

impl LogCapture {
    pub fn new(buffer: LogBuffer) -> Self {
        Self { buffer }
    }
}

impl<S> Layer<S> for LogCapture
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.buffer.push(LogEntry {
            timestamp_unix_ms: now_unix_ms(),
            level: event.metadata().level().as_str().to_ascii_lowercase(),
            target: event.metadata().target().to_string(),
            message: fields.finish(),
        });
    }
}

/// Collects the formatted event fields: `message` first, then `key=value`.
#[derive(Default)]
struct Fields {
    message: Option<String>,
    rest: Vec<String>,
}

impl Fields {
    fn push(&mut self, field: &Field, value: String) {
        if field.name() == "message" {
            self.message = Some(value);
        } else {
            self.rest.push(format!("{}={value}", field.name()));
        }
    }

    fn finish(&self) -> String {
        let mut out = self.message.clone().unwrap_or_default();
        for field in &self.rest {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(field);
        }
        out
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field, value.to_string());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.push(field, format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tracing_subscriber::prelude::*;

    /// Serializes tests that install a global subscriber.
    static INIT: Mutex<()> = Mutex::new(());

    #[test]
    fn captures_events_with_fields_and_redacts_secrets() {
        let _guard = INIT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let buffer = LogBuffer::new(100, 1 << 20);
        let subscriber = tracing_subscriber::registry().with(LogCapture::new(buffer.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(instance_id = "inst-1", "connected to controld");
            tracing::warn!(password = "hunter2", "login failed");
        });
        let entries = buffer.peek(10);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].level, "info");
        assert_eq!(entries[0].target, "agent_bin::capture::tests");
        assert!(entries[0].message.contains("connected to controld"));
        assert!(entries[0].message.contains("instance_id=inst-1"));
        assert_eq!(entries[1].level, "warn");
        assert!(!entries[1].message.contains("hunter2"), "{:?}", entries[1]);
        assert!(entries[1].message.contains("password=***"));
    }

    #[test]
    fn debug_formatted_values_are_kept_for_non_secret_fields() {
        let _guard = INIT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let buffer = LogBuffer::new(100, 1 << 20);
        let subscriber = tracing_subscriber::registry().with(LogCapture::new(buffer.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(retry_in_ms = 250, "retrying");
        });
        let entries = buffer.peek(1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].level, "debug");
        assert!(entries[0].message.contains("retry_in_ms=250"));
    }
}
