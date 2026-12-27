//! State/temp writes never follow links, and the data directory is validated (S6).

use agent_core::pb::{AgentAction, AgentOrder, AuditEvent, ExclusionRule};
use agent_core::{
    record_staged, Cursor, DiskBuffer, FileOps, FileRuleStore, LogBuffer, LogEntry, OrderLedger,
    RealFs, RuleStore, StagedUpdate,
};

const BIG: u64 = 1 << 20;

fn event(seq: u64) -> AuditEvent {
    AuditEvent {
        id: format!("evt-{seq}"),
        instance_id: "inst".into(),
        action: "LOGIN_FAILED".into(),
        sequence_no: seq,
        ..Default::default()
    }
}

fn link(target: &std::path::Path, at: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    // Creating file symlinks needs SeCreateSymbolicLinkPrivilege on Windows; a
    // hard link exercises the same legacy-temp-path overwrite without it.
    #[cfg(windows)]
    std::fs::hard_link(target, at).unwrap();
}

#[test]
fn buffer_rewrite_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("buf.dat");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("buf.tmp"));

    let mut buf = DiskBuffer::open(&path, BIG).unwrap();
    buf.append(&[event(1), event(2), event(3)]).unwrap();
    buf.ack(1).unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(
        DiskBuffer::open(&path, BIG).unwrap().peek(10).unwrap(),
        vec![event(2), event(3)]
    );
}

#[test]
fn cursor_save_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.cursor");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("c.cursor.tmp"));

    let cursor = Cursor {
        sequence: 7,
        ..Cursor::default()
    };
    cursor.save(&path).unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(Cursor::load(&path).unwrap().sequence, 7);
}

#[test]
fn order_ledger_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("order.json");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("order.json.tmp"));

    let mut ledger = OrderLedger::open(&path);
    let order = AgentOrder {
        id: "a".into(),
        action: AgentAction::ReadInventory as i32,
    };
    assert_eq!(ledger.accept(&order), Some(AgentAction::ReadInventory));

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(
        OrderLedger::open(&path).report().map(|r| r.id),
        Some("a".into())
    );
}

#[test]
fn exclusion_store_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exclusions.json");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("exclusions.json.tmp"));

    let store = FileRuleStore::new(&path);
    let rules = vec![ExclusionRule {
        id: "r".into(),
        field: "principal".into(),
        pattern: "a".into(),
        ..Default::default()
    }];
    store.save(&rules).unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(store.load().unwrap(), Some(rules));
}

#[test]
fn log_spool_compaction_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent-logs.dat");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("agent-logs.tmp"));

    {
        let buffer = LogBuffer::open_with(&path, 10, BIG as usize, 80).unwrap();
        for i in 0..6 {
            buffer.push(LogEntry::new(
                i,
                "info",
                "agent_core::test",
                &"x".repeat(80),
            ));
        }
    }

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert!(std::fs::metadata(&path).unwrap().is_file());
    assert!(!std::fs::read_to_string(&path).unwrap().is_empty());
}

#[test]
fn apply_write_does_not_follow_a_pre_created_temp_link() {
    let dir = tempfile::tempdir().unwrap();
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &dir.path().join("staged.json.tmp"));

    let staged = StagedUpdate {
        path: dir.path().join("agent-bin.staged"),
        version: "0.2.0".into(),
        sha256: "ab".repeat(32),
        size: 2,
    };
    record_staged(&RealFs, dir.path(), &staged).unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    let meta = std::fs::read_to_string(dir.path().join("staged.json")).unwrap();
    assert!(meta.contains("0.2.0"), "{meta}");
}

#[test]
fn apply_copy_replaces_but_never_follows_a_target_link() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from");
    let to = dir.path().join("to");
    let victim = dir.path().join("victim");
    std::fs::write(&from, b"source").unwrap();
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &to);

    RealFs.copy(&from, &to).unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(std::fs::read(&to).unwrap(), b"source");
}

#[test]
fn atomic_write_replaces_a_target_link_without_following_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"unchanged").unwrap();
    link(&victim, &path);

    agent_core::safefs::write_atomic(&path, b"new state").unwrap();

    assert_eq!(std::fs::read(&victim).unwrap(), b"unchanged");
    assert_eq!(std::fs::read(&path).unwrap(), b"new state");
}

#[cfg(unix)]
#[test]
fn a_data_dir_writable_by_another_principal_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    for mode in [0o777, 0o775, 0o770, 0o757, 0o700] {
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(mode)).unwrap();
        let result = agent_core::safefs::validate_private_dir(&data);
        let expected_ok = mode & 0o022 == 0;
        assert_eq!(result.is_ok(), expected_ok, "mode {mode:04o}: {result:?}");
    }
    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700)).unwrap();
    // A missing directory is not rejected here; opening it later fails clearly.
    assert!(agent_core::safefs::validate_private_dir(&dir.path().join("missing")).is_ok());
}
