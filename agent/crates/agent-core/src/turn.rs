//! One poll of one audit path, so that several paths can take turns.

use crate::audit_health::SharedPollHealth;
use crate::categories::SharedCategories;
use crate::exclusions::SharedExclusions;
use crate::pb::AuditEvent;
use crate::source::SourceError;
use std::future::Future;
use std::time::Duration;

/// What one poll of a path led to.
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    Events(Vec<AuditEvent>),
    /// Nothing to send yet, more to read right away.
    Again,
    /// Read to its end.
    Idle,
    /// Failed, or not ready: not before this long.
    Wait(Duration),
    /// The path matches no file any more: also not before this long.
    Gone(Duration),
}

/// The reader of one audit path.
pub trait PathReader: Send {
    /// One poll, without sleeping.
    fn turn(&mut self) -> impl Future<Output = Result<Turn, SourceError>> + Send;

    /// The last events returned are durably buffered.
    fn committed(&mut self) -> Result<(), SourceError>;

    fn use_exclusions(&mut self, _exclusions: SharedExclusions) {}
    fn use_categories(&mut self, _categories: SharedCategories) {}
    fn use_health(&mut self, _health: SharedPollHealth) {}
}
