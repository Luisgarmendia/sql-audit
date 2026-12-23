//! Remote orders: the two fixed actions controld may ask for, remembered on
//! disk so one order id runs at most once, and the state of each listed
//! database.

use crate::audit_health::parse_error_code;
use crate::pb::{
    AgentAction, AgentOrder, AgentOrderReport, AgentOrderState, DatabaseState, RestartBlocker,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: String,
    action: i32,
    done: bool,
    /// The restart was not carried out: the service manager would not undo it.
    #[serde(default)]
    refused: bool,
}

/// The last handled order, persisted beside the buffer.
#[derive(Debug)]
pub struct OrderLedger {
    path: PathBuf,
    last: Option<Record>,
}

impl OrderLedger {
    /// Opens the ledger once per process. A restart left unfinished by the
    /// previous process is done: this process is the restart.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let last = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok());
        let mut ledger = Self { path, last };
        if let Some(record) = ledger.last.clone() {
            if record.action == AgentAction::Restart as i32 && !record.done && !record.refused {
                ledger.finish(record);
            }
        }
        ledger
    }

    /// Returns the action to run for a new order, after recording it. An order
    /// already handled, unknown, or that cannot be recorded is not run.
    pub fn accept(&mut self, order: &AgentOrder) -> Option<AgentAction> {
        let action = AgentAction::try_from(order.action).ok()?;
        if action == AgentAction::Unspecified
            || order.id.is_empty()
            || self.last.as_ref().is_some_and(|r| r.id == order.id)
        {
            return None;
        }
        let record = Record {
            id: order.id.clone(),
            action: order.action,
            done: false,
            refused: false,
        };
        if let Err(error) = self.save(&record) {
            tracing::warn!(%error, "cannot record the remote order; not running it");
            return None;
        }
        self.last = Some(record);
        Some(action)
    }

    /// What to tell controld about the last order.
    pub fn report(&self) -> Option<AgentOrderReport> {
        self.last.as_ref().map(|record| AgentOrderReport {
            id: record.id.clone(),
            state: if record.done {
                AgentOrderState::Done
            } else if record.refused {
                AgentOrderState::Refused
            } else {
                AgentOrderState::Received
            } as i32,
        })
    }

    /// Completes a pending inventory order after a successful inventory read.
    pub fn inventory_done(&mut self) {
        if let Some(record) = self.last.clone() {
            if record.action == AgentAction::ReadInventory as i32 && !record.done {
                self.finish(record);
            }
        }
    }

    /// Marks a pending restart order as not carried out: the process stays.
    pub fn refuse_restart(&mut self) {
        let Some(record) = self.last.as_mut() else {
            return;
        };
        if record.action != AgentAction::Restart as i32 || record.done {
            return;
        }
        record.refused = true;
        let record = record.clone();
        if let Err(error) = self.save(&record) {
            tracing::warn!(%error, "cannot record the refused remote order");
        }
    }

    fn finish(&mut self, mut record: Record) {
        record.done = true;
        if let Err(error) = self.save(&record) {
            tracing::warn!(%error, "cannot record the finished remote order");
        }
        self.last = Some(record);
    }

    fn save(&self, record: &Record) -> std::io::Result<()> {
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let mut file = std::fs::File::create(&tmp)?;
        serde_json::to_writer(&mut file, record)?;
        file.sync_all()?;
        std::fs::rename(&tmp, &self.path)
    }
}

/// Whether the service manager would start this process again if it exited now.
pub type RestartGuard = Arc<dyn Fn() -> Result<(), RestartBlocker> + Send + Sync>;

type RestartHandler = Arc<dyn Fn() + Send + Sync>;

/// What a reporter needs to run remote orders.
#[derive(Clone)]
pub struct RemoteActions {
    ledger: Arc<Mutex<OrderLedger>>,
    started_unix_ms: i64,
    restart: Option<(RestartGuard, RestartHandler)>,
    read_requested: Arc<AtomicBool>,
}

impl std::fmt::Debug for RemoteActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RemoteActions")
    }
}

impl RemoteActions {
    /// `started_unix_ms` is the start of this process.
    pub fn new(ledger: OrderLedger, started_unix_ms: i64) -> Self {
        Self {
            ledger: Arc::new(Mutex::new(ledger)),
            started_unix_ms,
            restart: None,
            read_requested: Arc::default(),
        }
    }

    /// Enables restart orders while `guard` verifies that the service manager
    /// would start the process again; `restart` must stop it.
    #[must_use]
    pub fn with_restart(
        mut self,
        guard: RestartGuard,
        restart: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.restart = Some((guard, Arc::new(restart)));
        self
    }

    fn ledger(&self) -> MutexGuard<'_, OrderLedger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn started_unix_ms(&self) -> i64 {
        self.started_unix_ms
    }

    /// Why a restart is not possible now; `Unspecified` when it is. Blocks while
    /// the service manager is asked.
    pub(crate) fn restart_blocker(&self) -> RestartBlocker {
        match &self.restart {
            Some((guard, _)) => guard().err().unwrap_or(RestartBlocker::Unspecified),
            None => RestartBlocker::NotAService,
        }
    }

    /// See [`OrderLedger::refuse_restart`].
    pub fn refuse_restart(&self) {
        self.ledger().refuse_restart();
    }

    /// What to tell controld about the last order.
    pub fn report(&self) -> Option<AgentOrderReport> {
        self.ledger().report()
    }

    /// Records a new order of a supported action.
    pub(crate) fn accept(
        &self,
        order: &AgentOrder,
        supported: &[AgentAction],
    ) -> Option<AgentAction> {
        if !supported
            .iter()
            .any(|action| *action as i32 == order.action)
        {
            return None;
        }
        self.ledger().accept(order)
    }

    pub(crate) fn run(&self, action: AgentAction) {
        match action {
            AgentAction::Restart => {
                if let Some((_, restart)) = &self.restart {
                    restart();
                }
            }
            AgentAction::ReadInventory => self.read_requested.store(true, Ordering::SeqCst),
            AgentAction::Unspecified => {}
        }
    }

    /// True once after a read order.
    pub(crate) fn take_read_request(&self) -> bool {
        self.read_requested.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn inventory_done(&self) {
        self.ledger().inventory_done();
    }
}

/// State of a database that is not read at all; `None` means read it. `state`
/// is `sys.databases.state` (0 is online).
pub fn listed_state(database_id: i32, state: i32, has_access: bool) -> Option<DatabaseState> {
    if database_id <= 4 {
        Some(DatabaseState::System)
    } else if state != 0 {
        Some(DatabaseState::Offline)
    } else if !has_access {
        Some(DatabaseState::NoPermission)
    } else {
        None
    }
}

/// A read that returned no table: without `VIEW DEFINITION` the catalog hides
/// every table, so the database must not be taken as empty.
pub fn empty_inventory_state(can_view_definitions: bool) -> DatabaseState {
    if can_view_definitions {
        DatabaseState::Read
    } else {
        DatabaseState::NoPermission
    }
}

/// Classifies a failed database read by SQL Server error number only; the error
/// text never leaves the server.
pub fn failed_read_state(error: &str) -> DatabaseState {
    match parse_error_code(error) {
        Some(229 | 262 | 297 | 300 | 371 | 916) => DatabaseState::NoPermission,
        Some(942) => DatabaseState::Offline,
        _ => DatabaseState::Error,
    }
}
