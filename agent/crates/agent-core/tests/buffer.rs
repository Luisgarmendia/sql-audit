use agent_core::pb::AuditEvent;
use agent_core::{BufferError, DiskBuffer};
use std::io::Write;

fn event(seq: u64) -> AuditEvent {
    AuditEvent {
        id: format!("evt-{seq}"),
        instance_id: "inst".into(),
        action: "LOGIN_FAILED".into(),
        sequence_no: seq,
        ..Default::default()
    }
}

fn events(range: std::ops::RangeInclusive<u64>) -> Vec<AuditEvent> {
    range.map(event).collect()
}

const BIG: u64 = 1 << 20;

#[test]
fn survives_reopen_in_fifo_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("buf.dat");
    {
        let mut buf = DiskBuffer::open(&path, BIG).unwrap();
        buf.append(&events(1..=3)).unwrap();
        buf.append(&events(4..=5)).unwrap();
        assert_eq!(buf.len(), 5);
    }
    let buf = DiskBuffer::open(&path, BIG).unwrap();
    assert_eq!(buf.len(), 5);
    assert_eq!(buf.peek(100).unwrap(), events(1..=5));
    assert_eq!(buf.peek(2).unwrap(), events(1..=2));
    // Peeking does not remove anything.
    assert_eq!(buf.len(), 5);
}

#[test]
fn ack_removes_oldest_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("buf.dat");
    let mut buf = DiskBuffer::open(&path, BIG).unwrap();
    buf.append(&events(1..=5)).unwrap();
    let used_before = buf.used_bytes();

    buf.ack(2).unwrap();
    assert_eq!(buf.len(), 3);
    assert!(buf.used_bytes() < used_before);
    assert_eq!(buf.peek(100).unwrap(), events(3..=5));

    let mut buf = DiskBuffer::open(&path, BIG).unwrap();
    assert_eq!(buf.peek(100).unwrap(), events(3..=5));
    buf.ack(3).unwrap();
    assert!(buf.is_empty());
    assert_eq!(buf.used_bytes(), 0);
    let buf = DiskBuffer::open(&path, BIG).unwrap();
    assert!(buf.is_empty());
    assert!(buf.peek(10).unwrap().is_empty());
}

#[test]
fn ack_more_than_buffered_is_rejected_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut buf = DiskBuffer::open(dir.path().join("b"), BIG).unwrap();
    buf.append(&events(1..=2)).unwrap();
    let err = buf.ack(3).unwrap_err();
    assert!(matches!(err, BufferError::AckBeyondLen { .. }));
    assert_eq!(buf.peek(10).unwrap(), events(1..=2));
}

#[test]
fn full_buffer_applies_backpressure_without_loss() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("buf.dat");
    // Size the capacity to hold exactly 3 events.
    let mut probe = DiskBuffer::open(dir.path().join("probe"), BIG).unwrap();
    probe.append(&events(1..=3)).unwrap();
    let cap = probe.used_bytes();

    let mut buf = DiskBuffer::open(&path, cap).unwrap();
    buf.append(&events(1..=3)).unwrap();
    let err = buf.append(&events(4..=4)).unwrap_err();
    assert!(matches!(err, BufferError::Full { .. }));
    // Rejected batch left nothing behind and existing events are intact.
    assert_eq!(buf.len(), 3);
    assert_eq!(buf.peek(10).unwrap(), events(1..=3));
    assert_eq!(DiskBuffer::open(&path, cap).unwrap().len(), 3);

    // Acking frees room, then the same batch is accepted.
    buf.ack(1).unwrap();
    buf.append(&events(4..=4)).unwrap();
    assert_eq!(buf.peek(10).unwrap(), events(2..=4));
}

#[test]
fn batch_larger_than_capacity_is_rejected_as_too_large() {
    let dir = tempfile::tempdir().unwrap();
    let mut buf = DiskBuffer::open(dir.path().join("b"), 16).unwrap();
    let err = buf.append(&events(1..=3)).unwrap_err();
    assert!(matches!(err, BufferError::TooLarge { .. }));
    assert!(buf.is_empty());
}

#[test]
fn torn_tail_from_a_crash_is_discarded_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("buf.dat");
    {
        let mut buf = DiskBuffer::open(&path, BIG).unwrap();
        buf.append(&events(1..=2)).unwrap();
    }
    // Simulate a crash mid-write: a header promising 100 bytes, only 3 present.
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    f.write_all(&100u32.to_le_bytes()).unwrap();
    f.write_all(&[1, 2, 3]).unwrap();
    drop(f);

    let mut buf = DiskBuffer::open(&path, BIG).unwrap();
    assert_eq!(buf.peek(10).unwrap(), events(1..=2));
    buf.append(&events(3..=3)).unwrap();
    let buf = DiskBuffer::open(&path, BIG).unwrap();
    assert_eq!(buf.peek(10).unwrap(), events(1..=3));
}
