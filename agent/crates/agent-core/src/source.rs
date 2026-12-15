//! The engine-agnostic collection interface (ADR A5).

use crate::pb::AuditEvent;
use std::future::Future;

/// Errors a [`Source`] can raise while collecting.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// The underlying engine could not be read.
    #[error("source read failed: {0}")]
    Read(String),
}

/// A producer of canonical audit events. Collect only: no correlation, rules or
/// severity decisions (ADR A1). Every engine normalizes into [`AuditEvent`].
pub trait Source: Send {
    /// Waits for the next batch of events. Returns `Ok(None)` once the source is
    /// exhausted; live sources wait internally instead of returning empty batches.
    fn next_batch(
        &mut self,
    ) -> impl Future<Output = Result<Option<Vec<AuditEvent>>, SourceError>> + Send;

    /// Called once the last returned batch is durably buffered. Sources with a
    /// persisted read position advance it here, so a restart neither re-emits nor
    /// skips events (S8). Stateless sources keep the default no-op.
    fn commit(&mut self) -> Result<(), SourceError> {
        Ok(())
    }
}
