//! Deterministic synthetic source for development and tests.

use crate::pb::{AuditEvent, Category, Engine};
use crate::source::{Source, SourceError};
use prost_types::Timestamp;
use std::time::Duration;

/// Fixed base time (2024-01-01T00:00:00Z) so output never depends on the wall clock.
const BASE_SECONDS: i64 = 1_704_067_200;

/// Emits SQL Server shaped events with sequential `sequence_no` starting at 1.
#[derive(Debug, Clone)]
pub struct MockSource {
    instance_id: String,
    batch_size: usize,
    remaining: Option<u64>,
    next_seq: u64,
    delay: Duration,
}

impl MockSource {
    /// `limit` of `None` makes the source unbounded.
    pub fn new(instance_id: impl Into<String>, batch_size: usize, limit: Option<u64>) -> Self {
        Self {
            instance_id: instance_id.into(),
            batch_size: batch_size.max(1),
            remaining: limit,
            next_seq: 1,
            delay: Duration::ZERO,
        }
    }

    /// Waits `delay` before each batch, to emulate a live source.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    fn event(&self, seq: u64) -> AuditEvent {
        let (category, action, success) = match seq % 3 {
            0 => (Category::Ddl, "CREATE_TABLE", true),
            1 => (Category::Login, "LOGIN_SUCCEEDED", true),
            _ => (Category::Login, "LOGIN_FAILED", false),
        };
        AuditEvent {
            id: format!("{}-{seq}", self.instance_id),
            occurred_at: Some(Timestamp {
                seconds: BASE_SECONDS + i64::try_from(seq).unwrap_or(i64::MAX / 2),
                nanos: 0,
            }),
            instance_id: self.instance_id.clone(),
            database_name: (category == Category::Ddl).then(|| "mockdb".to_string()),
            engine: Engine::SqlServer as i32,
            category: category as i32,
            action: action.into(),
            principal: "mock_user".into(),
            client_host: Some("127.0.0.1".into()),
            success,
            severity: "info".into(),
            session_id: "1".into(),
            sequence_no: seq,
            raw: "{}".into(),
            ..Default::default()
        }
    }
}

impl Source for MockSource {
    async fn next_batch(&mut self) -> Result<Option<Vec<AuditEvent>>, SourceError> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        let want = match self.remaining {
            Some(r) => usize::try_from(r)
                .unwrap_or(usize::MAX)
                .min(self.batch_size),
            None => self.batch_size,
        };
        let batch: Vec<AuditEvent> = (0..want as u64)
            .map(|i| self.event(self.next_seq + i))
            .collect();
        self.next_seq += want as u64;
        if let Some(r) = self.remaining.as_mut() {
            *r -= want as u64;
        }
        Ok(Some(batch))
    }
}
