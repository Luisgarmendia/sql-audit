use agent_core::pb::{AgentAction, AgentOrder, AgentOrderState, DatabaseState};
use agent_core::{empty_inventory_state, failed_read_state, listed_state, OrderLedger};

fn order(id: &str, action: AgentAction) -> AgentOrder {
    AgentOrder {
        id: id.into(),
        action: action as i32,
    }
}

fn state(ledger: &OrderLedger) -> Option<(String, AgentOrderState)> {
    ledger.report().map(|r| (r.id.clone(), r.state()))
}

#[test]
fn inventory_order_is_done_only_after_a_read_even_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.json");
    let mut ledger = OrderLedger::open(&path);
    assert_eq!(state(&ledger), None);
    let read = order("a", AgentAction::ReadInventory);
    assert_eq!(ledger.accept(&read), Some(AgentAction::ReadInventory));
    assert_eq!(ledger.accept(&read), None);

    let mut ledger = OrderLedger::open(&path);
    assert_eq!(
        state(&ledger),
        Some(("a".into(), AgentOrderState::Received))
    );
    assert_eq!(ledger.accept(&read), None);
    ledger.inventory_done();
    assert_eq!(state(&ledger), Some(("a".into(), AgentOrderState::Done)));
    let ledger = OrderLedger::open(&path);
    assert_eq!(state(&ledger), Some(("a".into(), AgentOrderState::Done)));
}

#[test]
fn unknown_actions_and_unrecordable_orders_are_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let mut ledger = OrderLedger::open(dir.path().join("order.json"));
    assert_eq!(ledger.accept(&order("a", AgentAction::Unspecified)), None);
    assert_eq!(state(&ledger), None);
    // An order that cannot be remembered could run again: it is not run.
    let mut ledger = OrderLedger::open(dir.path().join("missing").join("order.json"));
    assert_eq!(ledger.accept(&order("b", AgentAction::Restart)), None);
    assert_eq!(state(&ledger), None);
}

#[test]
fn every_database_gets_a_state() {
    // System databases are listed, never read.
    assert_eq!(listed_state(1, 0, true), Some(DatabaseState::System));
    assert_eq!(listed_state(4, 6, false), Some(DatabaseState::System));
    assert_eq!(listed_state(5, 6, false), Some(DatabaseState::Offline));
    assert_eq!(listed_state(5, 0, false), Some(DatabaseState::NoPermission));
    assert_eq!(listed_state(5, 0, true), None);
    // No visible tables without VIEW DEFINITION is not an empty database.
    assert_eq!(empty_inventory_state(false), DatabaseState::NoPermission);
    assert_eq!(empty_inventory_state(true), DatabaseState::Read);
    for (error, want) in [
        (
            "query: Token error (code: 229): denied",
            DatabaseState::NoPermission,
        ),
        (
            "query: Token error (code: 916): no access",
            DatabaseState::NoPermission,
        ),
        (
            "query: Token error (code: 942): offline",
            DatabaseState::Offline,
        ),
        (
            "query: Token error (code: 976): secondary",
            DatabaseState::Error,
        ),
        ("query timed out", DatabaseState::Error),
    ] {
        assert_eq!(failed_read_state(error), want, "{error}");
    }
}

#[test]
fn a_refused_restart_is_never_reported_done_nor_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.json");
    let mut ledger = OrderLedger::open(&path);
    let restart = order("r", AgentAction::Restart);
    assert_eq!(ledger.accept(&restart), Some(AgentAction::Restart));
    ledger.refuse_restart();
    assert_eq!(state(&ledger), Some(("r".into(), AgentOrderState::Refused)));
    let mut ledger = OrderLedger::open(&path);
    assert_eq!(state(&ledger), Some(("r".into(), AgentOrderState::Refused)));
    assert_eq!(ledger.accept(&restart), None);
}
