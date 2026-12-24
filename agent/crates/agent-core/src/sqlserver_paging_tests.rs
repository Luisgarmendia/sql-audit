//! The invariant, against a function that behaves like the real one: whatever the
//! files, blocks, page size, restarts and failures, every row is delivered once.

use super::*;
use chrono::NaiveDate;
use std::collections::BTreeMap;

const COLUMNS: [&str; 11] = [
    "event_time",
    "file_name",
    "audit_file_offset",
    "sequence_number",
    "action_id",
    "class_type",
    "succeeded",
    "session_id",
    "server_principal_name",
    "object_name",
    "statement",
];

#[derive(Clone)]
struct SimRow {
    id: u64,
    time: u64,
    /// Columns the driver cannot decode, on every connection.
    poison: Vec<&'static str>,
}

/// Files by name, each a list of blocks (offset, rows).
#[derive(Default)]
struct Sim {
    files: BTreeMap<String, Vec<(i64, Vec<SimRow>)>>,
    /// Reads that fail next, whatever they select.
    transient: u32,
    broken: bool,
    /// A column of the wrong type on every row.
    mismatch: Option<&'static str>,
    reads: usize,
}

fn name(file: u64) -> String {
    format!("D:\\Audit\\a_GUID_0_{}.sqlaudit", 133_000_000 + file)
}

fn wide(s: &str) -> ColumnData<'static> {
    ColumnData::Binary(Some(
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>()
            .into(),
    ))
}

fn time_data(seconds: u64) -> ColumnData<'static> {
    let days = NaiveDate::from_ymd_opt(2024, 3, 1)
        .unwrap()
        .signed_duration_since(NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
        .num_days();
    ColumnData::DateTime2(Some(tiberius::time::DateTime2::new(
        tiberius::time::Date::new(u32::try_from(days).unwrap()),
        tiberius::time::Time::new(seconds * 10_000_000, 7),
    )))
}

impl Sim {
    /// Rows after the block `resume`, as the function returns them.
    fn after(&self, at: &Cursor) -> Vec<(&str, i64, &SimRow)> {
        let resume = at
            .resume
            .as_ref()
            .map(|b| (file_key(&b.file), b.file.as_str(), b.offset));
        let mut out: Vec<(&str, i64, &SimRow)> = self
            .files
            .iter()
            .flat_map(|(file, blocks)| {
                blocks.iter().flat_map(move |(offset, rows)| {
                    rows.iter().map(move |r| (file.as_str(), *offset, r))
                })
            })
            .filter(|(file, offset, _)| {
                resume.map_or(true, |r| (file_key(file), *file, *offset) > r)
            })
            // The floor of the WHERE clause: (time, file, offset, sequence).
            .filter(|(file, offset, row)| {
                at.floor.as_ref().map_or(true, |f| {
                    let floor = chrono::Timelike::num_seconds_from_midnight(&f.event_time.time());
                    (row.time, *file, *offset, 1)
                        > (u64::from(floor), f.file_name.as_str(), f.offset, f.row_seq)
                })
            })
            .collect();
        out.sort_by_key(|(file, offset, r)| (file_key(file), *file, *offset, r.time, r.id));
        out
    }

    fn cell(file: &str, offset: i64, row: &SimRow, column: &str) -> ColumnData<'static> {
        match column {
            "event_time" => time_data(row.time),
            "file_name" => wide(file),
            "audit_file_offset" => ColumnData::I64(Some(offset)),
            "sequence_number" => ColumnData::I64(Some(1)),
            "action_id" => wide("APRL"),
            "class_type" => wide("RL"),
            "succeeded" => ColumnData::Bit(Some(true)),
            "session_id" => ColumnData::I32(Some(57)),
            "server_principal_name" => wide("sa"),
            "object_name" => wide("sysadmin"),
            _ => wide(&row.id.to_string()),
        }
    }
}

impl Records for Sim {
    async fn read(
        &mut self,
        at: &Cursor,
        skip: usize,
        take: usize,
        column: Option<&'static str>,
    ) -> Result<Vec<Cells>, ReadError> {
        self.reads += 1;
        if self.transient > 0 {
            self.transient -= 1;
            self.broken = true;
            return Err(ReadError::Decode("Never got DONE token".into()));
        }
        assert!(!self.broken, "a failed connection was reused");
        let page: Vec<_> = self.after(at).into_iter().skip(skip).take(take).collect();
        let selected: Vec<&'static str> = column.map_or(COLUMNS.to_vec(), |c| vec![c]);
        if page
            .iter()
            .any(|(_, _, r)| r.poison.iter().any(|c| selected.contains(c)))
        {
            self.broken = true;
            return Err(ReadError::Decode("invalid token type".into()));
        }
        Ok(page
            .into_iter()
            .map(|(file, offset, row)| {
                selected
                    .iter()
                    .map(|c| {
                        if self.mismatch == Some(*c) {
                            (*c, wide("wrong"))
                        } else {
                            (*c, Self::cell(file, offset, row, c))
                        }
                    })
                    .collect()
            })
            .collect())
    }

    async fn newest(&mut self, at: &Cursor) -> Result<Vec<(Block, i64)>, ReadError> {
        let mut blocks: Vec<(Block, i64)> = Vec::new();
        for (file, offset, _) in self.after(at) {
            let block = Block {
                file: file.to_string(),
                offset,
            };
            match blocks.last_mut() {
                Some((last, count)) if *last == block => *count += 1,
                _ => blocks.push((block, 1)),
            }
        }
        Ok(blocks.into_iter().rev().take(2).collect())
    }

    fn columns(&self) -> Vec<&'static str> {
        COLUMNS.to_vec()
    }

    fn reconnect(&mut self) {
        self.broken = false;
    }
}

struct Run {
    sim: Sim,
    pager: Pager,
    cursor: Cursor,
    batch: usize,
    events: Vec<AuditEvent>,
    state: tempfile::TempDir,
}

impl Run {
    fn new(batch: usize) -> Self {
        Self {
            sim: Sim::default(),
            pager: Pager::default(),
            cursor: Cursor::default(),
            batch,
            events: Vec::new(),
            state: tempfile::tempdir().unwrap(),
        }
    }

    /// One poll; `commit` false is a crash before the cursor was saved. Returns
    /// how many events were committed.
    async fn poll(&mut self, commit: bool) -> Result<usize, String> {
        let page = self
            .pager
            .page(&mut self.sim, &self.cursor, self.batch)
            .await;
        self.sim.broken = false;
        let page = page?;
        let (next, events) = settle(&self.cursor, &page, "i", &[]);
        if !commit {
            return Ok(0);
        }
        self.cursor = next;
        let n = events.len();
        self.events.extend(events);
        Ok(n)
    }

    /// A process restart: only the cursor file survives.
    fn restart(&mut self) {
        let path = self.state.path().join("c.cursor");
        self.cursor.save(&path).unwrap();
        self.cursor = Cursor::load(&path).unwrap();
        self.pager = Pager::default();
    }

    /// Polls until nothing new arrives, within a bound.
    async fn drain(&mut self) {
        let mut idle = 0;
        for _ in 0..2_000 {
            match self.poll(true).await {
                Ok(0) => idle += 1,
                Ok(_) => idle = 0,
                Err(_) => idle = 0,
            }
            if idle == 3 {
                return;
            }
        }
        panic!("did not settle: cursor {}", self.cursor.describe());
    }

    fn append(&mut self, file: u64, new_block: bool, row: SimRow) {
        let blocks = self.sim.files.entry(name(file)).or_default();
        if new_block || blocks.is_empty() {
            let offset = blocks.last().map_or(3_584, |(o, _)| o + 4_096);
            blocks.push((offset, Vec::new()));
        }
        blocks.last_mut().unwrap().1.push(row);
    }

    /// Every row in the files was delivered exactly once.
    fn check(&self, what: &str) {
        let mut wanted: Vec<u64> = self
            .sim
            .files
            .values()
            .flatten()
            .flat_map(|(_, rows)| rows.iter().map(|r| r.id))
            .collect();
        wanted.sort_unstable();
        let mut got: Vec<u64> = self
            .events
            .iter()
            .map(|e| {
                let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
                raw["statement"].as_str().unwrap().parse().unwrap()
            })
            .collect();
        got.sort_unstable();
        let missing = wanted.len().saturating_sub(got.len());
        assert!(
            got == wanted,
            "{what}: {} of {} delivered ({missing} missing)",
            got.len(),
            wanted.len()
        );
    }
}

fn row(id: u64, time: u64) -> SimRow {
    SimRow {
        id,
        time,
        poison: Vec::new(),
    }
}

/// Deterministic pseudo random numbers.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

#[tokio::test]
async fn pages_that_end_inside_a_block_lose_nothing() {
    // The live case: more rows than a page, many of them sharing one offset.
    let mut run = Run::new(10);
    for id in 0..47 {
        run.append(1, id % 7 == 0, row(id, id));
    }
    run.drain().await;
    run.check("pages of 10 over blocks of 7");
}

#[tokio::test]
async fn every_row_is_delivered_once_whatever_happens() {
    for seed in 0..150 {
        let mut rng = Rng(seed);
        let mut run = Run::new(1 + usize::try_from(rng.below(12)).unwrap());
        let (mut id, mut file) = (0, 1);
        for _ in 0..12 {
            for _ in 0..rng.below(25) {
                if rng.below(20) == 0 {
                    file += 1;
                }
                // Ties and late rows: the time is not ordered by position.
                let time = (id / 3 + rng.below(4)).saturating_sub(2);
                // New rows may also land in the block already read. Some rows
                // have a column the driver cannot decode.
                let mut next = row(id, time);
                if rng.below(40) == 0 {
                    next.poison = vec![
                        ["object_name", "succeeded", "action_id"]
                            [usize::try_from(rng.below(3)).unwrap()],
                    ];
                }
                run.append(file, rng.below(4) == 0, next);
                id += 1;
            }
            match rng.below(6) {
                0 => run.restart(),
                1 => {
                    let _ = run.poll(false).await;
                }
                // Short and long outages of undecodable answers.
                2 => run.sim.transient = 1 + u32::try_from(rng.below(8)).unwrap(),
                _ => {}
            }
            let _ = run.poll(true).await;
        }
        run.drain().await;
        run.check(&format!("seed {seed}"));
        // Only the rows that cannot be decoded are marked.
        let poisoned = run
            .sim
            .files
            .values()
            .flatten()
            .flat_map(|(_, rows)| rows)
            .filter(|r| !r.poison.is_empty())
            .count();
        let marked = run
            .events
            .iter()
            .filter(|e| e.raw.contains("\"unreadable\":["))
            .count();
        assert_eq!(marked, poisoned, "seed {seed}");
    }
}

#[tokio::test]
async fn transient_protocol_errors_degrade_nothing() {
    let mut run = Run::new(5);
    for id in 0..5 {
        run.append(1, false, row(id, id));
    }
    run.sim.transient = 2;
    assert!(run.poll(true).await.is_err() && run.poll(true).await.is_err());
    run.drain().await;
    run.check("two transient errors");
    assert!(run.events.iter().all(|e| !e.raw.contains("unreadable")));
}

#[tokio::test]
async fn a_persistent_error_on_every_row_never_advances() {
    let mut run = Run::new(5);
    for id in 0..5 {
        run.append(1, false, row(id, id));
    }
    run.sim.transient = u32::MAX;
    for _ in 0..10 {
        assert!(run.poll(true).await.is_err());
    }
    assert_eq!(run.cursor, Cursor::default());
    assert!(run.events.is_empty());
}

#[tokio::test]
async fn one_bad_row_keeps_every_column_that_can_be_read() {
    let mut run = Run::new(4);
    for id in 0..9 {
        let mut r = row(id, id);
        if id == 5 {
            r.poison = vec!["object_name"];
        }
        run.append(1, id % 3 == 0, r);
    }
    run.drain().await;
    run.check("one poisoned column");
    let bad: Vec<_> = run
        .events
        .iter()
        .filter(|e| e.raw.contains("unreadable"))
        .collect();
    assert_eq!(bad.len(), 1);
    let raw: serde_json::Value = serde_json::from_str(&bad[0].raw).unwrap();
    assert_eq!(raw["unreadable"], serde_json::json!(["object_name"]));
    assert!(raw["object_name"].is_null());
    assert_eq!(raw["succeeded"], true);
    assert_eq!(raw["class_type"], "RL");
    assert_eq!(bad[0].principal, "sa");
    assert!(bad[0].success);
    assert_eq!(bad[0].action, "ADD_MEMBER");
}

#[tokio::test]
async fn an_unknown_result_is_not_reported_as_a_failure() {
    let mut run = Run::new(4);
    run.append(1, false, row(0, 0));
    let mut bad = row(1, 1);
    bad.poison = vec!["succeeded"];
    run.append(1, false, bad);
    run.drain().await;
    let e = run
        .events
        .iter()
        .find(|e| e.raw.contains("unreadable"))
        .unwrap();
    let raw: serde_json::Value = serde_json::from_str(&e.raw).unwrap();
    assert!(raw["succeeded"].is_null());
    assert_eq!(e.action, "UNREADABLE_RECORD");
    assert!(e.success, "an unknown result must not count as denied");
}

#[tokio::test]
async fn rows_nothing_can_decode_or_place_do_not_block_or_repeat() {
    for poison in [
        COLUMNS.to_vec(),
        vec!["audit_file_offset"],
        vec!["event_time"],
    ] {
        let mut run = Run::new(3);
        for id in 0..8 {
            let mut r = row(id, id);
            if id == 2 || id == 7 {
                r.poison = poison.clone();
            }
            run.append(1, id % 2 == 0, r);
        }
        run.drain().await;
        // The bad rows may not carry their id; count the events.
        assert_eq!(run.events.len(), 8, "{poison:?}");
        run.append(1, true, row(8, 8));
        run.drain().await;
        assert_eq!(run.events.len(), 9, "{poison:?}");
    }
}

#[tokio::test]
async fn a_column_of_the_wrong_type_on_every_row_stops_the_reading() {
    let mut run = Run::new(5);
    for id in 0..5 {
        run.append(1, false, row(id, id));
    }
    run.sim.mismatch = Some("session_id");
    let error = run.poll(true).await.unwrap_err();
    assert!(error.contains("session_id"), "{error}");
    assert_eq!(run.cursor, Cursor::default());
}

#[tokio::test]
async fn an_older_cursor_neither_repeats_nor_loses_what_follows_it() {
    let mut run = Run::new(3);
    for id in 0..10 {
        run.append(1, id % 4 == 0, row(id, id));
    }
    // What an older agent saved: the row it delivered last (id 5).
    let path = run.state.path().join("c.cursor");
    std::fs::write(
        &path,
        format!(
            r#"{{"event_time":"2024-03-01T00:00:05.000000000","file_name":{},"offset":7680,"row_seq":1,"sequence":6}}"#,
            serde_json::to_string(&name(1)).unwrap()
        ),
    )
    .unwrap();
    run.cursor = Cursor::load(&path).unwrap();
    run.drain().await;
    let ids: Vec<u64> = run.events.iter().map(|e| e.sequence_no).collect();
    assert_eq!(ids, [7, 8, 9, 10]);
}

#[tokio::test]
async fn a_quiet_poll_reads_no_row_again_until_the_open_block_grows() {
    let mut run = Run::new(100);
    for id in 0..40 {
        run.append(1, id == 0, row(id, id));
    }
    run.drain().await;
    let reads = run.sim.reads;
    for _ in 0..5 {
        assert_eq!(run.poll(true).await, Ok(0));
    }
    assert_eq!(run.sim.reads, reads, "the open block was transferred again");
    run.append(1, false, row(40, 40));
    assert_eq!(run.poll(true).await, Ok(1));
    run.check("a row added to the open block");
}
